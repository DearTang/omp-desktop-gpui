//! 旧 WebView localStorage 的本地 JSON 兼容层：提示词、人格与会话记忆。
//!
//! `root` 由调用方传入（通常是 `AppDirs::data_dir().join("ompdesktop")`），
//! 以便从其他位置迁移。写操作合并当前磁盘 JSON，未知顶层与条目字段原样保留。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::app_state;
use crate::file_storage::atomic_write;

pub const PROMPTS_KEY: &str = "ompdesktop-prompts";
pub const PERSONAS_KEY: &str = "ompdesktop-personas";
pub const MEMORIES_KEY: &str = "ompdesktop-session-memories";
pub const PROJECT_SCOPE_PREFIX: &str = "project:";
pub const PENDING_SESSION_ID: &str = "@pending";
pub const DEFAULT_BUSINESS_TYPES: [&str; 3] = ["dev", "design", "daily"];

fn file_path(root: &Path, key: &str) -> PathBuf {
    root.join(format!("{key}.json"))
}

static FILE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
    LazyLock::new(Default::default);

fn lock_file(path: &Path) -> Arc<Mutex<()>> {
    let mut locks = FILE_LOCKS.lock().unwrap_or_else(|error| error.into_inner());
    locks
        .entry(path.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn read_object(path: &Path) -> Result<Map<String, Value>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(err) => return Err(format!("读取 {} 失败：{err}", path.display())),
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|err| format!("解析 {} 失败：{err}", path.display()))?;
    value
        .as_object()
        .cloned()
        .ok_or_else(|| format!("{} 的顶层必须是 JSON 对象", path.display()))
}

/// 对象递归合并；id 数组整体替换（删除不能因合并旧数组而失效）。
fn merge_objects(existing: &mut Map<String, Value>, incoming: Map<String, Value>) {
    for (key, value) in incoming {
        match (existing.get_mut(&key), value) {
            (Some(Value::Object(existing)), Value::Object(incoming)) => {
                merge_objects(existing, incoming)
            }
            (_, value) => {
                existing.insert(key, value);
            }
        }
    }
}
fn write_object(root: &Path, key: &str, value: Map<String, Value>) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|err| format!("创建 {} 失败：{err}", root.display()))?;
    let mut bytes = serde_json::to_vec_pretty(&Value::Object(value))
        .map_err(|err| format!("序列化 {key} 失败：{err}"))?;
    bytes.push(b'\n');
    atomic_write(&file_path(root, key), &bytes)
}

fn load(
    root: &Path,
    key: &str,
    defaults: fn() -> Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    let mut value = read_object(&file_path(root, key))?;
    for (field, default) in defaults() {
        value.entry(field).or_insert(default);
    }
    Ok(value)
}

fn save_for_key_unlocked(root: &Path, key: &str, state: Map<String, Value>) -> Result<(), String> {
    let mut merged = read_object(&file_path(root, key))?;
    // 各写入 API 都先 load 再改完整状态；顶层合并不覆盖调用方未提供的未知字段。
    merged.extend(state);
    write_object(root, key, merged)
}

fn save(root: &Path, key: &str, state: Map<String, Value>) -> Result<(), String> {
    let lock = lock_file(&file_path(root, key));
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    app_state::ensure_writable_root(root)?;
    save_for_key_unlocked(root, key, state)
}

/// Transfer bridge entry point: only known stores, with the same merge and writer checks.
pub fn save_for_key(root: &Path, key: &str, state: Map<String, Value>) -> Result<(), String> {
    if ![PROMPTS_KEY, PERSONAS_KEY, MEMORIES_KEY].contains(&key) {
        return Err(format!("不支持的存储 key：{key}"));
    }
    save(root, key, state)
}

/// Keeps load+mutate+save in one process lock so concurrent RMW cannot lose fields.
fn update<T, F>(
    root: &Path,
    key: &str,
    defaults: fn() -> Map<String, Value>,
    mutate: F,
) -> Result<T, String>
where
    F: FnOnce(&mut Map<String, Value>) -> Result<T, String>,
{
    let lock = lock_file(&file_path(root, key));
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    app_state::ensure_writable_root(root)?;
    let mut state = load(root, key, defaults)?;
    let result = mutate(&mut state)?;
    save_for_key_unlocked(root, key, state)?;
    Ok(result)
}

fn str_at(object: &Map<String, Value>, key: &str) -> String {
    object
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .into()
}

fn bool_at(object: &Map<String, Value>, key: &str) -> bool {
    object.get(key).and_then(Value::as_bool).unwrap_or(true)
}

fn list_at(object: &Map<String, Value>, key: &str) -> Vec<String> {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn list_mut<'a>(object: &'a mut Map<String, Value>, key: &str) -> Option<&'a mut Vec<Value>> {
    if !object.get(key).is_some_and(Value::is_array) {
        object.insert(key.into(), json!([]));
    }
    object.get_mut(key).and_then(Value::as_array_mut)
}

fn map_mut<'a>(object: &'a mut Map<String, Value>, key: &str) -> Option<&'a mut Map<String, Value>> {
    if !object.get(key).is_some_and(Value::is_object) {
        object.insert(key.into(), json!({}));
    }
    object.get_mut(key).and_then(Value::as_object_mut)
}

fn entry_list_mut<'a>(
    state: &'a mut Map<String, Value>,
    scope: &str,
) -> Option<&'a mut Vec<Value>> {
    if scope == "global" {
        list_mut(state, "global")
    } else {
        let field = if project_path_of_scope(scope).is_some() {
            "byProject"
        } else {
            "byType"
        };
        let entries = map_mut(state, field)?;
        if !entries.get(scope).is_some_and(Value::is_array) {
            entries.insert(scope.into(), json!([]));
        }
        entries.get_mut(scope)?.as_array_mut()
    }
}

fn entry_list<'a>(state: &'a Map<String, Value>, scope: &str) -> &'a [Value] {
    if scope == "global" {
        state
            .get("global")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    } else {
        let field = if project_path_of_scope(scope).is_some() {
            "byProject"
        } else {
            "byType"
        };
        state
            .get(field)
            .and_then(|map| map.get(scope))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

fn upsert_in_list(list: &mut Vec<Value>, id: &str, fields: Map<String, Value>) -> bool {
    if let Some(existing) = list
        .iter_mut()
        .find(|entry| entry["id"].as_str() == Some(id))
    {
        if let Some(object) = existing.as_object_mut() {
            merge_objects(object, fields);
        }
        true
    } else {
        let mut entry = fields;
        entry.insert("id".into(), json!(id));
        list.push(Value::Object(entry));
        false
    }
}

fn remove_from_list(list: &mut Vec<Value>, id: &str) -> bool {
    let before = list.len();
    list.retain(|entry| entry["id"].as_str() != Some(id));
    list.len() != before
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}-{}-{:x}", now_ms(), rand::random::<u64>())
}

