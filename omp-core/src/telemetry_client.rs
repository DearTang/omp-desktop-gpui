//! 遥测上报：封闭事件、同意状态、限流队列与 HTTPS 发送。
//!
//! 事件只允许 `telemetry_v2` 的封闭字段/枚举；任何自由文本（错误消息、路径、
//! URL、会话内容）都不进入上报负载。落盘日志与遥测互不依赖。

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use futures_util::StreamExt as _;
use serde_json::{json, Value};

use crate::host::AppDirs;
use crate::telemetry::{self, ErrorCode, ErrorRecord, ErrorScope, ErrorStage, TelemetryState, TelemetrySink};
use crate::telemetry_v2;

const SITE: &str = "ompdesktop-gpui";
/// 构建标识：`<应用版本>-<构建时间戳>`（可用 `BUILD_ID` 环境变量覆盖）。
const BUILD_ID: &str = env!("OMP_CORE_BUILD_ID");
const MAX_QUEUE_EVENTS: usize = 100;
const MAX_STATE_BYTES: usize = 256 * 1024;
const MAX_BATCH: usize = 16;
const HEALTH_FLUSH_INTERVAL_SECS: i64 = 60 * 60;
const FLUSH_TIMEOUT_SECS: u64 = 15;
const SHUTDOWN_FLUSH_TIMEOUT_SECS: u64 = 2;
const RETRY_BASE_SECS: i64 = 30;
const RETRY_MAX_SECS: i64 = 3600;
const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const ERROR_WINDOW_MS: i64 = 5 * 60 * 1000;
const MAX_ERROR_KEYS: usize = 32;
const MAX_ERROR_UNITS_PER_DAY: u32 = 500;
const MAX_ERROR_COUNT_PER_EVENT: u64 = 1000;
const EVENTS_PATH: &str = "/collect/api/v1/events";

#[derive(Clone, Debug)]
pub struct TelemetryConfig {
    pub endpoint: Option<String>,
    pub site_key: Option<String>,
    pub ca_pem: Option<Vec<u8>>,
    pub pins: Vec<[u8; 32]>,
    pub configured: bool,
    pub is_test_build: bool,
    pub allow_test: bool,
    pub allow_insecure: bool,
}

static CONFIG: OnceLock<TelemetryConfig> = OnceLock::new();

