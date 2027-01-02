//! Tauri 与 GPUI 之间的本地数据桥。只迁移缺失目标，不覆盖已有共享文件。

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::{json, Map, Value};

use crate::app_state;
use crate::host::AppDirs;
use crate::prompt_data;

const SYNC_LEDGER: &str = "webview-sync.json";

fn prompts_root(dirs: &AppDirs) -> PathBuf {
    dirs.data_dir().join("ompdesktop")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn sync_ledger_path(dirs: &AppDirs) -> PathBuf {
    prompts_root(dirs).join(SYNC_LEDGER)
}

fn load_ledger(dirs: &AppDirs) -> Value {
    std::fs::read_to_string(sync_ledger_path(dirs))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn save_ledger(dirs: &AppDirs, ledger: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(ledger)
        .map_err(|error| format!("序列化同步账本失败：{error}"))?;
    let path = sync_ledger_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建同步账本目录失败：{}：{error}", parent.display()))?;
    }
    crate::file_storage::atomic_write(&path, &bytes)
        .map_err(|error| format!("写入同步账本失败：{error}"))
}

fn ledger_ids(ledger: &Value, key: &str) -> BTreeSet<String> {
    ledger
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn ledger_set(ledger: &mut Value, key: &str, ids: &BTreeSet<String>) {
    if let Some(object) = ledger.as_object_mut() {
        object.insert(
            key.to_string(),
            Value::Array(ids.iter().cloned().map(Value::String).collect()),
        );
    }
}

/// 已从 omp desktop 同步过的设置项字段名，避免用户改回默认值后被再次覆盖。
pub fn synced_settings_fields(dirs: &AppDirs) -> BTreeSet<String> {
    ledger_ids(&load_ledger(dirs), "settingsFields")
}

/// 记录已同步的设置项字段名。
pub fn record_synced_settings_fields(dirs: &AppDirs, fields: &[String]) -> Result<(), String> {
    if fields.is_empty() {
        return Ok(());
    }
    let mut ledger = load_ledger(dirs);
    let mut synced = ledger_ids(&ledger, "settingsFields");
    let before = synced.len();
    for field in fields {
        synced.insert(field.clone());
    }
    if synced.len() == before {
        return Ok(());
    }
    ledger_set(&mut ledger, "settingsFields", &synced);
    save_ledger(dirs, &ledger)
}

/// 读取上次从 omp desktop 同步的结果，供设置页展示。
pub fn load_sync_status(dirs: &AppDirs) -> Value {
    let ledger = load_ledger(dirs);
    json!({
        "lastSyncAt": ledger.get("lastSyncAt").cloned().unwrap_or(Value::Null),
        "lastReport": ledger.get("lastReport").cloned().unwrap_or(Value::Null),
    })
}

/// 导出可由 GPUI 导入的共享数据；文件缺失时返回空对象。
pub fn export(dirs: &AppDirs) -> Result<Value, String> {
    export_with_welcome(dirs, None)
}

/// Tauri 可附加本机欢迎草稿；GPUI 直接使用 `export`。
pub fn export_with_welcome(
    dirs: &AppDirs,
    welcome_drafts: Option<&Value>,
) -> Result<Value, String> {
    if welcome_drafts.is_some_and(|value| !value.is_object()) {
        return Err("welcomeDrafts 必须是对象".into());
    }
    let root = prompts_root(dirs);
    let settings = app_state::read_data_or_default(dirs, "settings")?;
    let owners = crate::worktree_owners::WorktreeOwners::load(dirs)?;
    Ok(json!({
        "schemaVersion": 1,
        "prompts": prompt_data::load_prompts(&root)?,
        "personas": prompt_data::load_personas(&root)?,
        "memories": prompt_data::load_memories(&root)?,
        "worktreeOwners": owners.entries(),
        "welcomeDrafts": welcome_drafts.cloned().unwrap_or(Value::Null),
        "settings": settings,
    }))
}

/// 导入旧版导出值。已有目标不覆盖；损坏文件直接报错。
pub fn import(dirs: &AppDirs, payload: &Value) -> Result<Value, String> {
    app_state::require_writer(dirs)?;
    let root = prompts_root(dirs);
    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    for (field, key) in [
        ("prompts", prompt_data::PROMPTS_KEY),
        ("personas", prompt_data::PERSONAS_KEY),
        ("memories", prompt_data::MEMORIES_KEY),
    ] {
        let Some(value) = payload.get(field) else {
            continue;
        };
        let object = value
            .as_object()
            .ok_or_else(|| format!("导入字段 {field} 必须是对象"))?;
        if root.join(format!("{key}.json")).exists() {
            skipped.push(field);
            continue;
        }
        prompt_data::save_for_key(&root, key, object.clone())?;
        imported.push(field);
    }

    if let Some(drafts) = payload
        .get("welcomeDrafts")
        .or_else(|| payload.get("gpuiWelcomeDrafts"))
    {
        let drafts = drafts
            .as_object()
            .ok_or_else(|| "welcomeDrafts 必须是对象".to_string())?;
        let projects = drafts
            .get("projects")
            .and_then(Value::as_object)
            .ok_or_else(|| "welcomeDrafts.projects 必须是对象".to_string())?;
        let added = std::rc::Rc::new(std::cell::Cell::new(false));
        let added_in_update = added.clone();
        app_state::update_data(dirs, "settings", move |data| {
            let settings = data
                .as_object_mut()
                .ok_or("settings.json 的 data 必须是对象")?;
            let stored = settings
                .entry("gpuiWelcomeDrafts")
                .or_insert_with(|| json!({ "projects": {} }));
            let stored = stored
                .as_object_mut()
                .ok_or("gpuiWelcomeDrafts 必须是对象")?;
            let stored_projects = stored.entry("projects").or_insert_with(|| json!({}));
            let stored_projects = stored_projects
                .as_object_mut()
                .ok_or("gpuiWelcomeDrafts.projects 必须是对象")?;
            for (cwd, draft) in projects {
                if !draft.is_object() {
                    return Err(format!("欢迎草稿 {cwd} 必须是对象"));
                }
                if !stored_projects.contains_key(cwd) {
                    stored_projects.insert(cwd.clone(), draft.clone());
                    added_in_update.set(true);
                }
            }
            Ok(())
        })?;
        if added.get() {
            imported.push("welcomeDrafts");
        } else {
            skipped.push("welcomeDrafts");
        }
    }

    if let Some(owners) = payload.get("worktreeOwners").and_then(Value::as_object) {
        let path = dirs.omp_dir()?.join(".ompdesktop/worktree-owners.json");
        if path.exists() {
            skipped.push("worktreeOwners");
        } else {
            let mut ledger = crate::worktree_owners::WorktreeOwners::default();
            for (worktree, source) in owners {
                let Some(source) = source.as_str() else {
                    return Err("worktreeOwners 的值必须是字符串".into());
                };
                ledger.remember(worktree, source);
            }
            ledger.save(dirs)?;
            imported.push("worktreeOwners");
        }
    }

    if let Some(settings) = payload.get("settings").and_then(Value::as_object) {
        let existing = app_state::read_data_or_default(dirs, "settings")?;
        let missing: serde_json::Map<String, Value> = settings
            .iter()
            .filter(|(key, _)| !existing.get(*key).is_some())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let skipped_settings: Vec<&str> = settings
            .keys()
            .map(String::as_str)
            .filter(|key| existing.get(*key).is_some())
            .collect();
        if !missing.is_empty() {
            app_state::update_data(dirs, "settings", move |data| {
                let object = data
                    .as_object_mut()
                    .ok_or("settings.json 的 data 必须是对象")?;
                object.extend(missing);
                Ok(())
            })?;
            imported.extend(
                settings
                    .keys()
                    .filter(|key| !existing.get(*key).is_some())
                    .map(String::as_str),
            );
        }
        skipped.extend(skipped_settings);
    }
    record_imported_ids(dirs, payload, &imported);
    Ok(json!({ "imported": imported, "skipped": skipped }))
}

/// 手动导入后把对应 id 记入同步账本，避免后续 WebView 同步复活已删除的条目。
fn record_imported_ids(dirs: &AppDirs, payload: &Value, imported: &[&str]) {
    let mut ledger = load_ledger(dirs);
    let mut changed = false;
    if imported.contains(&"prompts") {
        if let Some(source) = payload.get("prompts").and_then(Value::as_object) {
            let mut synced = ledger_ids(&ledger, "prompts");
            for entry in prompt_entries(source) {
                if let Some(id) = entry.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
                    changed |= synced.insert(id.to_string());
                }
            }
            ledger_set(&mut ledger, "prompts", &synced);
        }
    }
    if imported.contains(&"personas") {
        if let Some(source) = payload.get("personas").and_then(Value::as_object) {
            let mut synced = ledger_ids(&ledger, "personas");
            let before = synced.len();
            record_ids(source.get("personas"), &mut synced);
            changed |= synced.len() != before;
            ledger_set(&mut ledger, "personas", &synced);
        }
    }
    if imported.contains(&"memories") {
        if let Some(source) = payload.get("memories").and_then(Value::as_object) {
            let mut synced = ledger_ids(&ledger, "memories");
            let before = synced.len();
            if let Some(projects) = source.get("byProject").and_then(Value::as_object) {
                for project in projects.values() {
                    if let Some(object) = project.as_object() {
                        record_ids(object.get("memories"), &mut synced);
                        record_ids(object.get("guardrails"), &mut synced);
                    }
                }
            }
            changed |= synced.len() != before;
            ledger_set(&mut ledger, "memories", &synced);
        }
    }
    if changed {
        let _ = save_ledger(dirs, &ledger);
    }
}

fn ensure_object<'a>(
    object: &'a mut Map<String, Value>,
    key: &str,
) -> Option<&'a mut Map<String, Value>> {
    if !object.get(key).is_some_and(Value::is_object) {
        object.insert(key.into(), json!({}));
    }
    object.get_mut(key).and_then(Value::as_object_mut)
}