pub fn project_scope_of(cwd: &str) -> String {
    format!("{PROJECT_SCOPE_PREFIX}{cwd}")
}

pub fn project_path_of_scope(scope: &str) -> Option<&str> {
    scope.strip_prefix(PROJECT_SCOPE_PREFIX)
}

fn default_prompts() -> Map<String, Value> {
    match json!({
        "global": [], "byType": {}, "byProject": {}, "disabledBuiltin": [],
        "builtinOrder": [], "builtinEdits": {}, "businessTypes": DEFAULT_BUSINESS_TYPES,
        "businessTypeNames": {}, "sessionOrder": []
    }) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn default_personas() -> Map<String, Value> {
    match json!({"personas": [], "activeId": "", "personaBySession": {}}) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn default_memories() -> Map<String, Value> {
    match json!({"byProject": {}, "bySession": {}}) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

pub fn load_prompts(root: &Path) -> Result<Map<String, Value>, String> {
    load(root, PROMPTS_KEY, default_prompts)
}

pub fn save_prompts(root: &Path, state: Map<String, Value>) -> Result<(), String> {
    save(root, PROMPTS_KEY, state)
}

pub fn load_personas(root: &Path) -> Result<Map<String, Value>, String> {
    load(root, PERSONAS_KEY, default_personas)
}

pub fn save_personas(root: &Path, state: Map<String, Value>) -> Result<(), String> {
    save(root, PERSONAS_KEY, state)
}

pub fn load_memories(root: &Path) -> Result<Map<String, Value>, String> {
    load(root, MEMORIES_KEY, default_memories)
}

pub fn save_memories(root: &Path, state: Map<String, Value>) -> Result<(), String> {
    save(root, MEMORIES_KEY, state)
}

/// 导入旧 localStorage 字符串；`key` 为空时按 JSON 形状识别。
pub fn migrate_from_localstorage_values(root: &Path, key: &str, value: &str) -> Result<(), String> {
    let parsed: Value =
        serde_json::from_str(value).map_err(|err| format!("解析导入值失败：{err}"))?;
    let state = parsed
        .as_object()
        .cloned()
        .ok_or_else(|| "导入值的顶层必须是 JSON 对象".to_string())?;
    let detected = if state.contains_key("global") || state.contains_key("byType") {
        PROMPTS_KEY
    } else if state.contains_key("personas") {
        PERSONAS_KEY
    } else if state.contains_key("byProject") {
        MEMORIES_KEY
    } else {
        return Err("无法识别导入值，请显式传入存储 key".into());
    };
    let key = if key.is_empty() { detected } else { key };
    match key {
        PROMPTS_KEY => save_prompts(root, state),
        PERSONAS_KEY => save_personas(root, state),
        MEMORIES_KEY => save_memories(root, state),
        _ => Err(format!("不支持的存储 key：{key}")),
    }
}

// ---------- 提示词 ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinPrompt {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires_project_files: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromptSource {
    Builtin,
    Global,
    Type,
    Project,
}

#[derive(Clone, Debug)]
pub struct ResolvedPrompt {
    pub id: String,
    pub key: Option<String>,
    pub icon: String,
    pub label: String,
    pub prompt: String,
    pub enabled: bool,
    pub source: PromptSource,
    pub scope: String,
}

impl PromptEntry {
    fn fields(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }

    fn from_value(value: &Value) -> Self {
        serde_json::from_value(value.clone()).unwrap_or_default()
    }
}

/// 更新已有条目（保留未知字段）；id 为空则新增。
pub fn upsert_prompt(
    root: &Path,
    scope: &str,
    mut entry: PromptEntry,
) -> Result<PromptEntry, String> {
    let id = if entry.id.is_empty() {
        new_id("p")
    } else {
        entry.id.clone()
    };
    entry.id = id.clone();
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(list) = entry_list_mut(state, scope) else {
            return Err("提示词作用域数据无效".to_string());
        };
        upsert_in_list(list, &id, entry.fields());
        Ok(())
    })?;
    Ok(entry)
}

pub fn remove_prompt(root: &Path, scope: &str, id: &str) -> Result<bool, String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(list) = entry_list_mut(state, scope) else {
            return Err("提示词作用域数据无效".to_string());
        };
        let removed = remove_from_list(list, id);
        if removed {
            if let Some(order) = list_mut(state, "sessionOrder") {
                order.retain(|value| value.as_str() != Some(id));
            }
        }
        Ok(removed)
    })
}

pub fn toggle_prompt(root: &Path, scope: &str, id: &str, enabled: bool) -> Result<bool, String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(list) = entry_list_mut(state, scope) else {
            return Err("提示词作用域数据无效".to_string());
        };
        let Some(entry) = list
            .iter_mut()
            .find(|entry| entry["id"].as_str() == Some(id))
        else {
            return Ok(false);
        };
        if let Some(object) = entry.as_object_mut() {
            object.insert("enabled".into(), json!(enabled));
        }
        Ok(true)
    })
}

/// 将作用域内候选按 ids 排序；其余条目的顺序登记保留，未登记项仍排在后面。
pub fn reorder_prompts(root: &Path, scope: &str, ids: &[String]) -> Result<(), String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let scope_ids = entry_list(state, scope)
            .iter()
            .filter_map(|entry| entry["id"].as_str())
            .map(str::to_string)
            .collect::<BTreeSet<_>>();
        let Some(order) = list_mut(state, "sessionOrder") else {
            return Err("提示词顺序数据无效".to_string());
        };
        apply_order(order, &scope_ids, ids);
        Ok(())
    })
}

fn apply_order(order: &mut Vec<Value>, scope_ids: &BTreeSet<String>, ids: &[String]) {
    let mut seen = BTreeSet::new();
    let mut ordered = Vec::new();
    for id in ids {
        if scope_ids.contains(id) && seen.insert(id.clone()) {
            ordered.push(id.clone());
        }
    }
    order.retain(|value| {
        !value
            .as_str()
            .is_some_and(|id| scope_ids.contains(id) && !seen.contains(id))
    });
    for id in ordered {
        let position = order.iter().position(|value| value.as_str() == Some(&id));
        if let Some(position) = position {
            order.remove(position);
        }
        order.push(json!(id));
    }
}

