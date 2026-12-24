//! 会话 overlay 所需的能力发现子集：只读写 omp 配置与定义文件，
//! 不依赖 Tauri、不启动进程、不访问网络。

use serde::Deserialize;
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::file_storage::{atomic_write, config_path_in};

pub(crate) fn agent_dir() -> Option<PathBuf> {
    crate::host::try_host().and_then(|host| host.dirs().omp_dir().ok())
}

fn config_path() -> Option<PathBuf> {
    agent_dir().map(|dir| config_path_in(&dir))
}

pub(crate) fn read_config_yaml() -> Result<serde_yaml::Value, String> {
    let path = config_path().ok_or("无法定位用户主目录")?;
    if !path.is_file() {
        return Ok(serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));
    }
    let label = path.file_name().unwrap_or_default().to_string_lossy();
    let text = fs::read_to_string(&path).map_err(|e| format!("读取 {label} 失败：{e}"))?;
    let value: serde_yaml::Value =
        serde_yaml::from_str(&text).map_err(|e| format!("解析 {label} 失败：{e}"))?;
    Ok(normalize_config_yaml(value))
}

fn normalize_config_yaml(value: serde_yaml::Value) -> serde_yaml::Value {
    match value {
        // 空文件 / 只有注释时空配置，与 omp_config::read_root 同口径。
        serde_yaml::Value::Null => serde_yaml::Value::Mapping(serde_yaml::Mapping::new()),
        other => other,
    }
}

pub(crate) fn write_config_yaml(config: &serde_yaml::Value) -> Result<(), String> {
    let path = config_path().ok_or("无法定位用户主目录")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
    }
    let label = path.file_name().unwrap_or_default().to_string_lossy();
    let text = serde_yaml::to_string(config).map_err(|e| format!("序列化 {label} 失败：{e}"))?;
    atomic_write(&path, text.as_bytes())
}

