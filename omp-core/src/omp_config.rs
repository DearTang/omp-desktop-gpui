//! omp 全局配置（`~/.omp/agent/config.yml`）读写、字段快照与全量配置浏览。
//!
//! 写入统一走 `file_storage` 的原子落盘与日期备份；读取失败返回中文错误，
//! 文件不存在按空配置处理（首次保存时创建）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use serde_yaml::Value as YamlValue;

use crate::file_storage;
use crate::host::AppDirs;
use crate::lock_util::lock;

static CONFIG_WRITE_LOCK: Mutex<()> = Mutex::new(());

/// 可编辑的配置字段（对应解码后的 `config.yml` 结构）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OmpConfigSnapshot {
    pub path: String,
    pub exists: bool,
    pub raw: String,
    pub raw_revision: String,
    pub model_roles: BTreeMap<String, String>,
    pub model_role_storage: String,
    pub theme_dark: String,
    pub theme_light: String,
    pub symbol_preset: String,
    pub memory_backend: String,
    pub approval_mode: String,
    pub marketplace_auto_update: String,
    pub startup_quiet: Option<bool>,
    pub startup_show_splash: Option<bool>,
    pub web_search_enabled: Option<bool>,
    pub enabled_models: Vec<String>,
    pub task_max_concurrency: Option<u32>,
    pub task_per_call_model: String,
    pub task_max_effort: String,
    pub hindsight_global_scope: Option<bool>,
    pub btw_inject: Option<bool>,
    pub composer_prediction_alternatives: Option<bool>,
    pub update_auto: Option<bool>,
    pub compaction_thresholds: BTreeMap<String, String>,
    pub ignored_skills: Vec<String>,
    pub disabled_extensions: Vec<String>,
    pub project_path: String,
    pub project_exists: bool,
}

/// 一条可浏览/可编辑的配置项。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigEntry {
    pub key: String,
    pub tab: String,
    pub kind: String,
    pub options: Vec<String>,
    pub value: String,
    pub set: bool,
    pub redacted: bool,
}

/// 全量配置浏览的写回项。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigEntryPatch {
    pub key: String,
    pub kind: String,
    pub value: String,
}

pub fn global_config_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    let dir = dirs.omp_dir()?;
    Ok(file_storage::config_path_in(&dir))
}

pub fn project_config_path(cwd: &str) -> PathBuf {
    Path::new(cwd.trim()).join(".omp").join("config.yml")
}

fn yaml_to_json(value: &YamlValue) -> Value {
    match value {
        YamlValue::Null => Value::Null,
        YamlValue::Bool(flag) => Value::Bool(*flag),
        YamlValue::Number(number) => number
            .as_i64()
            .map(Value::from)
            .or_else(|| number.as_u64().map(Value::from))
            .or_else(|| number.as_f64().map(Value::from))
            .unwrap_or(Value::Null),
        YamlValue::String(text) => Value::String(text.clone()),
        YamlValue::Sequence(items) => Value::Array(items.iter().map(yaml_to_json).collect()),
        YamlValue::Mapping(map) => {
            let mut out = Map::new();
            for (key, item) in map {
                let key = key
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{key:?}"));
                out.insert(key, yaml_to_json(item));
            }
            Value::Object(out)
        }
        YamlValue::Tagged(tagged) => yaml_to_json(&tagged.value),
    }
}

fn json_to_yaml(value: &Value) -> YamlValue {
    match value {
        Value::Null => YamlValue::Null,
        Value::Bool(flag) => YamlValue::Bool(*flag),
        Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                YamlValue::Number(int.into())
            } else if let Some(int) = number.as_u64() {
                YamlValue::Number(int.into())
            } else {
                YamlValue::Number(number.as_f64().unwrap_or(0.0).into())
            }
        }
        Value::String(text) => YamlValue::String(text.clone()),
        Value::Array(items) => YamlValue::Sequence(items.iter().map(json_to_yaml).collect()),
        Value::Object(map) => YamlValue::Mapping(
            map.iter()
                .map(|(key, item)| (YamlValue::String(key.clone()), json_to_yaml(item)))
                .collect(),
        ),
    }
}

fn read_document(path: &Path) -> Result<(bool, String, Value), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((false, String::new(), Value::Object(Map::new())));
        }
        Err(error) => return Err(format!("读取 omp 配置失败：{}：{error}", path.display())),
    };
    let parsed: YamlValue = if text.trim().is_empty() {
        YamlValue::Null
    } else {
        serde_yaml::from_str(&text)
            .map_err(|error| format!("解析 omp 配置失败：{}：{error}", path.display()))?
    };
    let value = yaml_to_json(&parsed);
    let value = if value.is_object() {
        value
    } else if value.is_null() {
        Value::Object(Map::new())
    } else {
        return Err(format!("omp 配置根节点必须是对象：{}", path.display()));
    };
    Ok((true, text, value))
}

fn string_at<'a>(root: &'a Value, path: &[&str]) -> &'a str {
    let mut node = root;
    for key in path {
        node = match node.get(*key) {
            Some(next) => next,
            None => return "",
        };
    }
    node.as_str().unwrap_or("")
}

fn bool_at(root: &Value, path: &[&str]) -> Option<bool> {
    let mut node = root;
    for key in path {
        node = node.get(*key)?;
    }
    node.as_bool()
}

