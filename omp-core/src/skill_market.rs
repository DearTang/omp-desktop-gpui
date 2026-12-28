//! 技能列表与技能市场：读取用户 `~/.omp/agent/skills` 与项目 `.omp/skills` 下的 `SKILL.md`，
//! 并从插件市场缓存中筛出技能条目。只读写本地文件。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::host::AppDirs;
use crate::plugin_market::list_marketplace_catalogs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub path: String,
    pub source: String,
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

fn read_skill(dir: &Path, source: &str) -> Option<SkillEntry> {
    let name = dir.file_name()?.to_string_lossy().to_string();
    let file = dir.join("SKILL.md");
    let text = fs::read_to_string(&file).ok()?;
    let meta = parse_frontmatter(&text);
    let description = meta.get("description").cloned().unwrap_or_else(|| {
        let mut lines = text.lines();
        if lines.next().map(str::trim) == Some("---") {
            for line in lines.by_ref() {
                if line.trim() == "---" {
                    break;
                }
            }
        }
        lines
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| line.trim_start_matches('#').trim().to_string())
            .unwrap_or_default()
    });
    Some(SkillEntry {
        name: meta.get("name").cloned().unwrap_or(name),
        description,
        path: dir.to_string_lossy().to_string(),
        source: source.to_string(),
    })
}

fn scan_skills(root: &Path, source: &str) -> Vec<SkillEntry> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut skills: Vec<SkillEntry> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter_map(|path| read_skill(&path, source))
        .collect();
    skills.sort_by(|left, right| left.name.cmp(&right.name));
    skills
}

/// 列出项目级与用户级技能；项目级同名条目优先。
pub fn list_skills(dirs: &AppDirs, cwd: Option<&str>) -> Result<Vec<SkillEntry>, String> {
    let mut entries = Vec::new();
    if let Some(cwd) = cwd.map(str::trim).filter(|value| !value.is_empty()) {
        entries.extend(scan_skills(&project_skills_root(cwd), "project"));
    }
    entries.extend(scan_skills(&skills_root(dirs)?, "user"));
    let mut seen = BTreeSet::new();
    entries.retain(|entry| seen.insert(entry.name.clone()));
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(entries)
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
    if scope == "project" {
        let cwd = cwd
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "项目级技能需要先选择工作区".to_string())?;
        return Ok(project_skills_root(cwd).join(name));
    }
    Ok(skills_root(dirs)?.join(name))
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

        let market = list_market_skills(&dirs).unwrap();
        assert_eq!(market.len(), 1);
        assert!(market[0].installed);
        assert_eq!(market[0].marketplace, "skills-demo");

        assert!(delete_skill(&dirs, None, "user", "../escape").is_err());
        assert!(delete_skill(&dirs, None, "project", "alpha").is_err());
        delete_skill(&dirs, None, "user", "alpha").unwrap();
        assert!(!skill.exists());
        assert!(delete_skill(&dirs, None, "user", "alpha").is_err());
    }
}
