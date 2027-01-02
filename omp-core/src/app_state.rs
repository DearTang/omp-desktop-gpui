//! 桌面状态文件的纯文件层；路径、原子替换与项目格式均与 Web 端一致。

use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::host::AppDirs;
use crate::sidebar_state::ProjectsState;

pub const STATE_SCHEMA_VERSION: u32 = 1;
pub const DOMAINS: [&str; 5] = ["schedules", "projects", "flow-library", "settings", "app"];

static WRITERS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<Writer>>>>> =
    LazyLock::new(Default::default);
static DOMAIN_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
    LazyLock::new(Default::default);

struct Writer {
    read_only: AtomicBool,
    owned_lock: Option<PathBuf>,
}

fn writer_for(dir: &Path) -> Arc<Mutex<Writer>> {
    let mut writers = WRITERS.lock().unwrap_or_else(|error| error.into_inner());
    writers
        .entry(dir.to_path_buf())
        .or_insert_with(|| {
            Arc::new(Mutex::new(Writer {
                read_only: AtomicBool::new(true),
                owned_lock: None,
            }))
        })
        .clone()
}

fn domain_lock(path: &Path) -> Arc<Mutex<()>> {
    let mut locks = DOMAIN_LOCKS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    locks
        .entry(path.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

fn read_lock_pid(path: &Path) -> Option<u32> {
    let value: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    value
        .get("pid")?
        .as_u64()
        .and_then(|pid| u32::try_from(pid).ok())
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_INVALID_PARAMETER};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    // SAFETY: the handle is queried and closed here, never shared or retained.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() != ERROR_INVALID_PARAMETER;
        }
        let mut code = 0;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok != 0 && code == 259
    }
}

#[cfg(not(windows))]
fn pid_alive(pid: u32) -> bool {
    pid != 0 && Path::new(&format!("/proc/{pid}")).exists()
}

fn lock_file_is_stale(path: &Path) -> bool {
    const UNREADABLE_LOCK_GRACE: std::time::Duration = std::time::Duration::from_secs(10);
    for attempt in 0..5 {
        if let Some(pid) = read_lock_pid(path) {
            return !pid_alive(pid);
        }
        if !path.exists() {
            return false;
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age >= UNREADABLE_LOCK_GRACE)
}

fn remove_lock_if_owned(path: &Path) -> bool {
    read_lock_pid(path) == Some(std::process::id()) && fs::remove_file(path).is_ok()
}

fn legacy_state_dir(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/state"))
}

/// 每个应用标识使用独立状态目录，避免多版本共用同一把 `writer.lock`。
pub fn state_dir(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(legacy_state_dir(dirs)?.join(dirs.identifier()))
}

/// 首次进入新状态目录时复制旧共享目录的状态文件；只补缺失文件，不覆盖已有文件，
/// 不复制 `writer.lock` 与子目录。
fn migrate_legacy_state(dirs: &AppDirs, target: &Path) {
    let Ok(legacy) = legacy_state_dir(dirs) else {
        return;
    };
    if legacy == target {
        return;
    }
    let Ok(entries) = fs::read_dir(&legacy) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(name) = path.file_name() else {
            continue;
        };
        if name == "writer.lock" {
            continue;
        }
        let dest = target.join(name);
        if dest.exists() {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if let Err(error) = crate::file_storage::atomic_write(&dest, &bytes) {
            log::warn!("迁移旧状态文件失败 {}: {error}", dest.display());
        }
    }
}

/// Acquire the same `state/writer.lock` protocol used by Tauri; false means read-only.
pub fn initialize(dirs: &AppDirs) -> bool {
    let Ok(dir) = state_dir(dirs) else {
        return false;
    };
    let writer = writer_for(&dir);
    let mut writer = writer.lock().unwrap_or_else(|error| error.into_inner());
    if writer.owned_lock.is_some() {
        return true;
    }
    if fs::create_dir_all(&dir).is_err() {
        writer.read_only.store(true, Ordering::SeqCst);
        return false;
    }
    let path = dir.join("writer.lock");
    let mut acquired = false;
    for attempt in 0..2 {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let result =
                    serde_json::to_vec(&json!({"pid": std::process::id(), "startedAt": now_ms()}))
                        .map_err(std::io::Error::other)
                        .and_then(|bytes| file.write_all(&bytes).and_then(|_| file.sync_all()));
                if result.is_ok() {
                    writer.owned_lock = Some(path);
                    acquired = true;
                } else {
                    let _ = fs::remove_file(&path);
                }
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if attempt == 0 && lock_file_is_stale(&path) {
                    let _ = fs::remove_file(&path);
                    continue;
                }
                break;
            }
            Err(_) => break,
        }
    }
    if acquired {
        migrate_legacy_state(dirs, &dir);
    }
    writer.read_only.store(!acquired, Ordering::SeqCst);
    acquired
}

