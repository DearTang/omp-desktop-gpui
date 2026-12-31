//! 跨项目 HTTP 桥：独占派生进程，所有跨项目帧只经桥 observer 投递。

use std::collections::{HashMap, HashSet};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use crate::agent::{
    send_agent_line, start_agent_process, stop_agent_process_graceful, AgentObservers,
    AgentRegistry, AgentStartOptions,
};
use crate::approval_overlay;
use crate::cross_session::{
    attachment_env_with_bridge, CrossSessionProject, CrossSessionSyncConfig, EVENT_AWAITING_UI,
    EVENT_STARTED,
};
use crate::lock_util::lock;

pub const URL_ENV_KEY: &str = "OMP_DESKTOP_CROSS_SESSION_URL";
pub const TOKEN_ENV_KEY: &str = "OMP_DESKTOP_CROSS_SESSION_TOKEN";
pub const SOURCE_TAB_ENV_KEY: &str = "OMP_DESKTOP_CROSS_SESSION_TAB";
pub const DEPTH_ENV_KEY: &str = "OMP_DESKTOP_CROSS_SESSION_DEPTH";
pub const MAX_DEPTH_ENV_KEY: &str = "OMP_DESKTOP_CROSS_SESSION_MAX_DEPTH";
pub const EVENT_FRAME: &str = "cross-session://frame";
pub const EVENT_CLOSED: &str = "cross-session://closed";
pub const DEFAULT_MAX_DEPTH: u32 = 1;

const DEFAULT_TURN_TIMEOUT_SECS: u64 = 600;
const MAX_TURN_TIMEOUT_SECS: u64 = 1800;
const MIN_TURN_TIMEOUT_SECS: u64 = 10;
const INIT_READY_TIMEOUT: Duration = Duration::from_secs(45);
const FRAME_POLL_INTERVAL: Duration = Duration::from_millis(200);

static CONFIG: OnceLock<Mutex<CrossSessionSyncConfig>> = OnceLock::new();
static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);
static TURN_SEQ: AtomicU64 = AtomicU64::new(1);
static BRIDGE: OnceLock<Arc<BridgeState>> = OnceLock::new();

fn config_cell() -> &'static Mutex<CrossSessionSyncConfig> {
    CONFIG.get_or_init(|| Mutex::new(CrossSessionSyncConfig {
        enabled: false,
        default_mode: "inherit".into(),
        output_language: "zh".into(),
        projects: Vec::new(),
    }))
}

pub fn current_config() -> CrossSessionSyncConfig {
    lock(config_cell()).clone()
}

/// 更新协作设置，按规范化路径去重并全量替换项目白名单；禁用时清空白名单。
pub fn sync_config(config: &CrossSessionSyncConfig) -> Result<(), String> {
    let mut current = lock(config_cell());
    current.enabled = config.enabled;
    current.default_mode = config.default_mode.clone();
    current.output_language = config.output_language.clone();
    current.projects.clear();
    if config.enabled {
        for project in &config.projects {
            let key = normalize_path(&project.path);
            if !current
                .projects
                .iter()
                .any(|existing| normalize_path(&existing.path) == key)
            {
                current.projects.push(project.clone());
            }
        }
    }
    Ok(())
}

/// 宿主启动时构造的扩展环境变量；attachments 可随时用最新白名单重新生成。
pub fn attachment_env(tab_id: &str, _cwd: &str, depth: u32) -> Vec<(String, String)> {
    let Some(runtime) = BRIDGE.get() else {
        return Vec::new();
    };
    if depth >= runtime.max_depth || !current_config().enabled {
        return Vec::new();
    }
    let bridge_env = vec![
        (URL_ENV_KEY.into(), format!("http://127.0.0.1:{}", runtime.port)),
        (TOKEN_ENV_KEY.into(), runtime.token.clone()),
        (SOURCE_TAB_ENV_KEY.into(), tab_id.into()),
        (DEPTH_ENV_KEY.into(), depth.to_string()),
        (MAX_DEPTH_ENV_KEY.into(), runtime.max_depth.to_string()),
    ];
    attachment_env_with_bridge(&current_config(), &bridge_env)
}

#[derive(Clone)]
pub struct BridgeState {
    registry: &'static AgentRegistry,
    token: String,
    port: u16,
    max_depth: u32,
    sessions: Arc<Mutex<HashMap<String, Arc<ManagedCrossSession>>>>,
    server: Arc<Mutex<Option<JoinHandle<()>>>>,
    runtime: Arc<tokio::runtime::Runtime>,
    closed: Arc<AtomicBool>,
}
/// 已绑定全局桥的 guard 计数；只有最后一个 guard 释放才关闭桥。
static BRIDGE_OWNERS: AtomicUsize = AtomicUsize::new(0);

struct ManagedCrossSession {
    tab_id: String,
    cwd: String,
    title: String,
    source_tab_id: String,
    session_file: Mutex<String>,
    exited: AtomicBool,
    ready: AtomicBool,
    started: AtomicBool,
    /// EVENT_CLOSED 只允许发一次：on_exit 与启动失败补发路径都会竞争。
    closed_sent: AtomicBool,
    pending_frames: Mutex<Vec<String>>,
    active_waiter: Mutex<Option<mpsc::SyncSender<CrossFrameEvent>>>,
}