/// 读取 config.yml 中 `a.b: [..]` 形式的字符串列表（键顺序即嵌套层级）。
pub(crate) fn config_string_list(config: &serde_yaml::Value, keys: &[&str]) -> Vec<String> {
    let Some(node) = yaml_at(config, keys) else {
        return Vec::new();
    };
    node.as_sequence()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 读取 config.yml 中 `a.b: { k: v }` 形式的字符串映射（键顺序即嵌套层级）。
pub(crate) fn config_string_map(
    config: &serde_yaml::Value,
    keys: &[&str],
) -> BTreeMap<String, String> {
    let Some(node) = yaml_at(config, keys) else {
        return BTreeMap::new();
    };
    node.as_mapping()
        .map(|mapping| {
            mapping
                .iter()
                .filter_map(|(k, v)| {
                    let name = k.as_str()?.trim().to_string();
                    let value = v.as_str()?.trim().to_string();
                    (!name.is_empty() && !value.is_empty()).then_some((name, value))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn yaml_at<'a>(value: &'a serde_yaml::Value, keys: &[&str]) -> Option<&'a serde_yaml::Value> {
    keys.iter().try_fold(value, |node, key| node.get(*key))
}

/** 解析 markdown frontmatter（serde_yaml 子集）+ 正文。 */
fn parse_frontmatter(content: &str) -> (serde_yaml::Value, String) {
    let empty = serde_yaml::Value::Mapping(serde_yaml::Mapping::new());
    let text = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or("").trim_end();
    if first.trim() != "---" {
        return (empty, text.to_string());
    }
    let mut yaml_lines: Vec<&str> = Vec::new();
    let mut body_start = text.len();
    let mut consumed = first.len() + 1;
    for line in lines {
        if line.trim_end().trim() == "---" {
            body_start = consumed + line.len();
            break;
        }
        yaml_lines.push(line);
        consumed += line.len() + 1;
    }
    let parsed = serde_yaml::from_str::<serde_yaml::Value>(&yaml_lines.join("\n")).unwrap_or(empty);
    let body = text[body_start..]
        .trim_start_matches('\n')
        .trim()
        .to_string();
    (parsed, body)
}

/** frontmatter 的 name：字符串、单元素/多元素序列与数字/布尔标量。 */
fn frontmatter_name(front: &serde_yaml::Value) -> Option<String> {
    match front.get("name")? {
        serde_yaml::Value::String(text) => {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        }
        serde_yaml::Value::Sequence(items) => {
            let name = items
                .iter()
                .filter_map(|item| item.as_str())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
                .join(",");
            (!name.is_empty()).then_some(name)
        }
        serde_yaml::Value::Number(number) => Some(number.to_string()),
        serde_yaml::Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn agent_file_name(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let (front, _) = parse_frontmatter(&content);
    frontmatter_name(&front).or_else(|| {
        path.file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
    })
}

fn load_agents_from_dir(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("md")
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|path| agent_file_name(&path))
        .collect()
}

/** 内置定义（agents-hub 同源）；只保留发现所需的名称与顺序。 */
fn bundled_subagent_names() -> Vec<&'static str> {
    vec![
        "scout",
        "designer",
        "reviewer",
        "security-reviewer",
        "librarian",
        "task",
        "sonic",
    ]
}

fn mcp_json_paths(cwd: Option<&str>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(cwd) = cwd.filter(|value| !value.trim().is_empty()) {
        let base = Path::new(cwd).join(".omp");
        paths.push(base.join("mcp.json"));
        paths.push(base.join(".mcp.json"));
    }
    if let Some(agent) = agent_dir() {
        paths.push(agent.join("mcp.json"));
        paths.push(agent.join(".mcp.json"));
    }
    paths
}

fn mcp_names_in_root(root: &JsonValue) -> Vec<String> {
    let Some(servers) = root.get("mcpServers").and_then(JsonValue::as_object) else {
        return Vec::new();
    };
    let mut names: Vec<String> = servers
        .keys()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    names.sort();
    names
}

/**
 * 全部已登记的 MCP 服务器名（项目级与用户级 mcp.json，含 `enabled: false` 的）。
 * 只覆盖 mcp.json 定义的服务器；第三方来源不受桌面端白名单控制。
 */
pub(crate) fn registered_mcp_server_names(cwd: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for path in mcp_json_paths(cwd) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(root) = serde_json::from_str::<JsonValue>(&text) else {
            continue;
        };
        for name in mcp_names_in_root(&root) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct PluginInstallEntry {
    install_path: String,
    version: String,
}

/// 返回 `(插件键, 插件名, 版本, installPath)`；每个键只取第一个安装条目。
fn read_installed_plugins(plugins_dir: &Path) -> Vec<(String, String, String, String)> {
    let path = plugins_dir.join("installed_plugins.json");
    let Ok(text) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<JsonValue>(&text) else {
        return Vec::new();
    };
    let Some(map) = root.get("plugins").and_then(JsonValue::as_object) else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(key, entries)| {
            let first = entries.as_array()?.first()?;
            let entry: PluginInstallEntry =
                serde_json::from_value(first.clone()).unwrap_or_default();
            let name = key.split('@').next().unwrap_or(key).trim();
            if name.is_empty() {
                return None;
            }
            Some((
                key.clone(),
                name.to_string(),
                entry.version,
                entry.install_path,
            ))
        })
        .collect()
}

fn disabled_plugin_names(plugins_dir: &Path) -> HashSet<String> {
    let path = plugins_dir.join("omp-plugins.lock.json");
    let Ok(text) = fs::read_to_string(&path) else {
        return HashSet::new();
    };
    let Ok(root) = serde_json::from_str::<JsonValue>(&text) else {
        return HashSet::new();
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
    if let Some(text) = fs::read_to_string(base.join("package.json")).ok() {
        if let Ok(value) = serde_json::from_str::<JsonValue>(&text) {
            if let Some(name) = value.get("name").and_then(JsonValue::as_str) {
                let name = name.trim();
                if !name.is_empty() {
                    keys.push(name.to_string());
                }
            }
        }
    }
    keys
}

/// 插件缓存目录：installPath 优先，否则按版本选择最新缓存。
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
    let mut candidates: Vec<(PathBuf, Vec<u64>)> =
        fs::read_dir(plugins_dir.join("cache").join("plugins"))
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter_map(|path| {
                let name = path.file_name().and_then(|value| value.to_str())?;
                if !name.starts_with(&prefix) {
                    return None;
                }
                let version = name.rsplit("___").next().unwrap_or("");
                let parts = version
                    .split('.')
                    .map(|part| part.parse::<u64>().unwrap_or(0))
                    .collect();
                Some((path, parts))
            })
            .collect();
    candidates.sort_by(|a, b| {
        let len = a.1.len().max(b.1.len());
        for index in 0..len {
            let left = a.1.get(index).copied().unwrap_or(0);
            let right = b.1.get(index).copied().unwrap_or(0);
            match left.cmp(&right) {
                std::cmp::Ordering::Equal => continue,
                other => return other,
            }
        }
        std::cmp::Ordering::Equal
    });
    candidates.pop().map(|(path, _)| path)
}

/** 读插件 manifest：主清单优先，其次市场清单里的对应条目。 */
fn read_plugin_manifest(base: &Path, plugin_name: &str) -> Option<JsonValue> {
    for relative in [
        ".claude-plugin/plugin.json",
        ".omp-plugin/plugin.json",
        "plugin.json",
    ] {
        let path = base.join(relative);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(value) = serde_json::from_str::<JsonValue>(&text) {
            if value.is_object() {
                return Some(value);
            }
        }
    }
    for relative in [".claude-plugin/marketplace.json", "marketplace.json"] {
        let path = base.join(relative);
        let Ok(text) = fs::read_to_string(&path) else {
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

fn plugin_agent_names(plugins_dir: &Path) -> Vec<String> {
    let disabled = disabled_plugin_names(plugins_dir);
    let mut out = Vec::new();
    for (plugin_id, plugin_name, _version, install_path) in read_installed_plugins(plugins_dir) {
        let Some(base) = plugin_cache_dir(plugins_dir, &plugin_id, &install_path) else {
            continue;
        };
        if plugin_lock_keys(&plugin_id, &base)
            .iter()
            .any(|key| disabled.contains(key))
        {
            continue;
        }
        let manifest = read_plugin_manifest(&base, &plugin_name);
        // 插件清单是不可信输入：声明路径必须留在真实插件目录内。
        let Ok(real_base) = base.canonicalize() else {
            continue;
        };
        let mut roots: Vec<PathBuf> = Vec::new();
        let mut declared = manifest
            .as_ref()
            .and_then(|value| value.get("agents"))
            .and_then(|value| match value {
                JsonValue::String(text) => Some(vec![text.clone()]),
                JsonValue::Array(items) => Some(
                    items
                        .iter()
                        .filter_map(JsonValue::as_str)
                        .map(str::to_string)
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default();
        // 历史注册表的 installPath 为空时仍按缓存目录发现；旧 omp 只把显式
        // agents 声明当入口，没有声明才回落 agents/。
        if declared.is_empty() {
            roots.push(base.join("agents"));
        }
        for relative in declared.drain(..) {
            let relative = relative.trim().replace('\\', "/");
            if relative.is_empty() || relative.split('/').any(|segment| segment == "..") {
                continue;
            }
            let Ok(real) = base.join(&relative).canonicalize() else {
                continue;
            };
            if !real.starts_with(&real_base) {
                continue;
            }
            if real.is_dir() {
                roots.push(real);
            } else if real.is_file() && real.extension().and_then(|ext| ext.to_str()) == Some("md")
            {
                roots.push(real);
            }
        }
        let mut names = HashSet::new();
        for root in roots {
            let entries = if root.is_file() {
                agent_file_name(&root).into_iter().collect()
            } else {
                load_agents_from_dir(&root)
            };
            for name in entries {
                if names.insert(name.clone()) && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/** 工作区可见的全部子智能体名称：项目 + 用户 + 插件 + 内置，去重保序。 */
pub(crate) fn all_subagent_names(cwd: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |name: String| {
        if seen.insert(name.clone()) {
            names.push(name);
        }
    };
    if let Some(cwd) = cwd.map(str::trim).filter(|value| !value.is_empty()) {
        for name in load_agents_from_dir(&Path::new(cwd).join(".omp").join("agents")) {
            push(name);
        }
    }
    if let Some(agent) = agent_dir() {
        for name in load_agents_from_dir(&agent.join("agents")) {
            push(name);
        }
        if let Some(root) = agent.parent() {
            for name in plugin_agent_names(&root.join("plugins")) {
                push(name);
            }
        }
    }
    for name in bundled_subagent_names() {
        push(name.to_string());
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_test_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "omp-capabilities-{}-{tag}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn config_accessors_keep_string_filtering_and_nested_shape() {
        let config: serde_yaml::Value = serde_yaml::from_str(
            "task:\n  disabledAgents: [reviewer, 7, reviewer]\n  agentModelOverrides:\n    reviewer: ' @slow '\n    ' ': ignored\n    task: ''\n",
        )
        .unwrap();
        assert_eq!(
            config_string_list(&config, &["task", "disabledAgents"]),
            ["reviewer", "reviewer"]
        );
        assert_eq!(
            config_string_map(&config, &["task", "agentModelOverrides"]),
            BTreeMap::from([("reviewer".to_string(), "@slow".to_string())])
        );
        assert!(config_string_list(&config, &["task", "missing"]).is_empty());
        assert!(config_string_map(&config, &["task"]).is_empty());
    }

    #[test]
    fn frontmatter_name_uses_trimmed_scalar_or_sequence() {
        let (front, _) = parse_frontmatter("\u{feff}---\r\nname: ' custom '\r\n---\r\nbody");
        assert_eq!(frontmatter_name(&front).as_deref(), Some("custom"));
        let front: serde_yaml::Value = serde_yaml::from_str("name: [a, ' b ']").unwrap();
        assert_eq!(frontmatter_name(&front).as_deref(), Some("a,b"));
        let front: serde_yaml::Value = serde_yaml::from_str("name: ''").unwrap();
        assert_eq!(frontmatter_name(&front), None);
    }

    #[test]
    fn mcp_names_include_disabled_servers_but_skip_blank_and_malformed() {
        let root: JsonValue =
            serde_json::from_str(r#"{"mcpServers":{"dbx":{"enabled":false}," web ":{}," ":{}}}"#)
                .unwrap();
        assert_eq!(mcp_names_in_root(&root), ["dbx", "web"]);
        let malformed: JsonValue = serde_json::from_str(r#"{"mcpServers":[]}"#).unwrap();
        assert!(mcp_names_in_root(&malformed).is_empty());
    }

    #[test]
    fn empty_yaml_is_normalized_to_a_mapping() {
        let value = normalize_config_yaml(serde_yaml::from_str("# comment only\n").unwrap());
        assert_eq!(
            value,
            serde_yaml::Value::Mapping(serde_yaml::Mapping::new())
        );
    }

    #[test]
    fn agent_discovery_sorts_files_and_uses_frontmatter_names() {
        let dir = unique_test_dir("agents");
        fs::write(dir.join("b.md"), "---\nname: shared\n---\n").unwrap();
        fs::write(dir.join("a.md"), "---\nname: shared\n---\n").unwrap();
        fs::write(dir.join("c.md"), "no frontmatter\n").unwrap();
        fs::write(dir.join("ignored.txt"), "name: ignored\n").unwrap();
        assert_eq!(load_agents_from_dir(&dir), ["shared", "shared", "c"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plugin_discovery_rejects_traversal_and_duplicate_names() {
        let plugins = unique_test_dir("plugins");
        let outside = unique_test_dir("outside");
        fs::write(outside.join("escape.md"), "---\nname: escaped\n---\n").unwrap();
        let base = plugins.join("cache/plugins/market___tool___1.0.0");
        fs::create_dir_all(base.join("agents")).unwrap();
        fs::write(base.join("agents/a.md"), "---\nname: plugin-agent\n---\n").unwrap();
        fs::write(base.join("agents/b.md"), "---\nname: plugin-agent\n---\n").unwrap();
        fs::write(
            plugins.join("installed_plugins.json"),
            r#"{"plugins":{"tool@market":[{"installPath":"","version":"1.0.0"}]}}"#,
        )
        .unwrap();
        fs::create_dir_all(base.join(".claude-plugin")).unwrap();
        fs::write(
            base.join(".claude-plugin/plugin.json"),
            format!(
                r#"{{"name":"tool","agents":["agents","../{}"]}}"#,
                outside.file_name().unwrap().to_string_lossy()
            ),
        )
        .unwrap();
        assert_eq!(plugin_agent_names(&plugins), ["plugin-agent"]);
        fs::remove_dir_all(&plugins).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }
}