fn build_snapshot(
    path: &Path,
    exists: bool,
    raw: String,
    doc: &Value,
    cwd: Option<&str>,
) -> OmpConfigSnapshot {
    let mut model_roles = BTreeMap::new();
    if let Some(roles) = doc.get("modelRoles").and_then(Value::as_object) {
        for (role, selector) in roles {
            if let Some(selector) = selector.as_str() {
                model_roles.insert(role.clone(), selector.to_string());
            }
        }
    }
    let enabled_models = doc
        .get("enabledModels")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let task_max_concurrency = doc
        .get("task")
        .and_then(|task| task.get("maxConcurrency"))
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok());
    let mut compaction_thresholds = BTreeMap::new();
    if let Some(thresholds) = doc
        .get("compaction")
        .and_then(|item| item.get("modelThresholds"))
        .and_then(Value::as_object)
    {
        for (key, value) in thresholds {
            let text = match value {
                Value::String(text) => text.trim().to_string(),
                Value::Number(number) => number.to_string(),
                _ => continue,
            };
            if !key.trim().is_empty() && !text.is_empty() {
                compaction_thresholds.insert(key.trim().to_string(), text);
            }
        }
    }
    let project_path = cwd
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| project_config_path(text).display().to_string())
        .unwrap_or_default();
    let project_exists = !project_path.is_empty() && Path::new(&project_path).is_file();
    OmpConfigSnapshot {
        path: path.display().to_string(),
        exists,
        raw_revision: file_storage::digest_of(raw.as_bytes()),
        raw,
        model_roles,
        model_role_storage: string_at(doc, &["modelRoleStorage"]).to_string(),
        theme_dark: string_at(doc, &["theme", "dark"]).to_string(),
        theme_light: string_at(doc, &["theme", "light"]).to_string(),
        symbol_preset: string_at(doc, &["symbolPreset"]).to_string(),
        memory_backend: string_at(doc, &["memoryBackend"]).to_string(),
        approval_mode: string_at(doc, &["tools", "approvalMode"]).to_string(),
        marketplace_auto_update: string_at(doc, &["marketplace", "autoUpdate"]).to_string(),
        startup_quiet: bool_at(doc, &["startup", "quiet"]),
        startup_show_splash: bool_at(doc, &["startup", "showSplash"]),
        web_search_enabled: bool_at(doc, &["web_search", "enabled"]),
        enabled_models,
        task_max_concurrency,
        task_per_call_model: string_at(doc, &["task", "perCallModel"]).to_string(),
        task_max_effort: string_at(doc, &["task", "maxEffort"]).to_string(),
        hindsight_global_scope: bool_at(doc, &["hindsight", "globalScope"]),
        btw_inject: bool_at(doc, &["btw", "inject"]),
        composer_prediction_alternatives: bool_at(doc, &[
            "composer",
            "predictionAlternatives",
        ]),
        update_auto: bool_at(doc, &["update", "auto"]),
        compaction_thresholds,
        ignored_skills: string_list_at(doc, &["skills", "ignoredSkills"]),
        disabled_extensions: string_list_at(doc, &["disabledExtensions"]),
        project_path,
        project_exists,
    }
}

fn string_list_at(doc: &Value, path: &[&str]) -> Vec<String> {
    let mut node = doc;
    for key in path {
        node = match node.get(*key) {
            Some(next) => next,
            None => return Vec::new(),
        };
    }
    node.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn string_list_in(root: &Map<String, Value>, path: &[&str]) -> Vec<String> {
    let mut node: Option<&Value> = None;
    for key in path {
        node = match node {
            None => root.get(*key),
            Some(value) => value.get(*key),
        };
        if node.is_none() {
            return Vec::new();
        }
    }
    node.and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn read_config(dirs: &AppDirs, cwd: Option<&str>) -> Result<OmpConfigSnapshot, String> {
    let path = global_config_path(dirs)?;
    let (exists, raw, doc) = read_document(&path)?;
    Ok(build_snapshot(&path, exists, raw, &doc, cwd))
}

fn write_document(path: &Path, doc: &Value) -> Result<String, String> {
    let text = serde_yaml::to_string(&json_to_yaml(doc))
        .map_err(|error| format!("序列化 omp 配置失败：{error}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建 omp 配置目录失败：{}：{error}", parent.display()))?;
    }
    file_storage::backup_before_write(path, file_storage::SNAPSHOT_KEEP);
    file_storage::atomic_write(path, text.as_bytes())?;
    Ok(text)
}

fn with_document<F>(
    dirs: &AppDirs,
    cwd: Option<&str>,
    mutate: F,
) -> Result<OmpConfigSnapshot, String>
where
    F: FnOnce(&mut Map<String, Value>) -> Result<(), String>,
{
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONFIG_WRITE_LOCK);
    let path = global_config_path(dirs)?;
    let (_exists, _raw, doc) = read_document(&path)?;
    let mut root = doc.as_object().cloned().unwrap_or_default();
    mutate(&mut root)?;
    let value = Value::Object(root);
    let raw = write_document(&path, &value)?;
    Ok(build_snapshot(&path, true, raw, &value, cwd))
}

fn set_path(root: &mut Map<String, Value>, path: &[&str], value: Value) {
    if let Some((last, parents)) = path.split_last() {
        let mut node = root;
        for key in parents {
            if !node.get(*key).is_some_and(Value::is_object) {
                node.insert((*key).to_string(), Value::Object(Map::new()));
            }
            let Some(next) = node.get_mut(*key).and_then(Value::as_object_mut) else {
                return;
            };
            node = next;
        }
        node.insert((*last).to_string(), value);
    }
}

fn remove_path(root: &mut Map<String, Value>, path: &[&str]) {
    if let Some((last, parents)) = path.split_last() {
        let mut node = root;
        for key in parents {
            let Some(next) = node.get_mut(*key).and_then(Value::as_object_mut) else {
                return;
            };
            node = next;
        }
        node.remove(*last);
    }
}

fn string_patch(root: &mut Map<String, Value>, path: &[&str], value: &str, delete_empty: bool) {
    if value.is_empty() && delete_empty {
        remove_path(root, path);
    } else {
        set_path(root, path, Value::String(value.to_string()));
    }
}