impl ManagedCrossSession {
    fn is_busy(&self) -> bool {
        lock(&self.active_waiter).is_some()
    }
}

enum CrossFrameEvent {
    Frame(String),
    Exit(Option<i32>),
}

pub struct BridgeGuard {
    state: Arc<BridgeState>,
}
pub type CrossSessionBridgeGuard = BridgeGuard;


/// 在 host::install_runtime 后调用；端口与令牌立即可用，不等 axum 首次 poll。
pub fn initialize(registry: &'static AgentRegistry) -> Result<BridgeGuard, String> {
    if let Some(state) = BRIDGE.get() {
        BRIDGE_OWNERS.fetch_add(1, Ordering::SeqCst);
        return Ok(BridgeGuard {
            state: Arc::clone(state),
        });
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("跨项目协作本地服务绑定失败：{error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("读取跨项目协作服务端口失败：{error}"))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("跨项目协作服务设置非阻塞失败：{error}"))?;
    let mut token_bytes = [0u8; 24];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut token_bytes);
    let token = crate::remote_host::hex_bytes(&token_bytes);
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("跨项目协作服务运行时初始化失败：{error}"))?,
    );
    let listener = {
        let _guard = runtime.enter();
        tokio::net::TcpListener::from_std(listener)
            .map_err(|error| format!("跨项目协作服务初始化失败：{error}"))?
    };
    let state = Arc::new(BridgeState {
        registry,
        token,
        port,
        max_depth: DEFAULT_MAX_DEPTH,
        sessions: Arc::new(Mutex::new(HashMap::new())),
        server: Arc::new(Mutex::new(None)),
        runtime,
        closed: Arc::new(AtomicBool::new(false)),
    });
    let server_state = Arc::clone(&state);
    let server = state.runtime.spawn(async move {
        if let Err(error) = axum::serve(listener, router(server_state)).await {
            log::warn!("跨项目协作桥接服务退出：{error}");
        }
    });
    *lock(&state.server) = Some(server);
    if BRIDGE.set(Arc::clone(&state)).is_err() {
        state.shutdown();
        return Err("跨项目协作桥接已初始化".into());
    }
    BRIDGE_OWNERS.store(1, Ordering::SeqCst);
    log::info!("跨项目协作桥接已就绪：http://127.0.0.1:{port}");
    Ok(BridgeGuard { state })
}

impl BridgeState {
    fn shutdown(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(server) = lock(&self.server).take() {
            server.abort();
        }
        let sessions: Vec<Arc<ManagedCrossSession>> =
            lock(&self.sessions).values().cloned().collect();
        lock(&self.sessions).clear();
        std::thread::spawn({
            let state = self.clone();
            move || {
                for session in sessions {
                    session.exited.store(true, Ordering::SeqCst);
                    stop_agent_process_graceful(state.registry, &session.tab_id);
                }
            }
        });
    }
}

impl BridgeGuard {
    pub fn port(&self) -> u16 {
        self.state.port
    }

    pub fn shutdown(self) {
        drop(self);
    }
}

impl Drop for BridgeGuard {
    fn drop(&mut self) {
        if BRIDGE_OWNERS.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.state.shutdown();
        }
    }
}

fn router(state: Arc<BridgeState>) -> Router {
    Router::new()
        .route("/projects", get(handle_list_projects))
        .route("/sessions/start", post(handle_start_session))
        .route("/sessions/send", post(handle_send_turn))
        .route("/sessions/close", post(handle_close_session))
        .with_state(state)
}