fn ensure_array<'a>(
    object: &'a mut Map<String, Value>,
    key: &str,
) -> Option<&'a mut Vec<Value>> {
    if !object.get(key).is_some_and(Value::is_array) {
        object.insert(key.into(), json!([]));
    }
    object.get_mut(key).and_then(Value::as_array_mut)
}

fn prompt_entries(source: &Map<String, Value>) -> Vec<&Value> {
    let mut entries = Vec::new();
    if let Some(list) = source.get("global").and_then(Value::as_array) {
        entries.extend(list.iter());
    }
    for field in ["byType", "byProject"] {
        if let Some(map) = source.get(field).and_then(Value::as_object) {
            for list in map.values().filter_map(Value::as_array) {
                entries.extend(list.iter());
            }
        }
    }
    entries
}

fn record_ids(list: Option<&Value>, ids: &mut BTreeSet<String>) {
    if let Some(items) = list.and_then(Value::as_array) {
        for entry in items {
            if let Some(id) = entry.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
                ids.insert(id.to_string());
            }
        }
    }
}

fn merge_id_list(
    target: &mut Map<String, Value>,
    field: &str,
    source: Option<&Value>,
    synced: &mut BTreeSet<String>,
) -> usize {
    let Some(items) = source.and_then(Value::as_array) else {
        return 0;
    };
    let Some(target_list) = ensure_array(target, field) else {
        return 0;
    };
    let mut existing: BTreeSet<String> = target_list
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut added = 0;
    for entry in items {
        if !entry.is_object() {
            continue;
        }
        let Some(id) = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if existing.contains(id) || synced.contains(id) {
            continue;
        }
        target_list.push(entry.clone());
        existing.insert(id.to_string());
        synced.insert(id.to_string());
        added += 1;
    }
    added
}