pub fn release_writer(dirs: &AppDirs) {
    let Ok(dir) = state_dir(dirs) else { return };
    let writer = writer_for(&dir);
    let mut writer = writer.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(path) = writer.owned_lock.take() {
        if !remove_lock_if_owned(&path) {
            log::warn!("应用状态锁已不属于当前进程，保留不删：{}", path.display());
        }
    }
    writer.read_only.store(true, Ordering::SeqCst);
}

pub fn is_read_only(dirs: &AppDirs) -> bool {
    let Ok(dir) = state_dir(dirs) else {
        return true;
    };
    let writer = writer_for(&dir);
    let read_only = writer
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .read_only
        .load(Ordering::SeqCst);
    read_only
}

pub fn read_only_error() -> String {
    "应用状态文件当前为只读模式（另一个应用版本正在使用）".into()
}

/// Shared by every omp-core writer, including files outside the state directory.
pub(crate) fn ensure_writable(dirs: &AppDirs) -> Result<(), String> {
    if is_read_only(dirs) {
        Err(read_only_error())
    } else {
        Ok(())
    }
}

pub fn require_writer(dirs: &AppDirs) -> Result<(), String> {
    ensure_writable(dirs)
}

/// Check the installed host writer for prompt-data roots. Custom roots (tests/migration)
/// have no AppDirs identity and are not the shared production store.
pub(crate) fn ensure_writable_root(root: &Path) -> Result<(), String> {
    let Some(dirs) = crate::host::try_host().map(|host| host.dirs()) else {
        return Ok(());
    };
    if dirs.data_dir().join("ompdesktop") == root {
        ensure_writable(dirs)
    } else {
        Ok(())
    }
}

pub fn domain_path(dirs: &AppDirs, domain: &str) -> Result<PathBuf, String> {
    if !DOMAINS.contains(&domain) {
        return Err(format!("未知状态域：{domain}"));
    }
    Ok(state_dir(dirs)?.join(format!("{domain}.json")))
}

fn validate_wrapped(wrapped: &Value, path: &Path) -> Result<(), String> {
    let version = wrapped
        .get("schemaVersion")
        .or_else(|| wrapped.get("schema_version"));
    if version.and_then(Value::as_u64) != Some(STATE_SCHEMA_VERSION as u64) {
        return Err(format!(
            "不支持的状态版本：{}（{}）",
            version
                .map(Value::to_string)
                .unwrap_or_else(|| "缺失".into()),
            path.display()
        ));
    }
    if !wrapped.get("data").is_some_and(Value::is_object) {
        return Err(format!("状态 data 必须是 JSON 对象：{}", path.display()));
    }
    Ok(())
}

/// Missing returns Null; damaged JSON or wrappers are errors, never defaults.
pub fn read_data(dirs: &AppDirs, domain: &str) -> Result<Value, String> {
    let path = domain_path(dirs, domain)?;
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(error) => return Err(format!("读取状态失败：{}：{error}", path.display())),
    };
    let file: Value = serde_json::from_str(&text)
        .map_err(|error| format!("解析状态失败：{}：{error}", path.display()))?;
    validate_wrapped(&file, &path)?;
    Ok(file["data"].clone())
}

pub fn default_data(domain: &str) -> Value {
    match domain {
        "schedules" => json!({"tasks": [], "runs": []}),
        "flow-library" => json!({"entries": [], "dismissed": [], "pendingDrafts": []}),
        "projects" => serde_json::to_value(ProjectsState::default()).unwrap_or_else(|error| {
            log::error!("序列化默认项目状态失败：{error}");
            Value::Object(Default::default())
        }),
        "settings" => Value::Object(Default::default()),
        _ => Value::Null,
    }
}