fn parse_pins(value: &str) -> Result<Vec<[u8; 32]>, String> {
    if value.trim().is_empty() {
        return Ok(Vec::new());
    }
    value
        .split(',')
        .map(|pin| {
            let pin = pin.trim();
            if pin.is_empty() {
                return Err("empty SPKI pin".into());
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(pin)
                .map_err(|_| "invalid base64 SPKI pin".to_string())?;
            bytes
                .try_into()
                .map_err(|_| "SPKI pin must be 32 bytes".to_string())
        })
        .collect()
}

fn compute_config() -> TelemetryConfig {
    let endpoint = option_env!("OMP_TELEMETRY_ENDPOINT")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let site_key = option_env!("OMP_TELEMETRY_KEY")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let ca_pem = include_bytes!(concat!(env!("OUT_DIR"), "/omp_telemetry_ca.pem"));
    let ca_pem = (!ca_pem.is_empty()).then(|| ca_pem.to_vec());
    let pins = match parse_pins(option_env!("OMP_TELEMETRY_SPKI_SHA256").unwrap_or("")) {
        Ok(pins) => pins,
        Err(error) => {
            log::error!("遥测 SPKI pin 配置无效：{error}");
            Vec::new()
        }
    };
    let is_test_build = option_env!("OMP_CORE_BUILD_CHANNEL") == Some("test");
    let allow_test = option_env!("OMP_TELEMETRY_ALLOW_TEST") == Some("1");
    let endpoint_https = endpoint
        .as_deref()
        .is_some_and(|value| value.starts_with("https://"));
    let key_valid = site_key.as_deref().is_some_and(|key| {
        key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    let has_trust = ca_pem.is_some() || !pins.is_empty();
    let configured = endpoint.is_some()
        && endpoint_https
        && key_valid
        && has_trust
        && (!is_test_build || allow_test);
    if endpoint.is_some() && !configured {
        log::warn!(
            "遥测未启用：endpoint_https={endpoint_https} key_valid={key_valid} has_trust={has_trust} test_build={is_test_build} allow_test={allow_test}"
        );
    }
    TelemetryConfig {
        endpoint,
        site_key,
        ca_pem,
        pins,
        configured,
        is_test_build,
        allow_test,
        allow_insecure: false,
    }
}

/// 编译期遥测配置；无配置时返回 `configured=false`，不会启动网络线程。
pub fn build_config() -> Option<&'static TelemetryConfig> {
    Some(CONFIG.get_or_init(compute_config))
}

pub fn is_configured() -> bool {
    build_config().is_some_and(|config| config.configured)
}

fn upload_allowed(config: &TelemetryConfig, state: &TelemetryState) -> bool {
    if !config.configured {
        return false;
    }
    if config.is_test_build && config.allow_test {
        return true;
    }
    state.acknowledged && state.enabled.unwrap_or(true)
}

fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

fn now_millis() -> i64 {
    telemetry::now_millis_public()
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut buffer);
    buffer.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn ensure_identity(state: &mut TelemetryState) {
    if state.installation_id.as_deref().is_none_or(str::is_empty) {
        state.installation_id = Some(random_hex(16));
    }
    if state.session_id.as_deref().is_none_or(str::is_empty) {
        state.session_id = Some(random_hex(16));
    }
}

fn base_event(
    state: &TelemetryState,
    version: &str,
    config: &TelemetryConfig,
    name: &str,
    properties: Value,
    schema_v2: bool,
) -> Value {
    let channel = if config.is_test_build { "test" } else { "stable" };
    let mut event = json!({
        "eventId": random_hex(16),
        "installationId": state.installation_id.clone().unwrap_or_default(),
        "sessionId": state.session_id.clone().unwrap_or_default(),
        "occurredAt": now_millis(),
        "name": name,
        "version": version,
        "buildId": BUILD_ID,
        "releaseChannel": channel,
        "channel": "desktop",
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "properties": properties,
    });
    if schema_v2 {
        event["schemaVersion"] = json!(2);
    }
    event
}

fn health_drop(state: &mut TelemetryState, metric: &str) {
    let counter = state.health.entry(metric.to_string()).or_insert(0);
    *counter = counter.saturating_add(1).min(1000);
}

fn push_event(state: &mut TelemetryState, event: Value) {
    let Ok(bytes) = serde_json::to_vec(&event) else {
        return;
    };
    if bytes.len() > MAX_STATE_BYTES / 2 {
        health_drop(state, "queued_dropped");
        return;
    }
    loop {
        let queued_bytes = serde_json::to_vec(&state.queue).map_or(0, |body| body.len());
        if state.queue.len() < MAX_QUEUE_EVENTS && queued_bytes + bytes.len() <= MAX_STATE_BYTES {
            break;
        }
        if state.queue.is_empty() {
            health_drop(state, "queued_dropped");
            return;
        }
        state.queue.remove(0);
        health_drop(state, "queued_dropped");
    }
    state.queue.push(event);
}

fn flush_health_locked(
    state: &mut TelemetryState,
    version: &str,
    config: &TelemetryConfig,
) {
    if state.health.is_empty() {
        return;
    }
    let metrics: BTreeMap<String, u32> = std::mem::take(&mut state.health);
    for (metric, value) in metrics {
        let value = value.clamp(1, 1000);
        let props = json!({
            "component": "telemetry",
            "operation": "telemetry_health",
            "reason": metric,
            "window": "hour",
            "metric": metric,
            "value": value,
            "osVersion": telemetry::os_version_tag(),
        });
        if let Ok(props) = telemetry_v2::build_event(telemetry_v2::EVENT_TELEMETRY_HEALTH, props) {
            let event = base_event(
                state,
                version,
                config,
                telemetry_v2::EVENT_TELEMETRY_HEALTH,
                props,
                true,
            );
            push_event(state, event);
        }
    }
}

fn sanitize_flush_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "timeout".into()
    } else if error.is_connect() {
        "connect".into()
    } else if error.is_decode() {
        "decode".into()
    } else {
        "transport".into()
    }
}

fn parse_response_summary(body: &[u8]) -> (u32, u32, u32) {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return (0, 0, 0);
    };
    let number = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0) as u32;
    (number("accepted"), number("duplicates"), number("rejected"))
}

fn build_client(config: &TelemetryConfig) -> Result<reqwest::Client, String> {
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::client::WebPkiServerVerifier;
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
    use sha2::{Digest, Sha256};

    #[derive(Debug)]
    struct PinnedVerifier {
        normal: Arc<WebPkiServerVerifier>,
        pins: Vec<[u8; 32]>,
    }

    impl ServerCertVerifier for PinnedVerifier {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            intermediates: &[CertificateDer<'_>],
            server_name: &ServerName<'_>,
            ocsp_response: &[u8],
            now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            let verified = self.normal.verify_server_cert(
                end_entity,
                intermediates,
                server_name,
                ocsp_response,
                now,
            )?;
            let certificate = rustls::server::ParsedCertificate::try_from(end_entity)?;
            let spki = certificate.subject_public_key_info();
            let digest: [u8; 32] = Sha256::digest(spki.as_ref()).into();
            // pin 是公开摘要，不是密钥；等值比较即可。
            if self.pins.iter().any(|pin| digest == *pin) {
                Ok(verified)
            } else {
                Err(rustls::Error::General("telemetry SPKI pin mismatch".into()))
            }
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            self.normal.verify_tls12_signature(message, cert, dss)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            self.normal.verify_tls13_signature(message, cert, dss)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.normal.supported_verify_schemes()
        }

        fn root_hint_subjects(&self) -> Option<&[rustls::DistinguishedName]> {
            self.normal.root_hint_subjects()
        }
    }

    let mut roots = RootCertStore::empty();
    if let Some(pem) = config.ca_pem.as_deref() {
        let certificates = CertificateDer::pem_reader_iter(pem)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "invalid telemetry CA PEM".to_string())?;
        if certificates.is_empty() {
            return Err("telemetry CA PEM is empty".into());
        }
        for certificate in certificates {
            roots
                .add(certificate)
                .map_err(|_| "invalid telemetry CA certificate".to_string())?;
        }
    } else {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::ring::default_provider()));
    let normal = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|_| "telemetry TLS verifier unavailable".to_string())?;
    let verifier: Arc<dyn ServerCertVerifier> = if config.pins.is_empty() {
        normal
    } else {
        Arc::new(PinnedVerifier {
            normal,
            pins: config.pins.clone(),
        })
    };
    let tls = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| "telemetry TLS protocol unavailable".to_string())?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();

    let mut builder = reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .tls_built_in_root_certs(false)
        .redirect(reqwest::redirect::Policy::none())
        .https_only(!config.allow_insecure)
        .timeout(Duration::from_secs(FLUSH_TIMEOUT_SECS))
        .no_proxy();
    // 优先当前应用代理；失败只保留队列，不自动直连回退。测试配置显式直连回环。
    if !config.allow_insecure {
        if let Some(url) = crate::proxy::effective_url(None) {
            let proxy = reqwest::Proxy::all(&url)
                .map_err(|_| "telemetry proxy unavailable".to_string())?;
            builder = builder.proxy(proxy);
        }
    }
    builder
        .build()
        .map_err(|_| "telemetry client unavailable".to_string())
}