fn merge_entries(
    target: &mut Map<String, Value>,
    field: Option<&str>,
    scope: Option<&str>,
    source_list: Option<&Value>,
    synced: &mut BTreeSet<String>,
) -> usize {
    let Some(items) = source_list.and_then(Value::as_array) else {
        return 0;
    };
    let target_list: &mut Vec<Value> = match (field, scope) {
        (None, None) => match ensure_array(target, "global") {
            Some(list) => list,
            None => return 0,
        },
        (Some(field), Some(scope)) => {
            let Some(map) = ensure_object(target, field) else {
                return 0;
            };
            if !map.get(scope).is_some_and(Value::is_array) {
                map.insert(scope.into(), json!([]));
            }
            match map.get_mut(scope).and_then(Value::as_array_mut) {
                Some(list) => list,
                None => return 0,
            }
        }
        _ => return 0,
    };
    let mut existing: BTreeSet<String> = target_list
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut added = 0;
    for entry in items {
        if !entry.is_object() {
            continue;
        }
        let Some(id) = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if existing.contains(id) || synced.contains(id) {
            continue;
        }
        target_list.push(entry.clone());
        existing.insert(id.to_string());
        synced.insert(id.to_string());
        added += 1;
    }
    added
}

fn merge_prompts(
    target: &mut Map<String, Value>,
    source: &Map<String, Value>,
    synced: &mut BTreeSet<String>,
) -> usize {
    let mut added = 0;
    // 全局字段只在目标缺失或为空时补齐，避免覆盖 GPUI 内的排序与编辑。
    for key in [
        "builtinOrder",
        "builtinEdits",
        "disabledBuiltin",
        "businessTypes",
        "businessTypeNames",
        "sessionOrder",
    ] {
        let Some(source_value) = source.get(key) else {
            continue;
        };
        let source_empty = match source_value {
            Value::Array(items) => items.is_empty(),
            Value::Object(map) => map.is_empty(),
            _ => false,
        };
        if source_empty {
            continue;
        }
        let target_empty = match target.get(key) {
            None => true,
            Some(Value::Array(items)) => items.is_empty(),
            Some(Value::Object(map)) => map.is_empty(),
            Some(_) => false,
        };
        if target_empty {
            target.insert(key.to_string(), source_value.clone());
        }
    }
    added += merge_entries(target, None, None, source.get("global"), synced);
    for field in ["byType", "byProject"] {
        if let Some(map) = source.get(field).and_then(Value::as_object) {
            for (scope, list) in map {
                added += merge_entries(target, Some(field), Some(scope), Some(list), synced);
            }
        }
    }
    added
}