/// 跨作用域调整自定义提示词顺序（「全部」视图用）：`ids` 中非自定义条目自动忽略。
///
/// 只重排 `ids` 覆盖到的条目：它们按新顺序填回 `sessionOrder` 里原有的槽位，
/// 其余作用域条目的相对顺序与位置保持不变。
pub fn reorder_all_prompts(root: &Path, ids: &[String]) -> Result<(), String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let mut all_ids = BTreeSet::new();
        for entry in entry_list(state, "global") {
            if let Some(id) = entry["id"].as_str() {
                all_ids.insert(id.to_string());
            }
        }
        for field in ["byType", "byProject"] {
            if let Some(map) = state.get(field).and_then(Value::as_object) {
                for list in map.values().filter_map(Value::as_array) {
                    for entry in list {
                        if let Some(id) = entry["id"].as_str() {
                            all_ids.insert(id.to_string());
                        }
                    }
                }
            }
        }
        let mut seen = BTreeSet::new();
        let ordered = ids
            .iter()
            .filter(|id| all_ids.contains(*id) && seen.insert((*id).clone()))
            .cloned()
            .collect::<Vec<_>>();
        let ordered_set = ordered.iter().cloned().collect::<BTreeSet<_>>();
        let Some(order) = list_mut(state, "sessionOrder") else {
            return Err("提示词顺序数据无效".to_string());
        };
        let slots = order
            .iter()
            .enumerate()
            .filter_map(|(index, value)| {
                value
                    .as_str()
                    .is_some_and(|id| ordered_set.contains(id))
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        let mut remaining = ordered.into_iter();
        for index in slots {
            if let Some(id) = remaining.next() {
                order[index] = json!(id);
            }
        }
        for id in remaining {
            order.push(json!(id));
        }
        Ok(())
    })
}

/// 调整内置提示词顺序（写 `builtinOrder`）；`ids` 应只包含内置 key。
pub fn reorder_builtins(root: &Path, ids: &[String]) -> Result<(), String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(order) = list_mut(state, "builtinOrder") else {
            return Err("内置提示词顺序数据无效".to_string());
        };
        let mut seen = BTreeSet::new();
        let mut next = Vec::new();
        for id in ids {
            if seen.insert(id.clone()) {
                next.push(json!(id));
            }
        }
        for value in order.iter() {
            if value
                .as_str()
                .is_some_and(|id| !seen.contains(id))
            {
                next.push(value.clone());
            }
        }
        *order = next;
        Ok(())
    })
}

/// 当前业务类型编码列表（读 state["businessTypes"]，缺省回落内置三种）。
pub fn business_types(state: &Map<String, Value>) -> Vec<String> {
    let list = list_at(state, "businessTypes");
    if list.is_empty() {
        DEFAULT_BUSINESS_TYPES.iter().map(|value| value.to_string()).collect()
    } else {
        list
    }
}

pub fn add_business_type(root: &Path, name: &str) -> Result<Option<String>, String> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(None);
    }
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(types) = list_mut(state, "businessTypes") else {
            return Err("业务类型数据无效".to_string());
        };
        let mut index = 1;
        let code = loop {
            let candidate = format!("type-{index}");
            if !types.iter().any(|value| value.as_str() == Some(&candidate)) {
                break candidate;
            }
            index += 1;
        };
        types.push(json!(code));
        let Some(names) = map_mut(state, "businessTypeNames") else {
            return Err("业务类型名称数据无效".to_string());
        };
        names.insert(code.clone(), json!(name));
        Ok(Some(code))
    })
}

pub fn set_business_type_name(root: &Path, code: &str, name: &str) -> Result<bool, String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(types) = list_mut(state, "businessTypes") else {
            return Err("业务类型数据无效".to_string());
        };
        if !types.iter().any(|value| value.as_str() == Some(code)) {
            return Ok(false);
        }
        let Some(names) = map_mut(state, "businessTypeNames") else {
            return Err("业务类型名称数据无效".to_string());
        };
        let name = name.trim();
        if name.is_empty() {
            names.remove(code);
        } else {
            names.insert(code.into(), json!(name));
        }
        Ok(true)
    })
}

pub fn remove_business_type(root: &Path, code: &str) -> Result<bool, String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(types) = list_mut(state, "businessTypes") else {
            return Err("业务类型数据无效".to_string());
        };
        let before = types.len();
        types.retain(|value| value.as_str() != Some(code));
        if before == types.len() {
            return Ok(false);
        }
        let removed_ids = map_mut(state, "byType")
            .ok_or_else(|| "业务类型数据无效".to_string())?
            .remove(code)
            .as_ref()
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|entry| entry["id"].as_str().unwrap_or_default().to_string())
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default();
        if let Some(names) = map_mut(state, "businessTypeNames") {
            names.remove(code);
        }
        let prefix = format!("{code}-");
        for field in ["disabledBuiltin", "builtinOrder"] {
            if let Some(list) = list_mut(state, field) {
                list.retain(|value| !value.as_str().is_some_and(|key| key.starts_with(&prefix)));
            }
        }
        if let Some(order) = list_mut(state, "sessionOrder") {
            order.retain(|value| {
                !value
                    .as_str()
                    .is_some_and(|id| removed_ids.contains(id) || id.starts_with(&prefix))
            });
        }
        Ok(true)
    })
}

pub fn toggle_builtin(root: &Path, key: &str, enabled: bool) -> Result<(), String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(disabled) = list_mut(state, "disabledBuiltin") else {
            return Err("内置提示词状态数据无效".to_string());
        };
        disabled.retain(|value| value.as_str() != Some(key));
        if !enabled {
            disabled.push(json!(key));
        }
        Ok(())
    })
}

/// 内置文案覆盖；空字符串表示清除该字段覆盖，回落定义。
pub fn edit_builtin(
    root: &Path,
    key: &str,
    label: Option<&str>,
    prompt: Option<&str>,
) -> Result<(), String> {
    update(root, PROMPTS_KEY, default_prompts, |state| {
        let Some(edits) = map_mut(state, "builtinEdits") else {
            return Err("内置提示词覆盖数据无效".to_string());
        };
        let Some(edit) = map_mut(edits, key) else {
            return Err("内置提示词覆盖数据无效".to_string());
        };
        for (field, value) in [("label", label), ("prompt", prompt)] {
            if let Some(value) = value {
                let value = value.trim();
                if value.is_empty() {
                    edit.remove(field);
                } else {
                    edit.insert(field.into(), json!(value));
                }
            }
        }
        Ok(())
    })
}

fn order_by_id<T>(items: Vec<T>, order: &[String], id_of: impl Fn(&T) -> &str) -> Vec<T> {
    let mut tagged = items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let position = order
                .iter()
                .position(|id| id == id_of(&item))
                .unwrap_or(usize::MAX);
            (position, index, item)
        })
        .collect::<Vec<_>>();
    tagged.sort_by_key(|(position, index, _)| (*position, *index));
    tagged.into_iter().map(|(_, _, item)| item).collect()
}