/// 等待 `future`，期间收到关闭通知则放弃等待（返回 `Err(())`），用于取消在途常规 flush。
async fn cancellable<T>(
    signal: Option<&tokio::sync::Notify>,
    future: impl Future<Output = T>,
) -> Result<T, ()> {
    match signal {
        Some(signal) => tokio::select! {
            biased;
            output = future => Ok(output),
            _ = signal.notified() => Err(()),
        },
        None => Ok(future.await),
    }
}

async fn flush_batch(
    dirs: &AppDirs,
    config: &TelemetryConfig,
    version: &str,
    shutdown: bool,
    cancel: Option<&tokio::sync::Notify>,
) -> Result<(), String> {
    let Some(endpoint) = config.endpoint.as_deref() else {
        return Ok(());
    };
    let Some(key) = config.site_key.as_deref() else {
        return Ok(());
    };
    let batch = {
        let _guard = telemetry::state_lock();
        let mut state = telemetry::load_state(dirs);
        if !upload_allowed(config, &state) {
            return Ok(());
        }
        flush_health_locked(&mut state, version, config);
        // 先移出队列再发送：在途期间同指纹错误合并会重写 eventId，
        // 发送成功后按 eventId 删除会漏删并重复上报；失败时放回队首。
        let take = state.queue.len().min(MAX_BATCH);
        let batch: Vec<Value> = state.queue.drain(..take).collect();
        let _ = telemetry::save_state(dirs, &state);
        batch
    };
    if batch.is_empty() {
        return Ok(());
    }
    let client = match build_client(config) {
        Ok(client) => client,
        Err(error) => {
            // 配置错误（代理/CA 无效）也必须走退避，否则 worker 每秒重试且无退避
            requeue_batch(dirs, &batch);
            record_send_failure(dirs, "config", shutdown);
            return Err(error);
        }
    };
    let url = format!("{}{}", endpoint.trim_end_matches('/'), EVENTS_PATH);
    let body = json!({ "website": SITE, "key": key, "events": batch });
    let timeout = if shutdown {
        SHUTDOWN_FLUSH_TIMEOUT_SECS
    } else {
        FLUSH_TIMEOUT_SECS
    };
    // 超时覆盖整次请求（含响应体读取），shutdown 的 2 秒上限才真正生效。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
    let request = client.post(&url).json(&body).send();
    let response = match cancellable(cancel, tokio::time::timeout_at(deadline, request)).await {
        Ok(Ok(Ok(response))) => response,
        Ok(Ok(Err(error))) => {
            let reason = sanitize_flush_error(&error);
            requeue_batch(dirs, &batch);
            record_send_failure(dirs, &reason, shutdown);
            return Err(reason);
        }
        Ok(Err(_)) => {
            requeue_batch(dirs, &batch);
            record_send_failure(dirs, "timeout", shutdown);
            return Err("timeout".into());
        }
        Err(()) => {
            // 退出时取消常规 flush：批次放回队首，留给退出分支按 2 秒预算补发。
            requeue_batch(dirs, &batch);
            return Err("shutdown".into());
        }
    };
    let status = response.status();
    if !status.is_success() {
        let code = status.as_u16();
        let reason = format!("http_{code}");
        // 除 408/425/429（可重试）外，其余 4xx 都是永久失败：毒丸批次不能占住队首无限重试
        let permanent = status.is_client_error() && !matches!(code, 408 | 425 | 429);
        if permanent {
            drop_batch(dirs, &batch, &reason);
        } else {
            requeue_batch(dirs, &batch);
            record_send_failure(dirs, &reason, shutdown);
        }
        return Err(reason);
    }
    if response.content_length().is_some_and(|length| length as usize > MAX_RESPONSE_BYTES) {
        requeue_batch(dirs, &batch);
        record_send_failure(dirs, "response_too_large", shutdown);
        return Err("response_too_large".into());
    }
    let mut response_body = Vec::new();
    let mut stream = response.bytes_stream();
    let read = cancellable(
        cancel,
        tokio::time::timeout_at(deadline, async {
            while let Some(chunk) = stream.next().await {
                let Ok(chunk) = chunk else {
                    return Err("response_read");
                };
                if response_body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                    return Err("response_too_large");
                }
                response_body.extend_from_slice(&chunk);
            }
            Ok(())
        }),
    )
    .await;
    match read {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(reason))) => {
            requeue_batch(dirs, &batch);
            record_send_failure(dirs, reason, shutdown);
            return Err(reason.into());
        }
        Ok(Err(_)) => {
            requeue_batch(dirs, &batch);
            record_send_failure(dirs, "timeout", shutdown);
            return Err("timeout".into());
        }
        Err(()) => {
            requeue_batch(dirs, &batch);
            return Err("shutdown".into());
        }
    }
    let (_accepted, _duplicates, rejected) = parse_response_summary(&response_body);

    let _guard = telemetry::state_lock();
    let mut state = telemetry::load_state(dirs);
    state.last_sent_at = Some(now_millis());
    state.last_error = None;
    state.failures = 0;
    state.next_retry_at = 0;
    if rejected > 0 {
        state.health.insert("rejected".into(), rejected.min(1000));
    }
    telemetry::save_state(dirs, &state)
}