fn merge_personas(
    target: &mut Map<String, Value>,
    source: &Map<String, Value>,
    synced: &mut BTreeSet<String>,
) -> usize {
    let mut added = 0;
    if target
        .get("activeId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .is_empty()
    {
        if let Some(active) = source
            .get("activeId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            target.insert("activeId".into(), json!(active));
        }
    }
    if let Some(sessions) = source.get("personaBySession").and_then(Value::as_object) {
        let Some(target_sessions) = ensure_object(target, "personaBySession") else {
            return added;
        };
        for (session, persona) in sessions {
            if !target_sessions.contains_key(session) {
                target_sessions.insert(session.clone(), persona.clone());
                added += 1;
            }
        }
    }
    added += merge_id_list(target, "personas", source.get("personas"), synced);
    added
}

fn merge_memories(
    target: &mut Map<String, Value>,
    source: &Map<String, Value>,
    synced: &mut BTreeSet<String>,
) -> usize {
    let mut added = 0;
    if let Some(projects) = source.get("byProject").and_then(Value::as_object) {
        let Some(target_projects) = ensure_object(target, "byProject") else {
            return added;
        };
        for (project, value) in projects {
            match target_projects.get_mut(project) {
                None => {
                    let Some(object) = value.as_object() else {
                        continue;
                    };
                    let mut ids = BTreeSet::new();
                    record_ids(object.get("memories"), &mut ids);
                    record_ids(object.get("guardrails"), &mut ids);
                    synced.extend(ids);
                    target_projects.insert(project.clone(), value.clone());
                    added += 1;
                }
                Some(existing) => {
                    if let Some(object) = existing.as_object_mut() {
                        added += merge_id_list(object, "memories", value.get("memories"), synced);
                        added += merge_id_list(object, "guardrails", value.get("guardrails"), synced);
                    }
                }
            }
        }
    }
    if let Some(sessions) = source.get("bySession").and_then(Value::as_object) {
        let Some(target_sessions) = ensure_object(target, "bySession") else {
            return added;
        };
        for (session, value) in sessions {
            if !target_sessions.contains_key(session) {
                target_sessions.insert(session.clone(), value.clone());
                added += 1;
            }
        }
    }
    added
}

fn merge_worktree_owners(dirs: &AppDirs, source: &Map<String, Value>) -> Result<usize, String> {
    let mut owners = crate::worktree_owners::WorktreeOwners::load(dirs)?;
    let mut added = 0;
    for (worktree, value) in source {
        let Some(source_cwd) = value.as_str() else {
            continue;
        };
        if owners.lookup(worktree).is_none() && owners.remember(worktree, source_cwd) {
            added += 1;
        }
    }
    if added > 0 {
        owners.save(dirs)?;
    }
    Ok(added)
}

fn merge_welcome_drafts(
    dirs: &AppDirs,
    storage: &std::collections::BTreeMap<String, String>,
    synced: &mut BTreeSet<String>,
) -> Result<usize, String> {
    let mut pending = Vec::new();
    for (key, value) in storage {
        let Some(cwd) = key.strip_prefix("omp.welcome-draft:") else {
            continue;
        };
        if cwd.starts_with("remote:") || cwd.trim().is_empty() || synced.contains(cwd) {
            continue;
        }
        let goal = storage
            .get(&format!("omp.welcome-goal:{cwd}"))
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
        let mut draft = Map::new();
        draft.insert("text".into(), json!(value));
        draft.insert("attachments".into(), json!([]));
        if let Some(objective) = goal
            .as_ref()
            .and_then(|value| value.get("objective"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            draft.insert("objective".into(), json!(objective));
        }
        if let Some(budget) = goal
            .as_ref()
            .and_then(|value| value.get("tokenBudget"))
            .and_then(Value::as_u64)
        {
            draft.insert("tokenBudget".into(), json!(budget));
        }
        pending.push((cwd.to_string(), Value::Object(draft)));
    }
    if pending.is_empty() {
        return Ok(0);
    }
    let inserted = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let inserted_in = inserted.clone();
    app_state::update_data(dirs, "settings", move |data| {
        let settings = data
            .as_object_mut()
            .ok_or("settings.json 的 data 必须是对象")?;
        let stored = settings
            .entry("gpuiWelcomeDrafts")
            .or_insert_with(|| json!({ "projects": {} }));
        let stored = stored
            .as_object_mut()
            .ok_or("gpuiWelcomeDrafts 必须是对象")?;
        let projects = stored.entry("projects").or_insert_with(|| json!({}));
        let projects = projects
            .as_object_mut()
            .ok_or("gpuiWelcomeDrafts.projects 必须是对象")?;
        for (cwd, draft) in &pending {
            if projects.contains_key(cwd) {
                continue;
            }
            projects.insert(cwd.clone(), draft.clone());
            inserted_in.borrow_mut().push(cwd.clone());
        }
        Ok(())
    })?;
    let added: Vec<String> = inserted.borrow().clone();
    for cwd in &added {
        synced.insert(cwd.clone());
    }
    Ok(added.len())
}

fn parse_object(raw: &str, label: &str) -> Result<Map<String, Value>, String> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|error| format!("解析 omp desktop 的 {label} 失败：{error}"))?;
    value
        .as_object()
        .cloned()
        .ok_or_else(|| format!("omp desktop 的 {label} 顶层必须是对象"))
}