/// 按 Tauri `OmpConfigPatch` 的字段语义合并到 `config.yml`。
///
/// 省略键 = 不修改；`null` 对可空布尔/数字表示删除该键。
pub fn save_config_patch(
    dirs: &AppDirs,
    cwd: Option<&str>,
    patch: &Value,
) -> Result<OmpConfigSnapshot, String> {
    let object = patch
        .as_object()
        .ok_or_else(|| "omp 配置补丁必须是对象".to_string())?;
    with_document(dirs, cwd, |root| {
        if let Some(roles) = object.get("modelRoles") {
            let roles = roles
                .as_object()
                .ok_or_else(|| "modelRoles 必须是对象".to_string())?;
            let mut normalized = Map::new();
            for (role, selector) in roles {
                let role = role.trim();
                let selector = selector
                    .as_str()
                    .ok_or_else(|| "modelRoles 的值必须是字符串".to_string())?
                    .trim();
                if !role.is_empty() && !selector.is_empty() {
                    normalized.insert(role.to_string(), Value::String(selector.to_string()));
                }
            }
            set_path(root, &["modelRoles"], Value::Object(normalized));
        }
        if let Some(value) = object.get("modelRoleStorage").and_then(Value::as_str) {
            string_patch(root, &["modelRoleStorage"], value.trim(), true);
        }
        if let Some(value) = object.get("themeDark").and_then(Value::as_str) {
            string_patch(root, &["theme", "dark"], value.trim(), false);
        }
        if let Some(value) = object.get("themeLight").and_then(Value::as_str) {
            string_patch(root, &["theme", "light"], value.trim(), true);
        }
        if let Some(value) = object.get("symbolPreset").and_then(Value::as_str) {
            string_patch(root, &["symbolPreset"], value.trim(), false);
        }
        if let Some(value) = object.get("memoryBackend").and_then(Value::as_str) {
            string_patch(root, &["memoryBackend"], value.trim(), false);
        }
        if let Some(value) = object.get("approvalMode").and_then(Value::as_str) {
            string_patch(root, &["tools", "approvalMode"], value.trim(), false);
        }
        if let Some(value) = object.get("marketplaceAutoUpdate").and_then(Value::as_str) {
            string_patch(root, &["marketplace", "autoUpdate"], value.trim(), true);
        }
        if let Some(value) = object.get("startupQuiet").and_then(Value::as_bool) {
            set_path(root, &["startup", "quiet"], Value::Bool(value));
        }
        if let Some(value) = object.get("startupShowSplash").and_then(Value::as_bool) {
            set_path(root, &["startup", "showSplash"], Value::Bool(value));
        }
        if let Some(value) = object.get("webSearchEnabled").and_then(Value::as_bool) {
            set_path(root, &["web_search", "enabled"], Value::Bool(value));
        }
        if let Some(models) = object.get("enabledModels").and_then(Value::as_array) {
            let values = models
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(|text| Value::String(text.to_string()))
                .collect();
            set_path(root, &["enabledModels"], Value::Array(values));
        }
        match object.get("taskMaxConcurrency") {
            None => {}
            Some(Value::Null) => remove_path(root, &["task", "maxConcurrency"]),
            Some(value) => {
                let number = value
                    .as_u64()
                    .ok_or_else(|| "taskMaxConcurrency 必须是整数或 null".to_string())?;
                if !(1..=64).contains(&number) {
                    return Err("子智能体并发上限必须在 1 到 64 之间".into());
                }
                set_path(root, &["task", "maxConcurrency"], Value::from(number));
            }
        }
        if let Some(value) = object.get("taskPerCallModel").and_then(Value::as_str) {
            string_patch(root, &["task", "perCallModel"], value.trim(), true);
        }
        if let Some(value) = object.get("taskMaxEffort").and_then(Value::as_str) {
            string_patch(root, &["task", "maxEffort"], value.trim(), true);
        }
        for (field, path) in [
            ("hindsightGlobalScope", ["hindsight", "globalScope"]),
            ("btwInject", ["btw", "inject"]),
            ("composerPredictionAlternatives", ["composer", "predictionAlternatives"]),
        ] {
            match object.get(field) {
                None => {}
                Some(Value::Null) => remove_path(root, &path),
                Some(Value::Bool(flag)) => set_path(root, &path, Value::Bool(*flag)),
                Some(_) => return Err(format!("{field} 必须是布尔值或 null")),
            }
        }
        match object.get("updateAuto") {
            None => {}
            Some(Value::Null) => remove_path(root, &["update", "auto"]),
            Some(Value::Bool(flag)) => set_path(root, &["update", "auto"], Value::Bool(*flag)),
            Some(_) => return Err("updateAuto 必须是布尔值或 null".into()),
        }
        Ok(())
    })
}

/// 技能启停：写 `skills.ignoredSkills`（禁用加入、启用移除），并清理
/// `disabledExtensions` 中对应的 `skill:<name>`；保留配置中其余未知字段。
pub fn set_skill_enabled(
    dirs: &AppDirs,
    name: &str,
    enabled: bool,
) -> Result<OmpConfigSnapshot, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("技能名不能为空".into());
    }
    with_document(dirs, None, |root| {
        let mut ignored = string_list_in(root, &["skills", "ignoredSkills"]);
        let mut disabled = string_list_in(root, &["disabledExtensions"]);
        let skill_id = format!("skill:{name}");
        if enabled {
            ignored.retain(|item| item != name);
            disabled.retain(|item| item != &skill_id);
        } else if !ignored.iter().any(|item| item == name) {
            ignored.push(name.to_string());
        }
        if ignored.is_empty() {
            remove_path(root, &["skills", "ignoredSkills"]);
            if root
                .get("skills")
                .and_then(Value::as_object)
                .is_some_and(|object| object.is_empty())
            {
                remove_path(root, &["skills"]);
            }
        } else {
            set_path(
                root,
                &["skills", "ignoredSkills"],
                Value::Array(ignored.into_iter().map(Value::String).collect()),
            );
        }
        if disabled.is_empty() {
            remove_path(root, &["disabledExtensions"]);
        } else {
            set_path(
                root,
                &["disabledExtensions"],
                Value::Array(disabled.into_iter().map(Value::String).collect()),
            );
        }
        Ok(())
    })
}