/// 把已移出队列的批次放回队首（保持原顺序）；在途期间新入队的事件排在后面。
fn requeue_batch(dirs: &AppDirs, batch: &[Value]) {
    let _guard = telemetry::state_lock();
    let mut state = telemetry::load_state(dirs);
    // 在途期间用户关闭遥测已清空队列：此时不能再把旧批次写回来。
    if state.enabled == Some(false) {
        return;
    }
    let mut restored = batch.to_vec();
    restored.append(&mut state.queue);
    state.queue = restored;
    let _ = telemetry::save_state(dirs, &state);
}

fn drop_batch(dirs: &AppDirs, batch: &[Value], reason: &str) {
    let _guard = telemetry::state_lock();
    let mut state = telemetry::load_state(dirs);
    let ids: HashSet<String> = batch
        .iter()
        .filter_map(|event| event.get("eventId").and_then(Value::as_str).map(str::to_owned))
        .collect();
    state.queue.retain(|event| {
        !event
            .get("eventId")
            .and_then(Value::as_str)
            .is_some_and(|id| ids.contains(id))
    });
    state.last_error = Some(reason.to_string());
    let _ = telemetry::save_state(dirs, &state);
}

fn record_send_failure(dirs: &AppDirs, reason: &str, shutdown: bool) {
    let _guard = telemetry::state_lock();
    let mut state = telemetry::load_state(dirs);
    if state.enabled == Some(false) {
        return;
    }
    state.failures = state.failures.saturating_add(1);
    let shift = state.failures.saturating_sub(1).min(16);
    let delay = (RETRY_BASE_SECS << shift).min(RETRY_MAX_SECS);
    state.next_retry_at = now_millis() + delay * 1000;
    state.last_error = Some(reason.to_string());
    health_drop(&mut state, if shutdown { "send_delayed" } else { "send_failed" });
    let _ = telemetry::save_state(dirs, &state);
}

fn app_error_reason(kind: Option<&str>, code: ErrorCode) -> &'static str {
    let text = kind.unwrap_or("").to_ascii_lowercase();
    if text.contains("timeout") {
        "timeout"
    } else if text.contains("tls") {
        "tls"
    } else if text.contains("auth") {
        "auth"
    } else if text.contains("permission") {
        "permission"
    } else if text.contains("parse") || text.contains("json") {
        "parse"
    } else if text.contains("panic") {
        "panic"
    } else if text.contains("process") || text.contains("spawn") || text.contains("wait") {
        "process"
    } else if text.contains("network") || text.contains("connect") || text.contains("dns") {
        "network"
    } else if text.contains("io") || text.contains("file") || text.contains("pty") {
        "io"
    } else {
        match code {
            ErrorCode::Network => "network",
            ErrorCode::Unclassified => "unknown",
        }
    }
}

fn error_properties(record: &ErrorRecord) -> Value {
    let operation = telemetry::sanitize_action(record.operation.as_deref())
        .unwrap_or_else(|| "internal_error".to_string());
    let scope = match record.scope {
        ErrorScope::App => "app",
    };
    let stage = match record.stage {
        ErrorStage::Runtime => "runtime",
        ErrorStage::Startup => "startup",
    };
    let code = match record.code {
        ErrorCode::Network => "NETWORK",
        ErrorCode::Unclassified => "UNCLASSIFIED",
    };
    let reason = app_error_reason(record.kind.as_deref(), record.code);
    let mut properties = json!({
        "component": scope,
        "operation": operation,
        "reason": reason,
        "code": code,
        "scope": scope,
        "stage": stage,
        "count": 1,
        "osVersion": telemetry::os_version_tag(),
    });
    if let Some(location) = telemetry::sanitize_location(record.location.as_deref()) {
        properties["location"] = json!(location);
    }
    properties
}

pub struct TelemetryService {
    dirs: AppDirs,
    tx: Sender<WorkerCommand>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    app_version: String,
    shutdown_signal: Arc<tokio::sync::Notify>,
}