pub fn read_data_or_default(dirs: &AppDirs, domain: &str) -> Result<Value, String> {
    domain_path(dirs, domain)?;
    let data = read_data(dirs, domain)?;
    if data.is_null() {
        Ok(default_data(domain))
    } else {
        Ok(data)
    }
}

fn lock_domain(dirs: &AppDirs, domain: &str) -> Result<Arc<Mutex<()>>, String> {
    let path = domain_path(dirs, domain)?;
    Ok(domain_lock(&path))
}

fn read_wrapped(path: &Path) -> Result<Option<Value>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取状态失败：{}：{error}", path.display())),
    };
    let mut wrapped: Value = serde_json::from_str(&text)
        .map_err(|error| format!("解析状态失败：{}：{error}", path.display()))?;
    validate_wrapped(&wrapped, path)?;
    if wrapped.get("schemaVersion").is_none() {
        if let Some(object) = wrapped.as_object_mut() {
            object.insert("schemaVersion".into(), json!(STATE_SCHEMA_VERSION));
        }
    }
    Ok(Some(wrapped))
}

/// Direct-data projects compatibility: same path mutex and writer check, without a wrapper.
pub fn update_direct_json<F>(dirs: &AppDirs, path: &Path, mutate: F) -> Result<(), String>
where
    F: FnOnce(&mut Value) -> Result<(), String>,
{
    let lock = domain_lock(path);
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    ensure_writable(dirs)?;
    let mut value = match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("解析状态失败：{}：{error}", path.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Value::Object(Default::default())
        }
        Err(error) => return Err(format!("读取状态失败：{}：{error}", path.display())),
    };
    if !value.is_object() {
        return Err(format!("状态 data 必须是 JSON 对象：{}", path.display()))?;
    }
    let target = if value.get("schemaVersion").is_some()
        && value.get("data").is_some_and(Value::is_object)
    {
        value
            .get_mut("data")
            .ok_or_else(|| format!("状态缺少 data 字段：{}", path.display()))?
    } else {
        &mut value
    };
    mutate(target)?;
    if !value.is_object() {
        return Err("状态数据必须是 JSON 对象".into());
    }
    let parent = path.parent().ok_or("状态路径缺少父目录")?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("创建状态目录失败：{}：{error}", parent.display()))?;
    let text =
        serde_json::to_string_pretty(&value).map_err(|error| format!("序列化状态失败：{error}"))?;
    crate::file_storage::atomic_write(path, text.as_bytes())
        .map_err(|error| format!("写入状态失败：{}：{error}", path.display()))
}

fn write_wrapped(path: &Path, wrapped: Value) -> Result<(), String> {
    let parent = path.parent().ok_or("状态路径缺少父目录")?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("创建状态目录失败：{}：{error}", parent.display()))?;
    let text = serde_json::to_string_pretty(&wrapped)
        .map_err(|error| format!("序列化状态失败：{error}"))?;
    crate::file_storage::atomic_write(path, text.as_bytes())
        .map_err(|error| format!("写入状态失败：{}：{error}", path.display()))
}

fn write_validated(dirs: &AppDirs, domain: &str, data: Value) -> Result<(), String> {
    let path = domain_path(dirs, domain)?;
    let wrapped = match read_wrapped(&path)? {
        Some(mut wrapped) => {
            {
                let object = wrapped
                    .as_object_mut()
                    .ok_or_else(|| format!("状态根节点必须是对象：{}", path.display()))?;
                object.insert("data".into(), data);
            }
            wrapped
        }
        None => json!({"schemaVersion": STATE_SCHEMA_VERSION, "data": data}),
    };
    write_wrapped(&path, wrapped)
}

pub fn write_data(dirs: &AppDirs, domain: &str, data: Value) -> Result<(), String> {
    if !data.is_object() {
        return Err("状态数据必须是 JSON 对象".into());
    }
    let lock = lock_domain(dirs, domain)?;
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    ensure_writable(dirs)?;
    write_validated(dirs, domain, data)
}