/// 整体写回 `compaction.modelThresholds`；空表删除该键，回到引擎默认行为。
///
/// 只写用户级全局配置（压缩分档是设备级偏好，不随工作区分叉）。
pub fn save_compaction_thresholds(
    dirs: &AppDirs,
    records: &BTreeMap<String, String>,
) -> Result<OmpConfigSnapshot, String> {
    let mut normalized = Map::new();
    for (key, value) in records {
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() || value.is_empty() {
            continue;
        }
        if !key.contains('/') {
            return Err(format!("压缩阈值键必须是 provider/model 或 provider/*：{key}"));
        }
        normalized.insert(key.to_string(), Value::String(value.to_string()));
    }
    with_document(dirs, None, |root| {
        if normalized.is_empty() {
            remove_path(root, &["compaction", "modelThresholds"]);
        } else {
            set_path(
                root,
                &["compaction", "modelThresholds"],
                Value::Object(normalized),
            );
        }
        Ok(())
    })
}

/// 写入用户编辑过的原始 YAML 文本（先解析校验，再原子落盘）。
pub fn save_config_raw(dirs: &AppDirs, raw: &str) -> Result<OmpConfigSnapshot, String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONFIG_WRITE_LOCK);
    let parsed: YamlValue = if raw.trim().is_empty() {
        YamlValue::Null
    } else {
        serde_yaml::from_str(raw).map_err(|error| format!("解析 omp 配置失败：{error}"))?
    };
    let value = yaml_to_json(&parsed);
    let root = match &value {
        Value::Null => Value::Object(Map::new()),
        Value::Object(map) => Value::Object(map.clone()),
        _ => return Err("omp 配置根节点必须是对象".into()),
    };
    let path = global_config_path(dirs)?;
    let stored = write_document(&path, &root)?;
    Ok(build_snapshot(&path, true, stored, &root, None))
}

fn entry_tab(key: &str) -> &'static str {
    let head = key.split('.').next().unwrap_or_default();
    match head {
        "theme" | "symbolPreset" | "colorBlindMode" | "display" | "tui" | "statusLine" => {
            "appearance"
        }
        "context" | "images" => "context",
        "edit" => "files",
        "web_search" | "browser" => "tools",
        "providers" => "internal",
        "modelRoles" | "modelRoleStorage" | "enabledModels" | "tools" | "update"
        | "marketplace" | "startup" | "task" | "hindsight" | "btw" | "composer" | "stt" => {
            "interaction"
        }
        "memoryBackend" => "memory",
        _ => "other",
    }
}

fn enum_options(key: &str) -> Vec<String> {
    let values: &[&str] = match key {
        "symbolPreset" => &["unicode", "nerd", "ascii"],
        "memoryBackend" => &["off", "local", "hindsight", "mnemopi"],
        "tools.approvalMode" => &["always-ask", "write", "yolo"],
        "marketplace.autoUpdate" => &["off", "notify", "auto"],
        "task.perCallModel" => &["off", "eval", "on"],
        "modelRoleStorage" => &["global", "project"],
        "edit.mode" => &["apply_patch", "hashline", "patch", "replace", "sloppy", "magic", "none"],
        "update.channel" => &["stable", "canary"],
        "stt.language" => &["zh", "en"],
        _ => &[],
    };
    values.iter().map(|value| (*value).to_string()).collect()
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::Null => String::new(),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn flatten_entries(prefix: &str, value: &Value, out: &mut Vec<ConfigEntry>) {
    let key = prefix;
    if key.is_empty() {
        if let Some(map) = value.as_object() {
            for (child, item) in map {
                flatten_entries(child, item, out);
            }
        }
        return;
    }
    // 顶层少数复合字段整体呈现，其余 map 展开成点路径。
    let whole_record = matches!(key, "modelRoles" | "providers" | "images.urls.credentials");
    if whole_record || !value.is_object() {
        let redacted = key == "images.urls.credentials"
            || key == "providers"
            || key.starts_with("providers.");
        let kind = match value {
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::Array(_) => "array",
            Value::Object(_) => "record",
            Value::String(_) if !enum_options(key).is_empty() => "enum",
            _ => "string",
        };
        out.push(ConfigEntry {
            key: key.to_string(),
            tab: entry_tab(key).to_string(),
            kind: kind.to_string(),
            options: enum_options(key),
            value: if redacted {
                String::new()
            } else {
                scalar_text(value)
            },
            set: true,
            redacted,
        });
        return;
    }
    if let Some(map) = value.as_object() {
        for (child, item) in map {
            let path = format!("{prefix}.{child}");
            flatten_entries(&path, item, out);
        }
    }
}

/// 把解析后的文档展开为可浏览条目（按 key 排序，稳定输出）。
pub fn flatten_config_entries(doc: &Value) -> Vec<ConfigEntry> {
    let mut entries = Vec::new();
    flatten_entries("", doc, &mut entries);
    entries.sort_by(|left, right| left.key.cmp(&right.key));
    entries
}

pub fn list_entries(dirs: &AppDirs) -> Result<Vec<ConfigEntry>, String> {
    let path = global_config_path(dirs)?;
    let (_exists, _raw, doc) = read_document(&path)?;
    Ok(flatten_config_entries(&doc))
}

fn parse_entry_value(entry: &ConfigEntryPatch) -> Result<Option<Value>, String> {
    match entry.kind.as_str() {
        "boolean" => match entry.value.trim() {
            "true" => Ok(Some(Value::Bool(true))),
            "false" => Ok(Some(Value::Bool(false))),
            other => Err(format!("配置项 {} 的布尔值无效：{other}", entry.key)),
        },
        "number" => {
            if let Ok(int) = entry.value.trim().parse::<i64>() {
                Ok(Some(Value::from(int)))
            } else {
                let number = entry
                    .value
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite())
                    .ok_or_else(|| format!("配置项 {} 的数字无效：{}", entry.key, entry.value))?;
                Ok(Some(Value::from(number)))
            }
        }
        "array" | "record" => {
            let text = entry.value.trim();
            if text.is_empty() {
                Ok(None)
            } else {
                serde_json::from_str(text)
                    .map(Some)
                    .map_err(|error| format!("配置项 {} 的 JSON 无效：{error}", entry.key))
            }
        }
        _ => Ok(Some(Value::String(entry.value.clone()))),
    }
}

