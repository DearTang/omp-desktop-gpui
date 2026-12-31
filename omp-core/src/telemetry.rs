//! Telemetry sink, closed event contract and local consent state.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

pub use crate::record_internal_error_here;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    Network,
    Unclassified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorScope {
    App,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorStage {
    Runtime,
    Startup,
}

#[derive(Clone, Debug)]
pub struct ErrorRecord {
    pub code: ErrorCode,
    pub scope: ErrorScope,
    pub stage: ErrorStage,
    pub operation: Option<String>,
    pub kind: Option<String>,
    pub user_visible: bool,
    pub location: Option<String>,
}

pub trait TelemetrySink: Send + Sync + 'static {
    fn record_internal_error(&self, record: ErrorRecord);
    fn record_transport(
        &self,
        event: &str,
        reason: &str,
        bytes: usize,
        capacity: usize,
        dropped: bool,
        category: Option<&str>,
        count: Option<u32>,
        frame_bytes: Option<u64>,
    );
    fn record_session_exit(
        &self,
        code: Option<i32>,
        source: &str,
        uptime_secs: f64,
        startup_phase: &str,
        omp_version: &str,
        resumed: bool,
        detail: Option<&str>,
    );
    fn record_update(
        &self,
        _stage: &str,
        _result: &str,
        _reason: &str,
        _retryable: bool,
        _http_status: Option<u16>,
    ) {
    }
    fn record_panic(&self, _location: &str) {}
    fn shutdown(&self) {}
}

#[derive(Default)]
pub struct NullTelemetry;

impl TelemetrySink for NullTelemetry {
    fn record_internal_error(&self, _record: ErrorRecord) {}

    fn record_transport(
        &self,
        _event: &str,
        _reason: &str,
        _bytes: usize,
        _capacity: usize,
        _dropped: bool,
        _category: Option<&str>,
        _count: Option<u32>,
        _frame_bytes: Option<u64>,
    ) {
    }

    fn record_session_exit(
        &self,
        _code: Option<i32>,
        _source: &str,
        _uptime_secs: f64,
        _startup_phase: &str,
        _omp_version: &str,
        _resumed: bool,
        _detail: Option<&str>,
    ) {
    }
}

pub(crate) trait TelemetrySinkExt {
    fn error(
        &self,
        code: ErrorCode,
        stage: ErrorStage,
        operation: &str,
        kind: &str,
        user_visible: bool,
    );
}

impl<T: TelemetrySink + ?Sized> TelemetrySinkExt for T {
    fn error(
        &self,
        code: ErrorCode,
        stage: ErrorStage,
        operation: &str,
        kind: &str,
        user_visible: bool,
    ) {
        self.record_internal_error(ErrorRecord {
            code,
            scope: ErrorScope::App,
            stage,
            operation: Some(operation.to_string()),
            kind: Some(kind.to_string()),
            user_visible,
            location: None,
        });
    }
}

pub(crate) fn startup_phase(ready: bool, stderr: &str) -> &'static str {
    if ready {
        return "ready";
    }
    let text = stderr.to_ascii_lowercase();
    if text.contains("loadextensions") || text.contains("preparemodule") {
        "extensions"
    } else if text.contains("createagentsession") || text.contains("discoverttsrules") {
        "session_create"
    } else if text.contains("module load") || text.contains("pre-phase") {
        "module_load"
    } else {
        "unknown"
    }
}

pub(crate) fn record_transport(
    event: &str,
    reason: &str,
    bytes: usize,
    capacity: usize,
    dropped: bool,
    category: Option<&str>,
    count: Option<u32>,
    frame_bytes: Option<u64>,
) {
    let Some(sink) = crate::host::telemetry() else {
        return;
    };
    sink.record_transport(
        event, reason, bytes, capacity, dropped, category, count, frame_bytes,
    );
}

pub(crate) fn record_session_exit(
    code: Option<i32>,
    source: &str,
    uptime_secs: f64,
    startup_phase: &str,
    omp_version: &str,
    resumed: bool,
    detail: Option<&str>,
) {
    if let Some(sink) = crate::host::telemetry() {
        sink.record_session_exit(
            code,
            source,
            uptime_secs,
            startup_phase,
            omp_version,
            resumed,
            detail,
        );
    }
}