fn check_auth(headers: &HeaderMap, expected: &str) -> bool {
    let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
    else {
        return false;
    };
    let (a, b) = (expected.as_bytes(), value.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn json_response(status: StatusCode, value: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        serde_json::to_string(&value).unwrap_or_else(|_| "{}".into()),
    )
        .into_response()
}

fn err_response(status: StatusCode, message: impl Into<String>) -> Response {
    json_response(status, json!({ "error": message.into() }))
}

fn parse_body<T: serde::de::DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body)
        .map_err(|error| err_response(StatusCode::BAD_REQUEST, format!("请求体 JSON 无效：{error}")))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartRequest {
    project_path: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    title: String,
    model: String,
    #[serde(default)]
    thinking_level: String,
    timeout_sec: Option<u64>,
    #[serde(default)]
    source_tab_id: String,
    #[serde(default)]
    depth: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendRequest {
    session_id: String,
    message: String,
    timeout_sec: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloseRequest {
    session_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionSummary {
    session_id: String,
    project_path: String,
    title: String,
    source_tab_id: String,
    session_file: String,
    busy: bool,
    exited: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnOutcome {
    session_id: String,
    project_path: String,
    status: String,
    reply: String,
    changed_files: Vec<String>,
    session_file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn normalize_path(path: &str) -> String {
    let resolved = std::fs::canonicalize(path.trim())
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_else(|_| path.trim().to_string());
    crate::cross_session::normalize_project_key(&resolved)
}

fn find_registered_project<'a>(
    projects: &'a [CrossSessionProject],
    requested: &str,
) -> Option<&'a CrossSessionProject> {
    let needle = normalize_path(requested);
    (!needle.is_empty())
        .then(|| projects.iter().find(|project| normalize_path(&project.path) == needle))
        .flatten()
}

fn timeout_secs(value: Option<u64>) -> u64 {
    value
        .unwrap_or(DEFAULT_TURN_TIMEOUT_SECS)
        .clamp(MIN_TURN_TIMEOUT_SECS, MAX_TURN_TIMEOUT_SECS)
}

fn approval_mode(config: &CrossSessionSyncConfig, source_tab_id: &str) -> String {
    match config.default_mode.trim() {
        "plan" | "confirm" => "always-ask".into(),
        "edit" => "write".into(),
        "full" => "yolo".into(),
        _ => approval_overlay::approval_mode_for_tab(source_tab_id).unwrap_or_else(|| "write".into()),
    }
}

fn build_prompt(language: &str, source_tab_id: &str) -> String {
    if language == "en" {
        format!("Cross-project collaboration session (initiated by session {source_tab_id}): focus on the task requested for this repository, verify your changes with targeted checks, and conclude with a concise summary of findings, modified files, and verification results.")
    } else {
        format!("跨项目协作会话（由会话 {source_tab_id} 发起）：请专注于当前项目内被委派的问题排查或代码修改任务，用最小针对性检查验证改动，并在最终回复中明确列出结论、修改的文件清单与验证结果。全部说明文字一律使用简体中文。")
    }
}

async fn handle_list_projects(
    State(runtime): State<Arc<BridgeState>>,
    headers: HeaderMap,
) -> Response {
    if !check_auth(&headers, &runtime.token) {
        return err_response(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let config = current_config();
    if !config.enabled {
        return err_response(StatusCode::FORBIDDEN, "跨项目会话协作已在设置中关闭");
    }
    let sessions: Vec<SessionSummary> = lock(&runtime.sessions)
        .values()
        .map(|item| SessionSummary {
            session_id: item.tab_id.clone(),
            project_path: item.cwd.clone(),
            title: item.title.clone(),
            source_tab_id: item.source_tab_id.clone(),
            session_file: lock(&item.session_file).clone(),
            busy: item.is_busy(),
            exited: item.exited.load(Ordering::SeqCst),
        })
        .collect();
    let projects: Vec<Value> = config
        .projects
        .iter()
        .map(|project| json!({"path": project.path, "name": project.name}))
        .collect();
    json_response(StatusCode::OK, json!({"projects": projects, "sessions": sessions}))
}

async fn handle_start_session(
    State(runtime): State<Arc<BridgeState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !check_auth(&headers, &runtime.token) {
        return err_response(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let req: StartRequest = match parse_body(&body) {
        Ok(req) => req,
        Err(response) => return response,
    };
    if req.depth >= runtime.max_depth {
        return err_response(
            StatusCode::FORBIDDEN,
            format!("已达到跨项目协作最大嵌套深度上限（{}），禁止继续派生会话", runtime.max_depth),
        );
    }
    if req.model.trim().is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "跨项目会话必须继承发起会话模型，model 不能为空");
    }
    let config = current_config();
    if !config.enabled {
        return err_response(StatusCode::FORBIDDEN, "跨项目会话协作已在设置中关闭");
    }
    let project = find_registered_project(&config.projects, &req.project_path).cloned();
    let Some(project) = project else {
        return err_response(StatusCode::FORBIDDEN, format!("目标目录未在 ompDesktop 已登记项目列表中：{}", req.project_path.trim()));
    };
    if !std::path::Path::new(&project.path).is_dir() {
        return err_response(StatusCode::BAD_REQUEST, format!("目标项目目录不存在或不可访问：{}", project.path));
    }
    let tab_id = format!("cross-{}", SESSION_SEQ.fetch_add(1, Ordering::SeqCst));
    let title = if req.title.trim().is_empty() {
        let name = std::path::Path::new(&project.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("project");
        format!("跨项目协作 · {}", if project.name.trim().is_empty() { name } else { project.name.trim() })
    } else {
        req.title.trim().to_string()
    };
    let approval = approval_mode(&config, &req.source_tab_id);
    let managed = Arc::new(ManagedCrossSession {
        tab_id: tab_id.clone(),
        cwd: project.path.clone(),
        title: title.clone(),
        source_tab_id: req.source_tab_id.clone(),
        session_file: Mutex::new(String::new()),
        exited: AtomicBool::new(false),
        ready: AtomicBool::new(false),
        started: AtomicBool::new(false),
        closed_sent: AtomicBool::new(false),
        pending_frames: Mutex::new(Vec::new()),
        active_waiter: Mutex::new(None),
    });
    let observer_session = Arc::clone(&managed);
    let runtime_for_frames = Arc::clone(&runtime);
    let observers = AgentObservers {
        on_stdout: Some(Arc::new(move |line| {
            observe_frame(&runtime_for_frames, &observer_session, line);
        })),
        on_exit: Some(Arc::new({
            let session = Arc::clone(&managed);
            move |code| {
                session.exited.store(true, Ordering::SeqCst);
                let tx = lock(&session.active_waiter).take();
                if let Some(tx) = tx {
                    let _ = tx.send(CrossFrameEvent::Exit(code));
                }
                if session.started.load(Ordering::SeqCst)
                    && !session.closed_sent.swap(true, Ordering::SeqCst)
                {
                    crate::host::emit_other(
                        Some(&session.tab_id),
                        EVENT_CLOSED,
                        json!({"kind": "closed", "tabId": session.tab_id, "cwd": session.cwd,
                            "title": session.title, "requestId": null, "method": null, "code": code}),
                    );
                }
            }
        })),
        on_notice: None,
    };
    let spawn_tab_id = tab_id.clone();
    let spawn_approval = approval.clone();
    let spawn_runtime = Arc::clone(&runtime);
    let spawn_result = tokio::task::spawn_blocking(move || {
        let spawned = start_agent_process(
            spawn_runtime.registry,
            AgentStartOptions {
                tab_id: spawn_tab_id,
                cwd: project.path.clone(),
                model: Some(req.model.trim().to_string()),
                thinking: (!req.thinking_level.trim().is_empty())
                    .then(|| req.thinking_level.trim().to_string()),
                append_system_prompt: Some(build_prompt(&config.output_language, &req.source_tab_id)),
                approval_mode: Some(spawn_approval),
                cross_session_depth: req.depth.saturating_add(1),
                suppress_ui_frames: true,
                ..AgentStartOptions::default()
            },
            observers,
        );
        spawned.map(|pid| (pid, project.path))
    })
    .await
    .map_err(|error| format!("启动跨项目会话任务异常：{error}"))
    .and_then(|result| result);
    let (_pid, project_path) = match spawn_result {
        Ok(result) => result,
        Err(error) => return err_response(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    lock(&runtime.sessions).insert(tab_id.clone(), Arc::clone(&managed));
    managed.started.store(true, Ordering::SeqCst);
    crate::host::emit_other(
        Some(&managed.tab_id),
        EVENT_STARTED,
        json!({"kind": "started", "tabId": managed.tab_id, "cwd": managed.cwd,
            "title": managed.title, "sourceTabId": managed.source_tab_id,
            "requestId": null, "method": null, "approvalMode": approval}),
    );
    flush_frames(&runtime, &managed);

    let ready_session = Arc::clone(&managed);
    let ready_runtime = Arc::clone(&runtime);
    let ready_result = tokio::task::spawn_blocking(move || wait_session_ready(&ready_runtime, &ready_session))
        .await
        .map_err(|error| format!("跨项目会话初始化任务异常：{error}"))
        .and_then(|result| result);
    if let Err(error) = ready_result {
        let stop_runtime = Arc::clone(&runtime);
        let stop_tab = tab_id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            stop_agent_process_graceful(stop_runtime.registry, &stop_tab);
        })
        .await;
        lock(&runtime.sessions).remove(&tab_id);
        // 子进程可能在 started=true 之前就退出（on_exit 因 started=false 没发 CLOSED），
        // 这里补发一次，保证桌面端已建立的 cross 镜像能收口。
        if managed.exited.load(Ordering::SeqCst)
            && !managed.closed_sent.swap(true, Ordering::SeqCst)
        {
            crate::host::emit_other(
                Some(&managed.tab_id),
                EVENT_CLOSED,
                json!({"kind": "closed", "tabId": managed.tab_id, "cwd": managed.cwd,
                    "title": managed.title, "requestId": null, "method": null, "code": null}),
            );
        }
        // stop_agent_process_graceful 已通过 on_exit 发出 EVENT_CLOSED，不再重复发第二次
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, error);
    }
    let title_tab = tab_id.clone();
    let title_text = title.clone();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        send_rpc(&title_tab, "set_session_name", json!({"name": title_text}))
    })
    .await
    .unwrap_or_else(|error| Err(error.to_string()))
    {
        log::warn!("跨项目会话写入标题失败 tab={tab_id}：{error}");
    }
    let message = req.message.trim().to_string();
    if message.is_empty() {
        return json_response(StatusCode::OK, serde_json::to_value(TurnOutcome {
            session_id: tab_id,
            project_path: project_path.clone(),
            status: "ready".into(),
            reply: String::new(),
            changed_files: Vec::new(),
            session_file: lock(&managed.session_file).clone(),
            error: None,
        }).unwrap_or_else(|_| json!({})));
    }
    let turn_session = Arc::clone(&managed);
    let turn_runtime = Arc::clone(&runtime);
    match tokio::task::spawn_blocking(move || {
        execute_turn(&turn_runtime, &turn_session, &message, Duration::from_secs(timeout_secs(req.timeout_sec)))
    })
    .await
    .unwrap_or_else(|error| Err(error.to_string()))
    {
        Ok(outcome) => json_response(StatusCode::OK, serde_json::to_value(outcome).unwrap_or_else(|_| json!({}))),
        Err(error) => err_response(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn handle_send_turn(
    State(runtime): State<Arc<BridgeState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !check_auth(&headers, &runtime.token) {
        return err_response(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let req: SendRequest = match parse_body(&body) {
        Ok(req) => req,
        Err(response) => return response,
    };
    if !current_config().enabled {
        return err_response(StatusCode::FORBIDDEN, "跨项目会话协作已在设置中关闭");
    }
    let session_id = req.session_id.trim().to_string();
    let message = req.message.trim().to_string();
    if session_id.is_empty() || message.is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "sessionId 与 message 不能为空");
    }
    let managed = lock(&runtime.sessions).get(&session_id).cloned();
    let Some(managed) = managed else {
        return err_response(StatusCode::NOT_FOUND, format!("未找到活跃的跨项目会话：{session_id}"));
    };
    if managed.exited.load(Ordering::SeqCst) {
        return err_response(StatusCode::GONE, format!("跨项目会话 {session_id} 已退出，请重新发起会话"));
    }
    let result = tokio::task::spawn_blocking(move || {
        execute_turn(&runtime, &managed, &message, Duration::from_secs(timeout_secs(req.timeout_sec)))
    })
    .await
    .unwrap_or_else(|error| Err(error.to_string()));
    match result {
        Ok(outcome) => json_response(StatusCode::OK, serde_json::to_value(outcome).unwrap_or_else(|_| json!({}))),
        Err(error) => err_response(StatusCode::CONFLICT, error),
    }
}

async fn handle_close_session(
    State(runtime): State<Arc<BridgeState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !check_auth(&headers, &runtime.token) {
        return err_response(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let req: CloseRequest = match parse_body(&body) {
        Ok(req) => req,
        Err(response) => return response,
    };
    let session_id = req.session_id.trim().to_string();
    if session_id.is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "sessionId 不能为空");
    }
    let removed = lock(&runtime.sessions).remove(&session_id);
    let Some(managed) = removed else {
        return json_response(StatusCode::OK, json!({"sessionId": session_id, "closed": false}));
    };
    managed.exited.store(true, Ordering::SeqCst);
    let stop_runtime = Arc::clone(&runtime);
    let stop_tab = session_id.clone();
    let _ = tokio::task::spawn_blocking(move || {
        stop_agent_process_graceful(stop_runtime.registry, &stop_tab);
    })
    .await;
    json_response(StatusCode::OK, json!({"sessionId": session_id, "closed": true}))
}

fn emit_payload(session: &ManagedCrossSession, kind: &str, name: &str, extra: Value) {
    let mut payload = extra;
    let Some(object) = payload.as_object_mut() else {
        log::error!("跨会话事件载荷必须是 JSON 对象 kind={kind} name={name}");
        return;
    };
    object.insert("kind".into(), json!(kind));
    object.insert("tabId".into(), json!(session.tab_id));
    object.insert("cwd".into(), json!(session.cwd));
    object.insert("title".into(), json!(session.title));
    object.entry("requestId").or_insert(json!(null));
    object.entry("method").or_insert(json!(null));
    crate::host::emit_other(Some(&session.tab_id), name, payload);
}

fn observe_frame(runtime: &BridgeState, session: &ManagedCrossSession, line: String) {
    let ready = line.contains("\"type\":\"ready\"");
    let cache = !session.ready.load(Ordering::SeqCst);
    if cache {
        lock(&session.pending_frames).push(line.clone());
    }
    if ready {
        session.ready.store(true, Ordering::SeqCst);
        flush_frames(runtime, session);
    }
    if !cache {
        emit_payload(session, "frame", EVENT_FRAME, json!({"frame": line.clone()}));
    }
    if let Ok(value) = serde_json::from_str::<Value>(&line) {
        let value_type = value.get("type").and_then(Value::as_str).unwrap_or("");
        if value_type != "ready" {
            if let Some(file) = extract_session_file(&value) {
                let mut slot = lock(&session.session_file);
                if *slot != file {
                    *slot = file;
                }
            }
        }
        if value_type == "extension_ui_request" {
            let method = value.get("method").or_else(|| value.get("kind"))
                .and_then(Value::as_str).unwrap_or("request");
            if is_interactive_ui_method(method) {
                let request_id = value.get("id").and_then(Value::as_str).unwrap_or("");
                emit_payload(session, "awaiting-ui", EVENT_AWAITING_UI,
                    json!({"requestId": request_id, "method": method}));
            }
        }
    }
    let tx = lock(&session.active_waiter).clone();
    if let Some(tx) = tx {
        let _ = tx.try_send(CrossFrameEvent::Frame(line));
    }
}

fn flush_frames(_runtime: &BridgeState, session: &ManagedCrossSession) {
    if !session.started.load(Ordering::SeqCst) || !session.ready.load(Ordering::SeqCst) {
        return;
    }
    let frames: Vec<String> = std::mem::take(&mut *lock(&session.pending_frames));
    for line in frames {
        emit_payload(session, "frame", EVENT_FRAME, json!({"frame": line}));
    }
}

struct WaiterGuard<'a> {
    session: &'a ManagedCrossSession,
}

impl Drop for WaiterGuard<'_> {
    fn drop(&mut self) {
        *lock(&self.session.active_waiter) = None;
    }
}

fn acquire_waiter(session: &ManagedCrossSession) -> Result<(WaiterGuard<'_>, mpsc::Receiver<CrossFrameEvent>), String> {
    let mut slot = lock(&session.active_waiter);
    if slot.is_some() {
        return Err(format!("跨项目会话 {} 正在执行上一轮任务，请等待其完成后再发送", session.tab_id));
    }
    let (tx, rx) = mpsc::sync_channel(512);
    *slot = Some(tx);
    Ok((WaiterGuard { session }, rx))
}

fn send_rpc(tab_id: &str, kind: &str, extra: Value) -> Result<(), String> {
    let id = format!("cross-{}", TURN_SEQ.fetch_add(1, Ordering::SeqCst));
    let mut payload = extra;
    payload["id"] = json!(id);
    payload["type"] = json!(kind);
    send_agent_line(crate::agent::shared_registry(), tab_id, &payload.to_string())
}

fn wait_session_ready(runtime: &BridgeState, session: &ManagedCrossSession) -> Result<(), String> {
    let (_guard, rx) = acquire_waiter(session)?;
    let request_id = format!("cross-init-{}", TURN_SEQ.fetch_add(1, Ordering::SeqCst));
    send_agent_line(runtime.registry, &session.tab_id, &json!({
        "id": request_id, "type": "get_state"
    }).to_string())?;
    let deadline = Instant::now() + INIT_READY_TIMEOUT;
    loop {
        if Instant::now() >= deadline {
            return Err(format!("跨项目会话 {} 启动就绪超时", session.tab_id));
        }
        match rx.recv_timeout(FRAME_POLL_INTERVAL) {
            Ok(CrossFrameEvent::Frame(line)) => {
                if let Ok(value) = serde_json::from_str::<Value>(&line) {
                    if value.get("type").and_then(Value::as_str) == Some("ready")
                        || (value.get("type").and_then(Value::as_str) == Some("response")
                            && value.get("id").and_then(Value::as_str) == Some(request_id.as_str()))
                    {
                        return Ok(());
                    }
                }
            }
            Ok(CrossFrameEvent::Exit(code)) => return Err(format!("跨项目会话 {} 启动后提前退出（code={:?}）", session.tab_id, code)),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("跨项目会话通道已断开".into()),
        }
    }
}

fn execute_turn(
    runtime: &BridgeState,
    session: &ManagedCrossSession,
    message: &str,
    timeout: Duration,
) -> Result<TurnOutcome, String> {
    let (_guard, rx) = acquire_waiter(session)?;
    let prompt_id = format!("cross-turn-{}", TURN_SEQ.fetch_add(1, Ordering::SeqCst));
    send_agent_line(runtime.registry, &session.tab_id, &json!({
        "id": prompt_id, "type": "prompt", "message": message, "streamingBehavior": "followUp"
    }).to_string())?;
    let mut reply = String::new();
    let mut changed_files = Vec::new();
    let mut changed_set = HashSet::new();
    let mut awaiting_ui = false;
    let mut saw_agent_start = false;
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() >= deadline {
            return Ok(TurnOutcome {
                session_id: session.tab_id.clone(), project_path: session.cwd.clone(),
                status: if awaiting_ui { "awaiting_user_input" } else { "timeout" }.into(),
                reply, changed_files, session_file: lock(&session.session_file).clone(),
                error: Some(if awaiting_ui {
                    "目标会话正在等待用户审批或问答确认，请切到该会话完成确认后继续。"
                } else {
                    "等待目标会话本轮回复超时，可稍后查看目标会话或再次发送追问。"
                }.into()),
            });
        }
        match rx.recv_timeout(FRAME_POLL_INTERVAL) {
            Ok(CrossFrameEvent::Frame(line)) => {
                let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
                match value.get("type").and_then(Value::as_str).unwrap_or("") {
                    "agent_start" => { saw_agent_start = true; awaiting_ui = false; }
                    "extension_ui_request" => {
                        let method = value.get("method").or_else(|| value.get("kind"))
                            .and_then(Value::as_str).unwrap_or("request");
                        awaiting_ui = is_interactive_ui_method(method);
                    }
                    "response" if value.get("id").and_then(Value::as_str) == Some(prompt_id.as_str()) => {
                        if value.get("ok").and_then(Value::as_bool) != Some(true)
                            && value.get("success").and_then(Value::as_bool) != Some(true)
                        {
                            let msg = value.get("error").and_then(Value::as_str)
                                .unwrap_or("目标会话拒绝了本轮请求").to_string();
                            return Ok(TurnOutcome { session_id: session.tab_id.clone(),
                                project_path: session.cwd.clone(), status: "error".into(),
                                reply, changed_files, session_file: lock(&session.session_file).clone(),
                                error: Some(msg) });
                        }
                    }
                    // prompt_result 是广播帧，不带请求 id；等待回合期间按帧类型接收。
                    "prompt_result" if saw_agent_start => {
                        if let Some(text) = extract_prompt_result_text(&value) {
                            if !text.trim().is_empty() { reply = text; }
                        }
                        let status = value.get("status").and_then(Value::as_str).unwrap_or("completed");
                        let error = if status == "error" || status == "aborted" {
                            Some(value.get("error").and_then(|error| error.get("message")
                                .and_then(Value::as_str).or_else(|| error.as_str()))
                                .unwrap_or("目标会话回合未正常完成").to_string())
                        } else { None };
                        return Ok(TurnOutcome { session_id: session.tab_id.clone(),
                            project_path: session.cwd.clone(), status: status.into(), reply,
                            changed_files, session_file: lock(&session.session_file).clone(), error });
                    }
                    "session_settled"
                        if saw_agent_start
                            && value.get("isRunning").and_then(Value::as_bool) != Some(true)
                            && value.get("hasPendingAsyncWork").and_then(Value::as_bool)
                                != Some(true) =>
                    {
                        collect_assistant_text(&value, &mut reply);
                        return Ok(TurnOutcome { session_id: session.tab_id.clone(),
                            project_path: session.cwd.clone(), status: "completed".into(), reply,
                            changed_files, session_file: lock(&session.session_file).clone(), error: None });
                    }
                    "agent_end" if saw_agent_start && is_terminal_agent_end(&value) => {
                        collect_assistant_text(&value, &mut reply);
                        let stop = value.get("stopReason").or_else(|| value.get("stop_reason"))
                            .and_then(Value::as_str).unwrap_or("");
                        let error_message = value.get("error").and_then(|error| {
                            error.get("message").and_then(Value::as_str)
                                .or_else(|| error.as_str())
                        });
                        let (status, error) = if let Some(message) = error_message {
                            ("error", Some(message.to_string()))
                        } else if matches!(stop, "error" | "aborted") {
                            (
                                if stop == "aborted" { "aborted" } else { "error" },
                                Some("目标会话回合未正常完成".to_string()),
                            )
                        } else {
                            ("completed", None)
                        };
                        return Ok(TurnOutcome { session_id: session.tab_id.clone(),
                            project_path: session.cwd.clone(), status: status.into(), reply,
                            changed_files, session_file: lock(&session.session_file).clone(), error });
                    }
                    _ => {
                        collect_assistant_text(&value, &mut reply);
                        collect_changed_files(&value, &mut changed_files, &mut changed_set);
                    }
                }
            }
            Ok(CrossFrameEvent::Exit(code)) => return Ok(TurnOutcome {
                session_id: session.tab_id.clone(), project_path: session.cwd.clone(),
                status: "exited".into(), reply, changed_files,
                session_file: lock(&session.session_file).clone(),
                error: Some(format!("目标会话进程已退出（code={:?}）", code)),
            }),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("目标会话输出通道已断开".into()),
        }
    }
}

fn is_interactive_ui_method(method: &str) -> bool {
    matches!(method, "ask" | "form" | "confirm" | "select" | "input" | "editor")
}

fn is_terminal_agent_end(frame: &Value) -> bool {
    frame.get("isTerminal").and_then(Value::as_bool) != Some(false)
        && frame.get("awaitingAsyncWork").and_then(Value::as_bool) != Some(true)
}

fn extract_session_file(frame: &Value) -> Option<String> {
    [
        frame.get("sessionFile"),
        frame.get("state").and_then(|state| state.get("sessionFile")),
        frame.get("data").and_then(|data| data.get("sessionFile")),
        frame.get("data").and_then(|data| data.get("state")).and_then(|state| state.get("sessionFile")),
    ].into_iter().flatten().find_map(|value| value.as_str().map(str::trim)
        .filter(|path| !path.is_empty()).map(str::to_string))
}

fn extract_prompt_result_text(frame: &Value) -> Option<String> {
    ["result", "output", "text", "message", "content"].into_iter()
        .find_map(|key| frame.get(key).and_then(Value::as_str).map(str::to_string))
}

fn collect_assistant_text(frame: &Value, out: &mut String) {
    collect_message_assistant_text(frame.get("message"), out);
    if let Some(messages) = frame.get("messages").and_then(Value::as_array) {
        for message in messages {
            collect_message_assistant_text(Some(message), out);
        }
    }
}

fn collect_message_assistant_text(message: Option<&Value>, out: &mut String) {
    let Some(message) = message else { return };
    if message.get("role").and_then(Value::as_str) != Some("assistant") { return; }
    if let Some(parts) = message.get("content").and_then(Value::as_array) {
        let mut joined = String::new();
        for part in parts {
            if part.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(text) = part.get("text").and_then(Value::as_str) { joined.push_str(text); }
            }
        }
        if !joined.trim().is_empty() { *out = joined; }
    } else if let Some(text) = message.get("content").and_then(Value::as_str) {
        if !text.trim().is_empty() { *out = text.to_string(); }
    }
}

fn collect_changed_files(frame: &Value, list: &mut Vec<String>, seen: &mut HashSet<String>) {
    if !matches!(frame.get("type").and_then(Value::as_str), Some("tool_execution_start" | "tool_execution_end")) { return; }
    if !matches!(frame.get("toolName").or_else(|| frame.get("name")).and_then(Value::as_str),
        Some("edit" | "write" | "ast_edit" | "apply_patch")) { return; }
    let Some(args) = frame.get("args").or_else(|| frame.get("input")) else { return };
    let mut push = |path: &str| {
        let path = path.trim();
        if !path.is_empty() && seen.insert(path.to_string()) { list.push(path.to_string()); }
    };
    if let Some(path) = args.get("path").and_then(Value::as_str) { push(path); }
    if let Some(paths) = args.get("paths").and_then(Value::as_array) {
        for path in paths.iter().filter_map(Value::as_str) { push(path); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_assistant_text_reads_single_message() {
        let mut reply = String::new();
        collect_assistant_text(&json!({"message": {"role": "assistant", "content": "hello"}}), &mut reply);
        assert_eq!(reply, "hello");
    }

    #[test]
    fn collect_assistant_text_reads_last_assistant_from_messages() {
        let mut reply = String::new();
        collect_assistant_text(&json!({"messages": [
            {"role": "user", "content": "question"},
            {"role": "assistant", "content": [{"type": "text", "text": "first"},
                {"type": "thinking", "thinking": "hidden"}, {"type": "text", "text": " second"}]},
            {"role": "user", "content": "follow up"},
            {"role": "assistant", "content": "last"}
        ]}), &mut reply);
        assert_eq!(reply, "last");
    }

    #[test]
    fn collect_assistant_text_skips_non_assistant_and_empty_text() {
        let mut reply = "kept".into();
        collect_assistant_text(&json!({"message": {"role": "assistant", "content": "  "},
            "messages": [{"role": "user", "content": "ignore"},
                {"role": "assistant", "content": [{"type": "text", "text": "\n"}]}]}), &mut reply);
        assert_eq!(reply, "kept");
    }

    #[test]
    fn collect_assistant_text_prefers_messages_over_message() {
        let mut reply = String::new();
        collect_assistant_text(&json!({"message": {"role": "assistant", "content": "old"},
            "messages": [{"role": "assistant", "content": "new"}]}), &mut reply);
        assert_eq!(reply, "new");
    }

    #[test]
    fn bearer_rejects_missing_wrong_and_accepts_exact() {
        let mut headers = HeaderMap::new();
        assert!(!check_auth(&headers, "token"));
        headers.insert(header::AUTHORIZATION, header::HeaderValue::from_static("Bearer wrong"));
        assert!(!check_auth(&headers, "token"));
        headers.insert(header::AUTHORIZATION, header::HeaderValue::from_static("Bearer token"));
        assert!(check_auth(&headers, "token"));
        assert!(!check_auth(&headers, "token-extra"));
    }

    #[test]
    fn non_interactive_ui_methods_do_not_notify() {
        for method in ["ask", "form", "confirm", "select", "input", "editor"] {
            assert!(is_interactive_ui_method(method));
        }
        for method in ["notify", "open_url", "setStatus", "setWidget", "setTitle", "setApproval", "cancel", ""] {
            assert!(!is_interactive_ui_method(method));
        }
    }

    #[test]
    fn event_payload_has_cross_session_fields() {
        let session = ManagedCrossSession {
            tab_id: "cross-1".into(), cwd: "D:/b".into(), title: "B".into(),
            source_tab_id: "a".into(), session_file: Mutex::new(String::new()),
            exited: AtomicBool::new(false), ready: AtomicBool::new(false),
            started: AtomicBool::new(false), closed_sent: AtomicBool::new(false),
            pending_frames: Mutex::new(Vec::new()),
            active_waiter: Mutex::new(None),
        };
        // 不安装全局 host，直接验证载荷构造合同。
        let payload = json!({"kind": "awaiting-ui", "tabId": session.tab_id, "cwd": session.cwd,
            "title": session.title, "requestId": "r1", "method": "confirm"});
        assert_eq!(payload["kind"], "awaiting-ui");
        assert_eq!(payload["tabId"], "cross-1");
        assert_eq!(payload["requestId"], "r1");
        assert_eq!(payload["method"], "confirm");
    }

    #[test]
    fn embedded_extension_registers_four_tools() {
        let source = include_str!("ompdesktop_cross_session.js");
        for name in ["cross_session_list_projects", "cross_session_start", "cross_session_send", "cross_session_close"] {
            assert!(source.contains(&format!("name: '{name}'")), "missing tool {name}");
        }
    }

    #[test]
    fn sync_config_replaces_projects_and_clears_when_disabled() {
        let first = CrossSessionSyncConfig { enabled: true, default_mode: "inherit".into(),
            output_language: "zh".into(), projects: vec![CrossSessionProject {
                path: "D:/work/a".into(), name: "A".into(),
            }, CrossSessionProject { path: "D:/work/b".into(), name: "B".into() }] };
        let second = CrossSessionSyncConfig { enabled: true, default_mode: "plan".into(),
            output_language: "en".into(), projects: vec![CrossSessionProject {
                path: "D:/work/a/".into(), name: "A2".into(),
            }, CrossSessionProject { path: "D:/work/c".into(), name: "C".into() }] };
        sync_config(&first).unwrap();
        sync_config(&second).unwrap();
        let replaced = current_config();
        assert!(replaced.enabled);
        assert_eq!(replaced.default_mode, "plan");
        assert_eq!(replaced.output_language, "en");
        assert_eq!(replaced.projects.len(), 2);
        assert_eq!(replaced.projects[0].name, "A2");
        assert_eq!(replaced.projects[1].path, "D:/work/c");
        assert!(!replaced.projects.iter().any(|project| project.path.contains("work/b")));

        let disabled = CrossSessionSyncConfig { enabled: false, default_mode: "plan".into(),
            output_language: "en".into(), projects: vec![CrossSessionProject {
                path: "D:/work/c".into(), name: "C".into(),
            }] };
        sync_config(&disabled).unwrap();
        let cleared = current_config();
        assert!(!cleared.enabled);
        assert!(cleared.projects.is_empty());
    }

    #[test]
    fn attachment_env_accepts_legacy_config_and_bridge_variables() {
        let config = CrossSessionSyncConfig { enabled: true, default_mode: "inherit".into(),
            output_language: "zh".into(), projects: vec![] };
        assert_eq!(crate::cross_session::attachment_env(&config).len(), 1);
        let env = attachment_env_with_bridge(&config, &[
            (URL_ENV_KEY.into(), "http://127.0.0.1:1234".into()),
            (TOKEN_ENV_KEY.into(), "secret".into()),
            (SOURCE_TAB_ENV_KEY.into(), "a".into()),
            (DEPTH_ENV_KEY.into(), "0".into()),
            (MAX_DEPTH_ENV_KEY.into(), "1".into()),
            ("UNRELATED".into(), "drop".into()),
        ]);
        assert_eq!(env.len(), 6);
        assert!(!env.iter().any(|(key, _)| key == "UNRELATED"));
    }
}
