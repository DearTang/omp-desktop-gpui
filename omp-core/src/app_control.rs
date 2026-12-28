//! 应用控制接口设置、状态查询与审计日志（对应 Tauri `app_actions` 命令）。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::file_storage;
use crate::host::AppDirs;
use crate::lock_util::lock;

static CONTROL_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppControlSettings {
    pub enabled: bool,
    pub write_enabled: bool,
    pub admin_enabled: bool,
}

impl Default for AppControlSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            write_enabled: true,
            admin_enabled: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStateStatus {
    pub dir: String,
    pub read_only: bool,
    pub schema_version: u32,
    pub lock_pid: Option<u32>,
    pub last_error: Option<String>,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub ts: i64,
    pub tab_id: String,
    pub action: String,
    pub risk: String,
    pub outcome: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub args: Option<Value>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

fn settings_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("app-control.json")
}

fn audit_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("app-control-audit.jsonl")
}

pub fn settings_get(dirs: &AppDirs) -> Result<AppControlSettings, String> {
    let path = settings_path(dirs);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AppControlSettings::default())
        }
        Err(error) => return Err(format!("读取应用控制设置失败：{error}")),
    };
    serde_json::from_str(&text).map_err(|error| format!("解析应用控制设置失败：{error}"))
}

pub fn settings_set(
    dirs: &AppDirs,
    settings: AppControlSettings,
) -> Result<AppControlSettings, String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONTROL_LOCK);
    let path = settings_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建应用控制设置目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(&settings)
        .map_err(|error| format!("序列化应用控制设置失败：{error}"))?;
    file_storage::atomic_write(&path, text.as_bytes())
        .map_err(|error| format!("保存应用控制设置失败：{error}"))?;
    Ok(settings)
}

pub fn state_status(dirs: &AppDirs) -> Result<AppStateStatus, String> {
    let dir = crate::app_state::state_dir(dirs)?;
    let files = crate::app_state::DOMAINS
        .iter()
        .filter_map(|domain| crate::app_state::domain_path(dirs, domain).ok())
        .filter(|path| path.is_file())
        .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().to_string()))
        .collect();
    Ok(AppStateStatus {
        read_only: crate::app_state::is_read_only(dirs),
        dir: dir.display().to_string(),
        schema_version: 1,
        lock_pid: None,
        last_error: None,
        files,
    })
}

pub fn append_audit(dirs: &AppDirs, entry: AuditEntry) -> Result<(), String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONTROL_LOCK);
    let path = audit_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建应用审计目录失败：{error}"))?;
    }
    let mut text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("读取应用审计日志失败：{error}")),
    };
    let line = serde_json::to_string(&entry)
        .map_err(|error| format!("序列化应用审计记录失败：{error}"))?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&line);
    text.push('\n');
    file_storage::atomic_write(&path, text.as_bytes())
        .map_err(|error| format!("保存应用审计记录失败：{error}"))
}

pub fn audit_tail(dirs: &AppDirs, limit: usize) -> Result<Vec<AuditEntry>, String> {
    let path = audit_path(dirs);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取应用审计日志失败：{error}")),
    };
    let mut entries: Vec<AuditEntry> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<AuditEntry>(line).ok())
        .collect();
    let limit = limit.min(500);
    if entries.len() > limit {
        entries.drain(..entries.len() - limit);
    }
    Ok(entries)
}

pub fn audit_clear(dirs: &AppDirs) -> Result<(), String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONTROL_LOCK);
    let path = audit_path(dirs);
    if path.is_file() {
        file_storage::atomic_write(&path, b"")
            .map_err(|error| format!("清空应用审计日志失败：{error}"))?;
    }
    Ok(())
}
/// 主窗 UI 请求（对应 Tauri `app-control-ui-request` 事件）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppControlUiRequest {
    pub request_id: String,
    pub kind: String,
    #[serde(default)]
    pub payload: Value,
}

/// 解析 UI 请求事件载荷；缺 requestId 或 kind 返回 None。
pub fn parse_ui_request(payload: &Value) -> Option<AppControlUiRequest> {
    let request_id = payload.get("requestId").and_then(Value::as_str)?.trim();
    let kind = payload.get("kind").and_then(Value::as_str)?.trim();
    if request_id.is_empty() || kind.is_empty() {
        return None;
    }
    Some(AppControlUiRequest {
        request_id: request_id.to_string(),
        kind: kind.to_string(),
        payload: payload.get("payload").cloned().unwrap_or(Value::Null),
    })
}

