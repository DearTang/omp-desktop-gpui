//! Telemetry sink. The host owns consent, upload and batching.

pub use crate::record_internal_error_here;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    Network,
    Unclassified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorScope {
    App,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
        event,
        reason,
        bytes,
        capacity,
        dropped,
        category,
        count,
        frame_bytes,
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

pub(crate) fn record_internal_error(record: ErrorRecord, file: &str, line: u32) {
    if let Some(sink) = crate::host::telemetry() {
        sink.record_internal_error(ErrorRecord {
            operation: record
                .operation
                .map(|value| format!("{value} ({file}:{line})")),
            ..record
        });
    }
}

/// 本机遥测同意状态快照（与 Tauri 版 `TelemetryStatus` 字段对齐）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryStatus {
    pub configured: bool,
    pub enabled: bool,
    pub consent_required: bool,
    pub mandatory: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConsentFile {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    acknowledged: bool,
}

fn consent_path(dirs: &crate::host::AppDirs) -> std::path::PathBuf {
    dirs.data_file("telemetry-consent.json")
}

fn load_consent(dirs: &crate::host::AppDirs) -> ConsentFile {
    std::fs::read(consent_path(dirs))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn status_from(consent: &ConsentFile) -> TelemetryStatus {
    TelemetryStatus {
        // GPUI 侧尚未接入遥测上报端点；同意状态仍可记录，设置页据此显示“未配置”。
        configured: false,
        enabled: consent.enabled.unwrap_or(true),
        consent_required: !consent.acknowledged,
        mandatory: false,
    }
}

fn save_consent(
    dirs: &crate::host::AppDirs,
    consent: &ConsentFile,
) -> Result<TelemetryStatus, String> {
    let path = consent_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建遥测状态目录失败：{error}"))?;
    }
    let bytes = serde_json::to_vec_pretty(consent).map_err(|error| format!("序列化遥测状态失败：{error}"))?;
    std::fs::write(&path, bytes).map_err(|error| format!("写入遥测状态失败：{error}"))?;
    Ok(status_from(consent))
}

/// 读取本机遥测同意状态；首次运行 `consent_required` 为 true。
pub fn consent_status(dirs: &crate::host::AppDirs) -> TelemetryStatus {
    status_from(&load_consent(dirs))
}

/// 首次说明的“同意”：记录选择并标记已确认。
pub fn acknowledge_consent(
    dirs: &crate::host::AppDirs,
    enabled: bool,
) -> Result<TelemetryStatus, String> {
    save_consent(
        dirs,
        &ConsentFile {
            enabled: Some(enabled),
            acknowledged: true,
        },
    )
}

/// 设置页开关：保留已有确认标记。
pub fn set_enabled(dirs: &crate::host::AppDirs, enabled: bool) -> Result<TelemetryStatus, String> {
    let mut consent = load_consent(dirs);
    consent.enabled = Some(enabled);
    save_consent(dirs, &consent)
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
    fn set_enabled_keeps_acknowledgement_and_ignores_corrupt_file() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let toggled = set_enabled(&dirs, false).unwrap();
        assert!(toggled.consent_required);
        assert!(!toggled.enabled);
        acknowledge_consent(&dirs, false).unwrap();
        let enabled = set_enabled(&dirs, true).unwrap();
        assert!(!enabled.consent_required);
        assert!(enabled.enabled);

        std::fs::write(consent_path(&dirs), b"not-json").unwrap();
        assert!(consent_status(&dirs).consent_required);
    }
}