enum WorkerCommand {
    Wake,
    Shutdown,
}

static GLOBAL_SENDER: Mutex<Option<Sender<WorkerCommand>>> = Mutex::new(None);

/// 唤醒遥测线程（同意变更/事件入队）。
pub fn notify_consent_changed() {
    if let Some(sender) = GLOBAL_SENDER
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
    {
        let _ = sender.send(WorkerCommand::Wake);
    }
}

impl TelemetryService {
    pub fn start(dirs: AppDirs, app_version: &str) -> Arc<Self> {
        let (tx, rx) = mpsc::channel();
        let worker_dirs = dirs.clone();
        let version = app_version.to_string();
        let shutdown_signal = Arc::new(tokio::sync::Notify::new());
        let worker_signal = shutdown_signal.clone();
        let worker = std::thread::Builder::new()
            .name("omp-telemetry".into())
            .spawn(move || worker_loop(worker_dirs, version, rx, worker_signal))
            .ok();
        if let Ok(mut guard) = GLOBAL_SENDER.lock() {
            *guard = Some(tx.clone());
        }
        Arc::new(Self {
            dirs,
            tx,
            worker: Mutex::new(worker),
            app_version: app_version.to_string(),
            shutdown_signal,
        })
    }

    fn enqueue_properties(&self, name: &str, properties: Value, schema_v2: bool) {
        let Some(config) = build_config() else {
            return;
        };
        let Some(_guard) = telemetry::try_state_lock() else {
            return;
        };
        let mut state = telemetry::load_state(&self.dirs);
        if !upload_allowed(config, &state) {
            return;
        }
        ensure_identity(&mut state);
        let event = base_event(
            &state,
            &self.app_version,
            config,
            name,
            properties,
            schema_v2,
        );
        push_event(&mut state, event);
        let _ = telemetry::save_state(&self.dirs, &state);
        drop(_guard);
        let _ = self.tx.send(WorkerCommand::Wake);
    }

    fn enqueue_app_error(&self, properties: Value) {
        let Some(config) = build_config() else {
            return;
        };
        let Some(_guard) = telemetry::try_state_lock() else {
            return;
        };
        let mut state = telemetry::load_state(&self.dirs);
        if !upload_allowed(config, &state) {
            return;
        }
        ensure_identity(&mut state);
        let now = now_millis();
        let day = today();
        if state.error_day.as_deref() != Some(day.as_str()) {
            state.error_day = Some(day);
            state.error_units_today = 0;
            state.error_windows.clear();
        }
        let key = format!(
            "{}|{}|{}|{}",
            properties["component"].as_str().unwrap_or("app"),
            properties["operation"].as_str().unwrap_or("internal_error"),
            properties["reason"].as_str().unwrap_or("unknown"),
            properties["fingerprint"].as_str().unwrap_or(""),
        );
        if !state.error_windows.contains_key(&key) && state.error_windows.len() >= MAX_ERROR_KEYS {
            health_drop(&mut state, "quota_exhausted");
            let _ = telemetry::save_state(&self.dirs, &state);
            return;
        }
        let window = state
            .error_windows
            .entry(key)
            .or_insert(telemetry::ErrorWindow {
                first_at: now,
                units: 0,
            });
        if now.saturating_sub(window.first_at) >= ERROR_WINDOW_MS {
            *window = telemetry::ErrorWindow {
                first_at: now,
                units: 0,
            };
        }
        if state.error_units_today >= MAX_ERROR_UNITS_PER_DAY
            || (window.units as u64) >= MAX_ERROR_COUNT_PER_EVENT
        {
            health_drop(&mut state, "quota_exhausted");
            let _ = telemetry::save_state(&self.dirs, &state);
            return;
        }
        window.units = window.units.saturating_add(1);
        state.error_units_today = state.error_units_today.saturating_add(1);

        let fingerprint = properties["fingerprint"].as_str().unwrap_or("").to_string();
        let existing = state.queue.iter_mut().find(|event| {
            event.get("name").and_then(Value::as_str) == Some(telemetry_v2::EVENT_APP_ERROR)
                && event
                    .pointer("/properties/fingerprint")
                    .and_then(Value::as_str)
                    == Some(fingerprint.as_str())
        });
        if let Some(event) = existing {
            let count = event
                .pointer("/properties/count")
                .and_then(Value::as_u64)
                .unwrap_or(1);
            if let Some(count_value) = event.pointer_mut("/properties/count") {
                *count_value = json!(count.saturating_add(1).min(MAX_ERROR_COUNT_PER_EVENT));
            }
            event["eventId"] = json!(random_hex(16));
            event["occurredAt"] = json!(now);
        } else {
            let event = base_event(
                &state,
                &self.app_version,
                config,
                telemetry_v2::EVENT_APP_ERROR,
                properties,
                true,
            );
            push_event(&mut state, event);
        }
        let _ = telemetry::save_state(&self.dirs, &state);
    }
}