fn entry_path(key: &str) -> Result<Vec<&str>, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("配置项 key 不能为空".into());
    }
    let parts: Vec<&str> = key.split('.').collect();
    if parts.iter().any(|part| part.is_empty()) {
        return Err(format!("配置项 key 非法：{key}"));
    }
    if parts[0] == "images" && parts.get(1) == Some(&"urls") {
        return Err("不允许通过通用浏览器修改图片 URL 凭据".into());
    }
    Ok(parts)
}

/// 批量写回浏览器里编辑过的条目；只修改给定 key，其余配置原样保留。
pub fn save_entries(
    dirs: &AppDirs,
    entries: &[ConfigEntryPatch],
) -> Result<OmpConfigSnapshot, String> {
    let mut parsed = Vec::with_capacity(entries.len());
    for entry in entries {
        let path = entry_path(&entry.key)?;
        parsed.push((path, parse_entry_value(entry)?));
    }
    with_document(dirs, None, |root| {
        for (path, value) in parsed {
            match value {
                Some(value) => set_path(root, &path, value),
                None => remove_path(root, &path),
            }
        }
        Ok(())
    })
}

/// 构造只含 `update.auto` 的最小补丁，供「关于」页定点写入。
pub fn update_auto_patch(value: Option<bool>) -> Value {
    json!({ "updateAuto": value })
}

/// 配置目录状态（对应 Tauri `get_omp_config_dir_status`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OmpConfigDirStatus {
    pub omp_dir: String,
    pub exists: bool,
    pub is_linked: bool,
    pub target: Option<String>,
}

/// 迁移结果（对应 Tauri `migrate_omp_config_dir`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OmpMigrationOutcome {
    pub target: String,
    pub backup_left: Option<String>,
    pub skipped_links: Vec<String>,
}

/// 被跳过的链接摘要（最多列 5 条，超出以 ` …` 结尾）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedLinksSummary {
    pub count: usize,
    pub paths: String,
}

const CONFIG_MIGRATION_APP_DOMAIN: &str = "app";
const CONFIG_MIGRATION_APP_KEY: &str = "configDirMigration";
const CONFIG_MIGRATION_DISMISSED_FIELD: &str = "dismissed";
const CONFIG_MIGRATION_NOTIFIED_FIELD: &str = "notified";
const SKIPPED_LINKS_PREVIEW: usize = 5;

/// 去掉 Windows 规范路径的 `\\?\` 前缀，便于展示与传给 mklink。
fn plain_path(path: &Path) -> String {
    let text = path.display().to_string();
    #[cfg(target_os = "windows")]
    {
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return rest.to_string();
        }
    }
    text
}

fn read_link_target(path: &Path) -> Option<String> {
    std::fs::read_link(path).ok().map(|target| plain_path(&target))
}

/// 检查当前配置目录是否存在、是否为指向其他位置的链接。
pub fn inspect_config_dir(dirs: &AppDirs) -> Result<OmpConfigDirStatus, String> {
    let omp_dir = dirs.omp_dir()?;
    let target = read_link_target(&omp_dir);
    Ok(OmpConfigDirStatus {
        omp_dir: omp_dir.display().to_string(),
        exists: omp_dir.exists(),
        is_linked: target.is_some(),
        target,
    })
}

/// 迁移决策：`skip` 不提示，`notice` 提示已迁移，`prompt` 询问是否迁移。
pub fn decide_config_migration(
    status: &OmpConfigDirStatus,
    dismissed: bool,
    notified: bool,
) -> &'static str {
    if !status.exists {
        return "skip";
    }
    if status.is_linked {
        return if notified { "skip" } else { "notice" };
    }
    if dismissed {
        "skip"
    } else {
        "prompt"
    }
}

/// 读取「已忽略」「已提示」标记（存 app_state 的 `app` 域）。
pub fn config_migration_flags(dirs: &AppDirs) -> (bool, bool) {
    let data = crate::app_state::read_data_or_default(dirs, CONFIG_MIGRATION_APP_DOMAIN)
        .unwrap_or(Value::Null);
    let flags = data
        .get(CONFIG_MIGRATION_APP_KEY)
        .cloned()
        .unwrap_or(Value::Null);
    (
        flags
            .get(CONFIG_MIGRATION_DISMISSED_FIELD)
            .and_then(Value::as_bool)
            .unwrap_or(false),
        flags
            .get(CONFIG_MIGRATION_NOTIFIED_FIELD)
            .and_then(Value::as_bool)
            .unwrap_or(false),
    )
}

fn set_config_migration_flag(dirs: &AppDirs, field: &str) -> Result<(), String> {
    crate::app_state::update_data(dirs, CONFIG_MIGRATION_APP_DOMAIN, |data| {
        if data.is_null() {
            *data = json!({});
        }
        let object = data
            .as_object_mut()
            .ok_or_else(|| "应用状态格式非法".to_string())?;
        let flags = object
            .entry(CONFIG_MIGRATION_APP_KEY)
            .or_insert_with(|| json!({}));
        let flags = flags
            .as_object_mut()
            .ok_or_else(|| "配置迁移标记格式非法".to_string())?;
        flags.insert(field.to_string(), Value::Bool(true));
        Ok(())
    })
}

pub fn mark_config_migration_dismissed(dirs: &AppDirs) -> Result<(), String> {
    set_config_migration_flag(dirs, CONFIG_MIGRATION_DISMISSED_FIELD)
}