/// Process-domain mutex + shared writer check + current JSON + atomic write.
pub fn update_data<F>(dirs: &AppDirs, domain: &str, mutate: F) -> Result<(), String>
where
    F: FnOnce(&mut Value) -> Result<(), String>,
{
    let lock = lock_domain(dirs, domain)?;
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    ensure_writable(dirs)?;
    let path = domain_path(dirs, domain)?;
    let mut wrapped = match read_wrapped(&path)? {
        Some(wrapped) => wrapped,
        None => json!({"schemaVersion": STATE_SCHEMA_VERSION, "data": default_data(domain)}),
    };
    let data = wrapped
        .get_mut("data")
        .ok_or_else(|| format!("状态缺少 data 字段：{}", path.display()))?;
    mutate(data)?;
    if !wrapped["data"].is_object() {
        return Err("状态数据必须是 JSON 对象".into());
    }
    write_wrapped(&path, wrapped)
}

/// Merge known fields into an existing object without dropping future fields.
pub(crate) fn merge_known(existing: &mut Value, incoming: Value) {
    match (existing, incoming) {
        (Value::Object(existing), Value::Object(incoming)) => {
            for (key, value) in incoming {
                match existing.get_mut(&key) {
                    Some(old) if key == "archivedSessions" => {
                        merge_archived_sessions(old, value);
                    }
                    Some(old) if key == "projects" => {
                        merge_projects(old, value);
                    }
                    Some(old) if is_replaced_map_key(&key) => {
                        // 按 id / 路径记账的映射：删键本身就是用户操作（取消置顶、取消折叠、
                        // 清名/清标注、移除项目），必须用新表整体替换，逐键合并会让已删条目复活。
                        *old = value;
                    }
                    Some(old) => merge_known(old, value),
                    None => {
                        existing.insert(key, value);
                    }
                }
            }
        }
        (old, incoming) => *old = incoming,
    }
}

fn is_replaced_map_key(key: &str) -> bool {
    matches!(
        key,
        "pinnedSessions"
            | "pinnedProjects"
            | "sessionLabels"
            | "projectLabels"
            | "sessionNames"
            | "sessionPersonas"
            | "collapsedGroups"
            | "collapsedTags"
            | "tagProjectOrder"
            | "workspaceAliases"
    )
}

const KNOWN_PROJECT_KEYS: &[&str] = &[
    "path",
    "type",
    "typeChosen",
    "name",
    "lastBranch",
    "archivedAt",
    "tags",
    "extraDirs",
    "expertAgentNames",
    "remote",
];

/// 项目登记表：新表决定哪些项目保留（移除登记 / 清空字段必须落盘），
/// 命中旧条目的未知字段继续保留，供新旧版本互相兼容。
fn merge_projects(existing: &mut Value, incoming: Value) {
    let (Some(old_map), Some(new_map)) = (existing.as_object(), incoming.as_object()) else {
        *existing = incoming;
        return;
    };
    let mut merged = serde_json::Map::new();
    for (path, new_meta) in new_map {
        let mut meta = new_meta.clone();
        if let (Some(old_meta), Some(new_obj)) = (
            old_map.get(path).and_then(Value::as_object),
            meta.as_object_mut(),
        ) {
            for (key, value) in old_meta {
                if !KNOWN_PROJECT_KEYS.contains(&key.as_str()) && !new_obj.contains_key(key) {
                    new_obj.insert(key.clone(), value.clone());
                }
            }
        }
        merged.insert(path.clone(), meta);
    }
    *existing = Value::Object(merged);
}

/// The incoming list decides which entries remain (restore/delete/expire must persist);
/// surviving entries keep unknown fields from the stored copy.
fn merge_archived_sessions(existing: &mut Value, incoming: Value) {
    let (Some(old_items), Some(new_items)) = (existing.as_array_mut(), incoming.as_array()) else {
        *existing = incoming;
        return;
    };
    let merged = new_items
        .iter()
        .map(|new_item| {
            let new_id = new_item.get("id").and_then(Value::as_str);
            let old = new_id.and_then(|id| {
                old_items
                    .iter()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
                    .cloned()
            });
            match old {
                Some(mut old) => {
                    merge_known(&mut old, new_item.clone());
                    old
                }
                None => new_item.clone(),
            }
        })
        .collect();
    *old_items = merged;
}