fn builtins_of<'a>(
    scope: &'a str,
    builtins: &'a [BuiltinPrompt],
) -> impl Iterator<Item = &'a BuiltinPrompt> + 'a {
    let global = scope == "global";
    let kind = if DEFAULT_BUSINESS_TYPES.contains(&scope) {
        scope
    } else {
        ""
    };
    builtins.iter().filter(move |item| {
        if global {
            item.key.starts_with("common-") || item.key == "manual-qa-test"
        } else {
            !kind.is_empty() && item.key.starts_with(&format!("{kind}-"))
        }
    })
}

fn resolved_builtins(
    state: &Map<String, Value>,
    scope: &str,
    builtins: &[BuiltinPrompt],
    satisfied: Option<&BTreeSet<String>>,
) -> Vec<ResolvedPrompt> {
    let candidates = builtins_of(scope, builtins)
        .filter(|item| {
            satisfied.is_none_or(|paths| {
                item.requires_project_files.is_empty()
                    || item
                        .requires_project_files
                        .iter()
                        .all(|path| paths.contains(path))
            })
        })
        .collect::<Vec<_>>();
    let order = list_at(state, "builtinOrder");
    let disabled = list_at(state, "disabledBuiltin");
    let edits = state.get("builtinEdits").and_then(Value::as_object);
    order_by_id(candidates, &order, |item| item.key.as_str())
        .into_iter()
        .map(|item| {
            let edit = edits.and_then(|edits| edits.get(&item.key));
            let text = |field: &str, fallback: &str| {
                edit.and_then(|edit| edit.get(field))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or(fallback)
                    .to_string()
            };
            ResolvedPrompt {
                id: item.key.clone(),
                key: Some(item.key.clone()),
                icon: item.icon.clone(),
                label: text("label", &item.label),
                prompt: text("prompt", &item.prompt),
                enabled: !disabled.contains(&item.key),
                source: PromptSource::Builtin,
                scope: scope.into(),
            }
        })
        .collect()
}

fn custom_prompts(
    state: &Map<String, Value>,
    scope: &str,
    source: PromptSource,
) -> Vec<ResolvedPrompt> {
    entry_list(state, scope)
        .iter()
        .map(|value| {
            let entry = PromptEntry::from_value(value);
            ResolvedPrompt {
                id: entry.id,
                key: None,
                icon: entry.icon,
                label: entry.label,
                prompt: entry.prompt,
                enabled: entry.enabled,
                source,
                scope: scope.into(),
            }
        })
        .collect()
}

fn candidates(
    state: &Map<String, Value>,
    scope: &str,
    cwd: Option<&str>,
    builtins: &[BuiltinPrompt],
    satisfied: Option<&BTreeSet<String>>,
) -> Vec<ResolvedPrompt> {
    let mut result = Vec::new();
    if let Some(cwd) = cwd {
        let scope = project_scope_of(cwd);
        result.extend(custom_prompts(state, &scope, PromptSource::Project));
    }
    result.extend(resolved_builtins(state, "global", builtins, satisfied));
    if scope != "global" {
        result.extend(resolved_builtins(state, scope, builtins, satisfied));
    }
    result.extend(custom_prompts(state, "global", PromptSource::Global));
    if scope != "global" {
        result.extend(custom_prompts(state, scope, PromptSource::Type));
    }
    order_by_id(result, &list_at(state, "sessionOrder"), |entry| {
        entry.id.as_str()
    })
}

pub fn resolved_prompts(
    state: &Map<String, Value>,
    scope: &str,
    cwd: Option<&str>,
    builtins: &[BuiltinPrompt],
) -> Vec<ResolvedPrompt> {
    let mut result = candidates(state, scope, cwd, builtins, None);
    result.retain(|entry| entry.enabled && !entry.prompt.trim().is_empty());
    result
}

/// 排序面板候选：包含停用与空白条目，并可给内置定义加文件门槛。
pub fn prompt_candidates(
    state: &Map<String, Value>,
    scope: &str,
    cwd: Option<&str>,
    builtins: &[BuiltinPrompt],
    satisfied: Option<&BTreeSet<String>>,
) -> Vec<ResolvedPrompt> {
    candidates(state, scope, cwd, builtins, satisfied)
}

/// 「全部」视图候选：所有内置（全局 + 各业务类型）与所有自定义条目（全局 / 业务类型 / 项目），
/// 内置按 `builtinOrder`、自定义按 `sessionOrder` 排序，每条带真实 `scope` 供编辑与删除定位。
pub fn all_prompt_candidates(
    state: &Map<String, Value>,
    builtins: &[BuiltinPrompt],
    satisfied: Option<&BTreeSet<String>>,
) -> Vec<ResolvedPrompt> {
    let mut builtin_rows = Vec::new();
    let mut scopes = vec!["global".to_string()];
    scopes.extend(business_types(state));
    for scope in &scopes {
        builtin_rows.extend(resolved_builtins(state, scope, builtins, satisfied));
    }
    let builtin_order = list_at(state, "builtinOrder");
    let mut builtin_rows = order_by_id(builtin_rows, &builtin_order, |entry| entry.id.as_str());

    let mut custom_rows = custom_prompts(state, "global", PromptSource::Global);
    for scope in &scopes[1..] {
        custom_rows.extend(custom_prompts(state, scope, PromptSource::Type));
    }
    if let Some(projects) = state.get("byProject").and_then(Value::as_object) {
        let mut keys = projects.keys().cloned().collect::<Vec<_>>();
        keys.sort();
        for key in keys {
            if project_path_of_scope(&key).is_some() {
                custom_rows.extend(custom_prompts(state, &key, PromptSource::Project));
            }
        }
    }
    let session_order = list_at(state, "sessionOrder");
    let custom_rows = order_by_id(custom_rows, &session_order, |entry| entry.id.as_str());

    builtin_rows.extend(custom_rows);
    builtin_rows
}

// ---------- 人格 ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonaOrigin {
    #[serde(default)]
    pub expert_id: String,
    #[serde(default)]
    pub profession: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Persona {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<PersonaOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub updated_at: i64,
}

impl Persona {
    fn fields(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }
    fn from_value(value: &Value) -> Self {
        let mut persona: Self = serde_json::from_value(value.clone()).unwrap_or_default();
        if !["manual", "market"].contains(&persona.source.as_str()) {
            persona.source = "manual".into();
        }
        persona.summary = persona.summary.and_then(|summary| {
            let summary = summary.trim().to_string();
            (!summary.is_empty()).then_some(summary)
        });
        persona
    }
    fn valid(&self) -> bool {
        !self.id.is_empty() && !self.name.trim().is_empty() && !self.body.trim().is_empty()
    }
}

fn persona_list(state: &Map<String, Value>) -> &[Value] {
    state
        .get("personas")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn find_persona<'a>(state: &'a Map<String, Value>, id: &str) -> Option<Persona> {
    persona_list(state)
        .iter()
        .map(|value| Persona::from_value(value))
        .find(|persona| persona.id == id)
}