/// 需要用户弹窗确认的种类；其余（`activeSessions` / `uiAction`）立即 resolve。
pub fn is_dialog_kind(kind: &str) -> bool {
    matches!(kind, "confirm" | "secret")
}

/// 过滤出仍然存活的会话 id（对应 `isSessionFileLive`）。
pub fn live_session_ids(ids: &[String], is_live: impl Fn(&str) -> bool) -> Vec<String> {
    ids.iter().filter(|id| is_live(id)).cloned().collect()
}

static UI_QUEUE: LazyLock<Mutex<VecDeque<AppControlUiRequest>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

/// 入队 UI 请求；同 requestId 已存在时不重复入队（返回 false）。
pub fn enqueue_ui_request(request: AppControlUiRequest) -> bool {
    let mut queue = lock(&UI_QUEUE);
    if queue.iter().any(|item| item.request_id == request.request_id) {
        return false;
    }
    queue.push_back(request);
    true
}

pub fn ui_queue_len() -> usize {
    lock(&UI_QUEUE).len()
}

/// 当前队首（不改变队列）。
pub fn ui_queue_front() -> Option<AppControlUiRequest> {
    lock(&UI_QUEUE).front().cloned()
}

pub fn ui_queue_snapshot() -> Vec<AppControlUiRequest> {
    lock(&UI_QUEUE).iter().cloned().collect()
}

pub fn has_ui_request(request_id: &str) -> bool {
    lock(&UI_QUEUE)
        .iter()
        .any(|item| item.request_id == request_id)
}

/// 按 requestId 出队；不存在返回 None。
pub fn dequeue_ui_request(request_id: &str) -> Option<AppControlUiRequest> {
    let mut queue = lock(&UI_QUEUE);
    let index = queue.iter().position(|item| item.request_id == request_id)?;
    queue.remove(index)
}

/// resolve 失败时把请求放回队首（保持顺序，避免整轮挂死）。
pub fn requeue_ui_request(request: AppControlUiRequest) {
    let mut queue = lock(&UI_QUEUE);
    if queue.iter().any(|item| item.request_id == request.request_id) {
        return;
    }
    queue.push_front(request);
}

pub fn clear_ui_queue() {
    lock(&UI_QUEUE).clear();
}

/// 应用控制扩展读取的设置环境变量（JSON `AppControlSettings`）。
pub const APP_CONTROL_ENV_KEY: &str = "OMP_DESKTOP_APP_CONTROL";
/// 应用控制扩展读取的会话工作目录环境变量。
pub const APP_CONTROL_CWD_ENV_KEY: &str = "OMP_DESKTOP_APP_CONTROL_CWD";

const EXTENSION_SOURCE: &str = include_str!("ompdesktop_app_control.js");

static EXTENSION_SOURCE_LF: LazyLock<String> =
    LazyLock::new(|| EXTENSION_SOURCE.replace("\r\n", "\n"));

fn extension_source() -> &'static str {
    &EXTENSION_SOURCE_LF
}

fn extension_file() -> &'static str {
    "omp/app-control.js"
}

/// app_data/omp/app-control.js 的绝对路径。
pub fn extension_path() -> Result<PathBuf, String> {
    crate::host::try_host()
        .map(|host| host.dirs().data_file(extension_file()))
        .ok_or_else(|| "共享运行时宿主尚未初始化".to_string())
}

/// 把内嵌的应用控制扩展写到 app_data 下，返回绝对路径。
pub fn ensure_extension() -> Result<PathBuf, String> {
    let path = extension_path()?;
    let dir = path
        .parent()
        .ok_or("应用控制扩展路径缺少父目录")?
        .to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|err| format!("创建应用控制扩展目录失败：{err}"))?;
    if std::fs::read_to_string(&path)
        .map(|old| old == extension_source())
        .unwrap_or(false)
    {
        return Ok(path);
    }
    file_storage::atomic_write(&path, extension_source().as_bytes())
        .map_err(|err| format!("写入应用控制扩展失败：{err}"))?;
    Ok(path)
}