#[cfg(test)]
pub(crate) fn reset_writer_for_tests(dirs: &AppDirs) {
    release_writer(dirs);
    if let Ok(dir) = state_dir(dirs) {
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let dirs = AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home),
        );
        (temp, dirs)
    }

    fn locked_dirs() -> (tempfile::TempDir, AppDirs) {
        let (temp, dirs) = dirs();
        assert!(initialize(&dirs));
        (temp, dirs)
    }

    #[test]
    fn different_identifiers_share_home_without_lock_conflict() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let first = AppDirs::new(
            "app-a",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.clone()),
        );
        let second = AppDirs::new(
            "app-b",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home),
        );
        assert!(initialize(&first));
        assert!(initialize(&second));
        assert!(!is_read_only(&first));
        assert!(!is_read_only(&second));
        assert_ne!(state_dir(&first).unwrap(), state_dir(&second).unwrap());
        release_writer(&first);
        assert!(!state_dir(&first).unwrap().join("writer.lock").exists());
        assert!(state_dir(&second).unwrap().join("writer.lock").exists());
        release_writer(&second);
    }

    #[test]
    fn legacy_state_is_copied_once_into_identifier_dir() {
        let (_temp, dirs) = dirs();
        let legacy = legacy_state_dir(&dirs).unwrap();
        fs::create_dir_all(legacy.join("legacy-backup")).unwrap();
        fs::write(
            legacy.join("projects.json"),
            r#"{"schemaVersion":1,"data":{"projects":{}}}"#,
        )
        .unwrap();
        fs::write(
            legacy.join("writer.lock"),
            r#"{"pid":4294967295,"startedAt":1}"#,
        )
        .unwrap();
        fs::write(legacy.join("legacy-backup/projects.json"), "{}").unwrap();

        assert!(initialize(&dirs));
        let state = state_dir(&dirs).unwrap();
        assert_eq!(
            fs::read_to_string(state.join("projects.json")).unwrap(),
            r#"{"schemaVersion":1,"data":{"projects":{}}}"#
        );
        assert!(!state.join("legacy-backup").exists());
        assert!(legacy.join("writer.lock").exists());
        assert_eq!(
            read_lock_pid(&state.join("writer.lock")),
            Some(std::process::id())
        );

        // 旧目录后续变化不得覆盖新目录已有文件。
        fs::write(
            legacy.join("projects.json"),
            r#"{"schemaVersion":1,"data":{"changed":true}}"#,
        )
        .unwrap();
        release_writer(&dirs);
        assert!(initialize(&dirs));
        assert_eq!(
            fs::read_to_string(state.join("projects.json")).unwrap(),
            r#"{"schemaVersion":1,"data":{"projects":{}}}"#
        );
        release_writer(&dirs);
    }

    #[test]
    fn wraps_defaults_and_round_trips_projects() {
        let (_temp, dirs) = locked_dirs();
        assert_eq!(read_data(&dirs, "schedules").unwrap(), Value::Null);
        assert_eq!(
            read_data_or_default(&dirs, "flow-library").unwrap(),
            default_data("flow-library")
        );
        let projects = ProjectsState::default();
        write_data(&dirs, "projects", serde_json::to_value(&projects).unwrap()).unwrap();
        assert_eq!(ProjectsState::load(&dirs).unwrap().projects.len(), 0);
        assert_eq!(read_data(&dirs, "projects").unwrap()["projects"], json!({}));
        assert!(domain_path(&dirs, "unknown").is_err());
    }

    #[test]
    fn web_schema_version_is_read_and_written() {
        let (_temp, dirs) = locked_dirs();
        let path = domain_path(&dirs, "schedules").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"schemaVersion":1,"data":{"tasks":[],"runs":[]}}"#,
        )
        .unwrap();
        assert_eq!(read_data(&dirs, "schedules").unwrap()["tasks"], json!([]));
        write_data(&dirs, "schedules", json!({"tasks": [], "runs": []})).unwrap();
        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["schemaVersion"], 1);
        assert!(raw.get("schema_version").is_none());
    }

    #[test]
    fn corrupt_and_wrong_version_are_errors() {
        let (_temp, dirs) = locked_dirs();
        let path = domain_path(&dirs, "settings").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{").unwrap();
        assert!(read_data(&dirs, "settings").is_err());
        fs::write(&path, r#"{"schemaVersion":2,"data":{}}"#).unwrap();
        assert!(read_data(&dirs, "settings").is_err());
        assert!(write_data(&dirs, "settings", json!({})).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            r#"{"schemaVersion":2,"data":{}}"#
        );
    }

    #[test]
    fn live_lock_makes_second_instance_read_only() {
        let (_temp, dirs) = locked_dirs();
        release_writer(&dirs);
        let lock_path = state_dir(&dirs).unwrap().join("writer.lock");
        fs::write(
            &lock_path,
            json!({"pid": std::process::id(), "startedAt": now_ms()}).to_string(),
        )
        .unwrap();
        assert!(!initialize(&dirs));
        assert!(is_read_only(&dirs));
        assert_eq!(
            write_data(&dirs, "settings", json!({})).unwrap_err(),
            read_only_error()
        );
        assert_eq!(
            update_data(&dirs, "settings", |_| Ok(())).unwrap_err(),
            read_only_error()
        );
        assert!(!domain_path(&dirs, "settings").unwrap().exists());
        // Our old ownership is not deleted after another instance takes the lock.
        fs::write(
            &lock_path,
            json!({"pid": u32::MAX, "startedAt": now_ms()}).to_string(),
        )
        .unwrap();
        release_writer(&dirs);
        assert_eq!(read_lock_pid(&lock_path), Some(u32::MAX));
    }

    #[test]
    fn stale_and_corrupt_locks_are_reclaimed_only_after_grace() {
        let (_temp, dirs) = dirs();
        assert!(initialize(&dirs));
        let lock_path = state_dir(&dirs).unwrap().join("writer.lock");
        fs::write(
            &lock_path,
            json!({"pid": u32::MAX, "startedAt": 1}).to_string(),
        )
        .unwrap();
        assert!(initialize(&dirs));
        assert!(!is_read_only(&dirs));
        release_writer(&dirs);
        fs::write(&lock_path, "{").unwrap();
        assert!(!initialize(&dirs));
        assert!(is_read_only(&dirs));
        let old = now_ms() - 11_000;
        let file = fs::File::options().write(true).open(&lock_path).unwrap();
        file.set_times(
            fs::FileTimes::new().set_modified(UNIX_EPOCH + std::time::Duration::from_millis(old)),
        )
        .unwrap();
        assert!(initialize(&dirs));
        release_writer(&dirs);
        assert!(!lock_path.exists());
    }

    #[test]
    fn releases_only_own_lock_and_isolates_state_dirs() {
        let (_temp, first) = locked_dirs();
        let (_temp2, second) = locked_dirs();
        let lock_path = state_dir(&first).unwrap().join("writer.lock");
        fs::write(
            &lock_path,
            json!({"pid": u32::MAX, "startedAt": now_ms()}).to_string(),
        )
        .unwrap();
        release_writer(&first);
        assert!(lock_path.exists());
        assert!(!is_read_only(&second));
        release_writer(&second);
        assert!(!state_dir(&second).unwrap().join("writer.lock").exists());
    }

    #[test]
    fn update_preserves_wrapper_unknown_fields_and_serializes_threads() {
        let (_temp, dirs) = locked_dirs();
        let path = domain_path(&dirs, "settings").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"schemaVersion":1,"futureWrapper":{"v":1},"data":{"future":{"v":2}}}"#,
        )
        .unwrap();
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for index in 0..8 {
                let dirs = &dirs;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    update_data(dirs, "settings", |data| {
                        data[format!("key-{index}")] = json!(index);
                        std::thread::yield_now();
                        Ok(())
                    })
                    .unwrap();
                });
            }
        });
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["futureWrapper"], json!({"v": 1}));
        assert_eq!(raw["data"]["future"], json!({"v": 2}));
        for index in 0..8 {
            assert_eq!(raw["data"][format!("key-{index}")], index);
        }
    }

    #[test]
    fn write_data_preserves_wrapper_unknown_fields() {
        let (_temp, dirs) = locked_dirs();
        let path = domain_path(&dirs, "settings").unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"schemaVersion":1,"future":3,"data":{}}"#).unwrap();
        write_data(&dirs, "settings", json!({"known": true})).unwrap();
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["future"], 3);
        assert_eq!(raw["data"], json!({"known": true}));
    }
}
