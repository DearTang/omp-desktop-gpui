//! 插件市场与插件清单：读取本地 `~/.omp/plugins` 下的安装清单、锁文件与缓存市场目录。
//!
//! 只读写本地文件，不联网；市场刷新与安装由 omp CLI 负责。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as JsonValue};

use crate::file_storage::atomic_write;
use crate::host::AppDirs;

/// 推荐的市场来源（与 Tauri `ompMarketplaces.ts` 保持一致）。
pub const RECOMMENDED_SOURCES: &[(&str, &str, &str)] = &[
    ("mattpocock/skills", "github", "mattpocock/skills"),
    ("anthropics/skills", "github", "anthropics/skills"),
    (
        "anthropics/claude-plugins-official",
        "github",
        "anthropics/claude-plugins-official",
    ),
    ("wshobson/agents", "github", "wshobson/agents"),
    (
        "VoltAgent/awesome-claude-code-subagents",
        "github",
        "VoltAgent/awesome-claude-code-subagents",
    ),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketplaceSource {
    pub name: String,
    pub source_type: String,
    pub source_uri: String,
    pub catalog_path: String,
    pub added_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub key: String,
    pub name: String,
    pub marketplace: String,
    pub version: String,
    pub scope: String,
    pub install_path: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketPlugin {
    pub name: String,
    pub marketplace: String,
    pub description: String,
    pub category: String,
    pub version: String,
    pub author: String,
    pub homepage: String,
    pub installed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketplaceCatalog {
    pub name: String,
    pub description: String,
    pub owner: String,
    pub plugins: Vec<MarketPlugin>,
}

fn omp_home(dirs: &AppDirs) -> Result<PathBuf, String> {
    dirs.home_dir()
        .map(|home| home.join(".omp"))
        .ok_or_else(|| "无法确定用户主目录".to_string())
}

pub fn plugins_dir(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(omp_home(dirs)?.join("plugins"))
}

pub fn marketplaces_file(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(omp_home(dirs)?.join("marketplaces.json"))
}

fn read_json(path: &Path) -> JsonValue {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(JsonValue::Null)
}

fn write_json(path: &Path, value: &JsonValue) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建市场配置目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(value)
        .map_err(|error| format!("序列化市场配置失败：{error}"))?;
    atomic_write(path, text.as_bytes())
}

fn string_at(object: &Map<String, JsonValue>, key: &str) -> String {
    object
        .get(key)
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .to_string()
}

/// 读取 `~/.omp/marketplaces.json` 的市场来源列表。
pub fn list_marketplace_sources(dirs: &AppDirs) -> Result<Vec<MarketplaceSource>, String> {
    let root = read_json(&marketplaces_file(dirs)?);
    let Some(items) = root.get("marketplaces").and_then(JsonValue::as_array) else {
        return Ok(Vec::new());
    };
    let mut sources: Vec<MarketplaceSource> = items
        .iter()
        .filter_map(JsonValue::as_object)
        .map(|object| MarketplaceSource {
            name: string_at(object, "name"),
            source_type: string_at(object, "sourceType"),
            source_uri: string_at(object, "sourceUri"),
            catalog_path: string_at(object, "catalogPath"),
            added_at: string_at(object, "addedAt"),
            updated_at: string_at(object, "updatedAt"),
        })
        .filter(|source| !source.name.is_empty())
        .collect();
    sources.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(sources)
}

pub fn save_marketplace_sources(
    dirs: &AppDirs,
    sources: &[MarketplaceSource],
) -> Result<(), String> {
    let items: Vec<JsonValue> = sources
        .iter()
        .map(|source| {
            let mut object = Map::new();
            object.insert("name".into(), JsonValue::String(source.name.clone()));
            object.insert(
                "sourceType".into(),
                JsonValue::String(source.source_type.clone()),
            );
            object.insert(
                "sourceUri".into(),
                JsonValue::String(source.source_uri.clone()),
            );
            object.insert(
                "catalogPath".into(),
                JsonValue::String(source.catalog_path.clone()),
            );
            object.insert("addedAt".into(), JsonValue::String(source.added_at.clone()));
            object.insert(
                "updatedAt".into(),
                JsonValue::String(source.updated_at.clone()),
            );
            JsonValue::Object(object)
        })
        .collect();
    let mut root = Map::new();
    root.insert("version".into(), JsonValue::from(1));
    root.insert("marketplaces".into(), JsonValue::Array(items));
    write_json(&marketplaces_file(dirs)?, &JsonValue::Object(root))
}

pub fn add_marketplace_source(
    dirs: &AppDirs,
    name: &str,
    source_type: &str,
    source_uri: &str,
) -> Result<MarketplaceSource, String> {
    let name = name.trim();
    let source_uri = source_uri.trim();
    if name.is_empty() {
        return Err("市场名称不能为空".into());
    }
    if source_uri.is_empty() {
        return Err("市场来源地址不能为空".into());
    }
    let mut sources = list_marketplace_sources(dirs)?;
    if sources.iter().any(|source| source.name == name) {
        return Err(format!("市场来源已存在：{name}"));
    }
    let source = MarketplaceSource {
        name: name.to_string(),
        source_type: if source_type.trim().is_empty() {
            "github".into()
        } else {
            source_type.trim().to_string()
        },
        source_uri: source_uri.to_string(),
        catalog_path: String::new(),
        added_at: String::new(),
        updated_at: String::new(),
    };
    sources.push(source.clone());
    save_marketplace_sources(dirs, &sources)?;
    Ok(source)
}

pub fn remove_marketplace_source(dirs: &AppDirs, name: &str) -> Result<(), String> {
    let mut sources = list_marketplace_sources(dirs)?;
    let before = sources.len();
    sources.retain(|source| source.name != name);
    if sources.len() == before {
        return Err(format!("未找到市场来源：{name}"));
    }
    save_marketplace_sources(dirs, &sources)
}

fn lock_plugin_entries(dirs: &AppDirs) -> BTreeMap<String, JsonValue> {
    let path = plugins_dir(dirs).map(|dir| dir.join("omp-plugins.lock.json"));
    let Ok(path) = path else {
        return BTreeMap::new();
    };
    read_json(&path)
        .get("plugins")
        .and_then(JsonValue::as_object)
        .map(|map| map.iter().map(|(key, value)| (key.clone(), value.clone())).collect())
        .unwrap_or_default()
}

/// 列出 `~/.omp/plugins/installed_plugins.json` 中已安装的插件并合并锁文件的启用状态。
pub fn list_installed_plugins(dirs: &AppDirs) -> Result<Vec<InstalledPlugin>, String> {
    let path = plugins_dir(dirs)?.join("installed_plugins.json");
    let root = read_json(&path);
    let Some(map) = root.get("plugins").and_then(JsonValue::as_object) else {
        return Ok(Vec::new());
    };
    let lock = lock_plugin_entries(dirs);
    let mut plugins = Vec::new();
    for (key, value) in map {
        let (name, marketplace) = match key.split_once('@') {
            Some((name, marketplace)) => (name.to_string(), marketplace.to_string()),
            None => (key.clone(), String::new()),
        };
        let entries = value.as_array().cloned().unwrap_or_default();
        let Some(entry) = entries
            .iter()
            .filter_map(JsonValue::as_object)
            .find(|entry| {
                entry
                    .get("scope")
                    .and_then(JsonValue::as_str)
                    .map(|scope| scope == "user")
                    .unwrap_or(true)
            })
            .or_else(|| entries.first().and_then(JsonValue::as_object))
        else {
            continue;
        };
        let enabled = lock
            .get(key)
            .or_else(|| lock.get(&name))
            .and_then(|value| value.get("enabled"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(true);
        plugins.push(InstalledPlugin {
            key: key.clone(),
            name,
            marketplace,
            version: string_at(entry, "version"),
            scope: string_at(entry, "scope"),
            install_path: string_at(entry, "installPath"),
            enabled,
        });
    }
    plugins.sort_by(|left, right| left.key.cmp(&right.key));
    Ok(plugins)
}

fn parse_catalog(path: &Path, fallback_name: &str) -> Option<MarketplaceCatalog> {
    let root = read_json(path);
    let object = root.as_object()?;
    let marketplace = {
        let name = string_at(object, "name");
        if name.is_empty() {
            fallback_name.to_string()
        } else {
            name
        }
    };
    let owner = match object.get("owner") {
        Some(JsonValue::String(text)) => text.clone(),
        Some(JsonValue::Object(map)) => string_at(map, "name"),
        _ => String::new(),
    };
    let plugins = object
        .get("plugins")
        .and_then(JsonValue::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(JsonValue::as_object)
                .filter_map(|plugin| {
                    let name = string_at(plugin, "name");
                    if name.is_empty() {
                        return None;
                    }
                    let author = match plugin.get("author") {
                        Some(JsonValue::String(text)) => text.clone(),
                        Some(JsonValue::Object(map)) => string_at(map, "name"),
                        _ => String::new(),
                    };
                    Some(MarketPlugin {
                        name,
                        marketplace: marketplace.clone(),
                        description: string_at(plugin, "description"),
                        category: string_at(plugin, "category"),
                        version: string_at(plugin, "version"),
                        author,
                        homepage: string_at(plugin, "homepage"),
                        installed: false,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(MarketplaceCatalog {
        name: marketplace,
        description: string_at(object, "description"),
        owner,
        plugins,
    })
}

/// 读取 `~/.omp/plugins/cache/marketplaces/<name>/marketplace.json` 缓存的市场目录。
pub fn list_marketplace_catalogs(dirs: &AppDirs) -> Result<Vec<MarketplaceCatalog>, String> {
    let root = plugins_dir(dirs)?.join("cache").join("marketplaces");
    let mut catalogs = Vec::new();
    let Ok(entries) = fs::read_dir(&root) else {
        return Ok(catalogs);
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let fallback = entry.file_name().to_string_lossy().to_string();
        let catalog_file = dir.join("marketplace.json");
        if let Some(catalog) = parse_catalog(&catalog_file, &fallback) {
            catalogs.push(catalog);
        }
    }
    catalogs.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(catalogs)
}

/// 合并已安装插件与市场缓存，返回可展示的市场插件列表（`installed` 标记安装状态）。
pub fn list_market_plugins(dirs: &AppDirs) -> Result<Vec<MarketPlugin>, String> {
    let installed = list_installed_plugins(dirs)?;
    let mut plugins: Vec<MarketPlugin> = list_marketplace_catalogs(dirs)?
        .into_iter()
        .flat_map(|catalog| catalog.plugins)
        .collect();
    for plugin in &mut plugins {
        plugin.installed = installed.iter().any(|entry| {
            entry.name == plugin.name
                && (entry.marketplace.is_empty() || entry.marketplace == plugin.marketplace)
        });
    }
    Ok(plugins)
}

/// 查找锁文件中插件的键：指定市场时先匹配 `name@marketplace`，再匹配裸名。
pub fn resolve_lock_key(dirs: &AppDirs, name: &str, marketplace: Option<&str>) -> Option<String> {
    let lock = lock_plugin_entries(dirs);
    if let Some(marketplace) = marketplace {
        let qualified = format!("{name}@{marketplace}");
        if lock.contains_key(&qualified) {
            return Some(qualified);
        }
    }
    if lock.contains_key(name) {
        return Some(name.to_string());
    }
    if marketplace.is_some() {
        return None;
    }
    lock.keys()
        .find(|key| {
            let bare = key.trim_start_matches('@').split('@').next().unwrap_or(key);
            bare == name || bare.rsplit('/').next().unwrap_or(bare) == name
        })
        .cloned()
}

/// 在锁文件中启用或禁用插件；锁文件不存在该插件时返回错误。
pub fn set_plugin_enabled(
    dirs: &AppDirs,
    name: &str,
    marketplace: Option<&str>,
    enabled: bool,
) -> Result<(), String> {
    let key = resolve_lock_key(dirs, name, marketplace)
        .ok_or_else(|| format!("未找到插件锁记录：{name}"))?;
    let path = plugins_dir(dirs)?.join("omp-plugins.lock.json");
    let mut root = read_json(&path);
    if !root.is_object() {
        root = JsonValue::Object(Map::new());
    }
    let Some(root_object) = root.as_object_mut() else {
        return Err("插件锁文件根节点必须是对象".to_string());
    };
    let plugins = root_object
        .entry("plugins")
        .or_insert_with(|| JsonValue::Object(Map::new()));
    if !plugins.is_object() {
        *plugins = JsonValue::Object(Map::new());
    }
    let Some(plugins_map) = plugins.as_object_mut() else {
        return Err("插件锁文件 plugins 必须是对象".to_string());
    };
    let entry = plugins_map
        .entry(key)
        .or_insert_with(|| JsonValue::Object(Map::new()));
    if !entry.is_object() {
        *entry = JsonValue::Object(Map::new());
    }
    let Some(entry_map) = entry.as_object_mut() else {
        return Err("插件锁记录必须是对象".to_string());
    };
    entry_map.insert("enabled".into(), JsonValue::Bool(enabled));
    write_json(&path, &root)
}

/// `omp plugin doctor --json` 的一条诊断。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PluginDoctorItem {
    pub name: String,
    pub status: String,
    pub message: String,
}

/// 解析 `omp plugin doctor --json`：JSON 数组 `[{name, status, message}]`。
pub fn parse_plugin_doctor(output: &str) -> Result<Vec<PluginDoctorItem>, String> {
    let items: Vec<PluginDoctorItem> = serde_json::from_str(output.trim())
        .map_err(|error| format!("解析插件 doctor 输出失败：{error}"))?;
    Ok(items)
}

/// doctor 结果是否全部正常（`status == "ok"`）。
pub fn plugin_doctor_healthy(items: &[PluginDoctorItem]) -> bool {
    items.iter().all(|item| item.status == "ok")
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

    fn write_file(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn market_sources_add_remove_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(list_marketplace_sources(&dirs).unwrap().is_empty());
        add_marketplace_source(&dirs, "anthropics/skills", "github", "anthropics/skills").unwrap();
        assert!(add_marketplace_source(&dirs, "anthropics/skills", "github", "x").is_err());
        assert!(add_marketplace_source(&dirs, " ", "github", "x").is_err());
        assert!(add_marketplace_source(&dirs, "x", "github", " ").is_err());
        let sources = list_marketplace_sources(&dirs).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].source_type, "github");
        remove_marketplace_source(&dirs, "anthropics/skills").unwrap();
        assert!(remove_marketplace_source(&dirs, "anthropics/skills").is_err());
    }

    #[test]
    fn installed_plugins_and_market_catalog_merge() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let plugins = temp.path().join(".omp").join("plugins");
        write_file(
            &plugins.join("installed_plugins.json"),
            r#"{"version":2,"plugins":{
                "alpha@demo":[{"scope":"user","installPath":"/tmp/alpha","version":"1.0.0"}],
                "beta":[{"scope":"project","installPath":"/tmp/beta","version":"0.2.0"}]
            }}"#,
        );
        write_file(
            &plugins.join("omp-plugins.lock.json"),
            r#"{"plugins":{"alpha@demo":{"enabled":false,"version":"1.0.0"},"@scope/beta":{"enabled":true}}}"#,
        );
        write_file(
            &plugins.join("cache/marketplaces/demo/marketplace.json"),
            r#"{"name":"demo","description":"演示市场","owner":{"name":"argus"},
                "plugins":[{"name":"alpha","description":"A","category":"plugin","version":"1.0.0","author":{"name":"me"},"homepage":"https://x"},
                           {"name":"gamma","description":"G","category":"skill"}]}"#,
        );
        let installed = list_installed_plugins(&dirs).unwrap();
        assert_eq!(installed.len(), 2);
        let alpha = installed.iter().find(|entry| entry.name == "alpha").unwrap();
        assert_eq!(alpha.marketplace, "demo");
        assert!(!alpha.enabled);
        assert_eq!(alpha.version, "1.0.0");
        let beta = installed.iter().find(|entry| entry.name == "beta").unwrap();
        assert!(beta.enabled);
        assert_eq!(beta.scope, "project");

        let catalogs = list_marketplace_catalogs(&dirs).unwrap();
        assert_eq!(catalogs.len(), 1);
        assert_eq!(catalogs[0].owner, "argus");
        let market = list_market_plugins(&dirs).unwrap();
        assert_eq!(market.len(), 2);
        let alpha_market = market.iter().find(|item| item.name == "alpha").unwrap();
        assert!(alpha_market.installed);
        assert_eq!(alpha_market.author, "me");
        assert_eq!(alpha_market.homepage, "https://x");
        assert!(!market.iter().find(|item| item.name == "gamma").unwrap().installed);
    }

    #[test]
    fn toggle_plugin_enabled_updates_lock_file() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let plugins = temp.path().join(".omp").join("plugins");
        write_file(
            &plugins.join("omp-plugins.lock.json"),
            r#"{"plugins":{"@scope/ponytail":{"enabled":true}}}"#,
        );
        set_plugin_enabled(&dirs, "ponytail", None, false).unwrap();
        let root = read_json(&plugins.join("omp-plugins.lock.json"));
        assert_eq!(root["plugins"]["@scope/ponytail"]["enabled"], JsonValue::Bool(false));
        assert!(set_plugin_enabled(&dirs, "missing", None, true).is_err());
    }

    #[test]
    fn parse_plugin_doctor_reads_items_and_health() {
        let items = parse_plugin_doctor(
            r#"[{"name":"plugins_directory","status":"ok","message":"Found"},{"name":"node_modules","status":"error","message":"Missing"}]"#,
        )
        .unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].name, "node_modules");
        assert_eq!(items[1].status, "error");
        assert!(!plugin_doctor_healthy(&items));
        assert!(plugin_doctor_healthy(&items[..1]));
        assert!(parse_plugin_doctor("not json").is_err());
    }
}