pub fn mark_config_migration_notified(dirs: &AppDirs) -> Result<(), String> {
    set_config_migration_flag(dirs, CONFIG_MIGRATION_NOTIFIED_FIELD)
}

/// 链接跳过摘要：空返回 None。
pub fn skipped_links_summary(links: &[String]) -> Option<SkippedLinksSummary> {
    if links.is_empty() {
        return None;
    }
    let mut paths = links
        .iter()
        .take(SKIPPED_LINKS_PREVIEW)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if links.len() > SKIPPED_LINKS_PREVIEW {
        paths.push_str(" …");
    }
    Some(SkippedLinksSummary {
        count: links.len(),
        paths,
    })
}

fn copy_tree(
    source: &Path,
    target: &Path,
    skipped_links: &mut Vec<String>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(source)
        .map_err(|error| format!("读取目录 {} 失败：{error}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取目录项失败：{error}"))?;
        let path = entry.path();
        let name = entry.file_name();
        let destination = target.join(&name);
        if read_link_target(&path).is_some() {
            skipped_links.push(path.display().to_string());
            continue;
        }
        let meta = std::fs::metadata(&path)
            .map_err(|error| format!("读取 {} 元数据失败：{error}", path.display()))?;
        if meta.is_dir() {
            std::fs::create_dir_all(&destination)
                .map_err(|error| format!("创建目录 {} 失败：{error}", destination.display()))?;
            copy_tree(&path, &destination, skipped_links)?;
        } else {
            std::fs::copy(&path, &destination).map_err(|error| {
                format!("复制 {} 失败：{error}", path.display())
            })?;
        }
    }
    Ok(())
}

/// 统计目录下普通文件数量与字节数（不跟随链接）。
fn dir_stats(root: &Path) -> Result<(usize, u64), String> {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let entries = std::fs::read_dir(root)
        .map_err(|error| format!("读取目录 {} 失败：{error}", root.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取目录项失败：{error}"))?;
        let path = entry.path();
        if read_link_target(&path).is_some() {
            continue;
        }
        let meta = std::fs::metadata(&path)
            .map_err(|error| format!("读取 {} 元数据失败：{error}", path.display()))?;
        if meta.is_dir() {
            let (sub_files, sub_bytes) = dir_stats(&path)?;
            files += sub_files;
            bytes += sub_bytes;
        } else {
            files += 1;
            bytes += meta.len();
        }
    }
    Ok((files, bytes))
}

#[cfg(target_os = "windows")]
fn link_dir(target: &Path, link: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // cmd 内建 mklink 不接受正斜杠路径，统一转成反斜杠。
    let link = link.to_string_lossy().replace('/', "\\");
    let target = target.to_string_lossy().replace('/', "\\");
    let output = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .raw_arg(format!("\"{link}\""))
        .raw_arg(format!("\"{target}\""))
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("执行 mklink 失败：{error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if detail.is_empty() {
            format!("mklink 退出码 {:?}", output.status.code())
        } else {
            detail
        })
    }
}

#[cfg(not(target_os = "windows"))]
fn link_dir(target: &Path, link: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link).map_err(|error| format!("创建链接失败：{error}"))
}

#[cfg(target_os = "windows")]
fn remove_dir_link(link: &Path) -> Result<(), String> {
    std::fs::remove_dir(link).map_err(|error| format!("移除链接失败：{error}"))
}

#[cfg(not(target_os = "windows"))]
fn remove_dir_link(link: &Path) -> Result<(), String> {
    std::fs::remove_file(link).map_err(|error| format!("移除链接失败：{error}"))
}