fn detach_persona(state: &mut Map<String, Value>, id: &str) -> Result<(), String> {
    if state["activeId"].as_str() == Some(id) {
        state.insert("activeId".into(), json!(""));
    }
    let Some(sessions) = map_mut(state, "personaBySession") else {
        return Err("人格会话绑定数据无效".to_string());
    };
    let stale = sessions
        .iter()
        .filter(|(_, value)| value.as_str() == Some(id))
        .map(|(session, _)| session.clone())
        .collect::<Vec<_>>();
    for session in stale {
        sessions.remove(&session);
    }
    Ok(())
}

pub fn upsert_persona(root: &Path, mut persona: Persona) -> Result<Persona, String> {
    if !persona.valid() {
        return Err("人格 id、名称与正文不能为空".into());
    }
    persona.name = persona.name.trim().into();
    persona.body = persona.body.trim().into();
    persona.updated_at = now_ms();
    let id = persona.id.clone();
    update(root, PERSONAS_KEY, default_personas, |state| {
        let Some(list) = list_mut(state, "personas") else {
            return Err("人格数据无效".to_string());
        };
        upsert_in_list(list, &id, persona.fields());
        if !persona.enabled {
            detach_persona(state, &id)?;
        }
        Ok(())
    })?;
    Ok(persona)
}

pub fn remove_persona(root: &Path, id: &str) -> Result<bool, String> {
    update(root, PERSONAS_KEY, default_personas, |state| {
        let Some(list) = list_mut(state, "personas") else {
            return Err("人格数据无效".to_string());
        };
        let removed = remove_from_list(list, id);
        detach_persona(state, id)?;
        Ok(removed)
    })
}

pub fn set_persona_enabled(root: &Path, id: &str, enabled: bool) -> Result<bool, String> {
    update(root, PERSONAS_KEY, default_personas, |state| {
        let Some(list) = list_mut(state, "personas") else {
            return Err("人格数据无效".to_string());
        };
        let Some(entry) = list.iter_mut().find(|entry| entry["id"].as_str() == Some(id)) else {
            return Ok(false);
        };
        if let Some(object) = entry.as_object_mut() {
            object.insert("enabled".into(), json!(enabled));
        }
        if !enabled {
            detach_persona(state, id)?;
        }
        Ok(true)
    })
}

pub fn set_active_persona(root: &Path, id: &str) -> Result<(), String> {
    update(root, PERSONAS_KEY, default_personas, |state| {
        let next = find_persona(state, id)
            .filter(|persona| persona.enabled)
            .map(|persona| persona.id)
            .unwrap_or_default();
        state.insert("activeId".into(), json!(next));
        Ok(())
    })
}

pub fn bind_persona_session(root: &Path, session: &str, persona_id: &str) -> Result<(), String> {
    if session.is_empty() {
        return Ok(());
    }
    update(root, PERSONAS_KEY, default_personas, |state| {
        let enabled = find_persona(state, persona_id).is_some_and(|persona| persona.enabled);
        let Some(sessions) = map_mut(state, "personaBySession") else {
            return Err("人格会话绑定数据无效".to_string());
        };
        if enabled {
            sessions.insert(session.into(), json!(persona_id));
        } else {
            sessions.remove(session);
        }
        Ok(())
    })
}

/// header 由调用方按界面语言传入；正文压成单行，适配 Windows 进程参数。
pub fn synthesize_persona_prompt(persona: &Persona, header: &str) -> String {
    format!("{} {}", flatten(header), flatten(&persona.body))
        .trim()
        .into()
}

// ---------- 会话记忆 ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Guardrail {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub updated_at: i64,
}

impl Memory {
    fn fields(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }
    fn from_value(value: &Value) -> Self {
        serde_json::from_value(value.clone()).unwrap_or_default()
    }
}

impl Guardrail {
    fn fields(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }
    fn from_value(value: &Value) -> Self {
        serde_json::from_value(value.clone()).unwrap_or_default()
    }
}

fn project_items<'a>(state: &'a Map<String, Value>, project: &str) -> &'a [Value] {
    state
        .get("byProject")
        .and_then(|map| map.get(project))
        .and_then(|items| items.get("memories"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn project_guardrails<'a>(state: &'a Map<String, Value>, project: &str) -> &'a [Value] {
    state
        .get("byProject")
        .and_then(|map| map.get(project))
        .and_then(|items| items.get("guardrails"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn project_field_mut<'a>(
    state: &'a mut Map<String, Value>,
    project: &str,
    field: &str,
) -> Result<&'a mut Vec<Value>, String> {
    let by_project = map_mut(state, "byProject").ok_or_else(|| "记忆项目数据无效".to_string())?;
    let project = map_mut(by_project, project).ok_or_else(|| "记忆项目数据无效".to_string())?;
    if !project.get(field).is_some_and(Value::is_array) {
        project.insert(field.into(), json!([]));
    }
    project
        .get_mut(field)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "记忆项目字段数据无效".to_string())
}

fn binding_ids(state: &Map<String, Value>, session: &str, field: &str) -> Vec<String> {
    state
        .get("bySession")
        .and_then(|sessions| sessions.get(session))
        .and_then(|binding| binding.get(field))
        .map(list_at_empty)
        .unwrap_or_default()
}