fn sync_store(
    root: &std::path::Path,
    storage: &std::collections::BTreeMap<String, String>,
    key: &str,
    ledger_key: &str,
    ledger: &mut Value,
    merge: fn(&mut Map<String, Value>, &Map<String, Value>, &mut BTreeSet<String>) -> usize,
) -> Result<usize, String> {
    let Some(raw) = storage.get(key) else {
        return Ok(0);
    };
    let source = parse_object(raw, key)?;
    let mut synced = ledger_ids(ledger, ledger_key);
    let path = root.join(format!("{key}.json"));
    let count = if !path.exists() {
        if ledger_key == "prompts" {
            for entry in prompt_entries(&source) {
                if let Some(id) = entry.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
                    synced.insert(id.to_string());
                }
            }
        } else if ledger_key == "personas" {
            record_ids(source.get("personas"), &mut synced);
        } else if ledger_key == "memories" {
            if let Some(projects) = source.get("byProject").and_then(Value::as_object) {
                for project in projects.values() {
                    if let Some(object) = project.as_object() {
                        record_ids(object.get("memories"), &mut synced);
                        record_ids(object.get("guardrails"), &mut synced);
                    }
                }
            }
        }
        prompt_data::save_for_key(root, key, source.clone())?;
        source_len(&source, ledger_key)
    } else {
        let mut target = match ledger_key {
            "prompts" => prompt_data::load_prompts(root)?,
            "personas" => prompt_data::load_personas(root)?,
            _ => prompt_data::load_memories(root)?,
        };
        let added = merge(&mut target, &source, &mut synced);
        if added > 0 {
            match ledger_key {
                "prompts" => prompt_data::save_prompts(root, target)?,
                "personas" => prompt_data::save_personas(root, target)?,
                _ => prompt_data::save_memories(root, target)?,
            }
        }
        added
    };
    ledger_set(ledger, ledger_key, &synced);
    Ok(count)
}

fn source_len(source: &Map<String, Value>, ledger_key: &str) -> usize {
    match ledger_key {
        "prompts" => prompt_entries(source).len(),
        "personas" => source
            .get("personas")
            .and_then(Value::as_array)
            .map_or(0, Vec::len),
        _ => source
            .get("byProject")
            .and_then(Value::as_object)
            .map_or(0, |projects| projects.len()),
    }
}

/// 从 Tauri 版 omp desktop 的 WebView2 localStorage 增量同步共享数据。
///
/// 只补目标缺失且未同步过的条目；已有条目与删除都不覆盖。同步账本记录已同步 id，
/// 避免 GPUI 内删除的条目在下次启动被重新导入。设置项由 desktop-gpui 侧单独映射。
pub fn sync_from_webview(dirs: &AppDirs) -> Result<Value, String> {
    let storage = crate::webview_storage::read_tauri_local_storage(dirs)?;
    sync_from_webview_with_storage(dirs, &storage)
}