/// 把 `~/.omp/agent` 迁移到 target：复制并校验，再把原目录改为指向 target 的链接。
/// 任一步失败都保留原目录；备份删除失败时在 `backupLeft` 返回备份路径。
pub fn migrate_config_dir(dirs: &AppDirs, target: &str) -> Result<OmpMigrationOutcome, String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONFIG_WRITE_LOCK);
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("请选择迁移目标目录".into());
    }
    let omp_dir = dirs.omp_dir()?;
    if read_link_target(&omp_dir).is_some() {
        // shortcut: 已是链接的目录不自动重定向，需用户先还原；后续可按 Tauri relocate 支持
        return Err("配置目录已是链接，请先移除链接后再迁移".into());
    }
    if !omp_dir.exists() {
        return Err("当前配置目录不存在，无需迁移".into());
    }
    let target_path = PathBuf::from(trimmed);
    std::fs::create_dir_all(&target_path)
        .map_err(|error| format!("创建目标目录失败：{error}"))?;
    let source_canon = std::fs::canonicalize(&omp_dir)
        .map_err(|error| format!("无法解析当前配置目录：{error}"))?;
    let target_canon = std::fs::canonicalize(&target_path)
        .map_err(|error| format!("无法解析目标目录：{error}"))?;
    if target_canon == source_canon
        || target_canon.starts_with(&source_canon)
        || source_canon.starts_with(&target_canon)
    {
        return Err("目标目录不能与当前配置目录重叠".into());
    }
    let non_empty = std::fs::read_dir(&target_canon)
        .map_err(|error| format!("读取目标目录失败：{error}"))?
        .next()
        .is_some();
    if non_empty {
        return Err("目标目录不是空目录，请选择空目录或新目录".into());
    }

    let (source_files, source_bytes) = dir_stats(&omp_dir)?;
    let mut skipped_links = Vec::new();
    copy_tree(&omp_dir, &target_canon, &mut skipped_links)?;
    let (target_files, target_bytes) = dir_stats(&target_canon)?;
    if target_files != source_files || target_bytes != source_bytes {
        return Err(format!(
            "复制校验失败：源目录 {source_files} 个文件 / {source_bytes} 字节，目标 {target_files} 个文件 / {target_bytes} 字节；原目录未改动"
        ));
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let backup = omp_dir.with_file_name(format!("agent.backup-{stamp}"));
    std::fs::rename(&omp_dir, &backup)
        .map_err(|error| format!("无法移开原配置目录：{error}"))?;
    if let Err(error) = link_dir(Path::new(&plain_path(&target_canon)), &omp_dir) {
        let _ = std::fs::rename(&backup, &omp_dir);
        return Err(format!("创建配置目录链接失败：{error}"));
    }
    let linked_ok = std::fs::canonicalize(&omp_dir).ok() == std::fs::canonicalize(&target_canon).ok();
    if !linked_ok {
        let _ = remove_dir_link(&omp_dir);
        let _ = std::fs::rename(&backup, &omp_dir);
        return Err("配置目录链接校验失败，已还原原目录".into());
    }
    let backup_left = if std::fs::remove_dir_all(&backup).is_ok() {
        None
    } else {
        Some(backup.display().to_string())
    };
    Ok(OmpMigrationOutcome {
        target: plain_path(&target_canon),
        backup_left,
        skipped_links,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn test_dirs(root: &Path) -> AppDirs {
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        let dirs = AppDirs::new(
            "omp-config-test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(home),
        );
        assert!(crate::app_state::initialize(&dirs));
        dirs
    }

    #[test]
    fn config_migration_decision_matrix() {
        let local = OmpConfigDirStatus {
            omp_dir: "C:/Users/x/.omp/agent".into(),
            exists: true,
            is_linked: false,
            target: None,
        };
        assert_eq!(decide_config_migration(&local, false, false), "prompt");
        assert_eq!(decide_config_migration(&local, true, false), "skip");
        let missing = OmpConfigDirStatus {
            exists: false,
            ..local.clone()
        };
        assert_eq!(decide_config_migration(&missing, false, false), "skip");
        let linked = OmpConfigDirStatus {
            is_linked: true,
            target: Some("D:/omp".into()),
            ..local
        };
        assert_eq!(decide_config_migration(&linked, false, false), "notice");
        assert_eq!(decide_config_migration(&linked, false, true), "skip");
    }

    #[test]
    fn skipped_links_summary_truncates_after_five() {
        assert!(skipped_links_summary(&[]).is_none());
        let links: Vec<String> = (1..=7).map(|index| format!("link-{index}")).collect();
        let summary = skipped_links_summary(&links).unwrap();
        assert_eq!(summary.count, 7);
        assert_eq!(summary.paths, "link-1, link-2, link-3, link-4, link-5 …");
        let short = skipped_links_summary(&["a".to_string(), "b".to_string()]).unwrap();
        assert_eq!(short.paths, "a, b");
    }

    #[test]
    fn migrate_config_dir_copies_verifies_and_links() {
        let temp = tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let omp_dir = dirs.omp_dir().unwrap();
        std::fs::create_dir_all(omp_dir.join("nested")).unwrap();
        std::fs::write(omp_dir.join("config.yml"), "theme: x\n").unwrap();
        std::fs::write(omp_dir.join("nested").join("data.txt"), "hello").unwrap();

        let target = temp.path().join("moved-omp");
        let outcome = migrate_config_dir(&dirs, &target.to_string_lossy()).unwrap();
        assert_eq!(outcome.skipped_links.len(), 0);
        assert!(outcome.backup_left.is_none());
        assert_eq!(
            std::fs::read_to_string(omp_dir.join("config.yml")).unwrap(),
            "theme: x\n"
        );
        assert_eq!(
            std::fs::read_to_string(omp_dir.join("nested").join("data.txt")).unwrap(),
            "hello"
        );
        let status = inspect_config_dir(&dirs).unwrap();
        assert!(status.exists);
        assert!(status.is_linked);
        assert_eq!(
            status.target.as_deref(),
            Some(plain_path(&target.canonicalize().unwrap()).as_str())
        );
        // 清理链接，避免 tempdir 删除时跨目录失败
        let _ = remove_dir_link(&omp_dir);
    }

    #[test]
    fn migrate_config_dir_rejects_non_empty_and_overlapping_targets() {
        let temp = tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let omp_dir = dirs.omp_dir().unwrap();
        std::fs::write(omp_dir.join("config.yml"), "a: 1\n").unwrap();

        let non_empty = temp.path().join("occupied");
        std::fs::create_dir_all(&non_empty).unwrap();
        std::fs::write(non_empty.join("x.txt"), "x").unwrap();
        let error = migrate_config_dir(&dirs, &non_empty.to_string_lossy()).unwrap_err();
        assert!(error.contains("不是空目录"), "{error}");

        let inside = omp_dir.join("child");
        let error = migrate_config_dir(&dirs, &inside.to_string_lossy()).unwrap_err();
        assert!(error.contains("重叠"), "{error}");

        let error = migrate_config_dir(&dirs, "   ").unwrap_err();
        assert!(error.contains("请选择迁移目标目录"), "{error}");
        // 失败后原目录仍可用
        assert!(omp_dir.join("config.yml").is_file());
    }

    #[test]
    fn config_migration_flags_roundtrip() {
        let temp = tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        assert_eq!(config_migration_flags(&dirs), (false, false));
        mark_config_migration_notified(&dirs).unwrap();
        assert_eq!(config_migration_flags(&dirs), (false, true));
        mark_config_migration_dismissed(&dirs).unwrap();
        assert_eq!(config_migration_flags(&dirs), (true, true));
    }

    #[test]
    fn missing_config_reads_as_empty_snapshot() {
        let temp = tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let snapshot = read_config(&dirs, None).unwrap();
        assert!(!snapshot.exists);
        assert!(snapshot.model_roles.is_empty());
        assert_eq!(snapshot.web_search_enabled, None);
        assert!(snapshot.path.ends_with("config.yml"));
    }

    #[test]
    fn patch_roundtrip_preserves_unrelated_keys_and_raw() {
        let temp = tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let path = global_config_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "theme:\n  dark: titanium\ncustom:\n  keep: 1\n").unwrap();

        let patch = json!({
            "approvalMode": "write",
            "themeDark": "dracula",
            "themeLight": "",
            "startupQuiet": true,
            "webSearchEnabled": false,
            "taskMaxConcurrency": 8,
            "hindsightGlobalScope": null,
            "updateAuto": true,
            "marketplaceAutoUpdate": ""
        });
        let snapshot = save_config_patch(&dirs, None, &patch).unwrap();
        assert!(snapshot.exists);
        assert_eq!(snapshot.theme_dark, "dracula");
        assert_eq!(snapshot.theme_light, "");
        assert_eq!(snapshot.approval_mode, "write");
        assert_eq!(snapshot.startup_quiet, Some(true));
        assert_eq!(snapshot.web_search_enabled, Some(false));
        assert_eq!(snapshot.task_max_concurrency, Some(8));
        assert_eq!(snapshot.update_auto, Some(true));
        assert_eq!(snapshot.marketplace_auto_update, "");

        let doc: Value = yaml_to_json(&serde_yaml::from_str(&snapshot.raw).unwrap());
        assert_eq!(doc.get("custom").and_then(|v| v.get("keep")), Some(&json!(1)));
        assert!(doc.get("marketplace").is_none());
        assert!(doc.get("hindsight").is_none());

        let raw = save_config_raw(&dirs, "modelRoles:\n  default: a/b\n").unwrap();
        assert_eq!(raw.model_roles.get("default").map(String::as_str), Some("a/b"));
        assert!(save_config_raw(&dirs, "- not-object").is_err());
    }

    #[test]
    fn config_entries_flatten_and_save_typed_values() {
        let temp = tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let snapshot = save_config_patch(
            &dirs,
            None,
            &json!({
                "themeDark": "titanium",
                "approvalMode": "yolo",
                "taskMaxConcurrency": 5,
                "btwInject": true
            }),
        )
        .unwrap();
        let doc: Value = yaml_to_json(&serde_yaml::from_str(&snapshot.raw).unwrap());
        let entries = flatten_config_entries(&doc);
        let keys: Vec<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
        assert!(keys.contains(&"theme.dark"));
        assert!(keys.contains(&"tools.approvalMode"));
        assert!(keys.contains(&"task.maxConcurrency"));
        let approval = entries
            .iter()
            .find(|entry| entry.key == "tools.approvalMode")
            .unwrap();
        assert_eq!(approval.kind, "enum");
        assert_eq!(approval.value, "yolo");
        assert_eq!(approval.options, ["always-ask", "write", "yolo"]);
        let quiet = entries
            .iter()
            .find(|entry| entry.key == "btw.inject")
            .unwrap();
        assert_eq!(quiet.kind, "boolean");

        let saved = save_entries(
            &dirs,
            &[
                ConfigEntryPatch {
                    key: "tools.approvalMode".into(),
                    kind: "enum".into(),
                    value: "write".into(),
                },
                ConfigEntryPatch {
                    key: "images.evictionStep".into(),
                    kind: "number".into(),
                    value: "25".into(),
                },
                ConfigEntryPatch {
                    key: "display.usage.items".into(),
                    kind: "array".into(),
                    value: r#"["turn.tokens"]"#.into(),
                },
            ],
        )
        .unwrap();
        assert_eq!(saved.approval_mode, "write");
        assert_eq!(saved.task_max_concurrency, Some(5));
        let doc: Value = yaml_to_json(&serde_yaml::from_str(&saved.raw).unwrap());
        assert_eq!(
            doc.pointer("/images/evictionStep"),
            Some(&json!(25))
        );
        assert_eq!(
            doc.pointer("/display/usage/items"),
            Some(&json!(["turn.tokens"]))
        );
        assert!(save_entries(
            &dirs,
            &[ConfigEntryPatch {
                key: "tools.approvalMode".into(),
                kind: "enum".into(),
                value: "invalid".into(),
            }]
        )
        .is_ok());
        assert!(save_entries(
            &dirs,
            &[ConfigEntryPatch {
                key: "images.urls.credentials".into(),
                kind: "record".into(),
                value: "{}".into(),
            }]
        )
        .is_err());
        assert!(save_entries(
            &dirs,
            &[ConfigEntryPatch {
                key: "task.maxConcurrency".into(),
                kind: "number".into(),
                value: "abc".into(),
            }]
        )
        .is_err());
    }

    #[test]
    fn compaction_thresholds_roundtrip_and_delete_when_empty() {
        let temp = tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let mut records = BTreeMap::new();
        records.insert("anthropic/claude-opus-4".to_string(), "85%".to_string());
        records.insert("openai/*".to_string(), "60".to_string());
        let snapshot = save_compaction_thresholds(&dirs, &records).unwrap();
        assert_eq!(
            snapshot.compaction_thresholds.get("anthropic/claude-opus-4").map(String::as_str),
            Some("85%")
        );
        assert_eq!(
            snapshot.compaction_thresholds.get("openai/*").map(String::as_str),
            Some("60")
        );
        let mut bad = BTreeMap::new();
        bad.insert("no-slash".to_string(), "80%".to_string());
        assert!(save_compaction_thresholds(&dirs, &bad).is_err());
        let cleared = save_compaction_thresholds(&dirs, &BTreeMap::new()).unwrap();
        assert!(cleared.compaction_thresholds.is_empty());
        let doc: Value = yaml_to_json(&serde_yaml::from_str(&cleared.raw).unwrap());
        assert!(doc.pointer("/compaction/modelThresholds").is_none());
    }

    #[test]
    fn project_config_path_is_reported_when_present() {
        let temp = tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let project = temp.path().join("project");
        std::fs::create_dir_all(project.join(".omp")).unwrap();
        std::fs::write(project.join(".omp/config.yml"), "modelRoles: {}\n").unwrap();
        let snapshot = read_config(&dirs, project.to_str()).unwrap();
        assert!(snapshot.project_exists);
        assert!(snapshot.project_path.ends_with(".omp\\config.yml") || snapshot.project_path.ends_with(".omp/config.yml"));
    }
}