/// 挂载应用控制扩展时传给 omp 进程的环境变量。
pub fn attachment_env(settings: &AppControlSettings, cwd: &str) -> Vec<(String, String)> {
    let payload = serde_json::to_string(settings).unwrap_or_else(|_| "{}".to_string());
    vec![
        (APP_CONTROL_ENV_KEY.to_string(), payload),
        (APP_CONTROL_CWD_ENV_KEY.to_string(), cwd.to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use serde_json::json;

    fn dirs(root: &std::path::Path) -> AppDirs {
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        let dirs = AppDirs::new(
            "app-control-test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(home),
        );
        assert!(crate::app_state::initialize(&dirs));
        dirs
    }

    #[test]
    fn settings_defaults_and_roundtrip() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert_eq!(settings_get(&dirs).unwrap(), AppControlSettings::default());
        let next = AppControlSettings {
            enabled: true,
            write_enabled: false,
            admin_enabled: true,
        };
        assert_eq!(settings_set(&dirs, next.clone()).unwrap(), next);
        assert_eq!(settings_get(&dirs).unwrap(), next);
    }

    #[test]
    fn audit_tail_respects_limit_and_clear() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(audit_tail(&dirs, 30).unwrap().is_empty());
        for index in 0..5 {
            append_audit(
                &dirs,
                AuditEntry {
                    ts: index,
                    tab_id: "tab".into(),
                    action: format!("act-{index}"),
                    risk: "low".into(),
                    outcome: "ok".into(),
                    error: None,
                    args: None,
                    duration_ms: Some(1),
                },
            )
            .unwrap();
        }
        let tail = audit_tail(&dirs, 2).unwrap();
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[0].action, "act-3");
        assert_eq!(tail[1].action, "act-4");
        audit_clear(&dirs).unwrap();
        assert!(audit_tail(&dirs, 30).unwrap().is_empty());
    }

    #[test]
    fn ui_request_parse_and_queue_state_machine() {
        clear_ui_queue();
        assert!(parse_ui_request(&serde_json::json!({"kind": "confirm"})).is_none());
        assert!(parse_ui_request(&serde_json::json!({"requestId": "r1"})).is_none());
        let request = parse_ui_request(&serde_json::json!({
            "requestId": "r1",
            "kind": "confirm",
            "payload": {"title": "确认操作"}
        }))
        .unwrap();
        assert_eq!(request.request_id, "r1");
        assert_eq!(request.kind, "confirm");
        assert_eq!(request.payload["title"], "确认操作");
        assert!(is_dialog_kind("confirm"));
        assert!(is_dialog_kind("secret"));
        assert!(!is_dialog_kind("uiAction"));
        assert!(!is_dialog_kind("activeSessions"));

        assert!(enqueue_ui_request(request.clone()));
        assert!(!enqueue_ui_request(request.clone()));
        assert!(enqueue_ui_request(AppControlUiRequest {
            request_id: "r2".into(),
            kind: "secret".into(),
            payload: Value::Null,
        }));
        assert_eq!(ui_queue_len(), 2);
        assert_eq!(ui_queue_front().unwrap().request_id, "r1");

        // 失败回队：先出队再放回队首，不改变顺序
        let taken = dequeue_ui_request("r2").unwrap();
        assert_eq!(ui_queue_len(), 1);
        requeue_ui_request(taken);
        assert_eq!(ui_queue_front().unwrap().request_id, "r2");
        assert!(dequeue_ui_request("missing").is_none());
        assert!(has_ui_request("r1"));
        clear_ui_queue();
        assert_eq!(ui_queue_len(), 0);
    }

    #[test]
    fn live_session_ids_filter_keeps_live_only() {
        let ids = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let live = live_session_ids(&ids, |id| id != "b");
        assert_eq!(live, vec!["a".to_string(), "c".to_string()]);
    }

    #[test]
    fn extension_env_carries_settings_and_cwd() {
        let settings = AppControlSettings {
            enabled: true,
            write_enabled: false,
            admin_enabled: true,
        };
        let env = attachment_env(&settings, "D:/work");
        assert_eq!(env.len(), 2);
        assert_eq!(env[0].0, APP_CONTROL_ENV_KEY);
        assert_eq!(env[1].0, APP_CONTROL_CWD_ENV_KEY);
        assert_eq!(env[1].1, "D:/work");
        let parsed: AppControlSettings = serde_json::from_str(&env[0].1).unwrap();
        assert_eq!(parsed, settings);
    }

    #[test]
    fn state_status_reports_dirs_and_domain_files() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let status = state_status(&dirs).unwrap();
        assert_eq!(status.schema_version, 1);
        assert!(status.dir.contains("ompdesktop"));
        assert!(status.files.is_empty());
        crate::app_state::write_data(&dirs, "settings", serde_json::json!({})).unwrap();
        let status = state_status(&dirs).unwrap();
        assert!(status.files.iter().any(|file| file == "settings.json"));
    }
}