/// 与 `sync_from_webview` 相同，但复用调用方已读出的 localStorage，避免重复解析 LevelDB。
pub fn sync_from_webview_with_storage(
    dirs: &AppDirs,
    storage: &std::collections::BTreeMap<String, String>,
) -> Result<Value, String> {
    app_state::require_writer(dirs)?;
    let root = prompts_root(dirs);
    let mut ledger = load_ledger(dirs);
    let mut imported: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut details = Map::new();

    for (field, key, ledger_key) in [
        ("prompts", prompt_data::PROMPTS_KEY, "prompts"),
        ("personas", prompt_data::PERSONAS_KEY, "personas"),
        ("memories", prompt_data::MEMORIES_KEY, "memories"),
    ] {
        match sync_store(
            &root,
            storage,
            key,
            ledger_key,
            &mut ledger,
            match ledger_key {
                "prompts" => merge_prompts,
                "personas" => merge_personas,
                _ => merge_memories,
            },
        ) {
            Ok(count) => {
                details.insert(field.into(), json!(count));
                if count > 0 {
                    imported.push(field.into());
                } else {
                    skipped.push(field.into());
                }
            }
            Err(error) => return Err(error),
        }
    }

    if let Some(raw) = storage.get("omp-worktree-owners") {
        let source = parse_object(raw, "omp-worktree-owners")?;
        let count = merge_worktree_owners(dirs, &source)?;
        details.insert("worktreeOwners".into(), json!(count));
        if count > 0 {
            imported.push("worktreeOwners".into());
        } else {
            skipped.push("worktreeOwners".into());
        }
    } else {
        skipped.push("worktreeOwners".into());
    }

    let mut synced_drafts = ledger_ids(&ledger, "welcomeDrafts");
    let draft_count = merge_welcome_drafts(dirs, storage, &mut synced_drafts)?;
    ledger_set(&mut ledger, "welcomeDrafts", &synced_drafts);
    details.insert("welcomeDrafts".into(), json!(draft_count));
    if draft_count > 0 {
        imported.push("welcomeDrafts".into());
    } else {
        skipped.push("welcomeDrafts".into());
    }

    let now = now_ms();
    if let Some(object) = ledger.as_object_mut() {
        object.insert("lastSyncAt".into(), json!(now));
        object.insert(
            "lastReport".into(),
            json!({"imported": imported, "skipped": skipped, "details": details}),
        );
    }
    save_ledger(dirs, &ledger)?;
    Ok(json!({
        "imported": imported,
        "skipped": skipped,
        "details": details,
        "lastSyncAt": now,
    }))
}

