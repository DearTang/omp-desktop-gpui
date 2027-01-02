//! 技能列表与技能市场：读取项目 `.omp/skills`、用户 `~/.omp/agent/skills`、
//! `~/.omp/agent/managed-skills`、`~/.agent[s]/skills` 兼容目录与已安装插件里的
//! `SKILL.md`，并从插件市场缓存中筛出技能条目。只读写本地文件。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value as JsonValue;

use crate::host::AppDirs;
use crate::plugin_market::list_marketplace_catalogs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub path: String,
    /// project | user | managed | agents | plugin
    pub source: String,
    pub disabled: bool,
    /// 被哪些更高优先级来源的同名副本遮蔽（claude、plugin 等）。
    pub shadowed_by: Option<String>,
    pub plugin_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketSkill {
    pub name: String,
    pub marketplace: String,
    pub description: String,
    pub version: String,
    pub installed: bool,
}

fn skills_root(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join("skills"))
}

fn project_skills_root(cwd: &str) -> PathBuf {
    Path::new(cwd).join(".omp").join("skills")
}

/// 解析 `SKILL.md` 开头的 YAML frontmatter 的简单 `key: value` 行。
pub fn parse_frontmatter(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return map;
    }
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some((key, value)) = trimmed.split_once(':') {
            let value = value.trim().trim_matches('"').trim_matches('\'').to_string();
            map.insert(key.trim().to_string(), value);
        }
    }
    map
}

fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = trimmed.strip_prefix("---") else {
        return (None, trimmed);
    };
    let Some(rest) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return (None, trimmed);
    };
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']).trim() == "---" {
            return (Some(&rest[..offset]), &rest[offset + line.len()..]);
        }
        offset += line.len();
    }
    (None, trimmed)
}

fn build_skill_entry(
    dir: &Path,
    text: &str,
    source: &str,
    plugin_name: Option<&str>,
) -> Option<SkillEntry> {
    let name = dir.file_name()?.to_string_lossy().to_string();
    let meta = parse_frontmatter(text);
    let name = meta
        .get("name")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or(name);
    let description = meta.get("description").cloned().unwrap_or_else(|| {
        let (_, body) = split_frontmatter(text);
        body.lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| line.trim_start_matches('#').trim().to_string())
            .unwrap_or_default()
    });
    Some(SkillEntry {
        name,
        description,
        path: dir.to_string_lossy().to_string(),
        source: source.to_string(),
        disabled: false,
        shadowed_by: None,
        plugin_name: plugin_name.map(str::to_string),
    })
}