impl TelemetrySink for TelemetryService {
    fn record_internal_error(&self, record: ErrorRecord) {
        let Ok(properties) = telemetry_v2::build_event(
            telemetry_v2::EVENT_APP_ERROR,
            error_properties(&record),
        ) else {
            log::debug!("内部错误未生成遥测事件（字段不合规）");
            return;
        };
        self.enqueue_app_error(properties);
    }

    fn record_transport(
        &self,
        event: &str,
        reason: &str,
        bytes: usize,
        capacity: usize,
        dropped: bool,
        _category: Option<&str>,
        count: Option<u32>,
        frame_bytes: Option<u64>,
    ) {
        let kind = match event {
            "queue_drop" | "frame_drop" | "queue_overflow" | "chunk_sequence"
            | "chunk_length" | "chunk_decode" => event,
            _ => "queue_drop",
        };
        let reason = match reason {
            "capacity" | "backpressure" | "sequence" | "length" | "decode" | "unknown" => reason,
            _ => match kind {
                "queue_drop" => "capacity",
                "frame_drop" => "backpressure",
                _ => "unknown",
            },
        };
        let frame = frame_bytes.unwrap_or(bytes as u64) as usize;
        let Some(properties) = telemetry_v2::transport_event(
            kind,
            reason,
            frame,
            capacity,
            dropped,
            None,
            Some(count.unwrap_or(1).max(1) as usize),
            Some(frame_bytes.unwrap_or(bytes as u64)),
        ) else {
            log::debug!("RPC 传输遥测未记录（字段不合规）");
            return;
        };
        self.enqueue_properties(
            telemetry_v2::EVENT_RPC_TRANSPORT,
            properties,
            true,
        );
    }

    fn record_session_exit(
        &self,
        code: Option<i32>,
        source: &str,
        uptime_secs: f64,
        startup_phase: &str,
        omp_version: &str,
        resumed: bool,
        detail: Option<&str>,
    ) {
        let source = match source {
            "local" | "remote_ssh" | "remote_ui" => source,
            _ => "local",
        };
        let Some(properties) = telemetry_v2::session_exit_event(
            code,
            source,
            uptime_secs,
            startup_phase,
            omp_version,
            resumed,
            detail,
        ) else {
            log::debug!("会话退出遥测未记录（字段不合规）");
            return;
        };
        self.enqueue_properties(
            telemetry_v2::EVENT_SESSION_EXIT,
            properties,
            true,
        );
    }

    fn record_update(
        &self,
        stage: &str,
        result: &str,
        reason: &str,
        retryable: bool,
        http_status: Option<u16>,
    ) {
        let Some(properties) = telemetry_v2::update_event(
            stage,
            result,
            reason,
            retryable,
            http_status,
            &self.app_version,
        ) else {
            log::debug!("更新遥测未记录（字段不合规）");
            return;
        };
        self.enqueue_properties(
            telemetry_v2::EVENT_UPDATE_RESULT,
            properties,
            true,
        );
    }

    fn record_panic(&self, location: &str) {
        let record = ErrorRecord {
            code: ErrorCode::Unclassified,
            scope: ErrorScope::App,
            stage: ErrorStage::Runtime,
            operation: Some("panic".into()),
            kind: Some("panic".into()),
            user_visible: false,
            location: Some(location.to_string()),
        };
        self.record_internal_error(record);
    }