pub(crate) fn record_internal_error(mut record: ErrorRecord, file: &str, line: u32) {
    if record.location.is_none() {
        // file!() 在 Windows 构建下含反斜杠，sanitize_location 只接受 '/' 分隔
        record.location = Some(format!("{}:{line}", file.replace('\\', "/")));
    }
    if let Some(sink) = crate::host::telemetry() {
        sink.record_internal_error(record);
    }
}

/// 更新流程事件；reason 必须是封闭枚举（由调用方映射后传入）。
pub fn record_update(
    stage: &str,
    result: &str,
    reason: &str,
    retryable: bool,
    http_status: Option<u16>,
) {
    if let Some(sink) = crate::host::telemetry() {
        sink.record_update(stage, result, reason, retryable, http_status);
    }
}

/// 将任意错误文本收窄为封闭 reason 枚举，不携带原文。
pub fn classify_update_reason(error: &str) -> &'static str {
    // 错误串常带请求 URL（含 http/https 与端口）：先剥离 URL，避免连接失败被误判成 http
    let lowered = error.to_ascii_lowercase();
    let text = strip_urls(&lowered);
    if text.contains("timeout") || text.contains("timed out") || text.contains("超时") {
        "timeout"
    } else if text.contains("tls") || text.contains("certificate") || text.contains("证书") {
        "tls"
    } else if text.contains("401") || text.contains("403") || text.contains("auth") || text.contains("认证") {
        "auth"
    } else if text.contains("404") || text.contains("not found") || text.contains("不存在") {
        "not_found"
    } else if text.contains("permission") || text.contains("access denied") || text.contains("拒绝访问") {
        "permission"
    } else if text.contains("signature") || text.contains("sha256") || text.contains("签名") {
        "signature"
    } else if text.contains("parse") || text.contains("json") || text.contains("解析") {
        "parse"
    } else if text.contains("spawn") || text.contains("启动安装") {
        "spawn"
    } else if text.contains("unsupported") || text.contains("不支持") {
        "unsupported"
    } else if text.contains("network") || text.contains("connect") || text.contains("dns") || text.contains("网络") || text.contains("连接") || text.contains("error sending request") {
        "network"
    } else if text.contains("http") || text.contains("status") || text.contains("状态码") {
        "http"
    } else if text.contains("i/o") || text.contains("os error") || text.contains("io error") || text.contains("文件") || text.contains("写入") || text.contains("读取") {
        "io"
    } else {
        "unknown"
    }
}