fn load_skills_from_dir(
    dir: &Path,
    source: &str,
    plugin_name: Option<&str>,
    include_self: bool,
) -> Vec<SkillEntry> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut skills = Vec::new();
    let mut push_skill = |path: &Path, skill_md: &Path| {
        let Ok(content) = fs::read_to_string(skill_md) else {
            return;
        };
        if let Some(entry) = build_skill_entry(path, &content, source, plugin_name) {
            skills.push(entry);
        }
    };
    if include_self {
        let own = dir.join("SKILL.md");
        if own.is_file() {
            push_skill(dir, &own);
        }
    }
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let skill_md = path.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        push_skill(&path, &skill_md);
    }
    skills.sort_by(|left, right| left.name.cmp(&right.name));
    skills
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(position) = star {
            pi = position + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

/// 列出各来源技能；同名时先出现的来源生效，其余来源记入 `shadowed_by`。
pub fn list_skills(dirs: &AppDirs, cwd: Option<&str>) -> Result<Vec<SkillEntry>, String> {
    let omp_dir = dirs.omp_dir()?;
    let config = crate::omp_config::read_config(dirs, cwd).ok();
    let ignored = config
        .as_ref()
        .map(|snapshot| snapshot.ignored_skills.clone())
        .unwrap_or_default();
    let disabled_skill_names: BTreeSet<String> = config
        .as_ref()
        .map(|snapshot| {
            snapshot
                .disabled_extensions
                .iter()
                .filter_map(|item| item.strip_prefix("skill:").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let is_disabled = |name: &str| {
        ignored.iter().any(|pattern| glob_match(pattern, name))
            || disabled_skill_names.contains(name)
    };

    let mut entries: Vec<SkillEntry> = Vec::new();
    let mut winners: BTreeMap<String, usize> = BTreeMap::new();
    let mut absorb = |skill: SkillEntry, shadow: &str, entries: &mut Vec<SkillEntry>| {
        if let Some(&index) = winners.get(&skill.name) {
            let existing = &mut entries[index];
            let marker = match &skill.plugin_name {
                Some(_) if shadow == "plugin" => "plugin".to_string(),
                _ => shadow.to_string(),
            };
            match &mut existing.shadowed_by {
                Some(current) => {
                    if !current.split(", ").any(|item| item == marker) {
                        current.push_str(", ");
                        current.push_str(&marker);
                    }
                }
                None => existing.shadowed_by = Some(marker),
            }
            return;
        }
        let mut skill = skill;
        skill.disabled = is_disabled(&skill.name);
        winners.insert(skill.name.clone(), entries.len());
        entries.push(skill);
    };

    if let Some(cwd) = cwd.map(str::trim).filter(|value| !value.is_empty()) {
        for skill in load_skills_from_dir(&project_skills_root(cwd), "project", None, false) {
            absorb(skill, "project", &mut entries);
        }
    }
    for skill in load_skills_from_dir(&omp_dir.join("skills"), "user", None, false) {
        absorb(skill, "user", &mut entries);
    }
    for skill in load_skills_from_dir(&omp_dir.join("managed-skills"), "managed", None, false) {
        absorb(skill, "managed", &mut entries);
    }
    if let Some(home) = dirs.home_dir() {
        for root in [
            home.join(".agent").join("skills"),
            home.join(".agents").join("skills"),
        ] {
            for skill in load_skills_from_dir(&root, "agents", None, false) {
                absorb(skill, "agents", &mut entries);
            }
        }
    }
    if let Some(plugins_dir) = omp_dir.parent().map(|parent| parent.join("plugins")) {
        for skill in plugin_skill_entries(&plugins_dir) {
            absorb(skill, "plugin", &mut entries);
        }
    }
    if let Some(home) = dirs.home_dir() {
        let claude_dir = home.join(".claude").join("skills");
        for skill in load_skills_from_dir(&claude_dir, "claude", None, false) {
            absorb(skill, "claude", &mut entries);
        }
    }
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(entries)
}

// ============ 插件技能 ============

fn read_installed_plugins(plugins_dir: &Path) -> Vec<(String, String, String)> {
    let Ok(text) = fs::read_to_string(plugins_dir.join("installed_plugins.json")) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<JsonValue>(&text) else {
        return Vec::new();
    };
    let Some(map) = root.get("plugins").and_then(JsonValue::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, entries) in map {
        let Some(first) = entries.as_array().and_then(|items| items.first()) else {
            continue;
        };
        let install_path = first
            .get("installPath")
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if install_path.is_empty() {
            continue;
        }
        let name = key.split('@').next().unwrap_or(key).trim();
        if name.is_empty() {
            continue;
        }
        out.push((key.clone(), name.to_string(), install_path));
    }
    out
}

fn disabled_plugin_names(plugins_dir: &Path) -> BTreeSet<String> {
    let Ok(text) = fs::read_to_string(plugins_dir.join("omp-plugins.lock.json")) else {
        return BTreeSet::new();
    };
    let Ok(root) = serde_json::from_str::<JsonValue>(&text) else {
        return BTreeSet::new();
    };
    root.get("plugins")
        .and_then(JsonValue::as_object)
        .map(|map| {
            map.iter()
                .filter(|(_, value)| {
                    value.get("enabled").and_then(JsonValue::as_bool) == Some(false)
                })
                .map(|(name, _)| name.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn read_npm_package_name(base: &Path) -> Option<String> {
    let text = fs::read_to_string(base.join("package.json")).ok()?;
    let value: JsonValue = serde_json::from_str(&text).ok()?;
    let name = value.get("name").and_then(JsonValue::as_str)?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn plugin_lock_keys(plugin_id: &str, base: &Path) -> Vec<String> {
    let mut keys = vec![plugin_id.to_string()];
    let mut segments = plugin_id.split('@');
    let name = segments.next().unwrap_or(plugin_id).trim().to_string();
    let marketplace = segments.next().unwrap_or("").trim().to_string();
    if !name.is_empty() {
        keys.push(name);
    }
    if !marketplace.is_empty() {
        keys.push(marketplace);
    }
    if let Some(npm_name) = read_npm_package_name(base) {
        keys.push(npm_name);
    }
    keys
}

fn is_plugin_disabled(disabled: &BTreeSet<String>, plugin_id: &str, base: &Path) -> bool {
    plugin_lock_keys(plugin_id, base)
        .iter()
        .any(|key| disabled.contains(key))
}

fn plugin_skill_roots(base: &Path, manifest: &JsonValue) -> Vec<PathBuf> {
    let mut entries: Vec<String> = Vec::new();
    match manifest.get("skills") {
        Some(JsonValue::String(value)) => {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                entries.push(trimmed.to_string());
            }
        }
        Some(JsonValue::Array(items)) => {
            for item in items {
                if let Some(value) = item.as_str() {
                    let trimmed = value.trim();
                    if !trimmed.is_empty() {
                        entries.push(trimmed.to_string());
                    }
                }
            }
        }
        _ => {}
    }
    if entries.is_empty() {
        return vec![base.join("skills")];
    }
    let real_base = base.canonicalize().ok();
    let mut roots: Vec<PathBuf> = Vec::new();
    for relative in entries {
        let relative = relative.replace('\\', "/");
        if relative.split('/').any(|segment| segment == "..") {
            continue;
        }
        let path = base.join(relative);
        if !path.is_dir() {
            continue;
        }
        if let Some(real_base) = &real_base {
            let Ok(real) = path.canonicalize() else {
                continue;
            };
            if !real.starts_with(real_base) {
                continue;
            }
        }
        if !roots.contains(&path) {
            roots.push(path);
        }
    }
    roots
}

fn read_plugin_manifest(base: &Path, plugin_name: &str) -> Option<JsonValue> {
    for relative in [
        ".claude-plugin/plugin.json",
        ".omp-plugin/plugin.json",
        "plugin.json",
    ] {
        let Ok(text) = fs::read_to_string(base.join(relative)) else {
            continue;
        };
        if let Ok(value) = serde_json::from_str::<JsonValue>(&text) {
            if value.is_object() {
                return Some(value);
            }
        }
    }
    for relative in [".claude-plugin/marketplace.json", "marketplace.json"] {
        let Ok(text) = fs::read_to_string(base.join(relative)) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<JsonValue>(&text) else {
            continue;
        };
        let Some(items) = value.get("plugins").and_then(JsonValue::as_array) else {
            continue;
        };
        let named = items.iter().find(|item| {
            item.get("name")
                .and_then(JsonValue::as_str)
                .is_some_and(|name| name == plugin_name)
        });
        let with_skills: Vec<&JsonValue> = items
            .iter()
            .filter(|item| item.get("skills").is_some())
            .collect();
        let picked = named.or_else(|| {
            if with_skills.len() == 1 {
                Some(with_skills[0])
            } else {
                None
            }
        })?;
        return Some(picked.clone());
    }
    None
}

fn plugin_cache_dir(plugins_dir: &Path, plugin_id: &str, install_path: &str) -> Option<PathBuf> {
    let trimmed = install_path.trim();
    if !trimmed.is_empty() {
        let direct = PathBuf::from(trimmed);
        if direct.is_dir() {
            return Some(direct);
        }
        let joined = plugins_dir.join(trimmed.trim_start_matches(['/', '\\']));
        if joined.is_dir() {
            return Some(joined);
        }
    }
    let mut segments = plugin_id.split('@');
    let name = segments.next().unwrap_or(plugin_id);
    let marketplace = segments.next().unwrap_or("");
    let prefix = if marketplace.is_empty() {
        format!("{name}___")
    } else {
        format!("{marketplace}___{name}___")
    };
    let cache = plugins_dir.join("cache").join("plugins");
    let mut candidates: Vec<(PathBuf, Vec<u64>)> = fs::read_dir(&cache)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter_map(|path| {
            let name = path.file_name().and_then(|value| value.to_str())?;
            if !name.starts_with(&prefix) {
                return None;
            }
            let version = name.rsplit("___").next().unwrap_or("");
            let parts: Vec<u64> = version
                .split('.')
                .map(|part| part.parse::<u64>().unwrap_or(0))
                .collect();
            Some((path, parts))
        })
        .collect();
    candidates.sort_by(|left, right| {
        let len = left.1.len().max(right.1.len());
        for index in 0..len {
            let a = left.1.get(index).copied().unwrap_or(0);
            let b = right.1.get(index).copied().unwrap_or(0);
            match a.cmp(&b) {
                std::cmp::Ordering::Equal => continue,
                other => return other,
            }
        }
        std::cmp::Ordering::Equal
    });
    candidates.pop().map(|(path, _)| path)
}

fn plugin_skill_entries(plugins_dir: &Path) -> Vec<SkillEntry> {
    let disabled = disabled_plugin_names(plugins_dir);
    let mut out = Vec::new();
    for (plugin_id, plugin_name, install_path) in read_installed_plugins(plugins_dir) {
        let Some(base) = plugin_cache_dir(plugins_dir, &plugin_id, &install_path) else {
            continue;
        };
        if is_plugin_disabled(&disabled, &plugin_id, &base) {
            continue;
        }
        let Some(manifest) = read_plugin_manifest(&base, &plugin_name) else {
            continue;
        };
        for root in plugin_skill_roots(&base, &manifest) {
            out.extend(load_skills_from_dir(
                &root,
                "plugin",
                Some(&plugin_name),
                true,
            ));
        }
    }
    out
}

/// 从市场缓存中筛出技能类条目（`category` 含 `skill` 或名称/描述来自技能市场）。
pub fn list_market_skills(dirs: &AppDirs) -> Result<Vec<MarketSkill>, String> {
    let installed: BTreeSet<String> = list_skills(dirs, None)?
        .into_iter()
        .map(|skill| skill.name)
        .collect();
    let mut skills = Vec::new();
    for catalog in list_marketplace_catalogs(dirs)? {
        let marketplace_is_skills = catalog.name.to_lowercase().contains("skill");
        for plugin in catalog.plugins {
            let is_skill = plugin.category.to_lowercase().contains("skill")
                || (plugin.category.is_empty() && marketplace_is_skills);
            if !is_skill {
                continue;
            }
            skills.push(MarketSkill {
                installed: installed.contains(&plugin.name),
                name: plugin.name,
                marketplace: plugin.marketplace,
                description: plugin.description,
                version: plugin.version,
            });
        }
    }
    skills.sort_by(|left, right| {
        left.marketplace
            .cmp(&right.marketplace)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(skills)
}

fn skill_dir(dirs: &AppDirs, cwd: Option<&str>, scope: &str, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
    {
        return Err(format!("技能名称不合法：{name}"));
    }
    match scope {
        "project" => {
            let cwd = cwd
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "项目级技能需要先选择工作区".to_string())?;
            Ok(project_skills_root(cwd).join(name))
        }
        "managed" => Ok(dirs.omp_dir()?.join("managed-skills").join(name)),
        "user" => Ok(skills_root(dirs)?.join(name)),
        other => Err(format!("不支持操作该来源的技能：{other}")),
    }
}

/// 删除本地技能目录；只允许删除技能根目录下的一级子目录。
pub fn delete_skill(
    dirs: &AppDirs,
    cwd: Option<&str>,
    scope: &str,
    name: &str,
) -> Result<(), String> {
    let dir = skill_dir(dirs, cwd, scope, name)?;
    if !dir.is_dir() {
        return Err(format!("未找到技能：{name}"));
    }
    fs::remove_dir_all(&dir).map_err(|error| format!("删除技能失败：{error}"))
}

/// 技能名会进入 `skill:<name>` 禁用 id、目录名与 frontmatter，收紧到稳定的
/// ASCII 标识符集合；路径分隔符、盘符、控制字符和首尾标记均拒绝。
pub fn validate_skill_name(value: &str) -> Result<String, String> {
    const MAX_SKILL_NAME_CHARS: usize = 100;
    let name = value.trim();
    if name.is_empty() {
        return Err("技能名不能为空".into());
    }
    if name.starts_with('.') {
        return Err("技能名不能以点开头".into());
    }
    if ['/', '\\', ':', '*', '?', '"', '<', '>', '|']
        .iter()
        .any(|ch| name.contains(*ch))
    {
        return Err("技能名包含非法字符".into());
    }
    if name.chars().count() > MAX_SKILL_NAME_CHARS {
        return Err(format!("技能名过长（上限 {MAX_SKILL_NAME_CHARS} 字符）"));
    }
    if name.starts_with('-') || name.ends_with('-') || name.ends_with('.') {
        return Err("技能名首尾不能使用连字符或点号".into());
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err("技能名只能包含 ASCII 字母、数字、点、下划线和连字符".into());
    }
    Ok(name.to_string())
}

const MANAGED_SKILL_KEYS: [&str; 2] = ["name", "description"];
const HIDDEN_SKILL_KEYS: [&str; 3] = [
    "hide",
    "disable-model-invocation",
    "disableModelInvocation",
];
const SKILL_BACKUP_KEEP: usize = 10;

fn build_skill_frontmatter(
    old: Option<&str>,
    name: &str,
    description: &str,
    hidden: Option<bool>,
) -> String {
    let mut map = serde_yaml::Mapping::new();
    if let Some(old) = old {
        let (front, _) = split_frontmatter(old);
        if let Some(front) = front {
            if let Ok(serde_yaml::Value::Mapping(existing)) =
                serde_yaml::from_str::<serde_yaml::Value>(front)
            {
                for (key, value) in existing {
                    let Some(key) = key.as_str() else {
                        continue;
                    };
                    if key.is_empty() || MANAGED_SKILL_KEYS.contains(&key) {
                        continue;
                    }
                    if hidden.is_some() && HIDDEN_SKILL_KEYS.contains(&key) {
                        continue;
                    }
                    map.insert(serde_yaml::Value::String(key.to_string()), value);
                }
            }
        }
    }
    map.insert(
        serde_yaml::Value::String("name".into()),
        serde_yaml::Value::String(name.to_string()),
    );
    map.insert(
        serde_yaml::Value::String("description".into()),
        serde_yaml::Value::String(description.trim().to_string()),
    );
    if hidden == Some(true) {
        map.insert(
            serde_yaml::Value::String("hide".into()),
            serde_yaml::Value::Bool(true),
        );
    }
    let rendered = serde_yaml::to_string(&serde_yaml::Value::Mapping(map)).unwrap_or_default();
    format!("---\n{rendered}---\n\n")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn copy_dir_recursive(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let source = entry.path();
        let target = to.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&source, &target)?;
        } else {
            fs::copy(&source, &target)?;
        }
    }
    Ok(())
}

fn prune_backups(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    while names.len() > keep {
        let oldest = names.remove(0);
        let _ = fs::remove_dir_all(dir.join(oldest));
    }
}

/// 覆盖前把整个技能目录快照到 `~/.omp/agent/.ompdesktop/skill-backups/<name>/<stamp>/`。
fn backup_skill_dir(dirs: &AppDirs, skill_dir: &Path) -> Result<(), String> {
    let root = dirs.omp_dir()?.join(".ompdesktop").join("skill-backups");
    let Some(name) = skill_dir.file_name().and_then(|value| value.to_str()) else {
        return Err("技能目录名无效".into());
    };
    if !skill_dir.join("SKILL.md").is_file() {
        return Ok(());
    }
    let target = root.join(name).join(now_ms().to_string());
    copy_dir_recursive(skill_dir, &target).map_err(|error| format!("备份技能失败：{error}"))?;
    prune_backups(&root.join(name), SKILL_BACKUP_KEEP);
    Ok(())
}

/// 保存技能（新建或覆盖）：写 `SKILL.md`，保留已有 frontmatter 未知字段，覆盖前备份。
pub fn save_skill(
    dirs: &AppDirs,
    cwd: Option<&str>,
    scope: &str,
    name: &str,
    description: &str,
    content: &str,
    hidden: Option<bool>,
) -> Result<(), String> {
    let name = validate_skill_name(name)?;
    let dir = match scope {
        "project" => {
            let project = cwd
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or("项目级技能需要先选择工作区")?;
            let workspace = Path::new(project);
            if !workspace.is_absolute() {
                return Err(format!("工作区必须是绝对路径：{project}"));
            }
            if !workspace.is_dir() {
                return Err(format!("工作区目录不存在或不可访问：{project}"));
            }
            workspace.join(".omp").join("skills").join(&name)
        }
        _ => skills_root(dirs)?.join(&name),
    };
    fs::create_dir_all(&dir).map_err(|error| format!("创建技能目录失败：{error}"))?;
    let skill_md = dir.join("SKILL.md");
    if skill_md.is_file() {
        if let Err(error) = backup_skill_dir(dirs, &dir) {
            log::warn!("技能备份失败：{name}：{error}");
        }
    }
    let old = fs::read_to_string(&skill_md).ok();
    let front = build_skill_frontmatter(old.as_deref(), &name, description, hidden);
    let body = format!("{front}{}\n", content.trim());
    crate::file_storage::atomic_write(&skill_md, body.as_bytes())
        .map_err(|error| format!("写入 SKILL.md 失败：{error}"))
}

/// 注册表搜索（`omp skill search --json`）的单条结果。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct RegistrySkillHit {
    pub name: String,
    pub spec: String,
    pub version: String,
    pub description: String,
    pub owner: String,
    pub downloads: u64,
}

/// 解析 `omp skill search <q> --json`：`{total, page, perPage, hits: [...]}`。
/// 字段名在不同版本可能变化，按多个候选键取值，缺失时留空。
pub fn parse_skill_search(output: &str) -> Result<Vec<RegistrySkillHit>, String> {
    let root: JsonValue = serde_json::from_str(output.trim())
        .map_err(|error| format!("解析技能搜索输出失败：{error}"))?;
    let hits = root
        .get("hits")
        .and_then(JsonValue::as_array)
        .ok_or("技能搜索输出缺少 hits 数组")?;
    let text = |value: &JsonValue, keys: &[&str]| -> String {
        keys.iter()
            .find_map(|key| value.get(*key).and_then(JsonValue::as_str))
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .unwrap_or_default()
            .to_string()
    };
    Ok(hits
        .iter()
        .map(|hit| {
            let name = text(hit, &["name", "package", "packageName", "fullName"]);
            let owner = text(hit, &["owner", "scope", "author"]);
            let explicit = text(hit, &["spec", "id"]);
            let spec = if !explicit.is_empty() {
                explicit
            } else if name.is_empty() {
                String::new()
            } else if name.starts_with('@') {
                name.clone()
            } else if !owner.is_empty() {
                format!("@{owner}/{name}")
            } else {
                name.clone()
            };
            RegistrySkillHit {
                name,
                spec,
                version: text(hit, &["version", "latestVersion"]),
                description: text(hit, &["description", "summary"]),
                owner,
                downloads: hit
                    .get("downloads")
                    .or_else(|| hit.get("downloadCount"))
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(0),
            }
        })
        .filter(|hit| !hit.name.is_empty() || !hit.spec.is_empty())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: &Path) -> AppDirs {
        AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    fn write_skill(root: &Path, dir: &str, front: &str) {
        let path = root.join(dir);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("SKILL.md"), front).unwrap();
    }

    #[test]
    fn frontmatter_parsing() {
        let meta = parse_frontmatter("---\nname: \"demo\"\ndescription: 演示技能\n---\n# body\n");
        assert_eq!(meta.get("name").map(String::as_str), Some("demo"));
        assert_eq!(meta.get("description").map(String::as_str), Some("演示技能"));
        assert!(parse_frontmatter("# no frontmatter").is_empty());
    }

    #[test]
    fn list_skills_merges_user_and_project_with_shadowing() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let project = temp.path().join("project");
        let user_skill = home.join(".omp/agent/skills/alpha");
        fs::create_dir_all(&user_skill).unwrap();
        fs::write(
            user_skill.join("SKILL.md"),
            "---\nname: alpha\ndescription: 用户级\n---\n",
        )
        .unwrap();
        let user_dup = home.join(".omp/agent/skills/shared");
        fs::create_dir_all(&user_dup).unwrap();
        fs::write(user_dup.join("SKILL.md"), "# user shared\n").unwrap();
        let project_dup = project.join(".omp/skills/shared");
        fs::create_dir_all(&project_dup).unwrap();
        fs::write(
            project_dup.join("SKILL.md"),
            "---\nname: shared\ndescription: 项目级\n---\n",
        )
        .unwrap();
        let dirs = dirs(&home);
        let skills = list_skills(&dirs, Some(project.to_str().unwrap())).unwrap();
        assert_eq!(skills.len(), 2);
        assert_eq!(skills[0].name, "alpha");
        assert_eq!(skills[0].source, "user");
        let shared = skills.iter().find(|skill| skill.name == "shared").unwrap();
        assert_eq!(shared.source, "project");
        assert_eq!(shared.description, "项目级");
        assert_eq!(shared.shadowed_by.as_deref(), Some("user"));
    }

    #[test]
    fn list_skills_covers_managed_agents_plugin_and_claude_shadow() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        write_skill(
            &home.join(".omp/agent/managed-skills"),
            "managed-one",
            "---\nname: managed-one\ndescription: 自动习得\n---\n",
        );
        write_skill(
            &home.join(".agents/skills"),
            "agent-one",
            "---\nname: agent-one\ndescription: agents\n---\n",
        );
        write_skill(
            &home.join(".claude/skills"),
            "managed-one",
            "---\nname: managed-one\ndescription: claude 副本\n---\n",
        );
        let plugins_dir = home.join(".omp/plugins");
        let plugin_base = plugins_dir.join("cache/plugins/demo___pack___1.0.0");
        fs::create_dir_all(plugin_base.join(".claude-plugin")).unwrap();
        fs::write(
            plugin_base.join(".claude-plugin/plugin.json"),
            r#"{"name":"pack","skills":["skills"]}"#,
        )
        .unwrap();
        write_skill(
            &plugin_base.join("skills"),
            "plugin-one",
            "---\nname: plugin-one\ndescription: 插件技能\n---\n",
        );
        fs::create_dir_all(&plugins_dir).unwrap();
        fs::write(
            plugins_dir.join("installed_plugins.json"),
            format!(
                r#"{{"version":2,"plugins":{{"pack@demo":[{{"scope":"user","installPath":"{}","version":"1.0.0"}}]}}}}"#,
                plugin_base.display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let dirs = dirs(&home);
        let skills = list_skills(&dirs, None).unwrap();
        let names: Vec<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
        assert_eq!(names, vec!["agent-one", "managed-one", "plugin-one"]);
        let managed = skills.iter().find(|skill| skill.name == "managed-one").unwrap();
        assert_eq!(managed.source, "managed");
        assert_eq!(managed.shadowed_by.as_deref(), Some("claude"));
        let plugin = skills.iter().find(|skill| skill.name == "plugin-one").unwrap();
        assert_eq!(plugin.source, "plugin");
        assert_eq!(plugin.plugin_name.as_deref(), Some("pack"));
    }

    #[test]
    fn disabled_flags_follow_ignored_glob_and_disabled_extensions() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        write_skill(
            &home.join(".omp/agent/skills"),
            "git-flow",
            "---\nname: git-flow\ndescription: 流程\n---\n",
        );
        write_skill(
            &home.join(".omp/agent/skills"),
            "review",
            "---\nname: review\ndescription: 审查\n---\n",
        );
        write_skill(
            &home.join(".omp/agent/skills"),
            "plain",
            "---\nname: plain\ndescription: 普通\n---\n",
        );
        fs::create_dir_all(home.join(".omp/agent")).unwrap();
        fs::write(
            home.join(".omp/agent/config.yml"),
            "skills:\n  ignoredSkills:\n    - git-*\ndisabledExtensions:\n    - skill:review\n    - mcp:demo\n",
        )
        .unwrap();
        let dirs = dirs(&home);
        let skills = list_skills(&dirs, None).unwrap();
        let flag = |name: &str| skills.iter().find(|skill| skill.name == name).unwrap().disabled;
        assert!(flag("git-flow"));
        assert!(flag("review"));
        assert!(!flag("plain"));
    }

    #[test]
    fn glob_matching() {
        assert!(glob_match("git-*", "git-flow"));
        assert!(glob_match("*test*", "my-test-x"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "ac"));
        assert!(!glob_match("abc", "abcd"));
        assert!(glob_match("*", "anything"));
    }

    #[test]
    fn set_skill_enabled_writes_ignored_and_cleans_disabled_extensions() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        fs::create_dir_all(home.join(".omp/agent")).unwrap();
        fs::write(
            home.join(".omp/agent/config.yml"),
            "skills:\n  ignoredSkills:\n    - old\ndisabledExtensions:\n    - skill:review\n    - mcp:demo\nfuture:\n  keep: true\n",
        )
        .unwrap();
        let dirs = dirs(&home);
        assert!(crate::app_state::initialize(&dirs));
        crate::omp_config::set_skill_enabled(&dirs, "review", true).unwrap();
        let snapshot = crate::omp_config::read_config(&dirs, None).unwrap();
        assert_eq!(snapshot.ignored_skills, vec!["old".to_string()]);
        assert_eq!(snapshot.disabled_extensions, vec!["mcp:demo".to_string()]);
        assert!(snapshot.raw.contains("future:"));
        crate::omp_config::set_skill_enabled(&dirs, "review", false).unwrap();
        let snapshot = crate::omp_config::read_config(&dirs, None).unwrap();
        assert!(snapshot.ignored_skills.contains(&"review".to_string()));
        assert_eq!(snapshot.disabled_extensions, vec!["mcp:demo".to_string()]);
        crate::app_state::release_writer(&dirs);
    }

    #[test]
    fn save_skill_validates_name_and_preserves_frontmatter() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let dirs = dirs(&home);
        assert!(save_skill(&dirs, None, "user", "../escape", "描述", "正文", None).is_err());
        assert!(save_skill(&dirs, None, "user", "demo-skill", "描述", "正文", None).is_ok());
        let path = home.join(".omp/agent/skills/demo-skill/SKILL.md");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("name: demo-skill"));
        assert!(text.contains("description: 描述"));
        assert!(text.contains("正文"));
        fs::write(
            &path,
            "---\nname: demo-skill\ndescription: 旧\nversion: 2.0.0\ncustom:\n  nested: 1\n---\n\n旧正文\n",
        )
        .unwrap();
        assert!(save_skill(&dirs, None, "user", "demo-skill", "新描述", "新正文", Some(true)).is_ok());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("version: 2.0.0"));
        assert!(text.contains("nested: 1"));
        assert!(text.contains("description: 新描述"));
        assert!(text.contains("hide: true"));
        let backup_root = home.join(".omp/agent/.ompdesktop/skill-backups/demo-skill");
        assert!(fs::read_dir(&backup_root).unwrap().next().is_some());
    }

    #[test]
    fn market_skills_and_delete_guard() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let dirs = dirs(&home);
        let catalog = home.join(".omp/plugins/cache/marketplaces/skills-demo/marketplace.json");
        fs::create_dir_all(catalog.parent().unwrap()).unwrap();
        fs::write(
            &catalog,
            r#"{"name":"skills-demo","plugins":[
                {"name":"alpha","description":"A","category":"skill"},
                {"name":"other","description":"B","category":"plugin"}]}"#,
        )
        .unwrap();
        let skill = home.join(".omp/agent/skills/alpha");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), "# alpha\n").unwrap();
        let managed = home.join(".omp/agent/managed-skills/learned");
        fs::create_dir_all(&managed).unwrap();
        fs::write(managed.join("SKILL.md"), "# learned\n").unwrap();

        let market = list_market_skills(&dirs).unwrap();
        assert_eq!(market.len(), 1);
        assert!(market[0].installed);
        assert_eq!(market[0].marketplace, "skills-demo");

        assert!(delete_skill(&dirs, None, "user", "../escape").is_err());
        assert!(delete_skill(&dirs, None, "project", "alpha").is_err());
        delete_skill(&dirs, None, "user", "alpha").unwrap();
        assert!(!skill.exists());
        assert!(delete_skill(&dirs, None, "user", "alpha").is_err());
        delete_skill(&dirs, None, "managed", "learned").unwrap();
        assert!(!managed.exists());
    }

    #[test]
    fn parse_skill_search_reads_hits_and_builds_spec() {
        let hits = parse_skill_search(
            r#"{"total":2,"hits":[{"name":"pdf-tools","owner":"alice","version":"1.2.0","description":"PDF","downloads":42},{"package":"@bob/git-helper"}]}"#,
        )
        .unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].spec, "@alice/pdf-tools");
        assert_eq!(hits[0].version, "1.2.0");
        assert_eq!(hits[0].downloads, 42);
        assert_eq!(hits[1].spec, "@bob/git-helper");
        assert!(parse_skill_search("not json").is_err());
        assert!(parse_skill_search(r#"{"total":0}"#).is_err());
    }
}