fn list_at_empty(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn set_binding_ids(
    state: &mut Map<String, Value>,
    session: &str,
    field: &str,
    ids: &[String],
) -> Result<(), String> {
    if session.is_empty() {
        return Ok(());
    }
    let Some(sessions) = map_mut(state, "bySession") else {
        return Err("记忆会话绑定数据无效".to_string());
    };
    let has_other = ["memories", "guardrails"]
        .iter()
        .any(|key| key != &field && !binding_ids_from(sessions, session, key).is_empty());
    let mut seen = BTreeSet::new();
    let ids = ids
        .iter()
        .filter(|id| !id.is_empty() && seen.insert((*id).clone()))
        .cloned()
        .collect::<Vec<_>>();
    if ids.is_empty() && !has_other {
        sessions.remove(session);
        return Ok(());
    }
    let Some(binding) = map_mut(sessions, session) else {
        return Err("记忆会话绑定数据无效".to_string());
    };
    binding.insert(field.into(), json!(ids));
    Ok(())
}

fn binding_ids_from(sessions: &Map<String, Value>, session: &str, field: &str) -> Vec<String> {
    sessions
        .get(session)
        .map(|binding| list_at_empty(&binding[field]))
        .unwrap_or_default()
}

fn detach_memory_ids(state: &mut Map<String, Value>, field: &str, id: &str) -> Result<(), String> {
    let Some(sessions) = map_mut(state, "bySession") else {
        return Err("记忆会话绑定数据无效".to_string());
    };
    let stale = sessions
        .iter()
        .filter(|(_, binding)| list_at_empty(&binding[field]).contains(&id.to_string()))
        .map(|(session, _)| session.clone())
        .collect::<Vec<_>>();
    for session in stale {
        let Some(binding) = map_mut(sessions, &session) else {
            continue;
        };
        if let Some(list) = list_mut(binding, field) {
            list.retain(|value| value.as_str() != Some(id));
        }
        if ["memories", "guardrails"]
            .iter()
            .all(|key| list_at_empty(&binding[*key]).is_empty())
        {
            sessions.remove(&session);
        }
    }
    Ok(())
}

pub fn upsert_memory(root: &Path, project: &str, mut memory: Memory) -> Result<Memory, String> {
    if memory.name.trim().is_empty() || memory.body.trim().is_empty() {
        return Err("记忆名称与正文不能为空".into());
    }
    if memory.id.is_empty() {
        memory.id = new_id("m");
    }
    memory.name = memory.name.trim().into();
    memory.body = memory.body.trim().into();
    memory.updated_at = now_ms();
    let id = memory.id.clone();
    update(root, MEMORIES_KEY, default_memories, |state| {
        upsert_in_list(
            project_field_mut(state, project, "memories")?,
            &id,
            memory.fields(),
        );
        Ok(())
    })?;
    Ok(memory)
}

pub fn remove_memory(root: &Path, project: &str, id: &str) -> Result<bool, String> {
    update(root, MEMORIES_KEY, default_memories, |state| {
        let removed = remove_from_list(project_field_mut(state, project, "memories")?, id);
        if removed {
            detach_memory_ids(state, "memories", id)?;
        }
        Ok(removed)
    })
}

pub fn upsert_guardrail(
    root: &Path,
    project: &str,
    mut guardrail: Guardrail,
) -> Result<Guardrail, String> {
    if guardrail.name.trim().is_empty() || guardrail.allow.iter().all(|path| path.trim().is_empty())
    {
        return Err("护栏名称与允许路径不能为空".into());
    }
    if guardrail.id.is_empty() {
        guardrail.id = new_id("g");
    }
    guardrail.name = guardrail.name.trim().into();
    let mut seen = BTreeSet::new();
    guardrail.allow = guardrail
        .allow
        .iter()
        .map(|path| path.trim())
        .filter(|path| !path.is_empty())
        .filter(|path| seen.insert((*path).to_string()))
        .map(str::to_string)
        .collect();
    guardrail.updated_at = now_ms();
    let id = guardrail.id.clone();
    update(root, MEMORIES_KEY, default_memories, |state| {
        upsert_in_list(
            project_field_mut(state, project, "guardrails")?,
            &id,
            guardrail.fields(),
        );
        Ok(())
    })?;
    Ok(guardrail)
}

pub fn remove_guardrail(root: &Path, project: &str, id: &str) -> Result<bool, String> {
    update(root, MEMORIES_KEY, default_memories, |state| {
        let removed = remove_from_list(project_field_mut(state, project, "guardrails")?, id);
        if removed {
            detach_memory_ids(state, "guardrails", id)?;
        }
        Ok(removed)
    })
}

pub fn set_session_memories(root: &Path, session: &str, ids: &[String]) -> Result<(), String> {
    update(root, MEMORIES_KEY, default_memories, |state| {
        set_binding_ids(state, session, "memories", ids)?;
        Ok(())
    })
}

pub fn set_session_guardrails(root: &Path, session: &str, ids: &[String]) -> Result<(), String> {
    update(root, MEMORIES_KEY, default_memories, |state| {
        set_binding_ids(state, session, "guardrails", ids)?;
        Ok(())
    })
}

/// 欢迎页预选转给临时会话 id；目标已有绑定时保留目标，预选仍被消费。
/// 调用方须在合成注入文本前调用。
pub fn claim_pending(
    root: &Path,
    temporary_session: &str,
) -> Result<(Vec<String>, Vec<String>), String> {
    update(root, MEMORIES_KEY, default_memories, |state| {
        let result = (
            binding_ids(state, PENDING_SESSION_ID, "memories"),
            binding_ids(state, PENDING_SESSION_ID, "guardrails"),
        );
        if !temporary_session.is_empty() && (!result.0.is_empty() || !result.1.is_empty()) {
            let Some(sessions) = map_mut(state, "bySession") else {
                return Err("记忆会话绑定数据无效".to_string());
            };
            if let Some(pending) = sessions.remove(PENDING_SESSION_ID) {
                sessions
                    .entry(temporary_session.to_string())
                    .or_insert(pending);
            }
        }
        Ok(result)
    })
}

/// 临时 id 换成正式会话 id；目标已有绑定时保留目标，来源仍移除。
pub fn rekey_session(root: &Path, old_id: &str, next_id: &str) -> Result<(), String> {
    if old_id.is_empty() || next_id.is_empty() || old_id == next_id {
        return Ok(());
    }
    update(root, MEMORIES_KEY, default_memories, |state| {
        let Some(sessions) = map_mut(state, "bySession") else {
            return Err("记忆会话绑定数据无效".to_string());
        };
        if let Some(binding) = sessions.remove(old_id) {
            sessions.entry(next_id.to_string()).or_insert(binding);
        }
        Ok(())
    })
}

/// 项目路径过户：byProject 的键从旧路径改挂新路径，条目与会话绑定不动。
pub fn rekey_project(root: &Path, old_path: &str, new_path: &str) -> Result<(), String> {
    let from = old_path.trim();
    let to = new_path.trim();
    if from.is_empty() || to.is_empty() || from == to {
        return Ok(());
    }
    update(root, MEMORIES_KEY, default_memories, |state| {
        let Some(projects) = map_mut(state, "byProject") else {
            return Err("记忆项目数据无效".to_string());
        };
        if let Some(items) = projects.remove(from) {
            projects.entry(to.to_string()).or_insert(items);
        }
        Ok(())
    })
}

pub fn memories_of(state: &Map<String, Value>, session: &str, project: &str) -> Vec<Memory> {
    let by_id = project_items(state, project)
        .iter()
        .map(|value| Memory::from_value(value))
        .map(|memory| (memory.id.clone(), memory))
        .collect::<BTreeMap<_, _>>();
    binding_ids(state, session, "memories")
        .iter()
        .filter_map(|id| by_id.get(id).cloned())
        .collect()
}

pub fn guardrails_of(state: &Map<String, Value>, session: &str, project: &str) -> Vec<Guardrail> {
    let by_id = project_guardrails(state, project)
        .iter()
        .map(|value| Guardrail::from_value(value))
        .map(|guardrail| (guardrail.id.clone(), guardrail))
        .collect::<BTreeMap<_, _>>();
    binding_ids(state, session, "guardrails")
        .iter()
        .filter_map(|id| by_id.get(id).cloned())
        .collect()
}

fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 正文仅用于新会话注入；label 由调用方按界面语言传入。
pub fn synthesize_memory_prompt(memories: &[Memory], label: &str) -> String {
    let mut parts = Vec::new();
    for memory in memories {
        let body = flatten(&memory.body);
        if !body.is_empty() {
            parts.push(format!("[{} {}] {}", flatten(label), parts.len() + 1, body));
        }
    }
    parts.join(" ")
}

pub fn synthesize_guardrail_prompt(guardrails: &[Guardrail], label: &str) -> String {
    let allow = guardrail_allow_list_from(guardrails);
    if allow.is_empty() {
        String::new()
    } else {
        format!("{}：{}", flatten(label), allow.join("、"))
    }
}

fn guardrail_allow_list_from(guardrails: &[Guardrail]) -> Vec<String> {
    let mut allow = Vec::new();
    let mut seen = BTreeSet::new();
    for guardrail in guardrails {
        for path in &guardrail.allow {
            if !path.trim().is_empty() && seen.insert(path.trim().to_string()) {
                allow.push(path.trim().into());
            }
        }
    }
    allow
}

pub fn guardrail_allow_list(
    state: &Map<String, Value>,
    session: &str,
    project: &str,
) -> Vec<String> {
    guardrail_allow_list_from(&guardrails_of(state, session, project))
}

pub fn synthesize_session_prompt(
    root: &Path,
    session: &str,
    project: &str,
    memory_label: &str,
    guardrail_label: &str,
) -> Result<String, String> {
    let state = load_memories(root)?;
    let text = synthesize_memory_prompt(&memories_of(&state, session, project), memory_label);
    let guardrail =
        synthesize_guardrail_prompt(&guardrails_of(&state, session, project), guardrail_label);
    Ok([text, guardrail]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn builtins() -> Vec<BuiltinPrompt> {
        vec![
            BuiltinPrompt {
                key: "common-assist".into(),
                icon: "a".into(),
                label: "助手".into(),
                prompt: "帮助".into(),
                requires_project_files: Vec::new(),
            },
            BuiltinPrompt {
                key: "manual-qa-test".into(),
                icon: "t".into(),
                label: "真机".into(),
                prompt: "测试".into(),
                requires_project_files: vec!["qa.json".into()],
            },
            BuiltinPrompt {
                key: "dev-review".into(),
                icon: "r".into(),
                label: "审查".into(),
                prompt: "代码审查".into(),
                requires_project_files: Vec::new(),
            },
        ]
    }

    #[test]
    fn roundtrip_preserves_unknown_fields_and_project_path() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let project = r"F:\工作空间\Repo";
        let scope = project_scope_of(project);
        let entry = PromptEntry {
            id: "custom-1".into(),
            icon: "x".into(),
            label: "项目".into(),
            prompt: "正文".into(),
            enabled: true,
        };
        upsert_prompt(root, &scope, entry).unwrap();
        let mut raw = read_object(&file_path(root, PROMPTS_KEY)).unwrap();
        raw.insert("futureTop".into(), json!({"keep": true}));
        raw["byProject"][&scope][0]
            .as_object_mut()
            .unwrap()
            .insert("futureEntry".into(), json!(42));
        write_object(root, PROMPTS_KEY, raw).unwrap();
        assert!(toggle_prompt(root, &scope, "custom-1", false).unwrap());
        let loaded = load_prompts(root).unwrap();
        assert_eq!(loaded["futureTop"], json!({"keep": true}));
        assert_eq!(loaded["byProject"][&scope][0]["futureEntry"], json!(42));
        assert_eq!(loaded["byProject"][&scope][0]["enabled"], false);
        assert_eq!(project_path_of_scope(&scope), Some(project));
        assert!(remove_prompt(root, &scope, "custom-1").unwrap());
    }

    #[test]
    fn save_for_key_rejects_unknown_and_concurrent_updates_keep_unknown() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        assert!(save_for_key(root, "unknown", Map::new()).is_err());
        save_for_key(
            root,
            PROMPTS_KEY,
            json!({"futureTop": 1, "global": [{"id": "base", "futureEntry": 2}]})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for index in 0..8 {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    upsert_prompt(
                        root,
                        "global",
                        PromptEntry {
                            id: format!("p-{index}"),
                            label: "x".into(),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                });
            }
        });
        let state = load_prompts(root).unwrap();
        assert_eq!(state["futureTop"], 1);
        assert_eq!(state["global"].as_array().unwrap().len(), 9);
        assert_eq!(state["global"][0]["futureEntry"], 2);
    }

    #[test]
    fn corrupt_json_is_rejected_without_overwrite() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root).unwrap();
        fs::write(file_path(root, PERSONAS_KEY), b"{broken").unwrap();
        assert!(load_personas(root).is_err());
        assert!(save_personas(root, default_personas()).is_err());
        assert!(upsert_persona(
            root,
            Persona {
                id: "p".into(),
                name: "n".into(),
                body: "b".into(),
                source: "manual".into(),
                ..Default::default()
            }
        )
        .is_err());
        assert_eq!(fs::read(file_path(root, PERSONAS_KEY)).unwrap(), b"{broken");
    }

    #[test]
    fn business_type_crud_and_cleanup() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let code = add_business_type(root, "  自定义  ").unwrap().unwrap();
        assert_eq!(code, "type-1");
        assert_eq!(
            load_prompts(root).unwrap()["businessTypeNames"][&code],
            "自定义"
        );
        assert!(set_business_type_name(root, &code, "改名").unwrap());
        upsert_prompt(
            root,
            &code,
            PromptEntry {
                id: "x".into(),
                ..Default::default()
            },
        )
        .unwrap();
        toggle_builtin(root, &format!("{code}-one"), false).unwrap();
        let mut state = load_prompts(root).unwrap();
        list_mut(&mut state, "sessionOrder").unwrap().push(json!("x"));
        save_prompts(root, state).unwrap();
        assert!(remove_business_type(root, &code).unwrap());
        let state = load_prompts(root).unwrap();
        assert!(state["byType"].get(&code).is_none());
        assert_eq!(state["businessTypeNames"].get(&code), None);
        assert_eq!(state["sessionOrder"], json!([]));
    }

    #[test]
    fn builtin_override_disable_order_and_scope() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        edit_builtin(root, "common-assist", Some("别名"), Some("覆盖正文")).unwrap();
        toggle_builtin(root, "dev-review", false).unwrap();
        let mut state = load_prompts(root).unwrap();
        state.insert(
            "sessionOrder".into(),
            json!(["dev-review", "common-assist"]),
        );
        let resolved = resolved_prompts(&state, "dev", Some(r"F:\Repo"), &builtins());
        assert_eq!(
            resolved
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["common-assist", "manual-qa-test"]
        );
        assert_eq!(resolved[0].label, "别名");
        assert_eq!(resolved[0].prompt, "覆盖正文");
        let candidates = prompt_candidates(&state, "dev", None, &builtins(), None);
        assert_eq!(candidates[0].id, "dev-review");
        assert!(!candidates[0].enabled);
        let candidates = prompt_candidates(&state, "global", None, &builtins(), None);
        assert!(candidates.iter().any(|entry| entry.id == "manual-qa-test"));
        let satisfied = BTreeSet::from(["qa.json".to_string()]);
        assert!(
            prompt_candidates(&state, "global", None, &builtins(), Some(&satisfied))
                .iter()
                .any(|entry| entry.id == "manual-qa-test")
        );
    }

    #[test]
    fn persona_delete_and_disable_clean_references() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let persona = Persona {
            id: "persona-1".into(),
            name: "角色".into(),
            body: "第一行\n第二行".into(),
            source: "manual".into(),
            origin: None,
            summary: None,
            enabled: true,
            updated_at: 1,
        };
        upsert_persona(root, persona.clone()).unwrap();
        set_active_persona(root, &persona.id).unwrap();
        bind_persona_session(root, "s1", &persona.id).unwrap();
        assert!(synthesize_persona_prompt(&persona, "角色头").contains("第一行 第二行"));
        assert!(upsert_persona(
            root,
            Persona {
                name: " ".into(),
                ..persona.clone()
            }
        )
        .is_err());
        assert!(set_persona_enabled(root, &persona.id, false).unwrap());
        let loaded = load_personas(root).unwrap();
        assert_eq!(loaded["activeId"], "");
        assert!(loaded["personaBySession"].as_object().unwrap().is_empty());
        assert_eq!(loaded["personas"][0]["enabled"], false);
        assert!(remove_persona(root, &persona.id).unwrap());
        assert!(load_personas(root).unwrap()["personas"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn pending_migration_protects_target_and_injects_bodies() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let project = r"F:\Repo";
        upsert_memory(
            root,
            project,
            Memory {
                id: "m1".into(),
                name: "记忆".into(),
                body: "记住正文".into(),
                updated_at: 1,
            },
        )
        .unwrap();
        upsert_guardrail(
            root,
            project,
            Guardrail {
                id: "g1".into(),
                name: "护栏".into(),
                allow: vec!["src/**".into(), "src/**".into()],
                updated_at: 1,
            },
        )
        .unwrap();
        set_session_memories(root, PENDING_SESSION_ID, &["m1".into()]).unwrap();
        set_session_guardrails(root, PENDING_SESSION_ID, &["g1".into()]).unwrap();
        assert_eq!(claim_pending(root, "new-1").unwrap().0, ["m1"]);
        rekey_session(root, "new-1", "session-1").unwrap();
        assert_eq!(
            binding_ids(&load_memories(root).unwrap(), "session-1", "memories"),
            ["m1"]
        );
        set_session_memories(root, "session-2", &["target".into()]).unwrap();
        set_session_memories(root, "new-2", &["source".into()]).unwrap();
        rekey_session(root, "new-2", "session-2").unwrap();
        assert_eq!(
            binding_ids(&load_memories(root).unwrap(), "session-2", "memories"),
            ["target"]
        );
        assert!(binding_ids(&load_memories(root).unwrap(), "new-2", "memories").is_empty());
        set_session_memories(root, PENDING_SESSION_ID, &["pending".into()]).unwrap();
        claim_pending(root, "session-2").unwrap();
        assert_eq!(
            binding_ids(&load_memories(root).unwrap(), "session-2", "memories"),
            ["target"]
        );
        let state = load_memories(root).unwrap();
        let prompt = synthesize_session_prompt(root, "session-1", project, "记忆", "护栏").unwrap();
        assert!(prompt.contains("记住正文"));
        assert!(prompt.contains("src/**"));
        assert_eq!(
            guardrail_allow_list(&state, "session-1", project),
            ["src/**"]
        );
        assert!(remove_memory(root, project, "m1").unwrap());
        assert!(binding_ids(&load_memories(root).unwrap(), "session-1", "memories").is_empty());
    }

    #[test]
    fn migration_accepts_localstorage_json_and_preserves_unknown() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        migrate_from_localstorage_values(
            root,
            "",
            r#"{"personas":[],"activeId":"","personaBySession":{},"future":1}"#,
        )
        .unwrap();
        migrate_from_localstorage_values(
            root,
            PERSONAS_KEY,
            r#"{"personas":[],"activeId":"","personaBySession":{}}"#,
        )
        .unwrap();
        assert_eq!(load_personas(root).unwrap()["future"], 1);
        assert!(migrate_from_localstorage_values(root, "", "{broken").is_err());
        assert!(migrate_from_localstorage_values(root, "unknown", "{}").is_err());
    }

    #[test]
    fn all_candidates_cover_every_scope_and_reorder_updates_orders() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        upsert_prompt(
            root,
            "global",
            PromptEntry {
                id: "g1".into(),
                label: "全局".into(),
                prompt: "全局正文".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        upsert_prompt(
            root,
            "dev",
            PromptEntry {
                id: "t1".into(),
                label: "开发".into(),
                prompt: "开发正文".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        upsert_prompt(
            root,
            "project:F:/demo",
            PromptEntry {
                id: "p1".into(),
                label: "项目".into(),
                prompt: "项目正文".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        let state = load_prompts(root).unwrap();
        let all = all_prompt_candidates(&state, &builtins(), None);
        assert!(all.iter().any(|item| item.id == "common-assist"));
        assert!(all.iter().any(|item| item.id == "dev-review"));
        assert!(all.iter().any(|item| item.id == "g1" && item.scope == "global"));
        assert!(all.iter().any(|item| item.id == "t1" && item.scope == "dev"));
        assert!(all
            .iter()
            .any(|item| item.id == "p1" && item.scope == "project:F:/demo"));

        reorder_builtins(root, &["dev-review".into(), "common-assist".into()]).unwrap();
        let state = load_prompts(root).unwrap();
        let all = all_prompt_candidates(&state, &builtins(), None);
        let keys = all
            .iter()
            .filter(|item| item.key.is_some())
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(&keys[..2], &["dev-review", "common-assist"]);

        reorder_all_prompts(root, &["p1".into(), "g1".into(), "t1".into()]).unwrap();
        let state = load_prompts(root).unwrap();
        let all = all_prompt_candidates(&state, &builtins(), None);
        let customs = all
            .iter()
            .filter(|item| item.key.is_none())
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(customs, vec!["p1", "g1", "t1"]);
    }
}