/// 把错误串里的 URL 换成占位符：URL 里的 `http`、端口与 IPv4 会干扰原因与状态码提取。
fn strip_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = [rest.find("http://"), rest.find("https://")]
        .into_iter()
        .flatten()
        .min()
    {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        let end = tail
            .find(|ch: char| {
                ch.is_whitespace() || matches!(ch, ')' | '）' | '"' | '\'' | ',' | '，' | '。')
            })
            .unwrap_or(tail.len());
        out.push_str(" url ");
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// 从错误文本中提取 HTTP 状态码（100..=599），不保留原文。
/// 只在明确的 HTTP 上下文（`HTTP <code>` / `status <code>` / `状态码 <code>`）中提取，
/// 避免把 IPv4、端口、版本号里的数字误当状态码。
pub fn extract_http_status(error: &str) -> Option<u16> {
    let lowered = error.to_ascii_lowercase();
    let text = strip_urls(&lowered);
    for marker in ["http", "status", "状态码"] {
        let mut rest = text.as_str();
        while let Some(index) = rest.find(marker) {
            let tail = rest[index + marker.len()..]
                .trim_start()
                .trim_start_matches([' ', ':', '=', '：', '（', '(', '码']);
            let digits: String = tail.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            if let Ok(code) = digits.parse::<u16>() {
                if (100..=599).contains(&code) {
                    return Some(code);
                }
            }
            rest = &rest[index + marker.len()..];
        }
    }
    None
}

pub(crate) const APP_ERROR_REASONS: [&str; 21] = [
    "not_found", "timeout", "network", "tls", "auth", "permission", "missing_config",
    "parse", "io", "process", "rate_limited", "server_error", "invalid_input",
    "type_error", "reference_error", "dom_error", "aborted", "panic", "unclean_exit",
    "unknown", "resource_load",
];
pub(crate) const APP_ERROR_CODES: [&str; 12] = [
    "UNCLASSIFIED", "IPC", "NETWORK", "RENDER", "RESOURCE", "CSP", "VUE", "UPDATE",
    "TELEMETRY_TRANSPORT", "TELEMETRY_HTTP", "TELEMETRY_RESPONSE", "TELEMETRY_STATE",
];
pub(crate) const APP_ERROR_SCOPES: [&str; 8] = [
    "app", "window", "logger", "app_update", "telemetry", "ipc", "ui", "unknown",
];
pub(crate) const APP_ERROR_STAGES: [&str; 6] =
    ["startup", "runtime", "update", "flush", "ipc", "render"];
pub(crate) const APP_ERROR_ERROR_TYPES: [&str; 8] = [
    "TypeError", "ReferenceError", "SyntaxError", "RangeError", "DOMException",
    "AbortError", "Error", "unknown",
];
pub(crate) const APP_ERROR_WINDOW_LABELS: [&str; 6] = [
    "main", "float-panel", "float-ball", "desktop-pet", "desktop-activity", "unknown",
];
pub(crate) const APP_ERROR_RESOURCE_KINDS: [&str; 8] =
    ["img", "script", "link", "font", "style", "media", "other", "unknown"];
pub(crate) const APP_ERROR_RESOURCE_SCHEMES: [&str; 9] = [
    "bundled", "http", "https", "file", "data", "blob", "tauri", "other", "unknown",
];
pub(crate) const APP_ERROR_DETAILS: [&str; 24] = [
    "quota_auth", "quota_config", "quota_network", "quota_subscription", "quota_response",
    "quota_timeout", "git_invalid_path", "git_not_repository", "git_worktree_missing",
    "git_timeout", "git_locked", "git_hook_failed", "git_command_failed", "file_probe_docs",
    "file_missing_directory", "file_missing_file", "file_outside_root",
    "resource_markdown_local", "resource_markdown_remote", "resource_attachment",
    "resource_wallpaper", "resource_ui", "resource_other", "other",
];

pub(crate) fn sanitize_action(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim();
    let bytes = value.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 64
        || !bytes[0].is_ascii_alphanumeric()
        || bytes.iter().all(u8::is_ascii_digit)
        || value.contains("..")
    {
        return None;
    }
    bytes
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        .then(|| value.to_string())
}

pub(crate) fn sanitize_error_code(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim();
    let bytes = value.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 32
        || !bytes[0].is_ascii_alphabetic()
        || value.contains("..")
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    {
        return None;
    }
    Some(value.to_string())
}

/// 仅接受本仓库静态源码相对坐标，例如 `omp-core/src/agent.rs:1247`。
pub(crate) fn sanitize_location(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim();
    if value.is_empty() || value.len() > 128 || !value.is_ascii() || value.contains("..") || value.contains('\\') {
        return None;
    }
    let mut parts = value.split(':');
    let path = parts.next()?;
    let line = parts.next()?;
    let column = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let allowed_prefix = path.starts_with("assets/")
        || path.starts_with("src/")
        || path.starts_with("omp-core/src/")
        || path.starts_with("desktop-gpui/src/");
    if !allowed_prefix
        || path.ends_with('/')
        || !path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/'))
    {
        return None;
    }
    let valid_pos = |part: &str| {
        !part.is_empty()
            && part.len() <= 6
            && matches!(part.as_bytes()[0], b'1'..=b'9')
            && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    (valid_pos(line) && column.is_none_or(valid_pos)).then(|| value.to_string())
}

pub(crate) fn now_millis_public() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn os_version_tag() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

/// 本机遥测同意与待发送队列状态快照。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryStatus {
    pub configured: bool,
    pub enabled: bool,
    pub consent_required: bool,
    pub mandatory: bool,
    pub pending: usize,
    pub last_sent_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ErrorWindow {
    #[serde(default)]
    pub first_at: i64,
    #[serde(default)]
    pub units: u32,
}

/// `telemetry-consent.json` 是 GPUI 侧遥测唯一状态真值（队列 + 同意 + 限流）。
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TelemetryState {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub acknowledged: bool,
    #[serde(default)]
    pub installation_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub queue: Vec<serde_json::Value>,
    #[serde(default)]
    pub health: BTreeMap<String, u32>,
    #[serde(default)]
    pub last_heartbeat_day: Option<String>,
    #[serde(default)]
    pub last_sent_at: Option<i64>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub failures: u32,
    #[serde(default)]
    pub next_retry_at: i64,
    #[serde(default)]
    pub error_windows: BTreeMap<String, ErrorWindow>,
    #[serde(default)]
    pub error_day: Option<String>,
    #[serde(default)]
    pub error_units_today: u32,
}

static STATE_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn state_lock() -> MutexGuard<'static, ()> {
    STATE_LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

/// 非阻塞取锁：panic 钩子等重入敏感路径用，锁被占用时直接丢弃遥测事件而不是死锁。
pub(crate) fn try_state_lock() -> Option<MutexGuard<'static, ()>> {
    STATE_LOCK.try_lock().ok()
}

fn consent_path(dirs: &crate::host::AppDirs) -> std::path::PathBuf {
    dirs.data_file("telemetry-consent.json")
}

pub(crate) fn load_state(dirs: &crate::host::AppDirs) -> TelemetryState {
    std::fs::read(consent_path(dirs))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn save_state(
    dirs: &crate::host::AppDirs,
    state: &TelemetryState,
) -> Result<(), String> {
    let path = consent_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建遥测状态目录失败：{error}"))?;
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|error| format!("序列化遥测状态失败：{error}"))?;
    crate::file_storage::atomic_write(&path, &bytes)
}

fn status_from(
    state: &TelemetryState,
    config: Option<&crate::telemetry_client::TelemetryConfig>,
) -> TelemetryStatus {
    // 与 upload_active 同口径：未配置端点时不算强制上报，否则设置页会显示
    // 「已启用 / 无需同意」但实际什么也不发。
    let mandatory = config.is_some_and(|config| {
        config.configured && config.is_test_build && config.allow_test
    });
    let base_enabled = state.enabled.unwrap_or(true);
    TelemetryStatus {
        configured: config.is_some_and(|config| config.configured),
        enabled: if mandatory { true } else { base_enabled },
        consent_required: !state.acknowledged && !mandatory,
        mandatory,
        pending: state.queue.len(),
        last_sent_at: state.last_sent_at,
        last_error: state.last_error.clone(),
    }
}

/// 当前构建是否允许发送遥测（用户确认且开启，或测试强制模式）。
pub(crate) fn upload_active(
    _dirs: &crate::host::AppDirs,
    state: &TelemetryState,
) -> bool {
    let Some(config) = crate::telemetry_client::build_config() else {
        return false;
    };
    if !config.configured {
        return false;
    }
    let mandatory = config.is_test_build && config.allow_test;
    if mandatory {
        return true;
    }
    state.acknowledged && state.enabled.unwrap_or(true)
}

/// 读取本机遥测同意状态；首次运行 `consent_required` 为 true。
pub fn consent_status(dirs: &crate::host::AppDirs) -> TelemetryStatus {
    let _guard = state_lock();
    let state = load_state(dirs);
    status_from(&state, crate::telemetry_client::build_config())
}

/// 首次说明的“同意”：记录选择并标记已确认。
pub fn acknowledge_consent(
    dirs: &crate::host::AppDirs,
    enabled: bool,
) -> Result<TelemetryStatus, String> {
    let _guard = state_lock();
    let mut state = load_state(dirs);
    state.enabled = Some(enabled);
    state.acknowledged = true;
    if !enabled {
        clear_pending(&mut state);
    }
    save_state(dirs, &state)?;
    crate::telemetry_client::notify_consent_changed();
    Ok(status_from(&state, crate::telemetry_client::build_config()))
}

/// 设置页开关：保留已有确认标记；关闭清空待发送队列。
pub fn set_enabled(dirs: &crate::host::AppDirs, enabled: bool) -> Result<TelemetryStatus, String> {
    let _guard = state_lock();
    let mut state = load_state(dirs);
    state.enabled = Some(enabled);
    if !enabled {
        clear_pending(&mut state);
    }
    save_state(dirs, &state)?;
    crate::telemetry_client::notify_consent_changed();
    Ok(status_from(&state, crate::telemetry_client::build_config()))
}

fn clear_pending(state: &mut TelemetryState) {
    state.queue.clear();
    state.health.clear();
    state.failures = 0;
    state.next_retry_at = 0;
    state.error_windows.clear();
    // 当日错误配额也要清零，否则关闭再开启遥测后同一天仍被旧的 500 单位限流拦住
    state.error_day = None;
    state.error_units_today = 0;
}

#[cfg(test)]
mod consent_tests {
    use super::*;

    fn dirs(home: &std::path::Path) -> crate::host::AppDirs {
        crate::host::AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    #[test]
    fn consent_starts_required_and_persists_acknowledgement() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let initial = consent_status(&dirs);
        assert!(initial.consent_required);
        assert!(initial.enabled);
        assert!(!initial.configured);

        let acked = acknowledge_consent(&dirs, false).unwrap();
        assert!(!acked.consent_required);
        assert!(!acked.enabled);
        let reloaded = consent_status(&dirs);
        assert!(!reloaded.consent_required);
        assert!(!reloaded.enabled);
    }

    #[test]
    fn set_enabled_keeps_acknowledgement_and_clears_queue_when_disabled() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let toggled = set_enabled(&dirs, false).unwrap();
        assert!(toggled.consent_required);
        assert!(!toggled.enabled);
        acknowledge_consent(&dirs, true).unwrap();
        let mut state = load_state(&dirs);
        state.queue.push(serde_json::json!({"name":"app_start"}));
        save_state(&dirs, &state).unwrap();
        let enabled = set_enabled(&dirs, true).unwrap();
        assert!(!enabled.consent_required);
        assert!(enabled.enabled);
        assert_eq!(enabled.pending, 1);
        let disabled = set_enabled(&dirs, false).unwrap();
        assert_eq!(disabled.pending, 0);

        std::fs::write(consent_path(&dirs), b"not-json").unwrap();
        assert!(consent_status(&dirs).consent_required);
    }

    #[test]
    fn location_accepts_repo_sources_and_rejects_paths() {
        assert!(sanitize_location(Some("omp-core/src/agent.rs:1247")).is_some());
        assert!(sanitize_location(Some("desktop-gpui/src/main.rs:12:4")).is_some());
        assert!(sanitize_location(Some("C:/Users/alice/secret.rs:1")).is_none());
        assert!(sanitize_location(Some("omp-core/src/../secret.rs:1")).is_none());
    }

    #[test]
    fn update_reason_strips_urls_and_status_requires_http_context() {
        assert_eq!(
            classify_update_reason(
                "请求 https://gitee.com/argustang/x/releases/download/v1/a.exe 失败：error sending request"
            ),
            "network",
            "URL 里的 http 不能把连接失败误判成 http"
        );
        assert_eq!(
            classify_update_reason("请求 https://example.com/v1 超时"),
            "timeout"
        );
        assert_eq!(classify_update_reason("HTTP 503 服务不可用"), "http");
        assert_eq!(extract_http_status("更新失败：HTTP 503"), Some(503));
        assert_eq!(extract_http_status("状态码 404"), Some(404));
        assert_eq!(
            extract_http_status("更新包地址不在允许的主机白名单内：192.168.1.10"),
            None,
            "IPv4 数字不能当状态码"
        );
        assert_eq!(extract_http_status("连接 127.0.0.1:443 失败"), None);
        // https URL 在前、http URL 在后时，两个都要剥离（不能只剥后出现的那个）
        assert_eq!(
            classify_update_reason(
                "下载 https://a.example/x 后重试 http://b.example/y 失败：error sending request"
            ),
            "network"
        );
    }
}