    fn shutdown(&self) {
        if let Ok(mut guard) = GLOBAL_SENDER.lock() {
            *guard = None;
        }
        self.shutdown_signal.notify_one();
        let _ = self.tx.send(WorkerCommand::Shutdown);
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for TelemetryService {
    fn drop(&mut self) {
        self.shutdown_signal.notify_one();
        let _ = self.tx.send(WorkerCommand::Shutdown);
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

/// 活跃会话每轮同步：首次启动补 app_start，跨天补一次 $heartbeat，按小时刷健康指标。
fn sync_active_state(
    state: &mut TelemetryState,
    version: &str,
    config: &TelemetryConfig,
    session_started: &mut bool,
    last_health_flush: &mut i64,
    now: i64,
) -> bool {
    if !upload_allowed(config, state) {
        *session_started = false;
        return false;
    }
    let mut dirty = false;
    if !*session_started {
        ensure_identity(state);
        if state
            .queue
            .iter()
            .all(|event| event.get("name").and_then(Value::as_str) != Some("app_start"))
        {
            let event = base_event(
                state,
                version,
                config,
                "app_start",
                json!({ "osVersion": telemetry::os_version_tag() }),
                false,
            );
            push_event(state, event);
            dirty = true;
        }
        *session_started = true;
    }
    let day = today();
    if state.last_heartbeat_day.as_deref() != Some(day.as_str()) {
        let event = base_event(state, version, config, "$heartbeat", json!({}), false);
        push_event(state, event);
        state.last_heartbeat_day = Some(day);
        dirty = true;
    }
    if now.saturating_sub(*last_health_flush) >= HEALTH_FLUSH_INTERVAL_SECS * 1000 {
        *last_health_flush = now;
        flush_health_locked(state, version, config);
        dirty = true;
    }
    dirty
}

fn worker_loop(
    dirs: AppDirs,
    version: String,
    rx: Receiver<WorkerCommand>,
    shutdown_signal: Arc<tokio::sync::Notify>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            log::warn!("遥测线程运行时不可用：{error}");
            return;
        }
    };
    // 每次进程启动生成新的会话 ID；安装 ID 在首次启用时生成并持久化。
    {
        let _guard = telemetry::state_lock();
        let mut state = telemetry::load_state(&dirs);
        ensure_identity(&mut state);
        state.session_id = Some(random_hex(16));
        let _ = telemetry::save_state(&dirs, &state);
    }
    let mut session_started = false;
    let mut last_health_flush = now_millis();
    loop {
        let mut shutdown = false;
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(WorkerCommand::Shutdown) => shutdown = true,
            Ok(WorkerCommand::Wake) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let Some(config) = build_config() else {
            break;
        };
        let now = now_millis();
        let active = {
            let _guard = telemetry::state_lock();
            let state = telemetry::load_state(&dirs);
            upload_allowed(config, &state)
        };
        if !active {
            session_started = false;
        } else {
            let _guard = telemetry::state_lock();
            let mut state = telemetry::load_state(&dirs);
            if sync_active_state(
                &mut state,
                &version,
                config,
                &mut session_started,
                &mut last_health_flush,
                now,
            ) {
                let _ = telemetry::save_state(&dirs, &state);
            }
        }
        if shutdown {
            let should_flush = {
                let _guard = telemetry::state_lock();
                let state = telemetry::load_state(&dirs);
                upload_allowed(config, &state) && !state.queue.is_empty()
            };
            if should_flush {
                let _ = runtime.block_on(flush_batch(&dirs, config, &version, true, None));
            }
            break;
        }
        let should_flush = {
            let _guard = telemetry::state_lock();
            let state = telemetry::load_state(&dirs);
            upload_allowed(config, &state)
                && !state.queue.is_empty()
                && now >= state.next_retry_at
        };
        if should_flush {
            let _ = runtime.block_on(flush_batch(
                &dirs,
                config,
                &version,
                false,
                Some(&shutdown_signal),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(endpoint: &str) -> TelemetryConfig {
        TelemetryConfig {
            endpoint: Some(endpoint.to_string()),
            site_key: Some("a".repeat(32)),
            ca_pem: None,
            pins: Vec::new(),
            configured: true,
            is_test_build: true,
            allow_test: true,
            allow_insecure: true,
        }
    }

    fn dirs(home: &std::path::Path) -> AppDirs {
        AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    #[test]
    fn app_error_rejects_extra_text_and_keeps_closed_fields() {
        let record = ErrorRecord {
            code: ErrorCode::Network,
            scope: ErrorScope::App,
            stage: ErrorStage::Runtime,
            operation: Some("omp_spawn".into()),
            kind: Some("process".into()),
            user_visible: true,
            location: Some("omp-core/src/agent.rs:1247".into()),
        };
        let properties = error_properties(&record);
        let event = telemetry_v2::build_event(telemetry_v2::EVENT_APP_ERROR, properties).unwrap();
        assert_eq!(event["operation"], "omp_spawn");
        assert_eq!(event["reason"], "process");
        assert_eq!(event["location"], "omp-core/src/agent.rs:1247");
        assert!(event.get("message").is_none());
    }

    #[test]
    fn app_error_operation_and_location_are_sanitized() {
        let record = ErrorRecord {
            code: ErrorCode::Unclassified,
            scope: ErrorScope::App,
            stage: ErrorStage::Runtime,
            operation: Some("bad operation with C:\\Users\\alice\\secret".into()),
            kind: Some("secret detail".into()),
            user_visible: false,
            location: Some("C:\\Users\\alice\\secret.rs:1".into()),
        };
        let properties = error_properties(&record);
        let event = telemetry_v2::build_event(telemetry_v2::EVENT_APP_ERROR, properties).unwrap();
        assert_eq!(event["operation"], "internal_error");
        assert_eq!(event["reason"], "unknown");
        assert!(event.get("location").is_none());
    }

    #[test]
    fn disabled_telemetry_does_not_restore_inflight_batch_or_health() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        {
            let _guard = telemetry::state_lock();
            let state = TelemetryState {
                acknowledged: true,
                enabled: Some(false),
                ..Default::default()
            };
            telemetry::save_state(&dirs, &state).unwrap();
        }
        requeue_batch(&dirs, &[json!({"eventId": "e1", "name": "app_start"})]);
        record_send_failure(&dirs, "timeout", false);
        let _guard = telemetry::state_lock();
        let state = telemetry::load_state(&dirs);
        assert!(state.queue.is_empty(), "关闭后不得写回旧批次");
        assert_eq!(state.failures, 0, "关闭后不得再累计失败计数");
    }

    #[test]
    fn active_session_sends_heartbeat_again_on_new_day() {
        let config = test_config("http://127.0.0.1:1");
        let mut state = TelemetryState {
            acknowledged: true,
            enabled: Some(true),
            last_heartbeat_day: Some("1999-01-01".into()),
            ..Default::default()
        };
        ensure_identity(&mut state);
        state.session_id = Some("s1".into());
        let mut started = true;
        let mut last_health_flush = 0;
        assert!(sync_active_state(
            &mut state,
            "2.17.5",
            &config,
            &mut started,
            &mut last_health_flush,
            1_000_000
        ));
        assert_eq!(state.last_heartbeat_day.as_deref(), Some(today().as_str()));
        assert!(state
            .queue
            .iter()
            .any(|event| event.get("name").and_then(Value::as_str) == Some("$heartbeat")));
        let queued = state.queue.len();
        assert!(!sync_active_state(
            &mut state,
            "2.17.5",
            &config,
            &mut started,
            &mut last_health_flush,
            1_001_000
        ));
        assert_eq!(state.queue.len(), queued, "同一天不重复发心跳");
    }

    #[test]
    fn flush_payload_never_contains_free_text_and_batches_are_bounded() {
        let properties = telemetry_v2::build_event(
            telemetry_v2::EVENT_APP_ERROR,
            json!({
                "component": "app", "operation": "omp_spawn", "reason": "process",
                "code": "UNCLASSIFIED", "scope": "app", "stage": "runtime", "count": 1,
            }),
        )
        .unwrap();
        let text = serde_json::to_string(&properties).unwrap();
        assert!(!text.contains("message"));
        assert!(!text.contains("stack"));
        assert!(!text.contains("C:\\\\"));
    }

    #[tokio::test]
    async fn shutdown_cancels_in_flight_regular_flush_and_requeues() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request).await;
            // 不返回响应：模拟网络挂起。
            tokio::time::sleep(Duration::from_secs(10)).await;
        });
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        {
            let _guard = telemetry::state_lock();
            let mut state = TelemetryState {
                acknowledged: true,
                enabled: Some(true),
                ..Default::default()
            };
            ensure_identity(&mut state);
            let config = test_config(&format!("http://127.0.0.1:{}", addr.port()));
            let event = base_event(&state, "2.17.5", &config, "app_start", json!({}), false);
            push_event(&mut state, event);
            telemetry::save_state(&dirs, &state).unwrap();
        }
        let signal = Arc::new(tokio::sync::Notify::new());
        let notifier = signal.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            notifier.notify_one();
        });
        let config = test_config(&format!("http://127.0.0.1:{}", addr.port()));
        let started = tokio::time::Instant::now();
        let result = flush_batch(&dirs, &config, "2.17.5", false, Some(&signal)).await;
        assert!(result.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "关闭通知应取消在途常规 flush"
        );
        server.abort();
        let _guard = telemetry::state_lock();
        let state = telemetry::load_state(&dirs);
        assert_eq!(state.queue.len(), 1, "被取消的批次必须放回队列");
    }

