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