/// 兼容直接传入旧 localStorage 原始字符串的一次性迁移。
pub fn import_legacy(dirs: &AppDirs, key: &str, raw: &str) -> Result<(), String> {
    app_state::require_writer(dirs)?;
    prompt_data::migrate_from_localstorage_values(&prompts_root(dirs), key, raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: &std::path::Path) -> AppDirs {
        AppDirs::new(
            "transfer-test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    #[test]
    fn import_preserves_existing_targets_and_unknown_fields() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let root = prompts_root(&dirs);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join(format!("{}.json", prompt_data::PROMPTS_KEY)),
            r#"{"global":[],"future":{"keep":true}}"#,
        )
        .unwrap();
        let report = import(
            &dirs,
            &json!({
                "prompts": {"global": [{"id": "new"}]},
                "personas": {"personas": [{"id": "p", "future": 1}]},
                "settings": {"activeWorkspace": "F:/demo", "future": 2}
            }),
        )
        .unwrap();
        assert_eq!(
            report["imported"],
            json!(["personas", "activeWorkspace", "future"])
        );
        assert_eq!(report["skipped"], json!(["prompts"]));
        let prompts: Value = serde_json::from_slice(
            &std::fs::read(root.join(format!("{}.json", prompt_data::PROMPTS_KEY))).unwrap(),
        )
        .unwrap();
        assert_eq!(prompts["future"]["keep"], true);
        assert_eq!(prompts["global"], json!([]));
        let settings = app_state::read_data(&dirs, "settings").unwrap();
        assert_eq!(settings["activeWorkspace"], "F:/demo");
        assert_eq!(settings["future"], 2);
        app_state::release_writer(&dirs);
    }

    #[test]
    fn welcome_drafts_merge_by_project_and_preserve_future_fields() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        app_state::update_data(&dirs, "settings", |data| {
            data["gpuiWelcomeDrafts"] = json!({
                "future": { "keep": true },
                "projects": {
                    "F:/existing": { "text": "旧稿", "future": 1 }
                }
            });
            Ok(())
        })
        .unwrap();
        let report = import(
            &dirs,
            &json!({
                "welcomeDrafts": {
                    "projects": {
                        "F:/existing": { "text": "新稿", "attachments": ["a.txt"] },
                        "F:/new": { "text": "另一个项目" }
                    }
                }
            }),
        )
        .unwrap();
        assert_eq!(report["imported"], json!(["welcomeDrafts"]));
        let settings = app_state::read_data(&dirs, "settings").unwrap();
        let drafts = &settings["gpuiWelcomeDrafts"];
        assert_eq!(drafts["future"]["keep"], true);
        assert_eq!(drafts["projects"]["F:/existing"]["text"], "旧稿");
        assert_eq!(drafts["projects"]["F:/existing"]["future"], 1);
        assert_eq!(drafts["projects"]["F:/new"]["text"], "另一个项目");
        let second = import(
            &dirs,
            &json!({ "welcomeDrafts": { "projects": { "F:/existing": { "text": "忽略" } } } }),
        )
        .unwrap();
        assert_eq!(second["skipped"], json!(["welcomeDrafts"]));
        app_state::release_writer(&dirs);
    }

    #[test]
    fn export_includes_optional_welcome_drafts() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let drafts = json!({ "projects": { "F:/demo": { "text": "草稿" } } });
        let exported = export_with_welcome(&dirs, Some(&drafts)).unwrap();
        assert_eq!(exported["welcomeDrafts"], drafts);
        assert_eq!(export(&dirs).unwrap()["welcomeDrafts"], Value::Null);
        assert!(export_with_welcome(&dirs, Some(&json!([]))).is_err());
        app_state::release_writer(&dirs);
    }

    #[test]
    fn import_rejects_malformed_payload_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        assert!(import(&dirs, &json!({"prompts": []})).is_err());
        assert!(!prompts_root(&dirs)
            .join(format!("{}.json", prompt_data::PROMPTS_KEY))
            .exists());
        app_state::release_writer(&dirs);
    }

    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                break;
            }
            out.push(byte | 0x80);
        }
        out
    }

    fn webview_log(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut batch = Vec::new();
        batch.extend_from_slice(&1u64.to_le_bytes());
        batch.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (key, value) in entries {
            let raw_key = format!("_http://tauri.localhost\u{0}\u{1}{key}").into_bytes();
            let mut raw_value = vec![0u8];
            for unit in value.encode_utf16() {
                raw_value.extend_from_slice(&unit.to_le_bytes());
            }
            batch.push(1);
            batch.extend_from_slice(&varint(raw_key.len() as u64));
            batch.extend_from_slice(&raw_key);
            batch.extend_from_slice(&varint(raw_value.len() as u64));
            batch.extend_from_slice(&raw_value);
        }
        let mut log = vec![0u8; 4];
        log.extend_from_slice(&(batch.len() as u16).to_le_bytes());
        log.push(1);
        log.extend_from_slice(&batch);
        log
    }

    fn write_webview(dirs: &AppDirs, entries: &[(&str, &str)]) {
        let dir = dirs
            .local_data_dir()
            .join("EBWebView/Default/Local Storage/leveldb");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("000001.log"), webview_log(entries)).unwrap();
    }

    #[test]
    fn sync_from_webview_imports_missing_and_never_resurrects_deleted() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let prompts = json!({
            "global": [
                {"id":"p1","label":"继续","prompt":"继续执行","enabled":true},
                {"id":"p2","label":"同意","prompt":"同意","enabled":true}
            ],
            "byType": {"dev": [{"id":"d1","label":"审查","prompt":"审查代码","enabled":true}]},
            "byProject": {},
            "builtinOrder": ["dev-bug","dev-review"],
            "businessTypes": ["dev","custom-type"],
            "businessTypeNames": {"custom-type":"自定义"},
            "disabledBuiltin": [],
            "builtinEdits": {},
            "sessionOrder": []
        });
        let personas = json!({
            "personas": [{"id":"persona-1","name":"像素匠","body":"x"}],
            "activeId": "persona-1",
            "personaBySession": {}
        });
        let memories = json!({
            "byProject": {"F:/demo": {"memories": [{"id":"m1","name":"记忆","body":"内容"}], "guardrails": []}},
            "bySession": {}
        });
        let prompts_text = prompts.to_string();
        let personas_text = personas.to_string();
        let memories_text = memories.to_string();
        write_webview(
            &dirs,
            &[
                ("ompdesktop-prompts", &prompts_text),
                ("ompdesktop-personas", &personas_text),
                ("ompdesktop-session-memories", &memories_text),
                (
                    "omp-worktree-owners",
                    r#"{"C:/Users/x/.omp/wt/a":"F:/repo"}"#,
                ),
                ("omp.welcome-draft:F:/demo", "本地草稿"),
                (
                    "omp.welcome-goal:F:/demo",
                    r#"{"objective":"目标","tokenBudget":1000}"#,
                ),
            ],
        );
        let report = sync_from_webview(&dirs).unwrap();
        let imported: Vec<&str> = report["imported"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(imported.contains(&"prompts"));
        assert!(imported.contains(&"personas"));
        assert!(imported.contains(&"memories"));
        assert!(imported.contains(&"worktreeOwners"));
        assert!(imported.contains(&"welcomeDrafts"));
        assert_eq!(report["details"]["prompts"], 3);
        assert_eq!(report["details"]["personas"], 1);
        assert_eq!(report["details"]["welcomeDrafts"], 1);

        let root = prompts_root(&dirs);
        let state = prompt_data::load_prompts(&root).unwrap();
        assert_eq!(state["global"].as_array().unwrap().len(), 2);
        assert_eq!(state["builtinOrder"], json!(["dev-bug", "dev-review"]));
        assert_eq!(state["businessTypes"], json!(["dev", "custom-type"]));
        let loaded_personas = prompt_data::load_personas(&root).unwrap();
        assert_eq!(loaded_personas["activeId"], "persona-1");
        let owners = crate::worktree_owners::WorktreeOwners::load(&dirs).unwrap();
        assert!(owners.lookup("C:/Users/x/.omp/wt/a").is_some());
        let settings = app_state::read_data(&dirs, "settings").unwrap();
        let draft = &settings["gpuiWelcomeDrafts"]["projects"]["F:/demo"];
        assert_eq!(draft["text"], "本地草稿");
        assert_eq!(draft["objective"], "目标");
        assert_eq!(draft["tokenBudget"], 1000);
        assert!(draft.get("maxCost").is_none());

        // GPUI 内编辑 p1、删除 p2，再同步：不覆盖编辑、不复活删除，新 p3 被导入。
        let mut state = prompt_data::load_prompts(&root).unwrap();
        if let Some(entry) = state
            .get_mut("global")
            .unwrap()
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| entry["id"] == "p1")
        {
            entry["label"] = json!("本地改");
        }
        state["global"]
            .as_array_mut()
            .unwrap()
            .retain(|entry| entry["id"] != "p2");
        prompt_data::save_prompts(&root, state).unwrap();

        let mut prompts_v2 = prompts.clone();
        prompts_v2["global"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"p3","label":"新","prompt":"新","enabled":true}));
        let prompts_v2_text = prompts_v2.to_string();
        write_webview(
            &dirs,
            &[
                ("ompdesktop-prompts", &prompts_v2_text),
                ("ompdesktop-personas", &personas_text),
                ("ompdesktop-session-memories", &memories_text),
            ],
        );
        let second = sync_from_webview(&dirs).unwrap();
        assert_eq!(second["details"]["prompts"], 1);
        let state = prompt_data::load_prompts(&root).unwrap();
        let ids: Vec<&str> = state["global"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["id"].as_str())
            .collect();
        assert!(!ids.contains(&"p2"));
        assert!(ids.contains(&"p3"));
        let p1 = state["global"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "p1")
            .unwrap();
        assert_eq!(p1["label"], "本地改");
        app_state::release_writer(&dirs);
    }

    #[test]
    fn sync_from_webview_reads_real_tauri_data_when_present() {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let source = std::path::PathBuf::from(local)
            .join("com.argustang.ompdesktop")
            .join("EBWebView/Default/Local Storage/leveldb");
        if !source.is_dir() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let target = dirs
            .local_data_dir()
            .join("EBWebView/Default/Local Storage/leveldb");
        std::fs::create_dir_all(&target).unwrap();
        let mut copied = 0;
        for entry in std::fs::read_dir(&source).unwrap().flatten() {
            let path = entry.path();
            let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("");
            if path.is_file() && matches!(extension, "ldb" | "log") {
                std::fs::copy(&path, target.join(entry.file_name())).unwrap();
                copied += 1;
            }
        }
        if copied == 0 {
            return;
        }
        let report = sync_from_webview(&dirs).unwrap();
        assert!(report["lastSyncAt"].as_i64().is_some());
        let state = prompt_data::load_prompts(&prompts_root(&dirs)).unwrap();
        assert!(state.get("global").is_some());
        app_state::release_writer(&dirs);
    }

    #[test]
    fn sync_from_webview_fills_only_empty_global_fields_and_keeps_unknown() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let root = prompts_root(&dirs);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join(format!("{}.json", prompt_data::PROMPTS_KEY)),
            r#"{"global":[{"id":"p1","label":"本地","prompt":"本地","enabled":true}],"byType":{},"byProject":{},"disabledBuiltin":["dev-bug"],"builtinOrder":[],"builtinEdits":{},"businessTypeNames":{},"sessionOrder":[],"future":{"keep":true}}"#,
        )
        .unwrap();
        let source = json!({
            "global": [
                {"id":"p1","label":"远程","prompt":"远程","enabled":true},
                {"id":"p2","label":"新增","prompt":"新增","enabled":true}
            ],
            "byType": {},
            "byProject": {},
            "disabledBuiltin": ["dev-review"],
            "builtinOrder": ["dev-review", "dev-bug"],
            "businessTypeNames": {"dev": "开发"},
            "future": {"remote": true}
        });
        let source_text = source.to_string();
        write_webview(&dirs, &[("ompdesktop-prompts", &source_text)]);
        let report = sync_from_webview(&dirs).unwrap();
        assert_eq!(report["details"]["prompts"], 1);
        let state = prompt_data::load_prompts(&root).unwrap();
        let p1 = state["global"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "p1")
            .unwrap();
        assert_eq!(p1["label"], "本地");
        assert!(state["global"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == "p2"));
        assert_eq!(state["builtinOrder"], json!(["dev-review", "dev-bug"]));
        assert_eq!(state["disabledBuiltin"], json!(["dev-bug"]));
        assert_eq!(state["businessTypeNames"], json!({"dev": "开发"}));
        assert_eq!(state["future"]["keep"], true);
        assert!(state.get("future").unwrap().get("remote").is_none());
        app_state::release_writer(&dirs);
    }
}