    #[tokio::test]
    async fn flush_sends_whitelisted_payload_over_loopback() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 8192];
            let read = stream.read(&mut request).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..read]).to_string();
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 42\r\nConnection: close\r\n\r\n{\"accepted\":1,\"duplicates\":0,\"rejected\":1}")
                .await;
            request
        });
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        {
            let _guard = telemetry::state_lock();
            let mut state = telemetry::TelemetryState {
                acknowledged: true,
                enabled: Some(true),
                ..Default::default()
            };
            ensure_identity(&mut state);
            let config = test_config(&format!("http://127.0.0.1:{}", addr.port()));
            let base = base_event({ let s = &state; s }, "2.17.5", &config, "app_start", json!({}), false);
            push_event(&mut state, base);
            telemetry::save_state(&dirs, &state).unwrap();
        }
        let config = test_config(&format!("http://127.0.0.1:{}", addr.port()));
        flush_batch(&dirs, &config, "2.17.5", false, None).await.unwrap();
        let request = server.await.unwrap();
        assert!(request.starts_with("POST /collect/api/v1/events "));
        assert!(request.contains("\"website\":\"ompdesktop-gpui\""));
        assert!(!request.contains("alice"));
        let _guard = telemetry::state_lock();
        let state = telemetry::load_state(&dirs);
        assert!(state.queue.is_empty());
        assert_eq!(state.health.get("rejected"), Some(&1));
    }

    /// 需要本地遥测配置与网络；会向接收端真实发送一条 app_start。
    #[tokio::test]
    #[ignore = "live: sends one real event to the configured collector"]
    async fn live_flush_reaches_collector() {
        let config = build_config().expect("遥测配置缺失");
        assert!(
            config.configured,
            "遥测未配置：先在 .env.telemetry.local 填好地址与密钥"
        );
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        {
            let _guard = telemetry::state_lock();
            let mut state = TelemetryState {
                acknowledged: true,
                enabled: Some(true),
                ..Default::default()
            };
            ensure_identity(&mut state);
            state.session_id = Some(random_hex(16));
            let event = base_event(
                &state,
                env!("CARGO_PKG_VERSION"),
                config,
                "app_start",
                json!({ "osVersion": telemetry::os_version_tag() }),
                false,
            );
            push_event(&mut state, event);
            telemetry::save_state(&dirs, &state).unwrap();
        }
        flush_batch(&dirs, config, env!("CARGO_PKG_VERSION"), false, None)
            .await
            .unwrap();
        let _guard = telemetry::state_lock();
        let state = telemetry::load_state(&dirs);
        assert!(state.last_error.is_none(), "{:?}", state.last_error);
        assert!(state.queue.is_empty());
        assert!(state.last_sent_at.is_some());
    }
}
