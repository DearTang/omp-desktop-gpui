use indexmap::IndexMap;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use omp_core::agent::{send_agent_line, start_agent_process, AgentObservers, AgentStartOptions};
use omp_core::catalog::SessionMeta;
use omp_core::session_transcript::Transcript;
use serde_json::Value;

use crate::events;

/// 取转录里最后一条非空助手正文，作为闲时任务的「查看结果」输出。
fn last_assistant_text(transcript: &Transcript) -> String {
    transcript
        .messages
        .iter()
        .rev()
        .find(|message| {
            message.role == "assistant"
                && message.tool_name.is_none()
                && !message.text.trim().is_empty()
        })
        .map(|message| message.text.clone())
        .unwrap_or_default()
}

fn session_file_from_state(value: &Value) -> Option<String> {
    let state = value.get("state").unwrap_or(value);
    ["sessionFile", "session_file"]
        .iter()
        .find_map(|key| state.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
}

fn session_id_from_state(value: &Value) -> Option<String> {
    let state = value.get("state").unwrap_or(value);
    state
        .get("sessionId")
        .or_else(|| state.get("session_id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            state
                .get("sessionFile")
                .or_else(|| state.get("session_file"))
                .and_then(Value::as_str)
                .and_then(|path| {
                    std::path::Path::new(path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .and_then(|name| name.rsplit('_').next())
                        .and_then(|name| name.strip_suffix(".jsonl"))
                })
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
}

fn transcript_message_count(messages: &[Value]) -> usize {
    messages
        .iter()
        .map(|raw| {
            raw.get("payload")
                .and_then(|payload| payload.get("messages"))
                .and_then(Value::as_array)
                .map_or(1, Vec::len)
        })
        .sum()
}

/// 取走历史分页响应里的 messages 数组（支持顶层与 data.messages），避免整页深拷贝。
fn take_message_page(payload: &mut Value) -> Option<Vec<Value>> {
    let value = match payload.get_mut("messages") {
        Some(value) => value,
        None => payload.get_mut("data")?.get_mut("messages")?,
    };
    match value.take() {
        Value::Array(items) => Some(items),
        _ => None,
    }
}

fn local_date(now: i64) -> String {
    chrono::DateTime::from_timestamp_millis(now)
        .map(|value| {
            value
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

fn response_succeeded(value: &Value) -> bool {
    value
        .get("ok")
        .or_else(|| value.get("success"))
        .and_then(Value::as_bool)
        == Some(true)
}

fn response_failed(value: &Value) -> bool {
    value.get("ok").and_then(Value::as_bool) == Some(false)
        || value.get("success").and_then(Value::as_bool) == Some(false)
}

fn response_error(value: &Value, fallback: &str) -> String {
    value
        .get("error")
        .and_then(Value::as_str)
        .filter(|error| !error.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

fn history_error_code(value: &Value) -> Option<&str> {
    value
        .get("code")
        .and_then(Value::as_str)
        .or_else(|| {
            value
                .get("error")
                .and_then(|error| error.get("code"))
                .and_then(Value::as_str)
        })
}

/// omp 对 get_messages_page 的忙态回 session_busy（流式/压缩期间都算忙）。
fn is_session_busy_error(value: &Value) -> bool {
    let text = response_error(value, "");
    history_error_code(value) == Some("session_busy")
        || text.contains("session_busy")
        || text.contains("Cannot page messages while the session is changing")
}

/// cursor 过期：旧游标已失效，不能原样退避重试，需从第一页重新分页一次。
fn is_stale_cursor_error(value: &Value) -> bool {
    let text = response_error(value, "");
    history_error_code(value) == Some("stale_cursor")
        || text.contains("stale_cursor")
        || text.contains("RPC message cursor is stale")
}

/// 流式事件发布节流窗口：与界面 `FRAME_BUSY_INTERVAL`（80ms）对齐，避免每帧克隆整份转录。
const PUBLISH_THROTTLE: Duration = Duration::from_millis(80);

/// session_busy 自动重试总预算：长耗时恢复/流式回合最多等待 60 秒，超限后交给手动重试。
const HISTORY_RETRY_BUDGET: Duration = Duration::from_secs(60);
const HISTORY_RETRY_BASE: Duration = Duration::from_millis(500);
const HISTORY_RETRY_MAX_DELAY: Duration = Duration::from_secs(10);
/// 历史分页每页条数：omp get_messages_page 公开上限 256（页字节上限 768 KiB 先于条数生效）。
const HISTORY_PAGE_LIMIT: usize = 256;

fn prompt_texts(payload: &Value, keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for key in keys {
        let Some(items) = payload.get(*key).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let text = match item {
                Value::String(text) => text.clone(),
                Value::Object(object) => object
                    .get("message")
                    .or_else(|| object.get("text"))
                    .or_else(|| object.get("content"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                _ => String::new(),
            };
            if !text.trim().is_empty() {
                out.push(text);
            }
        }
    }
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct PromptImage {
    #[serde(rename = "type")]
    pub kind: &'static str,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub data: String,
}

#[derive(Clone, Debug)]
pub enum Command {
    Open {
        task_id: String,
        cwd: String,
        resume: String,
        /// 用 `--restore` 恢复（继续上次中断的轮次）；false 时走 `--resume`。
        restore: bool,
        approval_mode: Option<String>,
        run_id: Option<String>,
        lean: bool,
        /// 启动时要用的模型选择（用户在该会话/欢迎页选过的模型）；None 时回退缓存与磁盘会话模型。
        model: Option<String>,
        /// 恢复已有会话时随行的磁盘模型（来自会话列表，避免 actor 再全量查索引）。
        resume_model: Option<String>,
    },
    Prompt {
        task_id: String,
        message: String,
        model: Option<String>,
        thinking: Option<String>,
        images: Vec<PromptImage>,
        steer: bool,
    },
    /// 中止当前回合并紧接着发送新消息（队列「立即执行」）。
    AbortAndPrompt {
        task_id: String,
        message: String,
        images: Vec<PromptImage>,
    },
    /// 中止当前回合，把引擎里排队的消息恢复给界面（不杀会话进程）。
    Stop {
        task_id: String,
    },
    /// 关闭会话：结束会话进程并清理本地状态。
    Shutdown {
        task_id: String,
    },
    Rename {
        task_id: String,
        name: String,
    },
    Refresh {
        task_id: String,
    },
    /// 重新加载当前会话历史：full=true 全量（查看完整会话），full=false 失败重试。
    ReloadHistory {
        task_id: String,
        full: bool,
    },
    LoadCatalog,
    /// 后台全量扫描会话目录并写回索引；启动时先读索引出首屏，再靠它补齐最新会话。
    RescanCatalog,
    RespondUi {
        task_id: String,
        request_id: String,
        fields: Value,
    },
    CancelUi {
        task_id: String,
        request_id: String,
    },
    SetMode {
        task_id: String,
        mode: String,
    },
    /// 引擎计划模式开关：直接向引擎发 `/plan on|off`，不占本地队列与发送记录。
    SetPlanMode {
        task_id: String,
        enabled: bool,
    },
    SetFastMode {
        task_id: String,
        enabled: bool,
    },
    SetSlowMode {
        task_id: String,
        enabled: bool,
    },
    SyncReliability {
        settings: crate::settings::reliability::ReliabilitySettings,
        autoswitch: crate::settings::reliability::AutoSwitchData,
    },
    RecordModelChoice(String),
    RunAutoSwitch(String),
    Goal {
        task_id: String,
        op: String,
    },
    SetModel {
        task_id: String,
        selector: String,
        thinking: Option<String>,
    },
    SetThinking {
        task_id: String,
        level: String,
    },
    /// 面板专用的通用 RPC 桥：发任意命令，结果经 `Update::RpcResult` 带 `tag` 回到界面。
    Rpc {
        task_id: String,
        command: String,
        params: Value,
        tag: String,
    },
    /// 事件唤醒：让 actor 及时处理已到达的引擎帧；不改变状态。
    Wake,
}

impl Command {
    /// 命令作用的任务 id（没有会话维度的命令返回 None）。
    fn task_id(&self) -> Option<&str> {
        match self {
            Command::Open { task_id, .. }
            | Command::Prompt { task_id, .. }
            | Command::AbortAndPrompt { task_id, .. }
            | Command::Stop { task_id }
            | Command::Shutdown { task_id }
            | Command::Rename { task_id, .. }
            | Command::Refresh { task_id }
            | Command::ReloadHistory { task_id, .. }
            | Command::RespondUi { task_id, .. }
            | Command::CancelUi { task_id, .. }
            | Command::SetMode { task_id, .. }
            | Command::SetPlanMode { task_id, .. }
            | Command::SetFastMode { task_id, .. }
            | Command::SetSlowMode { task_id, .. }
            | Command::Goal { task_id, .. }
            | Command::SetModel { task_id, .. }
            | Command::SetThinking { task_id, .. }
            | Command::Rpc { task_id, .. } => Some(task_id),
            Command::LoadCatalog
            | Command::RescanCatalog
            | Command::SyncReliability { .. }
            | Command::RecordModelChoice(_)
            | Command::RunAutoSwitch(_)
            | Command::Wake => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Update {
    Transcript {
        task_id: String,
        transcript: Transcript,
    },
    QueueRestored {
        task_id: String,
        steering: Vec<String>,
        follow_up: Vec<String>,
    },
    RunState {
        task_id: String,
        running: bool,
        error: Option<String>,
    },
    TurnFinished {
        task_id: String,
    },
    Sessions(Vec<SessionMeta>),
    Closed {
        task_id: String,
    },
    /// 会话进程存活态变化：只用于侧栏三档徽标的存活过滤。
    SessionAlive {
        task_id: String,
        alive: bool,
    },
    Approval {
        task_id: String,
        request: Value,
        received_at_ms: i64,
    },
    /// 引擎侧撤销了一个待确认请求（扩展 UI 请求超时或被取消）：界面据此收起对应弹窗。
    ApprovalCancelled {
        task_id: String,
        request_id: String,
    },
    SessionCreated {
        task_id: String,
        session: SessionMeta,
    },
    WorktreeOwners(IndexMap<String, String>),
    Models {
        task_id: String,
        models: Vec<(String, String)>,
        thinking: HashMap<String, Vec<String>>,
    },
    DefaultModelChanged(String),
    /// 引擎确认的模型切换（自动切换、故障恢复、用户切换回执）：界面据此更新该会话的模型选择。
    ModelSwitched {
        task_id: String,
        selector: String,
    },
    FastMode {
        task_id: String,
        enabled: bool,
        supported: bool,
        error: Option<String>,
    },
    SlowMode {
        task_id: String,
        enabled: bool,
        supported: bool,
        scope: String,
        error: Option<String>,
    },
    ManagementChanged,
    ReliabilityNotice {
        task_id: String,
        text: String,
    },
    RpcResult {
        task_id: String,
        command: String,
        tag: String,
        result: Result<Value, String>,
    },
    /// 面板关心的推送帧（侧问、子智能体），原样转发给界面层。
    Frame {
        task_id: String,
        frame: Value,
    },
    Goal {
        task_id: String,
        state: Value,
    },
    /// RPC 初始化诊断：协商到的协议版本与降级项（诊断抽屉展示）。
    RpcDiagnostics {
        protocol_version: Option<u64>,
        degraded: Vec<String>,
    },
    ExtensionWidget {
        task_id: String,
        widget: Value,
    },
    /// 扩展 `setStatus` 单行状态请求，原样转发给界面层入账。
    ExtensionStatus {
        task_id: String,
        request: Value,
    },
    /// 扩展 `notify` 提示：只出 info 级提示，不计入失败横幅。
    ExtensionNotice {
        task_id: String,
        text: String,
    },
    /// 跨会话会话启动：需要把远端会话镜像进本地侧栏。
    CrossSessionStarted {
        event: omp_core::cross_session::CrossSessionEvent,
    },
    /// 跨会话等待界面确认：通知并允许打开会话。
    CrossSessionAwaitingUi {
        event: omp_core::cross_session::CrossSessionEvent,
    },
    /// 远程会话进程退出：保留会话条目与历史，标记连接丢失供告警条展示。
    ConnectionLost {
        task_id: String,
    },
    /// 退出回退结果：界面更新会话列表模型并记录一次回退标记。
    SessionFallback {
        task_id: String,
        kind: String,
        model: Option<String>,
        resume: bool,
        text: String,
    },
    /// 自动恢复判定需要重启会话：界面执行关闭后按原会话恢复。
    RecoveryRestart {
        task_id: String,
    },
}

#[derive(Clone, Debug)]
pub struct PendingApproval {
    pub task_id: String,
    pub request: Value,
    pub received_at_ms: i64,
}


struct DeferredPrompt {
    task_id: String,
    payload: Value,
    thinking: Option<String>,
}

struct RecoveryRequest {
    tab_id: String,
    kind: crate::reliability::TurnStallKind,
    had_response: bool,
    attempt: u32,
    deadline: Instant,
}

struct PendingRequest {
    tab_id: String,
    command: String,
    deadline: Instant,
}

struct PendingGoal {
    payload: Value,
    path: std::path::PathBuf,
    request_id: Option<String>,
}

struct Actor {
    dirs: omp_core::host::AppDirs,
    commands: Receiver<Command>,
    updates: Sender<Update>,
    transcripts: HashMap<String, Transcript>,
    tabs: HashMap<String, String>,
    identities: HashMap<String, String>,
    workspaces: HashMap<String, String>,
    running: HashMap<String, bool>,
    active_turns: HashSet<String>,
    pending: HashMap<String, PendingRequest>,
    ready_started: HashMap<String, Instant>,
    restored: HashSet<String>,
    approvals: HashMap<String, PendingApproval>,
    ready_tabs: HashSet<String>,
    management_runs: HashMap<String, String>,
    session_modes: HashMap<String, String>,
    queued_history: HashSet<String>,
    cross_sessions: HashSet<String>,
    cross_session_closed: HashSet<String>,
    cross_session_frames: HashMap<String, Vec<String>>,
    history_waiters: HashMap<String, Vec<(String, Value)>>,
    history_done: HashSet<String>,
    history_cursors: HashMap<String, Option<String>>,
    /// 已见过的历史分页游标：防止引擎返回重复/循环 cursor 时无限翻页。
    history_seen_cursors: HashMap<String, HashSet<String>>,
    expecting_history: HashSet<String>,
    history_loaded: HashMap<String, u32>,
    history_total: HashMap<String, u32>,
    history_full: HashSet<String>,
    /// 历史分页瞬时错误的退避重试：下次重试时间、已重试次数与 60 秒预算起点。
    history_retry_due: HashMap<String, Instant>,
    history_retry_counts: HashMap<String, u32>,
    history_retry_started: HashMap<String, Instant>,
    /// 本次历史加载是否已因 stale_cursor 从第一页重启过一次。
    history_stale_reset: HashSet<String>,
    /// 攒页缓冲：分页期间先收页，末页一次性恢复（避免每页重建整份转录与界面行模型）。
    history_pages: HashMap<String, Vec<Value>>,
    /// 攒页已提前提交（实时帧到达触发 flush），后续页退回逐页追加。
    history_flushed: HashSet<String>,
    model_options: HashMap<String, Vec<(String, String)>>,
    pending_fast_mode: HashMap<String, (String, bool)>,
    fast_mode_latest: HashMap<String, String>,
    pending_slow_mode: HashMap<String, (String, bool)>,
    slow_mode_latest: HashMap<String, String>,
    after_response: HashMap<String, DeferredPrompt>,
    lean_tabs: HashSet<String>,
    pending_goals: HashMap<String, PendingGoal>,
    goal_states: HashMap<String, Value>,
    reliability: crate::settings::reliability::ReliabilitySettings,
    autoswitch: crate::settings::reliability::AutoSwitchData,
    retry_states: HashMap<String, crate::reliability::RetryState>,
    /// 桌面层接管中的引擎重试（auto_retry_start 起、auto_retry_end/agent_start 止）。
    retry_takeover: HashSet<String>,
    /// 切模型时中止了等待中的重试：set_model 应答成功后用新模型补发一次 /retry。
    retry_after_switch: HashSet<String>,
    /// 安装 / 运行时修复引导已展示记录（每进程生命周期一次）。
    exit_guides: crate::session_exit_reason::ExitGuideState,
    /// 退出回退每类只触发一次。
    fallback_fired: HashMap<String, std::collections::BTreeSet<crate::session_exit_reason::SessionFallback>>,
    /// 每个模型的 max_tokens 自动修复次数。
    max_tokens_repairs: HashMap<String, u32>,
    /// 发 /retry 后等待回合启动的截止时间与预算快照。
    nudge_deadlines: HashMap<String, (u64, u32, Option<i64>)>,
    /// 活跃回合活动记录（自动恢复判定）。
    turn_activities: HashMap<String, crate::reliability::TurnActivity>,
    /// 自动恢复尝试次数。
    recovery_attempts: HashMap<String, u32>,
    /// 正在等待中止队列应答的恢复请求：request_id → 上下文。
    recovery_requests: HashMap<String, RecoveryRequest>,
    /// 重启恢复完成后待补发「继续」的标签。
    recovery_continue: HashSet<String>,
    /// 最近一次恢复检查时间。
    last_recovery_check: i64,
    session_models: HashMap<String, String>,
    selected_models: HashMap<String, String>,
    model_choice_stats: std::collections::BTreeMap<String, (u64, i64)>,
    pending_health: HashMap<String, (String, String)>,
    pending_model_switch: HashMap<String, (String, Option<String>, bool, String)>,
    restoring_models: HashSet<String>,
    health_receivers: Vec<
        Receiver<(
            String,
            Result<omp_core::model_health::ModelHealthResult, String>,
        )>,
    >,
    /// 通用 RPC 的在途请求：请求 id → (tab_id, command, tag)。
    rpc_waiters: HashMap<String, (String, String, String)>,
    /// 已落盘计划：task_id → (计划文件名键, 正文)。
    saved_plans: HashMap<String, (String, String)>,
    /// 恢复历史完成后需要注入计划提示的会话。
    resume_plan_tabs: HashSet<String>,
    /// 各会话 `negotiate_protocol` 成功协商到的协议版本。
    protocol_versions: HashMap<String, u64>,
    /// 各会话 RPC 初始化失败降级项（command 失败：原因）。
    init_degraded: HashMap<String, Vec<String>>,
    last_autoswitch_tick: i64,
    autoswitch_started: bool,
    /// 最近一次已经回填给界面的命令失败：(task_id, error)。
    /// 用来避免同一失败被推送两次（handle 内部已回填时 run 不再重复回填）。
    last_failure: Option<(String, String)>,
    /// 待发布的 tab：流式事件高频到达时按 PUBLISH_THROTTLE 合并发布。
    dirty_publish: HashSet<String>,
    /// 每个 tab 最近一次 publish 的时刻。
    last_publish_at: HashMap<String, Instant>,
    /// 事件唤醒去重标志：命令通道里已有一条未消费的 Wake。
    wake_pending: Arc<std::sync::atomic::AtomicBool>,
    /// 计划文本扫描缓存：tab → (消息签名, 上次扫描结果)。
    plan_cache: HashMap<String, (PlanScanSignature, String)>,
}

/// 计划扫描缓存签名：消息条数、尾消息身份、流式状态与文本长度。
/// 流式中的尾消息文本持续增长但 `incomplete` 会跳过该轮，签名忽略其长度避免每帧重扫。
#[derive(Clone, PartialEq, Eq)]
struct PlanScanSignature {
    len: usize,
    last_id: String,
    streaming: bool,
    completed_at: Option<i64>,
    text_len: usize,
}

impl PlanScanSignature {
    fn from(transcript: &Transcript) -> Self {
        let last = transcript.messages.last();
        let streaming = last.is_some_and(|message| message.streaming);
        Self {
            len: transcript.messages.len(),
            last_id: last.map(|message| message.id.clone()).unwrap_or_default(),
            streaming,
            completed_at: last.and_then(|message| message.completed_at),
            text_len: if streaming {
                0
            } else {
                last.map(|message| message.text.len()).unwrap_or(0)
            },
        }
    }
}

impl Actor {
    fn new(
        dirs: omp_core::host::AppDirs,
        commands: Receiver<Command>,
        updates: Sender<Update>,
        wake_pending: Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            dirs: dirs.clone(),
            commands,
            updates,
            transcripts: HashMap::new(),
            tabs: HashMap::new(),
            identities: HashMap::new(),
            workspaces: HashMap::new(),
            running: HashMap::new(),
            active_turns: HashSet::new(),
            pending: HashMap::new(),
            ready_started: HashMap::new(),
            goal_states: HashMap::new(),
            restored: HashSet::new(),
            approvals: HashMap::new(),
            ready_tabs: HashSet::new(),
            management_runs: HashMap::new(),
            session_modes: HashMap::new(),
            queued_history: HashSet::new(),
            cross_sessions: HashSet::new(),
            cross_session_closed: HashSet::new(),
            cross_session_frames: HashMap::new(),
            history_waiters: HashMap::new(),
            history_done: HashSet::new(),
            history_cursors: HashMap::new(),
            history_seen_cursors: HashMap::new(),
            expecting_history: HashSet::new(),
            history_loaded: HashMap::new(),
            history_total: HashMap::new(),
            history_full: HashSet::new(),
            history_retry_due: HashMap::new(),
            history_retry_counts: HashMap::new(),
            history_retry_started: HashMap::new(),
            history_stale_reset: HashSet::new(),
            history_pages: HashMap::new(),
            history_flushed: HashSet::new(),
            model_options: HashMap::new(),
            pending_fast_mode: HashMap::new(),
            fast_mode_latest: HashMap::new(),
            pending_slow_mode: HashMap::new(),
            slow_mode_latest: HashMap::new(),
            after_response: HashMap::new(),
            lean_tabs: HashSet::new(),
            pending_goals: HashMap::new(),
            reliability: crate::settings::store::load(&dirs)
                .map(|values| values.reliability.clone())
                .unwrap_or_default(),
            autoswitch: crate::settings::store::load_autoswitch(&dirs).unwrap_or_default(),
            retry_states: HashMap::new(),
            retry_takeover: HashSet::new(),
            retry_after_switch: HashSet::new(),
            exit_guides: crate::session_exit_reason::ExitGuideState::default(),
            fallback_fired: HashMap::new(),
            max_tokens_repairs: HashMap::new(),
            nudge_deadlines: HashMap::new(),
            turn_activities: HashMap::new(),
            recovery_attempts: HashMap::new(),
            recovery_requests: HashMap::new(),
            recovery_continue: HashSet::new(),
            last_recovery_check: 0,
            session_models: HashMap::new(),
            selected_models: HashMap::new(),
            model_choice_stats: crate::settings::store::load(&dirs)
                .map(|values| values.reliability.model_choice_stats)
                .unwrap_or_default(),
            pending_health: HashMap::new(),
            pending_model_switch: HashMap::new(),
            restoring_models: HashSet::new(),
            health_receivers: Vec::new(),
            rpc_waiters: HashMap::new(),
            saved_plans: HashMap::new(),
            resume_plan_tabs: HashSet::new(),
            protocol_versions: HashMap::new(),
            init_degraded: HashMap::new(),
            last_autoswitch_tick: 0,
            autoswitch_started: false,
            last_failure: None,
            dirty_publish: HashSet::new(),
            last_publish_at: HashMap::new(),
            wake_pending,
            plan_cache: HashMap::new(),
        }
    }

    fn run(mut self) {
        loop {
            self.tick_reliability();
            self.expire_requests();
            self.expire_ready_tabs();
            self.tick_history_retries();
            self.flush_due_publishes();
            let timeout = self.next_command_timeout();
            match self.commands.recv_timeout(timeout) {
                Ok(command) => {
                    let task_id = command.task_id().map(str::to_owned);
                    // 清掉上一条命令的失败标记：本轮 handle 是否已回填只看这一次。
                    self.last_failure = None;
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        self.handle(command)
                    }));
                    match result {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            log::warn!("会话命令失败：{error}");
                            // 命令失败必须让界面看见：否则发送态残留在界面上，
                            // 会话被永久判忙，后续输入全进队列，看起来像界面卡死。
                            if self.last_failure.is_none() {
                                self.report_failure(task_id.as_deref(), &error);
                            }
                        }
                        Err(_) => {
                            log::error!("会话命令处理发生 panic，已隔离并继续运行");
                            self.report_failure(task_id.as_deref(), "会话后台处理异常，已恢复运行");
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.drain_events();
            self.flush_due_publishes();
        }
    }

    /// 命令失败时把错误回填给界面：界面靠 RunState 清理发送态并还原草稿。
    ///
    /// 不这么做的话，界面仍以为提示词已发出去：`sent_prompts` 非空 → 会话恒忙 →
    /// 后续输入只进队列，用户看到的就是「输入没反应、界面卡死」。
    fn report_failure(&mut self, task_id: Option<&str>, error: &str) {
        let Some(task_id) = task_id else {
            // 没有会话维度的失败：全局提示即可。
            let _ = self.updates.send(Update::ReliabilityNotice {
                task_id: String::new(),
                text: error.to_owned(),
            });
            return;
        };
        self.set_error(task_id, error.to_owned());
        self.set_run_state(task_id, false, Some(error.to_owned()));
        self.finish_management_run(task_id, false, error);
    }

    fn drain_events(&mut self) {
        let mut completed = Vec::new();
        self.health_receivers
            .retain(|receiver| match receiver.try_recv() {
                Ok((request_id, result)) => {
                    completed.push((request_id, result));
                    false
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => true,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
            });
        for (request_id, result) in completed {
            if let Some((tab_id, original)) = self.pending_health.remove(&request_id) {
                match result {
                    Ok(result) if result.ok => {
                        if self.running.get(&tab_id).copied().unwrap_or(false) {
                            let _ = self.send(&tab_id, "abort", serde_json::json!({}));
                            let _ = self.send(&tab_id, "abort_retry", serde_json::json!({}));
                            self.restoring_models.insert(tab_id.clone());
                            self.retry_states.remove(&tab_id);
                            self.notice(
                                &tab_id,
                                &format!("原模型 {original} 已恢复，正在中断当前回合并切回"),
                            );
                        } else if let Err(error) =
                            self.switch_model(&tab_id, &original, Some(original.clone()), true)
                        {
                            self.notice(&tab_id, &format!("恢复原模型失败：{error}"));
                        } else {
                            self.notice(&tab_id, &format!("原模型 {original} 已恢复，正在切回"));
                        }
                    }
                    Ok(result) => {
                        self.notice(
                            &tab_id,
                            &format!("原模型 {original} 暂不可用：{}", result.message),
                        );
                        if let Some(state) = self.retry_states.get_mut(&tab_id) {
                            state.schedule_recovery(
                                &original,
                                crate::workbench::now_ms(),
                                &self.reliability,
                            );
                        }
                    }
                    Err(error) => {
                        self.notice(&tab_id, &format!("原模型探测失败：{error}"));
                        if let Some(state) = self.retry_states.get_mut(&tab_id) {
                            state.schedule_recovery(
                                &original,
                                crate::workbench::now_ms(),
                                &self.reliability,
                            );
                        }
                    }
                }
            }
        }
        for event in events::drain() {
            self.apply_event(event);
        }
    }

    fn cancel_user_task(&mut self, task_id: &str) {
        let Some(tab_id) = self.tab_id(task_id) else {
            return;
        };
        self.retry_states
            .entry(tab_id.clone())
            .or_default()
            .new_turn();
        self.restoring_models.remove(&tab_id);
    }

    /// 切模型时中止等待中的重试（引擎退避或桌面层待发 /retry）：返回是否取消了重试。
    fn cancel_retry_on_model_switch(&mut self, tab_id: &str) -> bool {
        let transcript = self.transcripts.get(tab_id);
        let engine_retrying = transcript.is_some_and(|transcript| {
            transcript.retrying || transcript.retry_deadline.is_some() || transcript.retry_in_flight
        });
        let retry_in_flight = transcript.is_some_and(|transcript| transcript.retry_in_flight);
        let desktop_retrying = self.retry_takeover.contains(tab_id)
            || self
                .retry_states
                .get(tab_id)
                .is_some_and(|state| state.pending_retry.is_some());
        if !engine_retrying && !desktop_retrying {
            return false;
        }
        let _ = self.send(tab_id, "abort_retry", serde_json::json!({}));
        if retry_in_flight {
            // 重试请求在途或重试回合生成中：先中断当前回合，再由新模型重发 /retry。
            let _ = self.send(tab_id, "abort", serde_json::json!({}));
        }
        self.retry_takeover.remove(tab_id);
        self.nudge_deadlines.remove(tab_id);
        if let Some(state) = self.retry_states.get_mut(tab_id) {
            state.model_switched();
        }
        if let Some(transcript) = self.transcripts.get_mut(tab_id) {
            transcript.clear_retry();
        }
        self.defer_publish(tab_id);
        true
    }

    fn tick_reliability(&mut self) {
        let now = crate::workbench::now_ms();
        let tabs = self.tabs.keys().cloned().collect::<Vec<_>>();
        for tab_id in tabs {
            let settings = self.reliability.clone();
            let running = self.running.get(&tab_id).copied().unwrap_or(false);
            let state = self.retry_states.entry(tab_id.clone()).or_default();
            let actions = state.tick(now, running, &settings);
            for action in actions {
                self.apply_reliability_action(&tab_id, action);
            }
        }
        self.check_nudge_deadlines(now);
        if now - self.last_recovery_check >= crate::reliability::RECOVERY_CHECK_INTERVAL_MS as i64 {
            self.last_recovery_check = now;
            self.check_turn_recovery(now);
        }
        self.expire_recovery_requests();
        if now - self.last_autoswitch_tick >= 1000 {
            self.last_autoswitch_tick = now;
            self.tick_autoswitch(now);
        }
    }

    fn apply_reliability_action(
        &mut self,
        tab_id: &str,
        action: crate::reliability::ReliabilityAction,
    ) {
        use crate::reliability::ReliabilityAction;
        match action {
            ReliabilityAction::RetryNow => {
                if let Some(transcript) = self.transcripts.get_mut(tab_id) {
                    transcript.set_retry_in_flight(true);
                    self.publish(tab_id);
                }
                let _ = self.send(
                    tab_id,
                    "prompt",
                    serde_json::json!({"message": "/retry", "streamingBehavior": "followUp"}),
                );
                let (attempts, handled) = self
                    .retry_states
                    .get(tab_id)
                    .map(|state| (state.attempts, state.handled_failure_at))
                    .unwrap_or((0, None));
                self.nudge_deadlines.insert(
                    tab_id.to_string(),
                    (
                        crate::workbench::now_ms().max(0) as u64
                            + crate::reliability::TURN_START_TIMEOUT_MS,
                        attempts,
                        handled,
                    ),
                );
            }
            ReliabilityAction::NudgeEmptyTurn { .. } => {
                let _ = self.send(
                    tab_id,
                    "prompt",
                    serde_json::json!({"message": "继续", "streamingBehavior": "followUp"}),
                );
                self.notice(
                    tab_id,
                    &crate::reliability::empty_turn_resume(1, crate::reliability::EMPTY_TURN_RESUME_LIMIT),
                );
            }
            ReliabilityAction::SwitchModel { selector } => {
                let recovery = (self.reliability.model_fallback_enabled
                    && self.reliability.auto_retry_recover_original
                    && !self.current_model(tab_id).is_empty())
                .then(|| self.current_model(tab_id));
                if let Err(error) = self.switch_model(tab_id, &selector, recovery, false) {
                    self.notice(tab_id, &crate::reliability::auto_retry_fallback_failed(&error));
                }
            }
            ReliabilityAction::ProbeRecovery { original } => {
                let dirs = self.dirs.clone();
                let tab_id = tab_id.to_string();
                let request_id = format!("gpui-health-{}", next_id());
                let (sender, receiver) = mpsc::channel();
                self.health_receivers.push(receiver);
                self.pending_health
                    .insert(request_id.clone(), (tab_id, original.clone()));
                std::thread::spawn(move || {
                    let agent_dir = dirs.omp_dir().unwrap_or_default();
                    let result =
                        omp_core::model_health::probe_model_health_blocking(&agent_dir, &original);
                    let _ = sender.send((request_id, result));
                });
            }
            ReliabilityAction::Notice { text } => self.notice(tab_id, &text),
            ReliabilityAction::ScheduleRetry
            | ReliabilityAction::ScheduleRecovery
            | ReliabilityAction::CancelRetry => {}
        }
    }

    /// 超时未等到回合启动（agent_start）：改发一次「继续」，同一预算快照只触发一次。
    fn check_nudge_deadlines(&mut self, now: i64) {
        let now = now.max(0) as u64;
        let due = self
            .nudge_deadlines
            .iter()
            .filter_map(|(tab_id, (deadline, attempts, handled))| {
                (now >= *deadline).then(|| (tab_id.clone(), *attempts, *handled))
            })
            .collect::<Vec<_>>();
        for (tab_id, attempts, handled) in due {
            self.nudge_deadlines.remove(&tab_id);
            if !self.running.get(&tab_id).copied().unwrap_or(false)
                || self.active_turns.contains(&tab_id)
                || !self.tabs.contains_key(&tab_id)
            {
                continue;
            }
            let same = self.retry_states.get(&tab_id).is_some_and(|state| {
                state.attempts == attempts && state.handled_failure_at == handled
            });
            if !same {
                continue;
            }
            let _ = self.send(
                &tab_id,
                "prompt",
                serde_json::json!({
                    "message": crate::reliability::recovery_continue_prompt(),
                    "streamingBehavior": "followUp"
                }),
            );
            if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                transcript.awaiting_response = false;
                transcript.push_system_line(
                    "retry",
                    crate::reliability::retry_not_started_fallback_text(),
                );
                self.publish(&tab_id);
            }
        }
    }

    /// 自动恢复定时检查：首响应超时或回合停滞时发起中止恢复（每会话最多 MAX_RECOVERY_ATTEMPTS 次）。
    fn check_turn_recovery(&mut self, now: i64) {
        let now = now.max(0) as u64;
        let tabs = self.tabs.keys().cloned().collect::<Vec<_>>();
        for tab_id in tabs {
            if !self.running.get(&tab_id).copied().unwrap_or(false) {
                continue;
            }
            let Some(transcript) = self.transcripts.get(&tab_id) else {
                continue;
            };
            if transcript.recovery_phase.as_deref() == Some("recovering") {
                continue;
            }
            let attempts = self.recovery_attempts.get(&tab_id).copied().unwrap_or(0);
            let activity = self
                .turn_activities
                .get(&tab_id)
                .cloned()
                .unwrap_or_default();
            let recent_aux = (transcript.advisor_catchup
                || transcript.background_jobs > 0
                || transcript.has_pending_async_work == Some(true))
                && activity.last_progress_at > 0
                && now.saturating_sub(activity.last_progress_at)
                    < crate::reliability::TURN_STALL_TIMEOUT_MS;
            let input = crate::reliability::TurnStallInput {
                attempts,
                exited: false,
                streaming: transcript.busy,
                awaiting_response: transcript.awaiting_response,
                retrying: transcript.retrying,
                compacting: transcript.compacting,
                recent_aux_activity: recent_aux,
            };
            let Some(kind) = crate::reliability::diagnose_turn_stall(&activity, input, now)
            else {
                continue;
            };
            let attempt = attempts + 1;
            self.recovery_attempts.insert(tab_id.clone(), attempt);
            let kind_text = match kind {
                crate::reliability::TurnStallKind::FirstResponse => "长时间未开始回应",
                crate::reliability::TurnStallKind::Streaming => "长时间无进展",
            };
            let started = crate::reliability::auto_recovery_started(
                kind_text,
                attempt,
                crate::reliability::MAX_RECOVERY_ATTEMPTS,
            );
            let had_response = activity.responded;
            if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                transcript.set_recovery_phase(Some("recovering"));
                transcript.push_system_line("recovery", started);
                self.publish(&tab_id);
            }
            self.notice(
                &tab_id,
                &crate::reliability::auto_recovery_in_progress(attempt),
            );
            match self.send_request(
                &tab_id,
                "abort_and_restore_queue",
                serde_json::json!({
                    "timeoutMs": crate::reliability::RECOVERY_ABORT_TIMEOUT_MS,
                    "preserveRecovery": true
                }),
            ) {
                Ok(request_id) => {
                    self.recovery_requests.insert(
                        request_id,
                        RecoveryRequest {
                            tab_id,
                            kind,
                            had_response,
                            attempt,
                            deadline: Instant::now()
                                + Duration::from_millis(
                                    crate::reliability::RECOVERY_ABORT_TIMEOUT_MS,
                                ),
                        },
                    );
                }
                Err(_) => self.finish_recovery_restart(&tab_id),
            }
        }
    }

    /// 中止请求超时未应答：按重启路径恢复，避免卡在 recovering 阶段。
    fn expire_recovery_requests(&mut self) {
        let now = Instant::now();
        let expired = self
            .recovery_requests
            .iter()
            .filter_map(|(id, request)| (now >= request.deadline).then(|| (id.clone(), request.tab_id.clone())))
            .collect::<Vec<_>>();
        for (id, tab_id) in expired {
            self.recovery_requests.remove(&id);
            self.finish_recovery_restart(&tab_id);
        }
    }

    fn finish_recovery_continue(&mut self, recovery: &RecoveryRequest) {
        let tab_id = recovery.tab_id.clone();
        let _ = self.send(
            &tab_id,
            "prompt",
            serde_json::json!({
                "message": crate::reliability::recovery_continue_prompt(),
                "streamingBehavior": "followUp"
            }),
        );
        self.mark_recovery_done(&tab_id);
    }

    fn finish_recovery_restart(&mut self, tab_id: &str) {
        let task_id = self
            .identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.to_string());
        // 重启后 Workbench 以真实 id 重开会话，继续指令挂在真实 id 上才能被 ready 事件命中。
        self.recovery_continue.insert(task_id.clone());
        let _ = self.updates.send(Update::RecoveryRestart { task_id });
        self.mark_recovery_done(tab_id);
    }

    fn mark_recovery_done(&mut self, tab_id: &str) {
        self.recovery_attempts.insert(tab_id.to_string(), 0);
        let text = crate::reliability::auto_recovery_done_text();
        if let Some(transcript) = self.transcripts.get_mut(tab_id) {
            transcript.set_recovery_phase(Some("idle"));
            transcript.push_system_line("recovery", text);
            self.publish(tab_id);
        }
        self.notice(tab_id, text);
    }

    /// 失败详情带上游 max_tokens 上限时，按 98% 上限修正模型配置并回执（不重启会话）。
    fn maybe_repair_max_tokens(&mut self, tab_id: &str, error_text: &str, selector: &str) {
        let Some(ceiling) = crate::reliability::parse_max_tokens_ceiling(error_text) else {
            return;
        };
        let Some((provider_hint, model_id)) = crate::reliability::split_selector(selector) else {
            return;
        };
        let applied = crate::reliability::repair_value_for(ceiling);
        if applied == 0 || self.max_tokens_repairs.get(selector).copied().unwrap_or(0) > 0 {
            return;
        }
        let Ok(providers) = omp_core::model_catalog::load_providers(&self.dirs) else {
            return;
        };
        let candidates = providers
            .iter()
            .filter(|provider| provider_hint.is_empty() || provider.id == provider_hint)
            .filter(|provider| provider.models.iter().any(|model| model.id == model_id))
            .collect::<Vec<_>>();
        if candidates.len() != 1 {
            return;
        }
        let mut provider = candidates[0].clone();
        let display = provider.alias.clone();
        let Some(model) = provider
            .models
            .iter_mut()
            .find(|model| model.id == model_id)
        else {
            return;
        };
        if !crate::reliability::should_repair_max_tokens(model.max_tokens, ceiling) {
            return;
        }
        model.max_tokens = applied;
        let label = if !display.trim().is_empty() {
            display
        } else {
            selector.to_string()
        };
        if crate::control::execute_data(
            &self.dirs,
            "models.providers.save",
            &serde_json::json!({ "provider": provider }),
            "",
        )
        .is_err()
        {
            return;
        }
        *self
            .max_tokens_repairs
            .entry(selector.to_string())
            .or_default() += 1;
        let line = crate::reliability::max_tokens_repaired_text(&label, applied);
        if let Some(transcript) = self.transcripts.get_mut(tab_id) {
            transcript.push_system_line("max-tokens", line);
            self.publish(tab_id);
        }
        self.notice(
            tab_id,
            &crate::reliability::max_tokens_repaired_toast(applied),
        );
    }

    fn notice(&self, tab_id: &str, text: &str) {
        let _ = self.updates.send(Update::ReliabilityNotice {
            task_id: self
                .identities
                .get(tab_id)
                .cloned()
                .unwrap_or_else(|| tab_id.into()),
            text: text.into(),
        });
    }

    /// 记录一条 RPC 初始化降级项并推给诊断抽屉（同一项不重复记）。
    fn record_init_degraded(&mut self, tab_id: &str, item: &str) {
        let entry = self.init_degraded.entry(tab_id.to_owned()).or_default();
        if !entry.iter().any(|existing| existing == item) {
            entry.push(item.to_owned());
        }
        self.emit_rpc_diagnostics();
    }

    fn emit_rpc_diagnostics(&self) {
        let mut degraded: Vec<String> = Vec::new();
        for items in self.init_degraded.values() {
            for item in items {
                if !degraded.contains(item) {
                    degraded.push(item.clone());
                }
            }
        }
        let _ = self.updates.send(Update::RpcDiagnostics {
            protocol_version: self.protocol_versions.values().next().copied(),
            degraded,
        });
    }

    fn switch_model(
        &mut self,
        tab_id: &str,
        selector: &str,
        recovery: Option<String>,
        restoring: bool,
    ) -> Result<(), String> {
        let (provider, model_id) = selector
            .split_once('/')
            .ok_or_else(|| format!("模型选择器必须为 provider/id：{selector}"))?;
        let request_id = self.send_request(
            tab_id,
            "set_model",
            serde_json::json!({"provider": provider, "modelId": model_id}),
        )?;
        self.pending_model_switch
            .insert(request_id, (tab_id.into(), recovery, restoring, selector.to_string()));
        Ok(())
    }

    fn model_candidates(&self, tab_id: &str) -> Vec<crate::reliability::FallbackCandidate> {
        self.model_options
            .get(tab_id)
            .map(|models| {
                models
                    .iter()
                    .map(|(provider, id)| crate::reliability::FallbackCandidate {
                        selector: format!("{provider}/{id}"),
                        provider: provider.clone(),
                        id: id.clone(),
                        available: true,
                        unavailable_windows: self
                            .reliability
                            .custom_fallback_chain
                            .iter()
                            .find(|entry| {
                                crate::reliability::selector_matches(
                                    &entry.selector,
                                    &format!("{provider}/{id}"),
                                )
                            })
                            .map(|entry| entry.windows.clone())
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn current_model(&self, tab_id: &str) -> String {
        self.session_models.get(tab_id).cloned().unwrap_or_default()
    }

    fn sync_model_state(&mut self, tab_id: &str, value: &Value) {
        let state = value.get("state").unwrap_or(value);
        let model = state.get("model").or_else(|| state.get("currentModel"));
        let selector = match model {
            Some(Value::String(selector)) => selector.clone(),
            Some(Value::Object(model)) => {
                let provider = model
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let id = model
                    .get("id")
                    .or_else(|| model.get("modelId"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if provider.is_empty() {
                    id.to_string()
                } else {
                    format!("{provider}/{id}")
                }
            }
            _ => return,
        };
        if !selector.is_empty() {
            self.session_models.insert(tab_id.into(), selector);
        }
    }

    fn tick_autoswitch(&mut self, now: i64) {
        let local = chrono::DateTime::from_timestamp_millis(now)
            .unwrap_or_default()
            .with_timezone(&chrono::Local)
            .naive_local();
        let due = crate::reliability::due_rules(&self.autoswitch, local, !self.autoswitch_started);
        self.autoswitch_started = true;
        for id in due {
            if self.autoswitch.rules.iter().any(|rule| {
                rule.id == id && rule.kind == crate::settings::reliability::AutoSwitchKind::Schedule
            }) {
                self.autoswitch
                    .last_fired
                    .insert(id.clone(), local.format("%Y-%m-%d").to_string());
            }
            self.run_autoswitch(&id, now);
        }
    }

    fn run_autoswitch(&mut self, id: &str, now: i64) {
        let Some(rule) = self
            .autoswitch
            .rules
            .iter()
            .find(|rule| rule.id == id)
            .cloned()
        else {
            return;
        };
        let disk = omp_core::catalog::list_sessions(&self.dirs, 1000, false).unwrap_or_default();
        let live: HashMap<String, String> = self
            .tabs
            .iter()
            .map(|(tab, _wire)| {
                (
                    self.identities
                        .get(tab)
                        .cloned()
                        .unwrap_or_else(|| tab.clone()),
                    tab.clone(),
                )
            })
            .collect();
        let mut sessions = Vec::new();
        for session in disk {
            sessions.push(crate::reliability::AutoSwitchSession {
                id: session.id.clone(),
                current_model: session.model.clone(),
                running: self
                    .running
                    .get(&live.get(&session.id).cloned().unwrap_or_default())
                    .copied()
                    .unwrap_or(false),
            });
        }
        for (task_id, tab_id) in &live {
            if !sessions.iter().any(|session| &session.id == task_id) {
                sessions.push(crate::reliability::AutoSwitchSession {
                    id: task_id.clone(),
                    current_model: self.current_model(tab_id),
                    running: true,
                });
            }
        }
        let trigger = match rule.kind {
            crate::settings::reliability::AutoSwitchKind::AppStart => "app_start",
            crate::settings::reliability::AutoSwitchKind::QuotaDrain => "quota",
            crate::settings::reliability::AutoSwitchKind::Schedule => "schedule",
        };
        let plan = crate::reliability::apply_rule(&rule, trigger, &sessions, now);
        let mut switched = 0u32;
        for (task_id, selector) in plan.live_switches {
            let tab = live.get(&task_id).cloned().unwrap_or(task_id);
            match self.switch_model(&tab, &selector, None, false) {
                Ok(()) => {
                    switched += 1;
                    let text = crate::reliability::auto_switched(&rule.name, &selector);
                    self.notice(&tab, &text);
                }
                Err(error) => self.notice(&tab, &format!("自动切换失败：{error}")),
            }
        }
        self.autoswitch.pending_models.extend(plan.pending_models);
        if let Some(log) = plan.log {
            self.autoswitch.logs.insert(0, log);
            self.autoswitch.logs.truncate(50);
        }
        if let Err(error) = crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch) {
            log::warn!("保存自动切换结果失败：{error}");
        }
        if rule.switch_primary {
            if let Ok(mut values) = crate::settings::store::load(&self.dirs) {
                values.default_model = rule.to_selector.clone();
                if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
                    log::warn!("保存默认模型失败：{error}");
                } else {
                    let _ = self
                        .updates
                        .send(Update::DefaultModelChanged(rule.to_selector.clone()));
                }
            }
        }
        if rule.kind == crate::settings::reliability::AutoSwitchKind::Schedule {
            let today = local_date(now);
            self.autoswitch.last_fired.insert(rule.id.clone(), today);
        }
        if switched > 0 || !self.autoswitch.pending_models.is_empty() {
            if let Err(error) =
                crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch)
            {
                log::warn!("保存自动切换状态失败：{error}");
            }
        }
    }

    fn alias_of(&self, task_id: &str) -> Option<String> {
        if self.tabs.contains_key(task_id) {
            return Some(task_id.into());
        }
        self.identities
            .iter()
            .find(|(alias, real)| {
                real.as_str() == task_id && self.tabs.contains_key(alias.as_str())
            })
            .map(|(alias, _)| alias.clone())
    }

    fn tab_id(&self, task_id: &str) -> Option<String> {
        self.alias_of(task_id)
            .and_then(|alias| self.tabs.get(&alias).cloned())
    }

    fn refresh_catalog(&mut self, refresh: bool) -> Result<(), String> {
        let mut sessions = omp_core::catalog::list_sessions(&self.dirs, 1000, refresh)?;
        let lean = omp_core::session_lean::lean_ids(&self.dirs).unwrap_or_default();
        for session in &mut sessions {
            session.lean = lean.contains(&session.id);
        }
        if omp_core::desktop_sessions::needs_rebuild(&self.dirs) {
            let running = self.transcripts.keys().cloned().collect::<Vec<_>>();
            let _ = omp_core::desktop_sessions::enable(&self.dirs, &sessions, &running);
        }
        let paths = sessions
            .iter()
            .map(|session| session.cwd.clone())
            .collect::<Vec<_>>();
        if let Ok(mut owners) = omp_core::worktree_owners::WorktreeOwners::load(&self.dirs) {
            if let Err(error) = owners.resolve(&self.dirs, &paths) {
                log::warn!("解析 worktree 归属失败：{error}");
            }
            let _ = self
                .updates
                .send(Update::WorktreeOwners(owners.entries().clone()));
        }
        let _ = self.updates.send(Update::Sessions(sessions));
        Ok(())
    }

    fn set_run_state(&mut self, task_id: &str, running: bool, error: Option<String>) {
        if let Some(error) = error.as_ref() {
            // 记下本次失败：run() 靠它判断这条错误是否已经回填给界面。
            self.last_failure = Some((task_id.to_owned(), error.clone()));
        }
        self.running.insert(task_id.into(), running);
        if !running {
            if let Some(original) = self.restoring_models.take(task_id) {
                if let Err(error) =
                    self.switch_model(task_id, &original.clone(), Some(original), true)
                {
                    self.notice(task_id, &format!("恢复原模型失败：{error}"));
                }
            }
        }
        let _ = self.updates.send(Update::RunState {
            task_id: task_id.into(),
            running,
            error: error.clone(),
        });
        if let Some(real_id) = self.identities.get(task_id) {
            let _ = self.updates.send(Update::RunState {
                task_id: real_id.clone(),
                running,
                error,
            });
        }
    }

    fn set_error(&mut self, task_id: &str, error: String) {
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.last_error = Some(error);
            self.publish(task_id);
        }
    }

    fn respond_ui(
        &mut self,
        task_id: &str,
        request_id: &str,
        fields: &Value,
    ) -> Result<(), String> {
        let tab_id = self.tab_id(task_id).ok_or("会话尚未连接")?;
        let response = ui_response(request_id, fields);
        send_agent_line(
            omp_core::agent::shared_registry(),
            &tab_id,
            &response.to_string(),
        )?;
        self.approvals.remove(request_id);
        Ok(())
    }

    /// 界面已先把请求出队；进程写入失败时重新发回 UI 队列，避免请求丢失。
    fn respond_ui_or_requeue(&mut self, task_id: &str, request_id: &str, fields: &Value) {
        if let Err(error) = self.respond_ui(task_id, request_id, fields) {
            log::warn!("扩展 UI 应答发送失败，重新排队 request_id={request_id}: {error}");
            if let Some(pending) = self.approvals.get(request_id).cloned() {
                let _ = self.updates.send(Update::Approval {
                    task_id: pending.task_id,
                    request: pending.request,
                    received_at_ms: pending.received_at_ms,
                });
            }
        }
    }

    fn send(&mut self, task_id: &str, command_type: &str, payload: Value) -> Result<(), String> {
        self.send_request(task_id, command_type, payload)
            .map(|_| ())
    }

    fn send_request(
        &mut self,
        task_id: &str,
        command_type: &str,
        payload: Value,
    ) -> Result<String, String> {
        let tab_id = self.tab_id(task_id).ok_or("会话尚未连接")?;
        // 进程已不在注册表（已停止/正在关闭）时直接失败，避免向死会话写管道刷 WARN。
        if !omp_core::agent::has_agent_process(omp_core::agent::shared_registry(), &tab_id) {
            return Err(format!("标签 {tab_id} 没有运行中的会话"));
        }
        let id = format!("gpui-{}", next_id());
        let mut request = serde_json::json!({"id": id, "type": command_type});
        if let Some(fields) = payload.as_object() {
            for (key, value) in fields {
                request[key] = value.clone();
            }
        }
        send_agent_line(
            omp_core::agent::shared_registry(),
            &tab_id,
            &request.to_string(),
        )
        .map_err(|error| format!("发送 {command_type} 失败：{error}"))?;
        self.pending.insert(
            id.clone(),
            PendingRequest {
                tab_id,
                command: command_type.into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        Ok(id)
    }

    fn expire_requests(&mut self) {
        let now = Instant::now();
        let expired = self
            .pending
            .iter()
            .filter_map(|(id, request)| {
                (now >= request.deadline)
                    .then(|| (id.clone(), request.tab_id.clone(), request.command.clone()))
            })
            .collect::<Vec<_>>();
        for (id, tab_id, command) in expired {
            self.pending.remove(&id);
            let error = format!("请求超时：{command}（180 秒）");
            // 记住被丢弃的延迟提示词：超时后它再也不会被投递，
            // 必须把失败回填到界面，否则用户输入静默消失。
            let deferred = self.after_response.remove(&id);
            if let Some((tab_id, rpc_command, tag)) = self.rpc_waiters.remove(&id) {
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                let _ = self.updates.send(Update::RpcResult {
                    task_id,
                    command: rpc_command,
                    tag,
                    result: Err(error.clone()),
                });
                continue;
            }
            if let Some((task_id, _)) = self.pending_fast_mode.remove(&id) {
                let _ = self.updates.send(Update::FastMode {
                    task_id,
                    enabled: false,
                    supported: true,
                    error: Some(error.clone()),
                });
            }
            if let Some((target, _, _, _)) = self.pending_model_switch.remove(&id) {
                self.retry_after_switch.remove(&target);
                self.notice(&target, &error);
            }
            if command == "goal" {
                if let Some((_, goal)) = self
                    .pending_goals
                    .iter_mut()
                    .find(|(_, goal)| goal.request_id.as_deref() == Some(id.as_str()))
                {
                    goal.request_id = None;
                }
            }
            if command == "get_messages_page" {
                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                    transcript.set_history_error(Some(format!("加载历史超时：{error}")));
                }
                self.finish_history(&tab_id);
            }
            if matches!(command.as_str(), "prompt" | "get_messages_page" | "goal") {
                self.set_error(&tab_id, error.clone());
            }
            if command == "prompt" {
                self.set_run_state(&tab_id, false, Some(error.clone()));
                self.finish_management_run(&tab_id, false, &error);
            } else if matches!(command.as_str(), "set_model" | "set_thinking_level") {
                self.notice(&tab_id, &error);
                if let Some(deferred) = deferred {
                    // 切模型/思考等级超时不代表提示词本身发不出去：
                    // 降级为「按当前设置继续发」，只有连提示词都投不出去才报失败。
                    if let Err(send_error) =
                        self.queue_or_send(&deferred.task_id, deferred.payload)
                    {
                        let message = format!("{error}，提示词未送达：{send_error}");
                        self.set_error(&deferred.task_id, message.clone());
                        self.set_run_state(&deferred.task_id, false, Some(message));
                    }
                }
            } else if command != "set_event_filter" {
                self.notice(&tab_id, &error);
            }
        }
    }

    fn expire_ready_tabs(&mut self) {
        let now = Instant::now();
        let expired = self
            .ready_started
            .iter()
            .filter_map(|(tab_id, started)| {
                (now.duration_since(*started) >= Duration::from_secs(180)).then(|| tab_id.clone())
            })
            .collect::<Vec<_>>();
        for tab_id in expired {
            let error = "RPC ready 超时（180 秒）".to_owned();
            if self.cross_sessions.contains(&tab_id) {
                // 跨项目进程归桥所有，Actor 只保留 mirror 等桥的 closed。
                self.ready_started.remove(&tab_id);
                self.set_run_state(&tab_id, false, Some(error.clone()));
                self.set_error(&tab_id, error);
                continue;
            }
            omp_core::agent::stop_agent_process(omp_core::agent::shared_registry(), &tab_id);
            self.clear_task_state(&tab_id);
            self.tabs.remove(&tab_id);
            self.set_run_state(&tab_id, false, Some(error.clone()));
            self.set_error(&tab_id, error.clone());
            self.finish_management_run(&tab_id, false, &error);
            let _ = self.updates.send(Update::Closed {
                task_id: tab_id.clone(),
            });
            if let Some(real_id) = self.identities.get(&tab_id) {
                let _ = self.updates.send(Update::Closed {
                    task_id: real_id.clone(),
                });
            }
        }
    }

    fn clear_task_state(&mut self, task_id: &str) {
        let tab_id = self.tab_id(task_id).unwrap_or_else(|| task_id.to_owned());
        self.cross_session_frames.remove(&tab_id);
        self.pending.retain(|_, request| request.tab_id != tab_id);
        self.pending_health.retain(|_, (tab, _)| tab != &tab_id);
        self.after_response
            .retain(|_, prompt| prompt.task_id != task_id && prompt.task_id != tab_id);
        self.pending_fast_mode
            .retain(|_, (tab, _)| tab != &task_id && tab != &tab_id);
        self.pending_slow_mode
            .retain(|_, (tab, _)| tab != &task_id && tab != &tab_id);
        self.slow_mode_latest.remove(&tab_id);
        self.pending_model_switch
            .retain(|_, (tab, _, _, _)| tab != &tab_id);
        self.retry_after_switch.remove(&tab_id);
        self.fast_mode_latest.remove(&tab_id);
        self.ready_started.remove(&tab_id);
        self.ready_tabs.remove(&tab_id);
        self.queued_history.remove(&tab_id);
        self.expecting_history.remove(&tab_id);
        self.history_waiters.remove(&tab_id);
        self.history_waiters.remove(task_id);
        self.history_done.remove(&tab_id);
        self.history_cursors.remove(&tab_id);
        self.history_seen_cursors.remove(&tab_id);
        self.history_full.remove(&tab_id);
        self.restored.remove(&tab_id);
        self.history_retry_due.remove(&tab_id);
        self.history_retry_counts.remove(&tab_id);
        self.history_retry_started.remove(&tab_id);
        self.history_stale_reset.remove(&tab_id);
        self.history_pages.remove(&tab_id);
        self.history_flushed.remove(&tab_id);
        self.goal_states.remove(&tab_id);
    }

    fn goal_task_id(&self, tab_id: &str) -> String {
        self.identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.into())
    }

    fn sync_goal_state(&mut self, tab_id: &str, value: &Value) {
        let state = value
            .get("state")
            .or_else(|| value.get("goal"))
            .unwrap_or(value);
        let task_id = self.goal_task_id(tab_id);
        self.goal_states.insert(tab_id.into(), state.clone());
        let _ = self.updates.send(Update::Goal {
            task_id,
            state: state.clone(),
        });
    }

    fn queue_or_send(&mut self, task_id: &str, payload: Value) -> Result<(), String> {
        let Some(tab_id) = self.tab_id(task_id) else {
            return Err("会话尚未连接".to_owned());
        };
        let ready = self.ready_tabs.contains(&tab_id);
        if ready
            && (self.history_done.contains(&tab_id) || !self.expecting_history.contains(&tab_id))
        {
            self.send(&tab_id, "prompt", payload)?;
        } else {
            self.history_waiters
                .entry(tab_id.clone())
                .or_default()
                .push((task_id.into(), payload));
            // 会话还没就绪时提示词只是排队：告诉用户它没丢，
            // 否则界面看起来像「输入没反应」。
            self.notice(task_id, "会话尚未就绪，提示词已排队等待发送");
        }
        Ok(())
    }

    fn mirror_cross_session(&mut self, event: &omp_core::cross_session::CrossSessionEvent) {
        let tab_id = event.tab_id.clone();
        if self.cross_session_closed.contains(&tab_id) || self.tabs.contains_key(&tab_id) {
            return;
        }
        self.cross_sessions.insert(tab_id.clone());
        let alive = omp_core::agent::shared_registry()
            .processes()
            .contains_key(&tab_id);
        self.tabs.insert(tab_id.clone(), tab_id.clone());
        self.workspaces.insert(tab_id.clone(), event.cwd.clone());
        self.transcripts.entry(tab_id.clone()).or_default();
        self.publish(&tab_id);
        self.ready_started
            .entry(tab_id.clone())
            .or_insert_with(Instant::now);
        self.set_run_state(&tab_id, false, None);
        let _ = self.updates.send(Update::SessionAlive {
            task_id: tab_id.clone(),
            alive,
        });
        if let Err(error) = self.restore_history(&tab_id) {
            self.set_error(&tab_id, error);
        }
        if let Some(frames) = self.cross_session_frames.remove(&tab_id) {
            for frame in frames {
                self.apply_event(omp_core::host::Event::Frame {
                    tab_id: tab_id.clone(),
                    frame,
                });
            }
        }
    }

    fn close_cross_session(&mut self, tab_id: &str) {
        if !self.cross_session_closed.insert(tab_id.to_owned()) {
            return;
        }
        self.cross_session_frames.remove(tab_id);
        let real_id = self.identities.get(tab_id).cloned();
        self.clear_task_state(tab_id);
        self.active_turns.remove(tab_id);
        self.resume_plan_tabs.remove(tab_id);
        self.pending_goals.remove(tab_id);
        self.retry_takeover.remove(tab_id);
        self.approvals.retain(|_, request| {
            request.task_id != tab_id
                && real_id.as_deref() != Some(request.task_id.as_str())
        });
        self.running.insert(tab_id.to_owned(), false);
        if let Some(transcript) = self.transcripts.get_mut(tab_id) {
            transcript.busy = false;
            transcript.awaiting_response = false;
            transcript.retrying = false;
            transcript.retry_in_flight = false;
            self.publish(tab_id);
        }
        self.set_run_state(tab_id, false, None);
        let _ = self.updates.send(Update::SessionAlive {
            task_id: tab_id.to_owned(),
            alive: false,
        });
        let _ = self.updates.send(Update::Closed {
            task_id: tab_id.to_owned(),
        });
        if let Some(real_id) = real_id {
            let _ = self.updates.send(Update::Closed {
                task_id: real_id,
            });
        }
    }

    fn restore_history(&mut self, task_id: &str) -> Result<(), String> {
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.retain_history_all = false;
        }
        self.restored.insert(task_id.into());
        self.expecting_history.insert(task_id.into());
        self.history_done.remove(task_id);
        self.history_cursors.insert(task_id.into(), None);
        self.history_seen_cursors.remove(task_id);
        self.history_loaded.insert(task_id.into(), 0);
        self.history_total.remove(task_id);
        self.history_full.remove(task_id);
        self.history_retry_due.remove(task_id);
        self.history_retry_counts.remove(task_id);
        self.history_retry_started.remove(task_id);
        self.history_stale_reset.remove(task_id);
        self.history_pages.remove(task_id);
        self.history_flushed.remove(task_id);
        // 重开/重载时丢弃上一代未返回的分页请求，旧响应到达后不再按新状态追加或误报游标重复。
        self.pending.retain(|_, request| {
            !(request.tab_id == task_id && request.command == "get_messages_page")
        });
        let ready = self
            .tab_id(task_id)
            .is_some_and(|tab| self.ready_tabs.contains(&tab));
        if ready {
            self.request_history_page(task_id)?;
        } else {
            self.queued_history.insert(task_id.into());
        }
        Ok(())
    }

    fn request_history_page(&mut self, task_id: &str) -> Result<(), String> {
        let mut payload = serde_json::json!({"limit": HISTORY_PAGE_LIMIT});
        if let Some(Some(cursor)) = self.history_cursors.get(task_id) {
            payload["cursor"] = serde_json::Value::String(cursor.clone());
        }
        self.sync_history_progress(task_id, true);
        self.send(task_id, "get_messages_page", payload)
    }

    /// session_busy 在 60 秒预算内做封顶指数退避；预算用尽返回 false 交给错误分支。
    fn schedule_history_retry(&mut self, task_id: &str) -> bool {
        let now = Instant::now();
        let started = *self.history_retry_started.entry(task_id.into()).or_insert(now);
        if now.duration_since(started) >= HISTORY_RETRY_BUDGET {
            return false;
        }
        let attempts = self.history_retry_counts.get(task_id).copied().unwrap_or(0);
        let shift = attempts.min(5);
        let delay = (HISTORY_RETRY_BASE * (1u32 << shift)).min(HISTORY_RETRY_MAX_DELAY);
        self.history_retry_counts
            .insert(task_id.into(), attempts + 1);
        self.history_retry_due
            .insert(task_id.into(), now + delay);
        log::info!(
            "会话正忙，历史分页退避重试 tab={task_id} 第 {} 次（{}ms 后）",
            attempts + 1,
            delay.as_millis()
        );
        true
    }

    /// stale_cursor 游标已失效：丢弃旧游标并从第一页重新分页一次。
    fn restart_history_after_stale_cursor(&mut self, task_id: &str) -> bool {
        if !self.history_stale_reset.insert(task_id.into()) {
            return false;
        }
        self.history_cursors.insert(task_id.into(), None);
        self.history_seen_cursors.remove(task_id);
        self.history_loaded.insert(task_id.into(), 0);
        self.history_pages.remove(task_id);
        self.history_flushed.remove(task_id);
        self.history_retry_due.remove(task_id);
        self.history_retry_counts.remove(task_id);
        self.history_retry_started.remove(task_id);
        self.history_retry_due.insert(task_id.into(), Instant::now());
        log::info!("历史分页游标失效，从头重新加载 tab={task_id}");
        true
    }

    fn tick_history_retries(&mut self) {
        let now = Instant::now();
        let due: Vec<String> = self
            .history_retry_due
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(task_id, _)| task_id.clone())
            .collect();
        for task_id in due {
            self.history_retry_due.remove(&task_id);
            if let Err(error) = self.request_history_page(&task_id) {
                self.set_error(&task_id, error);
                self.finish_history(&task_id);
            }
        }
    }

    /// 把 actor 累积的已载条数 / 总数写回转录；仅进度变化时发布，返回是否已发布。
    fn sync_history_progress(&mut self, task_id: &str, loading: bool) -> bool {
        let loaded = self.history_loaded.get(task_id).copied();
        let total = self.history_total.get(task_id).copied();
        let changed = self
            .transcripts
            .get_mut(task_id)
            .is_some_and(|transcript| transcript.set_history_progress(loading, loaded, total));
        if changed {
            self.publish(task_id);
        }
        changed
    }

    fn mark_ready(&mut self, tab_id: &str) {
        if !self.ready_tabs.insert(tab_id.to_owned()) {
            return;
        }
        self.ready_started.remove(tab_id);
        for (command, payload) in [
            ("get_available_models", serde_json::json!({})),
            (
                "negotiate_protocol",
                serde_json::json!({"protocolVersion": 2}),
            ),
            ("set_ask_dialog", serde_json::json!({"enabled": true})),
            (
                "set_subagent_subscription",
                serde_json::json!({"level": "progress"}),
            ),
        ] {
            if let Err(error) = self.send(tab_id, command, payload) {
                self.record_init_degraded(tab_id, &format!("{command} 失败：{error}"));
                self.notice(tab_id, &format!("RPC 初始化 {command} 失败：{error}"));
            }
        }
        if let Err(error) = self.send(tab_id, "set_event_filter", serde_json::json!({
            "events": EVENT_FILTER,
            "messageUpdates": "full"
        })) {
            self.record_init_degraded(tab_id, &format!("set_event_filter 失败：{error}"));
            self.notice(tab_id, &format!("事件订阅失败，已降级使用默认事件流：{error}"));
        }
        if let Err(error) = self.send(tab_id, "get_state", serde_json::json!({})) {
            self.record_init_degraded(tab_id, &format!("get_state 失败：{error}"));
            self.notice(tab_id, &format!("读取会话状态失败：{error}"));
        }
        if self.queued_history.remove(tab_id) {
            if let Err(error) = self.request_history_page(tab_id) {
                self.set_error(tab_id, error);
                self.finish_history(tab_id);
            }
        }
        if let Some(prompts) = self.history_waiters.remove(tab_id) {
            if self.history_done.contains(tab_id) || !self.expecting_history.contains(tab_id) {
                for (id, payload) in prompts {
                    if let Err(error) = self.send(&id, "prompt", payload) {
                        self.set_error(&id, error.clone());
                        self.set_run_state(&id, false, Some(error));
                    }
                }
            } else {
                self.history_waiters.insert(tab_id.to_owned(), prompts);
            }
        }
        self.register_goal(tab_id);
    }

    fn finish_history(&mut self, task_id: &str) {
        self.history_done.insert(task_id.into());
        self.restored.remove(task_id);
        self.expecting_history.remove(task_id);
        self.history_cursors.insert(task_id.into(), None);
        self.history_pages.remove(task_id);
        self.history_flushed.remove(task_id);
        self.history_retry_due.remove(task_id);
        self.history_retry_counts.remove(task_id);
        self.history_retry_started.remove(task_id);
        if !self.sync_history_progress(task_id, false) {
            self.publish(task_id);
        }
        if let Some(prompts) = self.history_waiters.remove(task_id) {
            for (id, payload) in prompts {
                if let Err(error) = self.send(&id, "prompt", payload) {
                    self.set_error(&id, error.clone());
                    self.set_run_state(&id, false, Some(error));
                }
            }
        }
        if self.resume_plan_tabs.remove(task_id) {
            self.inject_resume_plan(task_id);
        }
    }

    /// 上下文压缩会改写消息流；历史载入后若落盘计划已不在消息流里，作为提示注入模型。
    fn inject_resume_plan(&mut self, task_id: &str) {
        let session_id = self
            .transcripts
            .get(task_id)
            .map(|transcript| transcript.session_id.clone())
            .filter(|id| !id.is_empty())
            .or_else(|| self.identities.get(task_id).cloned())
            .unwrap_or_else(|| task_id.to_owned());
        let Ok(stored) = omp_core::session_plan::load_plan(&self.dirs, &session_id) else {
            return;
        };
        let stored = stored.trim();
        if stored.is_empty() {
            return;
        }
        let tail: String = {
            let chars = stored.chars().collect::<Vec<_>>();
            chars[chars.len().saturating_sub(80)..].iter().collect()
        };
        let present = self
            .transcripts
            .get(task_id)
            .map(|transcript| {
                omp_core::plan_detect::latest_plan_text(&transcript.messages).contains(&tail)
            })
            .unwrap_or(false);
        if present {
            return;
        }
        let note = format!(
            "以下是本会话之前保存的计划正文；请把它作为继续执行的依据（相关且未完成就继续，陈旧或不相关就忽略）：\n\n{stored}"
        );
        if let Err(error) = self.send(
            task_id,
            "prompt",
            serde_json::json!({"message": note, "streamingBehavior": "followUp"}),
        ) {
            log::warn!("注入恢复计划失败：{error}");
        }
    }

    fn restore_response(&mut self, task_id: &str, payload: &mut Value) {
        // 分页恢复会连续多次回调本函数：restored 必须保留到 finish_history 才清。
        if !self.restored.contains(task_id) {
            return;
        }
        // 成功翻到一页说明忙态已解除，重试计数清零。
        self.history_retry_due.remove(task_id);
        self.history_retry_counts.remove(task_id);
        self.history_retry_started.remove(task_id);
        let messages = take_message_page(payload);
        let full = self.history_full.contains(task_id);
        // 首页（cursor 为空）或已有攒页缓冲时走攒页：攒到末页一次性恢复，
        // 避免每页重建整份转录与界面行模型；实时帧到达会提前提交并退回逐页追加。
        let buffering = !self.history_flushed.contains(task_id)
            && (self
                .history_cursors
                .get(task_id)
                .is_none_or(|cursor| cursor.is_none())
                || self.history_pages.contains_key(task_id));
        let page_len = messages
            .as_deref()
            .map(|items| transcript_message_count(items) as u32)
            .unwrap_or(0);
        if let Some(messages) = messages {
            if buffering {
                self.history_pages
                    .entry(task_id.into())
                    .or_default()
                    .extend(messages);
            } else {
                self.apply_history_page(task_id, messages, full);
            }
        }
        if page_len > 0 {
            let loaded = self.history_loaded.entry(task_id.into()).or_insert(0);
            *loaded = loaded.saturating_add(page_len);
        }
        if let Some(total) = payload
            .get("totalMessages")
            .or_else(|| payload.get("total_messages"))
            .or_else(|| payload.get("total"))
            .and_then(Value::as_u64)
        {
            self.history_total.insert(task_id.into(), total as u32);
        }
        let next = payload
            .get("nextCursor")
            .or_else(|| payload.get("next_cursor"))
            .and_then(Value::as_str)
            .filter(|cursor| !cursor.is_empty())
            .map(str::to_owned);
        if let Some(cursor) = next {
            let seen = self.history_seen_cursors.entry(task_id.into()).or_default();
            if !seen.insert(cursor.clone()) {
                self.set_error(task_id, "历史分页游标重复，已停止加载".into());
                self.finish_history(task_id);
                return;
            }
            self.history_cursors.insert(task_id.into(), Some(cursor));
            self.sync_history_progress(task_id, true);
            if let Err(error) = self.request_history_page(task_id) {
                self.set_error(task_id, error);
                self.finish_history(task_id);
            }
        } else {
            if buffering {
                self.commit_history_pages(task_id, full);
            }
            self.finish_history(task_id);
        }
    }

    /// 直通模式（攒页提前提交后的后续页 / 无缓冲续页）：落盘后按游标逐页恢复或追加。
    fn apply_history_page(&mut self, task_id: &str, mut messages: Vec<Value>, full: bool) {
        let session_id = self.history_session_id(task_id);
        let spilled = omp_core::tool_output::spill_history_tool_outputs(
            &self.dirs,
            &session_id,
            &mut messages,
        );
        if spilled > 0 {
            log::info!("历史工具输出已落盘：{spilled} 条");
        }
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.retain_history_all = full;
            if self
                .history_cursors
                .get(task_id)
                .is_some_and(|cursor| cursor.is_some())
            {
                transcript.append_messages_with_policy(&messages, !full);
            } else {
                transcript.restore_messages(&messages);
                transcript.trim_history_window();
            }
        }
        self.publish(task_id);
    }

    /// 提交攒页缓冲：落盘工具输出后一次性恢复并裁剪窗口（不发布，由调用方发布）。
    fn commit_history_pages(&mut self, task_id: &str, full: bool) {
        let Some(mut messages) = self.history_pages.remove(task_id) else {
            return;
        };
        self.history_flushed.remove(task_id);
        let session_id = self.history_session_id(task_id);
        let spilled = omp_core::tool_output::spill_history_tool_outputs(
            &self.dirs,
            &session_id,
            &mut messages,
        );
        if spilled > 0 {
            log::info!("历史工具输出已落盘：{spilled} 条");
        }
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.retain_history_all = full;
            transcript.restore_messages(&messages);
            transcript.trim_history_window();
        }
    }

    fn history_session_id(&self, task_id: &str) -> String {
        self.transcripts
            .get(task_id)
            .map(|transcript| transcript.session_id.clone())
            .filter(|id| !id.is_empty())
            .or_else(|| self.identities.get(task_id).cloned())
            .unwrap_or_else(|| task_id.to_owned())
    }

    fn finish_management_run(&mut self, task_id: &str, succeeded: bool, error: &str) {
        let Some(run_id) = self.management_runs.remove(task_id) else {
            return;
        };
        let session_id = self
            .identities
            .get(task_id)
            .cloned()
            .unwrap_or_else(|| task_id.into());
        let result = self
            .transcripts
            .get(task_id)
            .map(last_assistant_text)
            .unwrap_or_default();
        if let Err(error) = crate::management::finish_management_run(
            &self.dirs,
            &run_id,
            &session_id,
            succeeded,
            error,
            &result,
        ) {
            log::warn!("任务运行记录收尾失败：{error}");
        }
        let _ = self.updates.send(Update::ManagementChanged);
    }

    fn handle(&mut self, command: Command) -> Result<(), String> {
        match command {
            Command::Wake => {
                self.wake_pending
                    .store(false, std::sync::atomic::Ordering::SeqCst);
            }
            Command::Rpc {
                task_id,
                command,
                params,
                tag,
            } => {
                let Some(tab_id) = self.tab_id(&task_id) else {
                    let _ = self.updates.send(Update::RpcResult {
                        task_id,
                        command,
                        tag,
                        result: Err("会话尚未连接".into()),
                    });
                    return Ok(());
                };
                match self.send_request(&task_id, &command, params) {
                    Ok(id) => {
                        self.rpc_waiters.insert(id, (tab_id, command, tag));
                    }
                    Err(error) => {
                        let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                        let _ = self.updates.send(Update::RpcResult {
                            task_id,
                            command,
                            tag,
                            result: Err(error),
                        });
                    }
                }
            }
            Command::Open {
                task_id,
                cwd,
                resume,
                restore,
                approval_mode,
                run_id,
                lean,
                model,
                resume_model,
            } => {
                if lean {
                    self.lean_tabs.insert(task_id.clone());
                }
                if let Some(run_id) = run_id {
                    self.management_runs.insert(task_id.clone(), run_id);
                }
                if let Some(mode) = &approval_mode {
                    self.session_modes.insert(task_id.clone(), mode.clone());
                }
                if let Some(selector) = model.clone().filter(|value| !value.trim().is_empty()) {
                    self.selected_models.insert(task_id.clone(), selector);
                }
                // 跨项目会话以 cross-N 键登记；Workbench 可能用解析后的真实 id 打开，
                // 先按真实 id 反查跨项目 tab 键，避免绕过跨会话分支
                let cross_key = if self.cross_sessions.contains(&task_id) {
                    Some(task_id.clone())
                } else {
                    self.identities
                        .iter()
                        .find(|(alias, real)| {
                            real.as_str() == task_id.as_str()
                                && self.cross_sessions.contains(*alias)
                        })
                        .map(|(alias, _)| alias.clone())
                };
                if let Some(cross_key) = cross_key {
                    if self.cross_session_closed.contains(&cross_key) {
                        return Err("跨项目会话已关闭".to_owned());
                    }
                    return Ok(());
                }
                if self.tabs.contains_key(&task_id) || self.alias_of(&task_id).is_some() {
                    // 预热复用时会对同一临时 id 再发一次 Open：新会话无需重放历史，
                    // 直接保留已启动的进程，等 Prompt 走正常排队/发送链路即可。
                    if resume.is_empty() {
                        return Ok(());
                    }
                    return self.restore_history(&task_id);
                }
                let running = omp_core::agent::shared_registry()
                    .processes()
                    .contains_key(&task_id);
                self.tabs.insert(task_id.clone(), task_id.clone());
                self.workspaces.insert(task_id.clone(), cwd.clone());
                self.transcripts.entry(task_id.clone()).or_default();
                if resume.is_empty() {
                    self.fallback_fired.remove(&task_id);
                }
                self.publish(&task_id);
                if running {
                    self.ready_started.insert(task_id.clone(), Instant::now());
                    self.set_run_state(&task_id, false, None);
                    let _ = self.updates.send(Update::SessionAlive {
                        task_id: task_id.clone(),
                        alive: true,
                    });
                    return self.restore_history(&task_id);
                }
                let has_resume = !resume.is_empty();
                let session_model = if has_resume {
                    resume_model
                        .filter(|model| !model.trim().is_empty())
                        .unwrap_or_else(|| {
                            omp_core::catalog::list_sessions(&self.dirs, 1000, false)
                                .ok()
                                .and_then(|sessions| {
                                    sessions.into_iter().find(|session| session.id == task_id)
                                })
                                .map(|session| session.model)
                                .unwrap_or_default()
                        })
                } else {
                    String::new()
                };
                let result = (|| {
                    let remote = remote_target_for_project(&self.dirs, &cwd)?;
                    if !has_resume && !self.management_runs.contains_key(&task_id) {
                        crate::session_prompt::claim_pending_bindings(&self.dirs, &task_id, &cwd)?;
                    }
                    let pending_model = self.autoswitch.pending_models.remove(&task_id);
                    if pending_model.is_some() {
                        if let Err(error) =
                            crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch)
                        {
                            log::warn!("消费待切换模型失败：{error}");
                        }
                    }
                    let prompt = crate::session_prompt::compose_session_prompt(
                        &self.dirs,
                        &task_id,
                        &cwd,
                        has_resume || self.management_runs.contains_key(&task_id),
                    )
                    .map_err(|error| format!("读取人格/记忆配置失败：{error}"))?;
                    let settings_values = crate::settings::store::load(&self.dirs).ok();
                    start_agent_process(
                        omp_core::agent::shared_registry(),
                        AgentStartOptions {
                            tab_id: task_id.clone(),
                            cwd: cwd.clone(),
                            resume: has_resume.then(|| resume),
                            restore,
                            untrusted_project: settings_values
                                .as_ref()
                                .is_some_and(|values| values.untrusted_project),
                            model: pending_model
                                .or_else(|| model.clone())
                                .or_else(|| self.selected_models.get(&task_id).cloned())
                                .or_else(|| {
                                    self.tab_id(&task_id)
                                        .and_then(|tab| self.selected_models.get(&tab).cloned())
                                })
                                .or_else(|| (!session_model.is_empty()).then_some(session_model)),
                            approval_mode,
                            thinking: lean.then(|| "medium".to_owned()),
                            cli_flags: lean.then(|| lean_cli_flags()),
                            allowed_tools: lean.then(|| lean_allowed_tools()),
                            excluded_tools: settings_values
                                .as_ref()
                                .filter(|values| values.memory_tools_disabled)
                                .map(|_| {
                                    omp_core::agent::memory_tool_names()
                                        .iter()
                                        .map(|name| (*name).to_owned())
                                        .collect()
                                }),
                            mcp_allowed: lean.then(Vec::new),
                            append_system_prompt: trim_lean_injections(
                                prompt.append_system_prompt.as_deref().unwrap_or_default(),
                            ),
                            guard_paths: prompt.guard_paths,
                            remote_host_id: remote.as_ref().map(|(host_id, _)| host_id.clone()),
                            remote_workspace: remote.as_ref().map(|(_, workspace)| workspace.clone()),
                            ..Default::default()
                        },
                        AgentObservers {
                            on_notice: Some(std::sync::Arc::new({
                                let updates = self.updates.clone();
                                let task_id = task_id.clone();
                                move |text: String| {
                                    let _ = updates.send(Update::ReliabilityNotice {
                                        task_id: task_id.clone(),
                                        text,
                                    });
                                }
                            })),
                            ..Default::default()
                        },
                    )
                    .map(|_| ())
                })();
                match result {
                    Ok(()) => {
                        self.ready_started.insert(task_id.clone(), Instant::now());
                        self.set_run_state(&task_id, false, None);
                        let _ = self.updates.send(Update::SessionAlive {
                            task_id: task_id.clone(),
                            alive: true,
                        });
                        self.history_done.insert(task_id.clone());
                        if has_resume {
                            self.resume_plan_tabs.insert(task_id.clone());
                            self.restore_history(&task_id)?;
                        }
                    }
                    Err(error) => {
                        self.set_run_state(&task_id, false, Some(error.clone()));
                        self.set_error(&task_id, error.clone());
                        self.finish_management_run(&task_id, false, &error);
                    }
                }
            }
            Command::Prompt {
                task_id,
                message,
                model,
                thinking,
                images,
                steer,
            } => {
                let result: Result<(), String> = (|| {
                    self.cancel_user_task(&task_id);
                    let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接，请先打开会话")?;
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.begin_user_turn();
                    }
                    let thinking = thinking
                        .filter(|value| !value.trim().is_empty())
                        .and_then(|value| {
                            omp_core::model_catalog::canonical_thinking_level(&value)
                        });
                    let mut payload = serde_json::json!({
                        "message": message,
                        "streamingBehavior": if steer { "steer" } else { "followUp" }
                    });
                    if !images.is_empty() {
                        payload["images"] = serde_json::to_value(images)
                            .map_err(|error| format!("序列化图片失败：{error}"))?;
                    }
                    let deferred = DeferredPrompt {
                        task_id: task_id.clone(),
                        payload,
                        thinking,
                    };
                    if let Some(model) =
                        model.filter(|value| !value.trim().is_empty() && value != "默认模型")
                    {
                        self.selected_models.insert(task_id.clone(), model.clone());
                        let options = self.model_options.get(&tab_id).cloned().unwrap_or_default();
                        let selected = model
                            .split_once('/')
                            .map(|(provider, id)| (provider.to_string(), id.to_string()))
                            .or_else(|| options.iter().find(|(_, id)| id == &model).cloned())
                            .ok_or_else(|| format!("模型清单中找不到 {model}，请刷新模型列表"))?;
                        let id = self.send_request(
                            &task_id,
                            "set_model",
                            serde_json::json!({"provider": selected.0, "modelId": selected.1}),
                        )?;
                        self.after_response.insert(id, deferred);
                    } else if let Some(level) = deferred.thinking.clone() {
                        let id = self.send_request(
                            &task_id,
                            "set_thinking_level",
                            serde_json::json!({"level": level}),
                        )?;
                        self.after_response.insert(id, deferred);
                    } else {
                        self.queue_or_send(&task_id, deferred.payload)?;
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    self.active_turns.remove(&task_id);
                    self.set_run_state(&task_id, false, Some(error.clone()));
                    self.set_error(&task_id, error.clone());
                    self.finish_management_run(&task_id, false, &error);
                    return Err(error);
                }
            }
            Command::AbortAndPrompt {
                task_id,
                message,
                images,
            } => {
                let result: Result<(), String> = (|| {
                    self.cancel_user_task(&task_id);
                    let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接，请先打开会话")?;
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.begin_user_turn();
                    }
                    self.active_turns.insert(tab_id);
                    let mut payload = serde_json::json!({"message": message});
                    if !images.is_empty() {
                        payload["images"] = serde_json::to_value(images)
                            .map_err(|error| format!("序列化图片失败：{error}"))?;
                    }
                    self.send(&task_id, "abort_and_prompt", payload)?;
                    Ok(())
                })();
                if let Err(error) = result {
                    if let Some(tab_id) = self.tab_id(&task_id) {
                        self.active_turns.remove(&tab_id);
                    }
                    self.set_run_state(&task_id, false, Some(error.clone()));
                    self.set_error(&task_id, error.clone());
                    self.finish_management_run(&task_id, false, &error);
                    return Err(error);
                }
            }
            Command::Stop { task_id } => {
                let Some(tab_id) = self.tab_id(&task_id) else {
                    return Ok(());
                };
                let busy = self.running.get(&tab_id).copied().unwrap_or(false)
                    || self
                        .transcripts
                        .get(&tab_id)
                        .is_some_and(|transcript| transcript.busy || transcript.awaiting_response);
                if !busy {
                    return Ok(());
                }
                self.cancel_user_task(&task_id);
                self.finish_management_run(&task_id, false, "用户停止了任务");
                let sent =
                    self.send(&tab_id, "abort_and_restore_queue", serde_json::json!({}));
                let _ = self.send(&tab_id, "abort_bash", serde_json::json!({}));
                // 正常路径等 abort_and_restore_queue 应答恢复服务端队列后再转空闲，
                // 否则 Workbench 会在恢复队列到达前抢跑本地队列。
                if sent.is_err() {
                    self.set_run_state(&tab_id, false, None);
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.busy = false;
                        transcript.awaiting_response = false;
                    }
                    self.publish(&tab_id);
                }
            }
            Command::Shutdown { task_id } => {
                // 调用方（Workbench）传真实会话 id，actor 的 tabs/进程注册表按 tab 键存储。
                let task_id = self.tab_id(&task_id).unwrap_or(task_id);
                // 跨会话在清理 identities 前先收口，否则后续 EVENT_CLOSED 取不到 real_id，
                // Workbench 的 cross_sessions 键（已迁移到 real_id）无法移除。
                if self.cross_sessions.contains(&task_id) {
                    self.close_cross_session(&task_id);
                }
                self.cancel_user_task(&task_id);
                self.finish_management_run(&task_id, false, "用户停止了任务");
                let _ = self.send(&task_id, "abort", serde_json::json!({}));
                let _ = self.send(&task_id, "abort_bash", serde_json::json!({}));
                self.active_turns.remove(&task_id);
                self.clear_task_state(&task_id);
                self.resume_plan_tabs.remove(&task_id);
                omp_core::agent::stop_agent_process_graceful(
                    omp_core::agent::shared_registry(),
                    &task_id,
                );
                self.set_run_state(&task_id, false, None);
                let _ = self.updates.send(Update::SessionAlive {
                    task_id: task_id.clone(),
                    alive: false,
                });
                if let Some(transcript) = self.transcripts.get_mut(&task_id) {
                    transcript.busy = false;
                    transcript.awaiting_response = false;
                }
                self.publish(&task_id);
                // 进程已停：摘掉 tab 与临时 id 别名，后续 Open 才会重新拉起引擎
                // （否则会被当成已打开会话，只走 restore_history 而不启动进程）。
                self.tabs.remove(&task_id);
                self.workspaces.remove(&task_id);
                // 会话级内存表同步清理：临时 tab 键下整份转录不清理会永久滞留
                self.transcripts.remove(&task_id);
                self.model_options.remove(&task_id);
                self.lean_tabs.remove(&task_id);
                self.session_modes.remove(&task_id);
                self.identities
                    .retain(|alias, real| alias != &task_id && real != &task_id);
            }
            Command::Rename { task_id, name } => {
                self.send(
                    &task_id,
                    "set_session_name",
                    serde_json::json!({"name": name}),
                )?;
            }
            Command::ReloadHistory { task_id, full } => {
                if full {
                    self.history_full.insert(task_id.clone());
                } else {
                    self.history_full.remove(&task_id);
                }
                self.restored.insert(task_id.clone());
                self.expecting_history.insert(task_id.clone());
                self.history_done.remove(&task_id);
                self.history_cursors.insert(task_id.clone(), None);
                self.history_seen_cursors.remove(&task_id);
                self.history_loaded.insert(task_id.clone(), 0);
                self.history_retry_due.remove(&task_id);
                self.history_retry_counts.remove(&task_id);
                self.history_retry_started.remove(&task_id);
                self.history_stale_reset.remove(&task_id);
                self.history_pages.remove(&task_id);
                self.history_flushed.remove(&task_id);
                self.pending.retain(|_, request| {
                    !(request.tab_id == task_id
                        && request.command == "get_messages_page")
                });
                if let Some(transcript) = self.transcripts.get_mut(&task_id) {
                    transcript.set_history_error(None);
                    transcript.set_history_progress(true, Some(0), None);
                    if !full {
                        transcript.retain_history_all = false;
                    }
                }
                self.publish(&task_id);
                let ready = self
                    .tab_id(&task_id)
                    .is_some_and(|tab| self.ready_tabs.contains(&tab));
                if ready {
                    if let Err(error) = self.request_history_page(&task_id) {
                        self.set_error(&task_id, error);
                        self.finish_history(&task_id);
                    }
                } else {
                    self.queued_history.insert(task_id);
                }
            }
            Command::Refresh { task_id } => {
                self.restored.insert(task_id.clone());
                self.send(
                    &task_id,
                    "get_messages_page",
                    serde_json::json!({"limit": 100}),
                )?;
            }
            Command::LoadCatalog => self.refresh_catalog(false)?,
            Command::RescanCatalog => self.refresh_catalog(true)?,
            Command::RespondUi {
                task_id,
                request_id,
                fields,
            } => self.respond_ui_or_requeue(&task_id, &request_id, &fields),
            Command::CancelUi {
                task_id,
                request_id,
            } => self.respond_ui_or_requeue(
                &task_id,
                &request_id,
                &serde_json::json!({"cancelled": true}),
            ),
            Command::SetMode { task_id, mode } => {
                let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接")?;
                omp_core::approval_overlay::set_approval_mode(&tab_id, &mode)?;
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                self.session_modes.insert(task_id, mode);
            }
            Command::SetPlanMode { task_id, enabled } => {
                let Some(tab_id) = self.tab_id(&task_id) else {
                    return Ok(());
                };
                let payload = serde_json::json!({
                    "message": if enabled { "/plan on" } else { "/plan off" },
                    "streamingBehavior": "steer",
                });
                let ready = self.ready_tabs.contains(&tab_id)
                    && (self.history_done.contains(&tab_id)
                        || !self.expecting_history.contains(&tab_id));
                if ready {
                    self.send(&tab_id, "prompt", payload)?;
                } else {
                    // 新会话首条消息前切档：排在 history_waiters 里，就绪后先于提示词发出。
                    self.history_waiters
                        .entry(tab_id)
                        .or_default()
                        .push((task_id, payload));
                }
            }
            Command::SyncReliability {
                settings,
                autoswitch,
            } => {
                if self.reliability != settings || self.autoswitch != autoswitch {
                    self.model_choice_stats = settings.model_choice_stats.clone();
                    self.reliability = settings;
                    self.autoswitch = autoswitch;
                    for state in self.retry_states.values_mut() {
                        state.settings_disabled(&self.reliability);
                    }
                }
            }
            Command::RecordModelChoice(selector) => {
                let now = crate::workbench::now_ms();
                let (count, last) = self.model_choice_stats.entry(selector.clone()).or_default();
                *count += 1;
                *last = now;
                self.reliability.model_choice_stats = self.model_choice_stats.clone();
                if let Ok(mut values) = crate::settings::store::load(&self.dirs) {
                    values.reliability.model_choice_stats = self.model_choice_stats.clone();
                    if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
                        log::warn!("保存模型选择统计失败：{error}");
                    }
                }
            }
            Command::RunAutoSwitch(id) => {
                self.run_autoswitch(&id, crate::workbench::now_ms());
            }
            Command::Goal { task_id, op } => {
                if !matches!(op.as_str(), "get" | "pause" | "resume" | "drop") {
                    return Err(format!("不支持的目标操作：{op}"));
                }
                self.send(&task_id, "goal", serde_json::json!({"op": op}))?;
            }
            Command::SetModel {
                task_id,
                selector,
                thinking,
            } => {
                let level = thinking.filter(|value| !value.trim().is_empty());
                self.selected_models
                    .insert(task_id.clone(), selector.clone());
                self.handle(Command::RecordModelChoice(selector.clone()))?;
                let Some(tab_id) = self.tab_id(&task_id) else {
                    return Ok(());
                };
                let cancelled_retry = self.cancel_retry_on_model_switch(&tab_id);
                if let Err(error) = self.switch_model(&tab_id, &selector, None, false) {
                    self.set_error(&tab_id, format!("切换模型失败：{error}"));
                    return Err(format!("切换模型失败：{error}"));
                }
                if cancelled_retry {
                    self.retry_after_switch.insert(tab_id.clone());
                }
                if let Some(level) = level {
                    let level = omp_core::model_catalog::canonical_thinking_level(&level)
                        .unwrap_or(level);
                    if let Err(error) = self.send(
                        &task_id,
                        "set_thinking_level",
                        serde_json::json!({"level": level}),
                    ) {
                        self.set_error(&tab_id, format!("切换思考等级失败：{error}"));
                        return Err(format!("切换思考等级失败：{error}"));
                    }
                }
            }
            Command::SetThinking { task_id, level } => {
                let Some(level) = omp_core::model_catalog::canonical_thinking_level(&level)
                    .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
                else {
                    return Err(format!("不支持的思考等级：{level}"));
                };
                let Some(tab_id) = self.tab_id(&task_id) else {
                    // 与 SetModel 一致：会话未连接时共享偏好已保存，恢复会话后 Prompt 链路会再下发
                    return Ok(());
                };
                self.send(
                    &task_id,
                    "set_thinking_level",
                    serde_json::json!({"level": level}),
                )
                .map_err(|error| {
                    self.set_error(&tab_id, format!("切换思考等级失败：{error}"));
                    format!("切换思考等级失败：{error}")
                })?;
            }
            Command::SetFastMode { task_id, enabled } => {
                let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接")?;
                let request_id = self.send_request(
                    &tab_id,
                    "set_fast_mode",
                    serde_json::json!({"enabled": enabled}),
                )?;
                self.fast_mode_latest
                    .insert(tab_id.clone(), request_id.clone());
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                self.pending_fast_mode
                    .insert(request_id, (task_id, enabled));
            }
            Command::SetSlowMode { task_id, enabled } => {
                let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接")?;
                let request_id = self.send_request(
                    &tab_id,
                    "set_slow_mode",
                    serde_json::json!({"enabled": enabled}),
                )?;
                self.slow_mode_latest
                    .insert(tab_id.clone(), request_id.clone());
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                self.pending_slow_mode
                    .insert(request_id, (task_id, enabled));
            }
        }
        Ok(())
    }

    /// 命令通道等待时长：默认 200ms，有等待节流到期的发布时提前唤醒。
    fn next_command_timeout(&self) -> Duration {
        let base = Duration::from_millis(200);
        let Some(earliest) = self
            .dirty_publish
            .iter()
            .map(|tab| {
                self.last_publish_at
                    .get(tab)
                    .map(|at| PUBLISH_THROTTLE.saturating_sub(at.elapsed()))
                    .unwrap_or(Duration::ZERO)
            })
            .min()
        else {
            return base;
        };
        earliest.max(Duration::from_millis(1)).min(base)
    }

    /// 到期的待发布 tab 立即发布，未到期的留到下一个节流窗口。
    fn flush_due_publishes(&mut self) {
        if self.dirty_publish.is_empty() {
            return;
        }
        let due: Vec<String> = self
            .dirty_publish
            .iter()
            .filter(|tab| {
                self.last_publish_at
                    .get(*tab)
                    .is_none_or(|at| at.elapsed() >= PUBLISH_THROTTLE)
            })
            .cloned()
            .collect();
        for tab in due {
            self.dirty_publish.remove(&tab);
            self.publish(&tab);
        }
    }

    /// 高频事件路径延迟发布：同 tab 在 PUBLISH_THROTTLE 窗口内合并成一次克隆与推送。
    fn defer_publish(&mut self, task_id: &str) {
        self.dirty_publish.insert(task_id.to_owned());
    }

    fn publish(&mut self, task_id: &str) {
        self.last_publish_at.insert(task_id.to_owned(), Instant::now());
        let Some((signature, key, cached_plan)) =
            self.transcripts.get(task_id).map(|transcript| {
                let signature = PlanScanSignature::from(transcript);
                let key = if !transcript.session_id.is_empty() {
                    transcript.session_id.clone()
                } else {
                    self.identities
                        .get(task_id)
                        .cloned()
                        .unwrap_or_else(|| task_id.to_owned())
                };
                let cached = self
                    .plan_cache
                    .get(task_id)
                    .filter(|(cached_signature, _)| cached_signature == &signature)
                    .map(|(_, text)| text.clone());
                (signature, key, cached)
            })
        else {
            return;
        };
        let plan = match cached_plan {
            Some(text) => text,
            None => {
                let text = self
                    .transcripts
                    .get(task_id)
                    .map(|transcript| {
                        omp_core::plan_detect::latest_plan_text(&transcript.messages)
                    })
                    .unwrap_or_default();
                if self.plan_cache.len() >= 256 && !self.plan_cache.contains_key(task_id) {
                    self.plan_cache.clear();
                }
                self.plan_cache
                    .insert(task_id.to_owned(), (signature, text.clone()));
                text
            }
        };
        if !plan.trim().is_empty()
            && self
                .saved_plans
                .get(task_id)
                .is_none_or(|(saved_key, saved)| saved_key != &key || saved != &plan)
        {
            match omp_core::session_plan::save_plan(&self.dirs, &key, &plan) {
                Ok(()) => {
                    self.saved_plans.insert(task_id.to_owned(), (key, plan));
                }
                Err(error) => log::warn!("保存会话计划失败：{error}"),
            }
        }
        if let Some(transcript) = self.transcripts.get(task_id) {
            let _ = self.updates.send(Update::Transcript {
                task_id: task_id.into(),
                transcript: transcript.clone(),
            });
            if let Some(real_id) = self.identities.get(task_id) {
                let _ = self.updates.send(Update::Transcript {
                    task_id: real_id.clone(),
                    transcript: transcript.clone(),
                });
            }
        }
    }

    fn register_goal(&mut self, tab_id: &str) {
        let real_id = self.identities.get(tab_id).cloned();
        let Some(real_id) = real_id else {
            return;
        };
        if self.pending_goals.contains_key(tab_id) {
            if self.pending_goals[tab_id].request_id.is_none() {
                self.send_pending_goal(tab_id);
            }
            return;
        }
        let Some((path, goal)) = [tab_id, real_id.as_str()].into_iter().find_map(|session| {
            let path = self
                .dirs
                .data_dir()
                .join("ompdesktop/goals")
                .join(format!("{session}.json"));
            let bytes = std::fs::read(&path).ok()?;
            let goal = serde_json::from_slice::<Value>(&bytes).ok()?;
            Some((path, goal))
        }) else {
            return;
        };
        let Some(mut payload) = goal.as_object().cloned() else {
            return;
        };
        if let Some(budget) = payload.remove("tokenBudget") {
            payload.insert("token_budget".into(), budget);
        }
        payload.insert("op".into(), Value::String("create".into()));
        self.pending_goals.insert(
            tab_id.into(),
            PendingGoal {
                payload: Value::Object(payload),
                path,
                request_id: None,
            },
        );
        self.send_pending_goal(tab_id);
    }

    fn send_pending_goal(&mut self, tab_id: &str) {
        let Some(goal) = self.pending_goals.get(tab_id) else {
            return;
        };
        let payload = goal.payload.clone();
        if !self.ready_tabs.contains(tab_id) {
            return;
        }
        match self.send_request(tab_id, "goal", payload) {
            Ok(request_id) => {
                if let Some(goal) = self.pending_goals.get_mut(tab_id) {
                    goal.request_id = Some(request_id);
                }
            }
            Err(error) => self.set_error(tab_id, format!("登记会话目标失败：{error}")),
        }
    }

    fn retain_goal(&mut self, tab_id: &str) {
        let Some(goal) = self.pending_goals.remove(tab_id) else {
            return;
        };
        let bytes = match serde_json::to_vec(&goal.payload) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::warn!("序列化会话目标失败：{error}");
                return;
            }
        };
        if let Err(error) = omp_core::file_storage::atomic_write(&goal.path, &bytes) {
            log::warn!("保留会话目标失败：{error}");
        }
    }

    fn session_created(&mut self, tab_id: &str, value: &Value) {
        let Some(real_id) = session_id_from_state(value) else {
            return;
        };
        if real_id.is_empty() || real_id == tab_id {
            return;
        }
        self.identities.insert(tab_id.into(), real_id.clone());
        if let Some(selector) = self.selected_models.remove(tab_id) {
            self.selected_models.insert(real_id.clone(), selector);
        }
        if self.lean_tabs.contains(tab_id) {
            if let Err(error) =
                omp_core::session_lean::set_lean(&self.dirs, &[real_id.clone()], true)
            {
                self.set_error(tab_id, format!("登记精简模式失败：{error}"));
            }
        }
        if let Err(error) =
            crate::session_prompt::migrate_session_bindings(&self.dirs, tab_id, &real_id)
        {
            self.set_error(tab_id, format!("迁移人格/记忆绑定失败：{error}"));
        }
        let file = session_file_from_state(value).unwrap_or_default();
        if !file.is_empty() {
            if let Err(error) = omp_core::desktop_sessions::mark(&self.dirs, &[file.clone()]) {
                log::warn!("登记桌面会话来源失败：{error}");
            }
        }
        let title = value
            .get("sessionName")
            .or_else(|| value.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("新会话");
        let lean = self.lean_tabs.contains(tab_id);
        let session = SessionMeta {
            id: real_id.clone(),
            title: title.into(),
            cwd: self.workspaces.get(tab_id).cloned().unwrap_or_default(),
            file,
            modified: crate::workbench::now_ms() as f64 / 1000.0,
            owned: true,
            lean,
            ..Default::default()
        };
        self.register_goal(tab_id);
        let alive = omp_core::agent::shared_registry()
            .processes()
            .contains_key(tab_id);
        let _ = self.updates.send(Update::SessionAlive {
            task_id: real_id.clone(),
            alive,
        });
        let _ = self.updates.send(Update::SessionCreated {
            task_id: tab_id.into(),
            session,
        });
        self.sync_fast_mode_state(tab_id, value);
        self.sync_slow_mode_state(tab_id, value);
    }

    fn sync_fast_mode_state(&mut self, tab_id: &str, value: &Value) {
        let state = value.get("state").unwrap_or(value);
        let Some(enabled) = state
            .get("fastModeEnabled")
            .or_else(|| state.get("fastMode"))
            .and_then(Value::as_bool)
        else {
            return;
        };
        let task_id = self
            .identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.into());
        let _ = self.updates.send(Update::FastMode {
            task_id,
            enabled,
            supported: state.get("fastModeSupported").and_then(Value::as_bool) == Some(true),
            error: None,
        });
    }

    fn sync_slow_mode_state(&mut self, tab_id: &str, value: &Value) {
        let state = value.get("state").unwrap_or(value);
        let Some(supported) = state.get("slowModeSupported").and_then(Value::as_bool) else {
            return;
        };
        let task_id = self
            .identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.into());
        let _ = self.updates.send(Update::SlowMode {
            task_id,
            enabled: state.get("slowModeEnabled").and_then(Value::as_bool) == Some(true),
            supported,
            scope: state
                .get("slowModeScope")
                .and_then(Value::as_str)
                .unwrap_or("session")
                .to_string(),
            error: None,
        });
    }

    fn apply_event(&mut self, event: omp_core::host::Event) {
        match event {
            omp_core::host::Event::Frame { tab_id, frame } => {
                let Ok(mut value) = serde_json::from_str::<Value>(&frame) else {
                    return;
                };
                let kind = value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let mut skip_transcript_frame = false;
                if let Some(id) = value.get("id").and_then(Value::as_str).map(str::to_owned) {
                    if let Some(request) = self.pending.remove(&id) {
                        let command = request.command;
                        if let Some((tab_id, rpc_command, tag)) = self.rpc_waiters.remove(&id) {
                            let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                            let result = if response_failed(&value) {
                                Err(response_error(&value, "请求失败"))
                            } else {
                                Ok(value
                                    .get("payload")
                                    .or_else(|| value.get("data"))
                                    .cloned()
                                    .unwrap_or_else(|| value.clone()))
                            };
                            let _ = self.updates.send(Update::RpcResult {
                                task_id,
                                command: rpc_command,
                                tag,
                                result,
                            });
                            return;
                        }
                        if kind == "response" {
                            if command == "abort_and_restore_queue" {
                                let task_id = self
                                    .identities
                                    .get(&tab_id)
                                    .cloned()
                                    .unwrap_or_else(|| tab_id.clone());
                                if response_failed(&value) {
                                    let _ = self.send(&tab_id, "abort", serde_json::json!({}));
                                    let _ =
                                        self.send(&tab_id, "abort_bash", serde_json::json!({}));
                                    let _ = self.updates.send(Update::QueueRestored {
                                        task_id: task_id.clone(),
                                        steering: Vec::new(),
                                        follow_up: Vec::new(),
                                    });
                                    self.notice(&tab_id, "恢复队列失败，已改用兼容中止");
                                } else {
                                    let payload = value
                                        .get("payload")
                                        .or_else(|| value.get("data"))
                                        .unwrap_or(&value);
                                    let steering = prompt_texts(payload, &["steering"]);
                                    let follow_up =
                                        prompt_texts(payload, &["followUp", "follow_up"]);
                                    let _ = self.updates.send(Update::QueueRestored {
                                        task_id: task_id.clone(),
                                        steering,
                                        follow_up,
                                    });
                                }
                                self.set_run_state(&tab_id, false, None);
                                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                    transcript.busy = false;
                                    transcript.awaiting_response = false;
                                }
                                self.defer_publish(&tab_id);
                                if let Some(recovery) = self.recovery_requests.remove(&id) {
                                    if response_failed(&value) {
                                        self.finish_recovery_restart(&recovery.tab_id);
                                    } else {
                                        self.finish_recovery_continue(&recovery);
                                    }
                                }
                            }
                            if command == "goal" {
                                self.sync_goal_state(
                                    &tab_id,
                                    value
                                        .get("payload")
                                        .or_else(|| value.get("data"))
                                        .unwrap_or(&value),
                                );
                                if let Some((goal_tab, _)) = self
                                    .pending_goals
                                    .iter()
                                    .find(|(_, goal)| goal.request_id.as_deref() == Some(id.as_str()))
                                {
                                    let goal_tab = goal_tab.clone();
                                    if response_succeeded(&value) {
                                        if let Some(goal) = self.pending_goals.remove(&goal_tab) {
                                            if let Err(error) = std::fs::remove_file(&goal.path) {
                                                log::warn!("清理已登记目标文件失败：{error}");
                                            }
                                        }
                                    } else {
                                        let error = response_error(&value, "创建会话目标失败");
                                        self.retain_goal(&goal_tab);
                                        self.set_error(&goal_tab, error.clone());
                                        self.set_run_state(&goal_tab, false, Some(error));
                                    }
                                }
                            }
                            if command == "get_messages_page" {
                                if let Some(payload) = value.get_mut("payload") {
                                    self.restore_response(&tab_id, payload);
                                } else if let Some(payload) = value.get_mut("data") {
                                    self.restore_response(&tab_id, payload);
                                }
                            }
                            if command == "get_state" {
                                if let Some(payload) =
                                    value.get("payload").or_else(|| value.get("data"))
                                {
                                    self.sync_model_state(&tab_id, payload);
                                    self.session_created(&tab_id, payload);
                                    let state = payload.get("state").unwrap_or(payload);
                                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                        transcript.apply_state_snapshot(state);
                                        self.defer_publish(&tab_id);
                                    }
                                }
                            }
                            if command == "negotiate_protocol" && response_succeeded(&value) {
                                let payload = value
                                    .get("payload")
                                    .or_else(|| value.get("data"))
                                    .unwrap_or(&value);
                                let version = payload
                                    .get("protocolVersion")
                                    .or_else(|| payload.get("protocol_version"))
                                    .or_else(|| value.get("protocolVersion"))
                                    .and_then(Value::as_u64);
                                if let Some(version) = version {
                                    self.protocol_versions.insert(tab_id.clone(), version);
                                    self.emit_rpc_diagnostics();
                                }
                            }
                            if command == "set_model" {
                                if let Some((target_tab, recovery, restoring, requested)) =
                                    self.pending_model_switch.remove(&id)
                                {
                                    if response_succeeded(&value) {
                                        let reported = value
                                            .get("model")
                                            .or_else(|| value.get("selector"))
                                            .and_then(Value::as_str)
                                            .map(str::to_owned)
                                            .unwrap_or_default();
                                        let selector = if reported.is_empty() {
                                            requested
                                        } else {
                                            reported
                                        };
                                        if !selector.is_empty() {
                                            self.session_models
                                                .insert(target_tab.clone(), selector.clone());
                                            let task_id = self
                                                .identities
                                                .get(&target_tab)
                                                .cloned()
                                                .unwrap_or_else(|| target_tab.clone());
                                            let _ = self.updates.send(Update::ModelSwitched {
                                                task_id,
                                                selector,
                                            });
                                        }
                                        if let Some(state) = self.retry_states.get_mut(&target_tab)
                                        {
                                            state.model_switched();
                                        }
                                        if self.retry_after_switch.remove(&target_tab) {
                                            self.apply_reliability_action(
                                                &target_tab,
                                                crate::reliability::ReliabilityAction::RetryNow,
                                            );
                                        }
                                        if let Some(original) = recovery {
                                            let state = self
                                                .retry_states
                                                .entry(target_tab.clone())
                                                .or_default();
                                            if restoring {
                                                state.fallback_recovery = None;
                                                let _ = self.send(&target_tab, "prompt", serde_json::json!({"message": "/retry", "streamingBehavior": "followUp"}));
                                                self.notice(
                                                    &target_tab,
                                                    &format!("已切回原模型 {original}"),
                                                );
                                            } else {
                                                state.schedule_recovery(
                                                    &original,
                                                    crate::workbench::now_ms(),
                                                    &self.reliability,
                                                );
                                            }
                                        }
                                    } else {
                                        self.retry_after_switch.remove(&target_tab);
                                        let error = value
                                            .get("error")
                                            .and_then(Value::as_str)
                                            .unwrap_or("切换模型失败");
                                        self.notice(&target_tab, error);
                                    }
                                }
                            }
                            if command == "set_fast_mode"
                                && self.fast_mode_latest.get(&tab_id).map(String::as_str)
                                    == Some(id.as_str())
                            {
                                if let Some((task_id, enabled)) = self.pending_fast_mode.remove(&id)
                                {
                                    self.fast_mode_latest.remove(&tab_id);
                                    let task_id =
                                        self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                                    let error = if response_succeeded(&value) {
                                        None
                                    } else {
                                        Some(
                                            value
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("极速模式切换失败")
                                                .to_string(),
                                        )
                                    };
                                    let _ = self.updates.send(Update::FastMode {
                                        task_id,
                                        enabled: error.is_none() && enabled,
                                        supported: true,
                                        error,
                                    });
                                }
                            }
                            if command == "set_slow_mode"
                                && self.slow_mode_latest.get(&tab_id).map(String::as_str)
                                    == Some(id.as_str())
                            {
                                if let Some((task_id, enabled)) = self.pending_slow_mode.remove(&id)
                                {
                                    self.slow_mode_latest.remove(&tab_id);
                                    let task_id =
                                        self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                                    let error = if response_succeeded(&value) {
                                        None
                                    } else {
                                        Some(
                                            value
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("低优先级模式切换失败")
                                                .to_string(),
                                        )
                                    };
                                    // omp 回的是生效后的真实值，以它为准；scope 由状态帧 sync_slow_mode_state 维护。
                                    let applied = value.as_bool().unwrap_or(enabled);
                                    let _ = self.updates.send(Update::SlowMode {
                                        task_id,
                                        enabled: error.is_none() && applied,
                                        supported: true,
                                        scope: String::new(),
                                        error,
                                    });
                                }
                            }
                            if command == "get_available_models" {
                                if let Some(payload) =
                                    value.get("payload").or_else(|| value.get("data"))
                                {
                                    if let Some(models) =
                                        payload.get("models").and_then(Value::as_array)
                                    {
                                        let mut options = Vec::new();
                                        let mut thinking = HashMap::new();
                                        for model in models {
                                            let id = model
                                                .get("id")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default();
                                            let provider = model
                                                .get("provider")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default();
                                            if !id.is_empty() && !provider.is_empty() {
                                                let selector = format!("{provider}/{id}");
                                                let reasoning = model
                                                    .get("reasoning")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(true);
                                                let spec = model.get("thinking").map(|thinking| {
                                                    omp_core::model_catalog::ThinkingSpec {
                                                        efforts: thinking
                                                            .get("efforts")
                                                            .and_then(Value::as_array)
                                                            .into_iter()
                                                            .flatten()
                                                            .filter_map(Value::as_str)
                                                            .map(str::to_owned)
                                                            .collect(),
                                                        ..Default::default()
                                                    }
                                                });
                                                let levels =
                                                    omp_core::model_catalog::thinking_levels_for(
                                                        reasoning,
                                                        spec.as_ref(),
                                                    );
                                                thinking.insert(selector, levels);
                                                options.push((provider.into(), id.into()));
                                            }
                                        }
                                        self.model_options.insert(tab_id.clone(), options.clone());
                                        let _ = self.updates.send(Update::Models {
                                            task_id: tab_id.clone(),
                                            models: options,
                                            thinking: thinking.clone(),
                                        });
                                        if let Some(real_id) = self.identities.get(&tab_id) {
                                            let _ = self.updates.send(Update::Models {
                                                task_id: real_id.clone(),
                                                models: self.model_options[&tab_id].clone(),
                                                thinking: thinking.clone(),
                                            });
                                        }
                                    }
                                }
                            }
                            if let Some(mut deferred) = self.after_response.remove(&id) {
                                let failed = response_failed(&value);
                                if failed {
                                    // 切模型/思考等级失败不应该吃掉用户的消息：
                                    // 记一条提示后继续把提示词发出去。
                                    let error = response_error(&value, "切换模型或思考等级失败");
                                    self.notice(
                                        &deferred.task_id,
                                        &format!("{error}，已按当前设置继续发送"),
                                    );
                                }
                                if failed {
                                    // 直接把提示词发出去，不再等下一层 after_response。
                                    if let Err(error) =
                                        self.queue_or_send(&deferred.task_id, deferred.payload)
                                    {
                                        self.set_error(&deferred.task_id, error.clone());
                                        self.set_run_state(
                                            &deferred.task_id,
                                            false,
                                            Some(error),
                                        );
                                    }
                                } else if let Some(level) = deferred.thinking.take() {
                                    match self.send_request(
                                        &deferred.task_id,
                                        "set_thinking_level",
                                        serde_json::json!({"level": level}),
                                    ) {
                                        Ok(id) => {
                                            self.after_response.insert(id, deferred);
                                        }
                                        Err(error) => {
                                            // 发送思考等级失败：提示词照样发出去，
                                            // 不能因为它没送达就把用户输入丢掉。
                                            self.notice(
                                                &deferred.task_id,
                                                &format!("{error}，已按当前设置继续发送"),
                                            );
                                            if let Err(error) = self.queue_or_send(
                                                &deferred.task_id,
                                                deferred.payload,
                                            ) {
                                                self.set_error(&deferred.task_id, error.clone());
                                                self.set_run_state(
                                                    &deferred.task_id,
                                                    false,
                                                    Some(error),
                                                );
                                            }
                                        }
                                    }
                                } else if let Err(error) =
                                    self.queue_or_send(&deferred.task_id, deferred.payload)
                                {
                                    self.set_error(&deferred.task_id, error.clone());
                                    self.set_run_state(&deferred.task_id, false, Some(error));
                                }
                            }
                            if response_failed(&value) {
                                let error = response_error(&value, "请求失败");
                                // 历史分页失败只写 history_error（状态条芯片 + 重试入口），
                                // 不写 last_error：会话本身照常运行，写 last_error 会被判成异常（红点）。
                                let history_failed = command == "get_messages_page";
                                // session_busy 在 60 秒预算内退避重试；stale_cursor 旧游标
                                // 已失效，改为从第一页重启一次；都不把错误提前甩给用户。
                                let retrying_history = history_failed
                                    && if is_stale_cursor_error(&value) {
                                        self.restart_history_after_stale_cursor(&tab_id)
                                    } else if is_session_busy_error(&value) {
                                        self.schedule_history_retry(&tab_id)
                                    } else {
                                        false
                                    };
                                if history_failed {
                                    // 失败帧不能进 Transcript.apply_frame，否则它会把
                                    // last_error 写进红色横幅并让会话被判成异常。
                                    skip_transcript_frame = true;
                                } else if command == "abort_and_restore_queue" {
                                    // 已在上方按成功/失败分别处理并回传队列。
                                } else if matches!(
                                    command.as_str(),
                                    "set_event_filter"
                                        | "get_available_models"
                                        | "negotiate_protocol"
                                        | "set_ask_dialog"
                                        | "set_subagent_subscription"
                                        | "get_state"
                                ) {
                                    self.record_init_degraded(
                                        &tab_id,
                                        &format!("{command} 失败：{error}"),
                                    );
                                    self.notice(
                                        &tab_id,
                                        &format!("RPC 初始化 {command} 失败，已降级：{error}"),
                                    );
                                } else {
                                    self.set_error(&tab_id, error.clone());
                                }
                                if history_failed && !retrying_history {
                                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                        transcript.set_history_error(Some(format!(
                                            "加载历史失败：{error}"
                                        )));
                                    }
                                    self.finish_history(&tab_id);
                                }
                                if command == "prompt" {
                                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                        transcript.busy = false;
                                        transcript.awaiting_response = false;
                                        self.defer_publish(&tab_id);
                                    }
                                    self.active_turns.remove(&tab_id);
                                    self.set_run_state(&tab_id, false, Some(error.clone()));
                                    self.finish_management_run(&tab_id, false, &error);
                                }
                            }
                        }
                    }
                }
                let remote_tab = self
                    .workspaces
                    .get(&tab_id)
                    .is_some_and(|cwd| cwd.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX));
                let owns_engine_retry = kind == "auto_retry_start" && {
                    let code = self
                        .transcripts
                        .get(&tab_id)
                        .and_then(|transcript| transcript.last_error_status)
                        .unwrap_or(0);
                    let retry_enabled = self.reliability.retry_enabled;
                    let codes = self.reliability.retry_error_codes.clone();
                    crate::reliability::desktop_owns_engine_retry(
                        retry_enabled,
                        code,
                        &codes,
                        remote_tab,
                    )
                };
                if owns_engine_retry {
                    // 桌面层接管引擎重试：中止引擎自己的退避，退避文案与状态位静音。
                    self.retry_takeover.insert(tab_id.clone());
                    let _ = self.send(&tab_id, "abort_retry", serde_json::json!({}));
                }
                let retry_takeover = self.retry_takeover.contains(&tab_id)
                    && matches!(kind.as_str(), "auto_retry_start" | "auto_retry_end");
                if matches!(
                    kind.as_str(),
                    "btw_delta"
                        | "btw_record"
                        | "subagent_lifecycle"
                        | "subagent_progress"
                        | "todo_auto_clear"
                ) {
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = self.updates.send(Update::Frame {
                        task_id,
                        frame: value.clone(),
                    });
                }
                if kind == "session_info_update" {
                    self.sync_model_state(&tab_id, &value);
                    self.session_created(&tab_id, &value);
                }
                if kind == "model_changed" {
                    self.sync_model_state(&tab_id, &value);
                }
                if kind == "extension_ui_request" {
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let request_id = value
                        .get("id")
                        .or_else(|| value.get("requestId"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if request_id.is_empty() {
                        return;
                    }
                    let method = value
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    // `cancel` 是引擎收回待确认请求的单向通知（targetId 指向原请求），
                    // 不是新的弹窗请求：按 targetId 出队并让界面收起对应弹窗，不回响应。
                    if method == "cancel" {
                        let target_id = value
                            .get("targetId")
                            .or_else(|| value.get("target_id"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        log::debug!(
                            "扩展 UI 取消帧 tab={tab_id} request_id={request_id} target_id={target_id}"
                        );
                        if !target_id.is_empty() {
                            if let Some(pending) = self.approvals.remove(&target_id) {
                                let _ = self.updates.send(Update::ApprovalCancelled {
                                    task_id: pending.task_id,
                                    request_id: target_id,
                                });
                            }
                        }
                        return;
                    }
                    let yolo = self.session_modes.get(&tab_id).map(String::as_str) == Some("yolo")
                        || self
                            .identities
                            .get(&tab_id)
                            .and_then(|id| self.session_modes.get(id))
                            .map(String::as_str)
                            == Some("yolo");
                    if yolo {
                        let fields = match method {
                            "ask" => crate::workbench::automatic_ask_fields(&value),
                            "form" => crate::workbench::automatic_form_fields(&value),
                            "select" => crate::ui_request::automatic_approval_fields(&value),
                            _ => None,
                        };
                        if let Some(fields) = fields {
                            let _ = self.respond_ui(&tab_id, &request_id, &fields);
                            return;
                        }
                    }
                    if matches!(method, "setStatus" | "setWidget") {
                        if method == "setStatus" {
                            let _ = self.updates.send(Update::ExtensionStatus {
                                task_id: task_id.clone(),
                                request: value.clone(),
                            });
                        }
                        if method == "setWidget" {
                            let _ = self.updates.send(Update::ExtensionWidget {
                                task_id: task_id.clone(),
                                widget: value.clone(),
                            });
                        }
                        let _ = self.respond_ui(&tab_id, &request_id, &serde_json::json!({}));
                        return;
                    }
                    if matches!(method, "notify" | "open_url") {
                        let fields = if method == "notify" {
                            let _ = self.updates.send(Update::ExtensionNotice {
                                text: crate::extension_widgets::notify_text(&value),
                                task_id: task_id.clone(),
                            });
                            serde_json::json!({"confirmed": true})
                        } else {
                            if let Some(url) = value.get("url").and_then(Value::as_str) {
                                if url.starts_with("https://") || url.starts_with("http://") {
                                    let _ = std::process::Command::new("explorer").arg(url).spawn();
                                }
                            }
                            serde_json::json!({"confirmed": true})
                        };
                        let _ = self.respond_ui(&tab_id, &request_id, &fields);
                        return;
                    }
                    // 只有六类弹窗方法进队列：setTitle / set_editor_text 等单向通知与未来未知
                    // 方法不能落进确认弹窗兜底（会渲染成空白「OMP 请求确认」）。
                    if !matches!(
                        method,
                        "select" | "confirm" | "input" | "editor" | "ask" | "form"
                    ) {
                        log::debug!(
                            "忽略非弹窗扩展 UI 请求 tab={tab_id} request_id={request_id} method={method}"
                        );
                        return;
                    }
                    let received_at_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|duration| duration.as_millis() as i64)
                        .unwrap_or(0);
                    self.approvals.insert(
                        request_id.clone(),
                        PendingApproval {
                            task_id: task_id.clone(),
                            request: value.clone(),
                            received_at_ms,
                        },
                    );
                    let _ = self.updates.send(Update::Approval {
                        task_id,
                        request: value,
                        received_at_ms,
                    });
                    return;
                }
                if kind == "ready" {
                    self.mark_ready(&tab_id);
                    if self.recovery_continue.remove(&tab_id) {
                        let _ = self.send(
                            &tab_id,
                            "prompt",
                            serde_json::json!({
                                "message": crate::reliability::recovery_continue_prompt(),
                                "streamingBehavior": "followUp"
                            }),
                        );
                    }
                    return;
                }
                if kind == "goal_updated" {
                    self.sync_goal_state(
                        &tab_id,
                        value
                            .get("payload")
                            .or_else(|| value.get("data"))
                            .unwrap_or(&value),
                    );
                }
                if kind == "tool_execution_end" {
                    let session_id = self
                        .transcripts
                        .get(&tab_id)
                        .map(|transcript| transcript.session_id.clone())
                        .filter(|id| !id.is_empty())
                        .or_else(|| self.identities.get(&tab_id).cloned())
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = omp_core::tool_output::spill_frame_tool_output(
                        &self.dirs,
                        &session_id,
                        &mut value,
                    );
                }
                let terminal = kind != "agent_end"
                    || (value.get("awaitingAsyncWork").and_then(Value::as_bool) != Some(true)
                        && value.get("isTerminal").and_then(Value::as_bool) != Some(false));
                let restoring_history =
                    self.restored.contains(&tab_id) || self.expecting_history.contains(&tab_id);
                let now_ms = crate::workbench::now_ms().max(0) as u64;
                if kind == "agent_start" && !restoring_history {
                    self.active_turns.insert(tab_id.clone());
                    self.retry_takeover.remove(&tab_id);
                    self.nudge_deadlines.remove(&tab_id);
                    self.turn_activities
                        .entry(tab_id.clone())
                        .or_default()
                        .note_turn_start(now_ms);
                } else {
                    let activity = self.turn_activities.entry(tab_id.clone()).or_default();
                    activity.note_turn_progress(&kind, now_ms);
                    if kind == "agent_end" && terminal && !restoring_history {
                        activity.mark_inactive();
                    }
                }
                if kind == "message_update" {
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.set_recovery_phase(Some("idle"));
                    }
                }
                if self.recovery_attempts.get(&tab_id).copied().unwrap_or(0) > 0
                    && self
                        .turn_activities
                        .get(&tab_id)
                        .is_some_and(|activity| activity.responded)
                {
                    self.recovery_attempts.insert(tab_id.clone(), 0);
                }
                if matches!(kind.as_str(), "agent_start" | "agent_end") {
                    self.set_run_state(&tab_id, kind == "agent_start" || !terminal, None);
                }
                if kind == "session_settled" {
                    // 引擎保证此刻无运行/排队/流转：yielded agent_end 之后 running 只能靠它收口，
                    // 否则 running 恒真会让 is_session_busy 卡住，待发队列永远不出队。
                    if self.running.get(&tab_id).copied().unwrap_or(false) {
                        self.set_run_state(&tab_id, false, None);
                    }
                    if self.active_turns.remove(&tab_id) {
                        let task_id = self
                            .identities
                            .get(&tab_id)
                            .cloned()
                            .unwrap_or_else(|| tab_id.clone());
                        self.dirty_publish.remove(&tab_id);
                        self.publish(&tab_id);
                        let _ = self.updates.send(Update::TurnFinished { task_id });
                    }
                    self.finish_management_run(&tab_id, true, "");
                }
                let system_line = crate::reliability::frame_system_line(&kind, &value, retry_takeover);
                // 攒页期间到达会改转录的实时帧：先把已攒页提交进转录，后续页退回逐页追加。
                if self.history_pages.contains_key(&tab_id)
                    && kind != "response"
                    && (!skip_transcript_frame || system_line.is_some())
                {
                    let full = self.history_full.contains(&tab_id);
                    self.commit_history_pages(&tab_id, full);
                    self.history_flushed.insert(tab_id.clone());
                }
                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                    if !skip_transcript_frame {
                        transcript.apply_frame(&value);
                    }
                    if let Some((line_kind, text)) = system_line {
                        transcript.push_system_line(line_kind, text);
                    }
                    self.defer_publish(&tab_id);
                }
                if kind == "auto_retry_end" {
                    self.retry_takeover.remove(&tab_id);
                }
                if kind == "agent_end" && terminal && !restoring_history {
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.set_retry_in_flight(false);
                    }
                    self.retry_takeover.remove(&tab_id);
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let snapshot = self.transcripts.get(&tab_id).cloned().unwrap_or_default();
                    let failed = snapshot.last_error.is_some()
                        || snapshot
                            .last_stop_reason
                            .as_deref()
                            .is_some_and(|reason| matches!(reason, "error" | "aborted" | "failed"));
                    let code = snapshot.last_error_status.unwrap_or(0);
                    let error_text = snapshot.last_error.clone().unwrap_or_default();
                    let failure_at = snapshot
                        .last_failure_at
                        .unwrap_or_else(crate::workbench::now_ms);
                    // 回合以错误收尾（用户主动中断/取消重试除外）：运行态记 Failed，
                    // 状态条与侧栏据此标红「异常」，而不是被 TurnFinished 写成「已完成」。
                    let cancelled = snapshot
                        .last_stop_reason
                        .as_deref()
                        .is_some_and(|reason| {
                            matches!(reason, "aborted" | "interrupted" | "cancelled")
                        })
                        || snapshot.last_error.as_deref().is_some_and(|error| {
                            error.trim().to_ascii_lowercase().starts_with("retry cancel")
                        });
                    let abnormal = !cancelled
                        && (snapshot.last_error.is_some()
                            || snapshot
                                .last_stop_reason
                                .as_deref()
                                .is_some_and(omp_core::session_transcript::is_failure_stop_reason));
                    if abnormal {
                        let reason = if error_text.is_empty() {
                            "本轮执行失败".to_owned()
                        } else {
                            error_text.clone()
                        };
                        self.set_run_state(&tab_id, false, Some(reason));
                    }
                    if self.active_turns.remove(&tab_id) {
                        // 先发布转录再发回合结束：通知分级读 last_stop_reason，
                        // 不能让它落在 80ms 节流窗口后面读到上一回合。
                        self.dirty_publish.remove(&tab_id);
                        self.publish(&tab_id);
                        let _ = self.updates.send(Update::TurnFinished { task_id });
                    }
                    let settings = self.reliability.clone();
                    let available = self.model_candidates(&tab_id);
                    let current = self.current_model(&tab_id);
                    let state = self.retry_states.entry(tab_id.clone()).or_default();
                    if failed {
                        let actions = state.on_turn_finished(
                            true,
                            true,
                            code,
                            &error_text,
                            failure_at,
                            &current,
                            &available,
                            crate::workbench::now_ms(),
                            &settings,
                        );
                        for action in actions {
                            self.apply_reliability_action(&tab_id, action);
                        }
                    } else {
                        state.on_turn_finished(
                            false,
                            true,
                            0,
                            "",
                            0,
                            &current,
                            &available,
                            crate::workbench::now_ms(),
                            &settings,
                        );
                        if let Some(turn_key) =
                            crate::reliability::detect_empty_turn(&snapshot.messages)
                        {
                            let actions =
                                state.on_empty_turn(&turn_key, settings.empty_turn_resume_enabled);
                            if actions.is_empty()
                                && state.empty_turn_attempts
                                    >= crate::reliability::EMPTY_TURN_RESUME_LIMIT
                                && state.handled_turn_key.as_deref() != Some(turn_key.as_str())
                            {
                                let text = crate::reliability::empty_turn_gave_up(
                                    state.empty_turn_attempts,
                                );
                                self.notice(&tab_id, &text);
                            }
                            for action in actions {
                                self.apply_reliability_action(&tab_id, action);
                            }
                        }
                    }
                    self.nudge_deadlines.remove(&tab_id);
                    if failed {
                        self.maybe_repair_max_tokens(&tab_id, &error_text, &current);
                    }
                    self.finish_management_run(&tab_id, !failed, &error_text);
                }
            }
            omp_core::host::Event::Exit {
                tab_id,
                ..
            } if self.cross_sessions.contains(&tab_id) => {
                self.close_cross_session(&tab_id);
            }
            omp_core::host::Event::Exit {
                tab_id,
                code,
                detail,
            } => {
                let remote_tab = self
                    .workspaces
                    .get(&tab_id)
                    .is_some_and(|cwd| cwd.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX));
                if remote_tab {
                    // 远程会话进程退出：保留会话条目与历史，标记连接丢失供告警条展示。
                    self.running.insert(tab_id.clone(), false);
                    self.active_turns.remove(&tab_id);
                    self.retry_takeover.remove(&tab_id);
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.busy = false;
                        transcript.awaiting_response = false;
                        transcript.last_error =
                            Some(crate::connection_banner::DISCONNECTED_TEXT.to_string());
                        self.defer_publish(&tab_id);
                    }
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = self.updates.send(Update::ConnectionLost {
                        task_id: task_id.clone(),
                    });
                    let _ = self.updates.send(Update::ReliabilityNotice {
                        task_id,
                        text: crate::connection_banner::DISCONNECTED_TEXT.to_string(),
                    });
                    return;
                }
                let stderr = detail.clone().unwrap_or_default();
                let reason = crate::session_exit_reason::classify_omp_exit(&stderr);
                if let Some(reason) = reason {
                    if self.exit_guides.should_show(reason) {
                        if let Some(guidance) = crate::session_exit_reason::exit_guidance(reason) {
                            self.notice(&tab_id, guidance);
                        }
                    }
                }
                let fallback_model = crate::settings::store::load(&self.dirs)
                    .map(|values| values.default_model)
                    .unwrap_or_default();
                let recorded = crate::session_exit_reason::restore_failed_model(&stderr);
                let usable_recorded = (!recorded.is_empty()
                    && self
                        .model_candidates(&tab_id)
                        .iter()
                        .any(|candidate| candidate.selector == recorded))
                .then_some(recorded.as_str())
                .unwrap_or("");
                let tried = self.fallback_fired.entry(tab_id.clone()).or_default();
                if let Some(fallback) = crate::session_exit_reason::pick_session_fallback(
                    reason,
                    tried,
                    &fallback_model,
                    usable_recorded,
                ) {
                    tried.insert(fallback);
                    use crate::session_exit_reason::SessionFallback;
                    let (kind, model, resume, text) = match fallback {
                        SessionFallback::Model => {
                            let label = if fallback_model.trim().is_empty() {
                                "默认模型".to_string()
                            } else {
                                fallback_model.clone()
                            };
                            (
                                "model",
                                (!fallback_model.trim().is_empty()).then(|| fallback_model.clone()),
                                false,
                                format!("模型 {label} 不可用，已回退 omp 默认模型并重开会话"),
                            )
                        }
                        SessionFallback::SessionModel => {
                            let model = if fallback_model.trim().is_empty() {
                                usable_recorded.to_string()
                            } else {
                                fallback_model.clone()
                            };
                            (
                                "session-model",
                                Some(model.clone()),
                                false,
                                format!(
                                    "该会话记录的模型已失效，已改用 {model} 重新打开（对话记录不丢）"
                                ),
                            )
                        }
                        SessionFallback::Resume => (
                            "resume",
                            None,
                            true,
                            "原历史会话不存在（可能已被删除），已自动新建会话".to_string(),
                        ),
                    };
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = self.updates.send(Update::SessionFallback {
                        task_id,
                        kind: kind.to_string(),
                        model,
                        resume,
                        text,
                    });
                }
                self.tabs.remove(&tab_id);
                self.clear_task_state(&tab_id);
                self.goal_states.remove(&tab_id);
                self.restoring_models.remove(&tab_id);
                self.resume_plan_tabs.remove(&tab_id);
                self.session_modes.remove(&tab_id);
                self.finish_management_run(&tab_id, false, "会话进程提前退出");
                self.running.insert(tab_id.clone(), false);
                self.active_turns.remove(&tab_id);
                self.restored.remove(&tab_id);
                self.expecting_history.remove(&tab_id);
                self.approvals
                    .retain(|_, request| request.task_id != tab_id);
                self.lean_tabs.remove(&tab_id);
                self.pending_goals.remove(&tab_id);
                // 进程没了但界面可能还挂着「已发送」的提示词：
                // 把失败显式回填，界面才会清掉发送态并把草稿还原回来。
                let exit_error = detail
                    .clone()
                    .or_else(|| code.map(|code| format!("omp 退出（{code}）")))
                    .unwrap_or_else(|| "会话进程已退出".to_string());
                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                    transcript.busy = false;
                    transcript.awaiting_response = false;
                    transcript.last_error = Some(exit_error.clone());
                    self.defer_publish(&tab_id);
                }
                self.set_run_state(&tab_id, false, Some(exit_error.clone()));
                self.set_error(&tab_id, exit_error);
                let _ = self.updates.send(Update::Closed {
                    task_id: tab_id.clone(),
                });
                if let Some(real_id) = self.identities.get(&tab_id) {
                    let _ = self.updates.send(Update::Closed {
                        task_id: real_id.clone(),
                    });
                }
                if self.refresh_catalog(true).is_err() {
                    let _ = self.refresh_catalog(false);
                }
            }
            omp_core::host::Event::Other { tab_id, name, payload } => {
                let cross_tab_id = payload
                    .get("tabId")
                    .and_then(Value::as_str)
                    .or(tab_id.as_deref())
                    .unwrap_or_default();
                if name == omp_core::cross_session_bridge::EVENT_FRAME {
                    let Some(frame) = payload.get("frame").and_then(Value::as_str) else {
                        return;
                    };
                    if cross_tab_id.is_empty() {
                        return;
                    }
                    if self.cross_session_closed.contains(cross_tab_id) {
                        // 会话已关闭：桥退出后的迟到帧丢弃，避免写回已关闭会话。
                    } else if self.tabs.contains_key(cross_tab_id) {
                        self.apply_event(omp_core::host::Event::Frame {
                            tab_id: cross_tab_id.to_string(),
                            frame: frame.to_string(),
                        });
                    } else {
                        self.cross_session_frames
                            .entry(cross_tab_id.to_string())
                            .or_default()
                            .push(frame.to_string());
                    }
                } else if name == omp_core::cross_session_bridge::EVENT_CLOSED {
                    self.cross_session_frames.remove(cross_tab_id);
                    if !cross_tab_id.is_empty() {
                        self.close_cross_session(cross_tab_id);
                    }
                } else if name == omp_core::cross_session::EVENT_STARTED {
                    if let Some(event) = omp_core::cross_session::parse_event(&payload) {
                        self.mirror_cross_session(&event);
                        let _ = self.updates.send(Update::CrossSessionStarted { event });
                    }
                } else if name == omp_core::cross_session::EVENT_AWAITING_UI {
                    if let Some(event) = omp_core::cross_session::parse_event(&payload) {
                        let _ = self.updates.send(Update::CrossSessionAwaitingUi { event });
                    }
                }
            }
            _ => {}
        }
    }
}

/// `set_event_filter` 订阅的事件白名单：缺哪类帧就收不到（对齐 Tauri session-events.ts）。
pub(crate) const EVENT_FILTER: &[&str] = &[
    "agent_start",
    "agent_end",
    "turn_end",
    "message_start",
    "message_update",
    "message_end",
    "tool_execution_start",
    "tool_execution_update",
    "tool_execution_end",
    "session_info_update",
    "model_changed",
    "thinking_level_changed",
    "extension_ui_request",
    "prompt_result",
    "session_settled",
    "notice",
    "command_output",
    "btw_delta",
    "btw_record",
    "subagent_lifecycle",
    "subagent_progress",
    "goal_updated",
    "queue_update",
    "auto_retry_start",
    "auto_retry_end",
    "auto_compaction_start",
    "auto_compaction_end",
    "manual_compaction_start",
    "manual_compaction_end",
    "retry_fallback_applied",
    "retry_fallback_succeeded",
    "todo_auto_clear",
    "config_warnings_changed",
    "advisor_yielded",
    "advisor_catchup_start",
    "advisor_catchup_end",
    "ttsr_triggered",
    "extension_error",
];

pub(crate) const LEAN_CLI_FLAGS: &[&str] = &["--no-skills", "--no-extensions", "--no-lsp"];

/// 解析远程项目键 `remote:<hostId>:<workspace>` 为主机与远端工作区；本机项目返回 `Ok(None)`。
pub(crate) fn remote_target_for_project(
    dirs: &omp_core::host::AppDirs,
    cwd: &str,
) -> Result<Option<(String, String)>, String> {
    let Some(rest) = cwd.strip_prefix(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX) else {
        return Ok(None);
    };
    let Some((host_id, workspace)) = rest.split_once(':') else {
        return Err(format!("远程项目键格式不正确：{cwd}"));
    };
    if host_id.trim().is_empty() || !omp_core::sidebar_state::is_remote_path_like(workspace) {
        return Err(format!("远程项目键缺少主机或远端路径：{cwd}"));
    }
    let backend = omp_core::sidebar_state::ProjectsState::load(dirs)
        .ok()
        .and_then(|state| {
            state
                .projects
                .get(cwd)
                .and_then(|meta| meta.remote.as_ref())
                .map(|remote| remote.backend.clone())
        })
        .unwrap_or_else(|| "omp".into());
    if !backend.eq_ignore_ascii_case("omp") {
        return Err(format!("暂不支持 {backend} 远程项目会话"));
    }
    Ok(Some((host_id.to_string(), workspace.to_string())))
}

pub(crate) fn lean_cli_flags() -> Vec<String> {
    LEAN_CLI_FLAGS
        .iter()
        .map(|flag| (*flag).to_owned())
        .collect()
}

pub(crate) fn lean_allowed_tools() -> Vec<String> {
    ["read", "edit", "write", "bash", "grep", "glob"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// The current GPUI injector adds language/persona/memory/guardrail text; named desktop segments are omitted.
pub(crate) fn trim_lean_injections(text: &str) -> Option<String> {
    let mut kept = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let desktop_segment = ["[askTool]", "[challengeGate]"]
            .iter()
            .any(|marker| trimmed.starts_with(marker));
        if !desktop_segment {
            kept.push(line);
        }
    }
    let text = kept.join("\n");
    (!text.trim().is_empty()).then_some(text)
}

// 唤醒回调只弱持有发送端：SessionActor 释放后通道断开，worker 可正常退出。
fn weak_waker(
    commands: &Arc<Sender<Command>>,
    pending: Arc<std::sync::atomic::AtomicBool>,
) -> events::Waker {
    let weak = Arc::downgrade(commands);
    Arc::new(move || {
        use std::sync::atomic::Ordering;
        // 命令通道里已有未消费的 Wake 时不再重复入队：事件仍在队列里，
        // actor 醒来后的 drain_events 会一并取走。
        if pending.swap(true, Ordering::SeqCst) {
            return;
        }
        let sent = weak
            .upgrade()
            .is_some_and(|commands| commands.send(Command::Wake).is_ok());
        if !sent {
            pending.store(false, Ordering::SeqCst);
        }
    })
}

pub struct SessionActor {
    commands: Option<Arc<Sender<Command>>>,
    updates: Receiver<Update>,
    worker: Option<thread::JoinHandle<()>>,
}

impl SessionActor {
    pub fn new(dirs: omp_core::host::AppDirs) -> Self {
        events::install();
        let (command_tx, command_rx) = mpsc::channel();
        let command_tx = Arc::new(command_tx);
        let wake_pending = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waker = weak_waker(&command_tx, wake_pending.clone());
        events::set_waker(&waker);
        let (update_tx, update_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let _waker = waker;
            Actor::new(dirs, command_rx, update_tx, wake_pending).run();
        });
        let actor = Self {
            commands: Some(command_tx),
            updates: update_rx,
            worker: Some(worker),
        };
        if let Some(commands) = &actor.commands {
            let _ = commands.send(Command::LoadCatalog);
        }
        actor
    }

    pub fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    pub fn drain(&self) -> Vec<Update> {
        self.updates.try_iter().collect()
    }
}

impl Drop for SessionActor {
    fn drop(&mut self) {
        drop(self.commands.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn ui_response(request_id: &str, fields: &Value) -> String {
    let mut response = serde_json::json!({"type": "extension_ui_response", "id": request_id});
    if let Some(values) = fields.as_object() {
        for (key, value) in values {
            response[key] = value.clone();
        }
    }
    response.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor_with_updates() -> (
        Actor,
        omp_core::host::AppDirs,
        tempfile::TempDir,
        Receiver<Update>,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let (_commands, commands) = mpsc::channel();
        let (updates, receiver) = mpsc::channel();
        assert!(omp_core::app_state::initialize(&dirs));
        (
            Actor::new(
                dirs.clone(),
                commands,
                updates,
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ),
            dirs,
            temp,
            receiver,
        )
    }

    fn actor() -> (Actor, omp_core::host::AppDirs, tempfile::TempDir) {
        let (actor, dirs, temp, _) = actor_with_updates();
        (actor, dirs, temp)
    }

    #[test]
    fn wake_command_is_a_no_op() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        actor.handle(Command::Wake).unwrap();
        assert!(updates.try_recv().is_err());
    }

    #[test]
    fn weak_waker_does_not_keep_actor_channel_alive() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(tx);
        let pending = Arc::new(AtomicBool::new(false));
        let waker = weak_waker(&tx, pending.clone());
        waker();
        waker();
        assert!(matches!(rx.try_recv(), Ok(Command::Wake)));
        // 未消费唤醒前重复触发不重复入队。
        assert!(rx.try_recv().is_err());
        // actor 消费 Wake 后清标志，下一次事件唤醒重新入队。
        pending.store(false, Ordering::SeqCst);
        waker();
        assert!(matches!(rx.try_recv(), Ok(Command::Wake)));
        drop(tx);
        pending.store(false, Ordering::SeqCst);
        waker();
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn user_stop_cancels_pending_model_recovery() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-recovery";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .retry_states
            .insert(tab_id.into(), crate::reliability::RetryState::default());
        actor.restoring_models.insert(tab_id.into());
        actor.cancel_user_task(tab_id);
        assert!(!actor.restoring_models.contains(tab_id));
        assert!(actor.retry_states[tab_id].fallback_recovery.is_none());
        assert_eq!(actor.retry_states[tab_id].generation, 1);
    }

    #[test]
    fn abort_and_restore_queue_restores_before_going_idle() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-stop";
        let real_id = "real-stop";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.identities.insert(tab_id.into(), real_id.into());
        actor.running.insert(tab_id.into(), true);
        let mut transcript = Transcript::default();
        transcript.busy = true;
        transcript.awaiting_response = true;
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.pending.insert(
            "stop-1".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "abort_and_restore_queue".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id": "stop-1",
                "type": "response",
                "success": true,
                "payload": {"steering": ["插队"], "followUp": ["后续一", "后续二"]}
            }),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(
            matches!(
                updates.first(),
                Some(Update::QueueRestored { task_id, steering, follow_up })
                    if task_id == real_id
                        && steering == &vec!["插队".to_string()]
                        && follow_up == &vec!["后续一".to_string(), "后续二".to_string()]
            ),
            "队列恢复必须先于空闲状态: {updates:?}"
        );
        assert_eq!(actor.running.get(tab_id), Some(&false));
        let transcript = &actor.transcripts[tab_id];
        assert!(!transcript.busy && !transcript.awaiting_response);
        assert!(
            updates.iter().any(|update| matches!(update, Update::RunState { task_id, running: false, .. } if task_id == real_id)),
            "应转空闲: {updates:?}"
        );
    }

    #[test]
    fn fast_mode_ack_only_applies_to_the_latest_request() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-fast";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        for (request, enabled) in [("fast-1", true), ("fast-2", false)] {
            actor.pending.insert(
                request.into(),
                PendingRequest {
                    tab_id: tab_id.to_string(),
                    command: "set_fast_mode".into(),
                    deadline: Instant::now() + Duration::from_secs(180),
                },
            );
            actor
                .pending_fast_mode
                .insert(request.into(), (tab_id.into(), enabled));
            actor.fast_mode_latest.insert(tab_id.into(), request.into());
        }
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-1", "type": "response", "ok": true}),
        );
        assert!(updates.try_iter().next().is_none());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-2", "type": "response", "ok": false, "error": "不支持"}),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert_eq!(updates.len(), 1);
        assert!(
            matches!(&updates[0], Update::FastMode { task_id, enabled: false, supported: true, error: Some(error) }
            if task_id == tab_id && error == "不支持")
        );
    }

    #[test]
    fn fast_mode_ack_follows_the_wire_alias_after_session_id_migration() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-alias";
        let real_id = "real-session";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.identities.insert(tab_id.into(), real_id.into());
        actor.pending.insert(
            "fast-1".into(),
            PendingRequest {
                tab_id: tab_id.to_string(),
                command: "set_fast_mode".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor
            .pending_fast_mode
            .insert("fast-1".into(), (tab_id.into(), true));
        actor
            .fast_mode_latest
            .insert(tab_id.into(), "fast-1".into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-1", "type": "response", "ok": true}),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(
            matches!(&updates[0], Update::FastMode { task_id, enabled: true, supported: true, error: None }
            if task_id == real_id)
        );
    }

    #[test]
    fn request_carries_rpc_id_type_and_payload() {
        let request = serde_json::json!({"id":"ui-1","type":"prompt","message":"你好","streamingBehavior":"followUp"});
        assert_eq!(request["type"], "prompt");
        assert_eq!(request["message"], "你好");
        assert_eq!(request["streamingBehavior"], "followUp");
    }

    #[test]
    fn session_state_accepts_id_file_and_wrapped_payload() {
        assert_eq!(
            session_id_from_state(&serde_json::json!({"sessionId": "real-1"})).as_deref(),
            Some("real-1")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({"state": {"sessionId": "real-2"}}))
                .as_deref(),
            Some("real-2")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({"sessionFile": "/tmp/real-3.jsonl"}))
                .as_deref(),
            Some("real-3")
        );
        assert_eq!(
            session_id_from_state(
                &serde_json::json!({"state": {"sessionFile": "/tmp/real-4.jsonl"}})
            )
            .as_deref(),
            Some("real-4")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({
                "sessionFile": "C:/sessions/2026-12-20T02-59-00-000Z_real-5.jsonl"
            }))
            .as_deref(),
            Some("real-5")
        );
        assert_eq!(session_id_from_state(&serde_json::json!({})), None);
    }

    #[test]
    fn rpc_response_accepts_legacy_and_current_success_fields() {
        assert!(response_succeeded(&serde_json::json!({"ok": true})));
        assert!(response_succeeded(&serde_json::json!({"success": true})));
        assert!(!response_succeeded(&serde_json::json!({"ok": false})));
        assert!(!response_succeeded(&serde_json::json!({"success": false})));
        assert!(!response_succeeded(&serde_json::json!({})));

        let (mut actor, _dirs, _temp) = actor();
        actor.pending.insert(
            "filter-1".into(),
            PendingRequest {
                tab_id: "gpui-new-ready".into(),
                command: "set_event_filter".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor.apply_event(omp_core::host::Event::Frame {
            tab_id: "gpui-new-ready".into(),
            frame: serde_json::json!({
                "id": "filter-1",
                "type": "response",
                "command": "set_event_filter",
                "success": true
            })
            .to_string(),
        });
        assert!(
            !actor.ready_tabs.contains("gpui-new-ready"),
            "可选能力应答不再代表协议 ready"
        );
        assert!(!actor.pending.contains_key("filter-1"));
    }

    #[test]
    fn ready_marks_protocol_ready_before_optional_capabilities() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-ready-filter";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.ready_started.insert(tab_id.into(), Instant::now());
        actor.pending.insert(
            "filter".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_event_filter".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"ready"}));
        assert!(actor.ready_tabs.contains(tab_id), "ready 不能等待可选能力");
        assert!(!actor.ready_started.contains_key(tab_id));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"filter", "type":"response", "ok":false, "error":"不支持事件过滤"
            }),
        );
        assert!(actor.ready_tabs.contains(tab_id));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::ReliabilityNotice { text, .. } if text.contains("不支持事件过滤")
        )));
    }

    #[test]
    fn request_timeout_is_observable_and_prompt_stops_running() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-timeout";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.running.insert(tab_id.into(), true);
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.pending.insert(
            "prompt-timeout".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now() - Duration::from_secs(1),
            },
        );
        actor.expire_requests();
        assert!(!actor.pending.contains_key("prompt-timeout"));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. }
                if error.contains("请求超时") && error.contains("180")
        )));
        assert!(!actor.running[tab_id]);
        assert!(actor.transcripts[tab_id]
            .last_error
            .as_deref()
            .unwrap()
            .contains("180"));
    }

    #[test]
    fn ready_timeout_is_observable_and_closes_the_tab() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-ready-timeout";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .ready_started
            .insert(tab_id.into(), Instant::now() - Duration::from_secs(181));
        actor.expire_ready_tabs();
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. } if error.contains("ready 超时")
        )));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::Closed { task_id } if task_id == tab_id
        )));
        assert!(!actor.tabs.contains_key(tab_id));
    }

    #[test]
    fn exit_clears_all_deferred_and_history_state() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-exit";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.pending.insert(
            "p".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now(),
            },
        );
        actor.after_response.insert(
            "p".into(),
            DeferredPrompt {
                task_id: tab_id.into(),
                payload: serde_json::json!({}),
                thinking: None,
            },
        );
        actor
            .pending_model_switch
            .insert("m".into(), (tab_id.into(), None, false, "provider/model".into()));
        actor
            .pending_fast_mode
            .insert("f".into(), (tab_id.into(), true));
        actor
            .history_waiters
            .insert(tab_id.into(), vec![(tab_id.into(), serde_json::json!({}))]);
        actor.ready_started.insert(tab_id.into(), Instant::now());
        actor.apply_event(omp_core::host::Event::Exit {
            tab_id: tab_id.into(),
            code: None,
            detail: None,
        });
        assert!(actor.pending.is_empty());
        assert!(actor.after_response.is_empty());
        assert!(actor.pending_model_switch.is_empty());
        assert!(actor.pending_fast_mode.is_empty());
        assert!(actor.history_waiters.is_empty());
        assert!(actor.ready_started.is_empty());
    }

    #[test]
    fn failed_goal_ack_keeps_draft_and_emits_error() {
        let (mut actor, dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-failure";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", Some(100)).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor
            .identities
            .insert(tab_id.into(), "real-goal-failure".into());
        actor.pending_goals.insert(tab_id.into(), PendingGoal {
            payload: serde_json::json!({"op":"create","objective":"完成目标","token_budget":100}),
            path: path.clone(),
            request_id: Some("goal-request".into()),
        });
        actor.pending.insert(
            "goal-request".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "goal".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"goal-request", "type":"response", "ok":false, "error":"目标被拒绝"
            }),
        );
        assert!(path.exists(), "失败目标草稿必须保留");
        assert!(!actor.pending_goals.contains_key(tab_id));
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some("目标被拒绝")
        );
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. } if error == "目标被拒绝"
        )));
    }

    #[test]
    fn successful_goal_ack_removes_draft_and_pending_request() {
        let (mut actor, dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-success";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", None).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor
            .identities
            .insert(tab_id.into(), "real-goal-success".into());
        actor.pending_goals.insert(
            tab_id.into(),
            PendingGoal {
                payload: serde_json::json!({"op":"create","objective":"完成目标"}),
                path: path.clone(),
                request_id: Some("goal-request".into()),
            },
        );
        actor.pending.insert(
            "goal-request".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "goal".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id":"goal-request", "type":"response", "ok":true}),
        );
        assert!(!path.exists());
        assert!(!actor.pending_goals.contains_key(tab_id));
        assert!(!actor.pending.contains_key("goal-request"));
    }

    fn cross_started(tab_id: &str, cwd: &str) -> omp_core::cross_session::CrossSessionEvent {
        omp_core::cross_session::CrossSessionEvent {
            tab_id: tab_id.to_owned(),
            cwd: cwd.to_owned(),
            title: "跨项目".into(),
            request_id: String::new(),
            method: String::new(),
        }
    }

    fn cross_other(name: &str, tab_id: &str, payload: Value) -> omp_core::host::Event {
        omp_core::host::Event::Other {
            tab_id: Some(tab_id.to_owned()),
            name: name.to_owned(),
            payload,
        }
    }

    #[test]
    fn started_mirrors_cross_session_without_spawning() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let event = cross_started("cross-mirror", "F:/other");
        actor.apply_event(cross_other(
            omp_core::cross_session::EVENT_STARTED,
            &event.tab_id,
            serde_json::json!({"tabId": event.tab_id, "cwd": event.cwd}),
        ));
        assert_eq!(actor.tabs["cross-mirror"], "cross-mirror");
        assert_eq!(actor.workspaces["cross-mirror"], "F:/other");
        assert!(actor.transcripts.contains_key("cross-mirror"));
        assert!(actor.queued_history.contains("cross-mirror"));
        assert!(actor.restored.contains("cross-mirror"));
        assert!(!actor.identities.contains_key("cross-mirror"));
        assert!(!omp_core::agent::shared_registry().processes().contains_key("cross-mirror"));
        assert!(updates.try_iter().any(|update| matches!(update, Update::CrossSessionStarted { .. })));
    }

    #[test]
    fn early_cross_ready_is_buffered_and_replayed_once() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor.apply_event(cross_other(
            omp_core::cross_session_bridge::EVENT_FRAME,
            "cross-early",
            serde_json::json!({"tabId": "cross-early", "frame": r#"{"type":"ready"}"#}),
        ));
        assert!(!actor.transcripts.contains_key("cross-early"));
        assert_eq!(actor.cross_session_frames["cross-early"].len(), 1);
        let event = cross_started("cross-early", "F:/other");
        actor.apply_event(cross_other(
            omp_core::cross_session::EVENT_STARTED,
            &event.tab_id,
            serde_json::json!({"tabId": event.tab_id, "cwd": event.cwd}),
        ));
        assert!(actor.ready_tabs.contains("cross-early"));
        assert!(!actor.cross_session_frames.contains_key("cross-early"));
        assert!(!actor.queued_history.contains("cross-early"));
    }

    #[test]
    fn cross_started_ready_frame_closed_keeps_mirror() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let event = cross_started("cross-lifecycle", "F:/other");
        actor.apply_event(cross_other(
            omp_core::cross_session::EVENT_STARTED,
            &event.tab_id,
            serde_json::json!({"tabId": event.tab_id, "cwd": event.cwd}),
        ));
        updates.try_iter().for_each(drop);
        for frame in [
            serde_json::json!({"type": "ready"}),
            serde_json::json!({"type": "agent_start"}),
            serde_json::json!({"type": "extension_ui_request", "id": "ask-1", "method": "ask", "title": "确认"}),
        ] {
            actor.apply_event(cross_other(
                omp_core::cross_session_bridge::EVENT_FRAME,
                "cross-lifecycle",
                serde_json::json!({"tabId": "cross-lifecycle", "frame": frame.to_string()}),
            ));
        }
        assert!(actor.running["cross-lifecycle"]);
        assert!(actor.transcripts["cross-lifecycle"].busy);
        assert!(updates.try_iter().any(|update| matches!(update, Update::Approval { .. })));
        actor.apply_event(cross_other(
            omp_core::cross_session_bridge::EVENT_CLOSED,
            "cross-lifecycle",
            serde_json::json!({"tabId": "cross-lifecycle"}),
        ));
        assert!(!actor.running["cross-lifecycle"]);
        assert!(!actor.transcripts["cross-lifecycle"].busy);
        assert!(!actor.transcripts["cross-lifecycle"].awaiting_response);
        assert!(actor.approvals.is_empty());
        assert!(actor.cross_session_closed.contains("cross-lifecycle"));
        assert!(actor.tabs.contains_key("cross-lifecycle"));
        assert!(actor.transcripts.contains_key("cross-lifecycle"));
        assert!(actor.workspaces.contains_key("cross-lifecycle"));
        assert!(updates.try_iter().any(|update| matches!(update, Update::SessionAlive { task_id, alive: false } if task_id == "cross-lifecycle")));
        assert!(updates.try_iter().any(|update| matches!(update, Update::Closed { task_id } if task_id == "cross-lifecycle")));
        let result = actor.handle(Command::Open {
            task_id: "cross-lifecycle".into(),
            cwd: "F:/other".into(),
            resume: "real-session".into(),
            restore: false,
            approval_mode: None,
            run_id: None,
            lean: false,
            model: None,
            resume_model: None,
        });
        assert!(result.is_err());
    }

    #[test]
    fn cross_open_reuses_existing_mirror_without_history_replay() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor.cross_sessions.insert("cross-open".into());
        actor.tabs.insert("cross-open".into(), "cross-open".into());
        actor.restored.insert("cross-open".into());
        actor.handle(Command::Open {
            task_id: "cross-open".into(),
            cwd: "F:/other".into(),
            resume: "real-session".into(),
            restore: false,
            approval_mode: None,
            run_id: None,
            lean: false,
            model: None,
            resume_model: None,
        }).unwrap();
        assert!(!actor.expecting_history.contains("cross-open"));
        assert!(actor.restored.contains("cross-open"));
        assert!(!omp_core::agent::shared_registry().processes().contains_key("cross-open"));
        assert_eq!(actor.history_loaded.get("cross-open"), None);
    }

    #[test]
    fn closed_cross_session_does_not_touch_normal_tab() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        actor.tabs.insert("normal".into(), "normal".into());
        actor.running.insert("normal".into(), true);
        actor.approvals.insert(
            "normal-ask".into(),
            PendingApproval {
                task_id: "normal".into(),
                request: serde_json::json!({"id": "normal-ask"}),
                received_at_ms: 1,
            },
        );
        let event = cross_started("cross-isolated", "F:/other");
        actor.apply_event(cross_other(
            omp_core::cross_session::EVENT_STARTED,
            &event.tab_id,
            serde_json::json!({"tabId": event.tab_id, "cwd": event.cwd}),
        ));
        updates.try_iter().for_each(drop);
        actor.apply_event(cross_other(
            omp_core::cross_session_bridge::EVENT_CLOSED,
            "cross-isolated",
            serde_json::json!({"tabId": "cross-isolated"}),
        ));
        assert!(actor.running["normal"]);
        assert!(actor.approvals.contains_key("normal-ask"));
        assert!(actor.tabs.contains_key("normal"));
    }

    #[test]
    fn prompt_alias_waits_for_canonical_tab_history() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor.tabs.insert("cross-history".into(), "cross-history".into());
        actor.identities.insert("cross-history".into(), "real-history".into());
        actor.ready_tabs.insert("cross-history".into());
        actor.expecting_history.insert("cross-history".into());
        actor.queue_or_send("real-history", serde_json::json!({"message": "继续"})).unwrap();
        assert_eq!(actor.history_waiters["cross-history"].len(), 1);
    }

    fn apply_frame(actor: &mut Actor, tab_id: &str, value: Value) {
        actor.apply_event(omp_core::host::Event::Frame {
            tab_id: tab_id.into(),
            frame: value.to_string(),
        });
    }

    fn history_page_failure(
        actor: &mut Actor,
        tab_id: &str,
        id: &str,
        code: Option<&str>,
        message: &str,
    ) {
        actor.pending.insert(
            id.into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "get_messages_page".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        let mut frame = serde_json::json!({
            "id": id, "type": "response", "ok": false, "error": message
        });
        if let Some(code) = code {
            frame["code"] = Value::String(code.into());
        }
        apply_frame(actor, tab_id, frame);
    }

    #[test]
    fn busy_history_page_retries_until_budget_then_shows_error() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-busy-history";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.expecting_history.insert(tab_id.into());
        history_page_failure(
            &mut actor,
            tab_id,
            "busy-1",
            Some("session_busy"),
            "Cannot page messages while the session is changing",
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error, None);
        assert_eq!(transcript.history_error, None);
        assert_eq!(actor.history_retry_counts.get(tab_id).copied(), Some(1));
        assert!(actor.history_retry_due.contains_key(tab_id));
        assert!(!actor.history_done.contains(tab_id));
        actor.history_retry_started.insert(
            tab_id.into(),
            Instant::now() - HISTORY_RETRY_BUDGET - Duration::from_secs(1),
        );
        history_page_failure(
            &mut actor,
            tab_id,
            "busy-exhausted",
            Some("session_busy"),
            "Cannot page messages while the session is changing",
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error, None);
        assert!(transcript
            .history_error
            .as_deref()
            .is_some_and(|error| error.starts_with("加载历史失败：")));
        assert!(actor.history_done.contains(tab_id));
        assert!(actor.history_retry_due.is_empty());
        assert!(actor.history_retry_counts.is_empty());
        assert!(actor.history_retry_started.is_empty());
    }

    #[test]
    fn stale_cursor_restarts_once_then_errors_and_other_errors_fail_immediately() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-stale-cursor";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.expecting_history.insert(tab_id.into());
        actor
            .history_cursors
            .insert(tab_id.into(), Some("old-cursor".into()));
        actor.history_loaded.insert(tab_id.into(), 2);
        history_page_failure(
            &mut actor,
            tab_id,
            "stale-1",
            Some("stale_cursor"),
            "RPC message cursor is stale",
        );
        assert_eq!(actor.history_retry_counts.get(tab_id).copied(), None);
        assert!(actor.history_retry_due.contains_key(tab_id));
        assert_eq!(actor.history_cursors.get(tab_id), Some(&None));
        assert_eq!(actor.history_loaded.get(tab_id).copied(), Some(0));
        assert!(actor.history_stale_reset.contains(tab_id));
        assert_eq!(actor.transcripts.get(tab_id).unwrap().last_error, None);
        assert!(!actor.history_done.contains(tab_id));
        history_page_failure(
            &mut actor,
            tab_id,
            "stale-2",
            Some("stale_cursor"),
            "RPC message cursor is stale",
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error, None);
        assert!(transcript
            .history_error
            .as_deref()
            .is_some_and(|error| error.starts_with("加载历史失败：")));
        assert!(actor.history_done.contains(tab_id));

        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-bad-history";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.expecting_history.insert(tab_id.into());
        history_page_failure(
            &mut actor,
            tab_id,
            "broken-1",
            Some("bad_request"),
            "未知错误",
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error, None);
        assert_eq!(
            transcript.history_error.as_deref(),
            Some("加载历史失败：未知错误")
        );
        assert!(actor.history_done.contains(tab_id));
    }

    #[test]
    fn history_pages_keep_memory_window_and_full_mode_retains_all() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-window";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), None);
        actor.history_loaded.insert(tab_id.into(), 0);
        let mut messages = Vec::new();
        for turn in 0..210 {
            messages.push(serde_json::json!({
                "role": "user", "id": format!("u{turn}"), "content": format!("问题 {turn}")
            }));
            messages.push(serde_json::json!({
                "role": "assistant", "id": format!("a{turn}"), "content": format!("回答 {turn}"),
                "usage": {"total": 10}
            }));
        }
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({"messages": messages, "totalMessages": 420}),
        );
        let transcript = &actor.transcripts[tab_id];
        assert_eq!(transcript.messages.len(), 400);
        assert_eq!(transcript.messages.first().unwrap().id, "u10");
        assert!(transcript.history_window_trimmed);
        assert_eq!(transcript.archived_stats.tokens, 100);
        assert_eq!(actor.history_loaded[tab_id], 420);

        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), None);
        actor.history_loaded.insert(tab_id.into(), 0);
        actor.history_full.insert(tab_id.into());
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({"messages": messages, "totalMessages": 420}),
        );
        let transcript = &actor.transcripts[tab_id];
        assert_eq!(transcript.messages.len(), 420);
        assert!(!transcript.history_window_trimmed);
        assert!(transcript.retain_history_all);
        assert_eq!(transcript.messages.first().unwrap().id, "u0");
    }

    #[test]
    fn full_history_first_page_failure_preserves_existing_window() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-full-history-failure";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[
            serde_json::json!({"role":"user","id":"u1","content":"保留的问题"}),
            serde_json::json!({"role":"assistant","id":"a1","content":"保留的回答"}),
        ]);
        actor.transcripts.insert(tab_id.into(), transcript);
        actor
            .handle(Command::ReloadHistory {
                task_id: tab_id.into(),
                full: true,
            })
            .unwrap();
        assert_eq!(actor.transcripts[tab_id].messages.len(), 2);
        history_page_failure(
            &mut actor,
            tab_id,
            "full-page-failed",
            Some("bad_request"),
            "首页失败",
        );
        assert_eq!(actor.transcripts[tab_id].messages.len(), 2);
        assert_eq!(actor.transcripts[tab_id].messages[0].id, "u1");
        assert!(actor.transcripts[tab_id]
            .history_error
            .as_deref()
            .is_some_and(|error| error.contains("首页失败")));
    }

    #[test]
    fn reload_history_ignores_stale_page_response() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-stale-page";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.pending.insert(
            "stale-page".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "get_messages_page".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor
            .handle(Command::ReloadHistory {
                task_id: tab_id.into(),
                full: false,
            })
            .unwrap();
        assert!(!actor.pending.contains_key("stale-page"));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id": "stale-page", "type": "response", "ok": true,
                "payload": {"messages": [{"role": "user", "id": "old", "content": "旧页"}]}
            }),
        );
        assert!(actor.transcripts[tab_id].messages.is_empty(), "迟到的旧页响应不能写入新历史");
        assert!(actor.transcripts[tab_id].history_error.is_none());
    }

    #[test]
    fn history_pages_append_in_chronological_order() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-order";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        let mut transcript = Transcript::default();
        transcript
            .restore_messages(&[serde_json::json!({"role": "user", "id": "q1", "content": "问题"})]);
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor
            .history_cursors
            .insert(tab_id.into(), Some("page-2".into()));
        actor.history_loaded.insert(tab_id.into(), 1);
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({
                "messages": [{"role": "assistant", "id": "a1", "content": "结果"}],
                "totalMessages": 2
            }),
        );
        let ids = actor
            .transcripts
            .get(tab_id)
            .unwrap()
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["q1", "a1"]);
    }

    #[test]
    fn history_pages_buffer_until_last_page_and_commit_once() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-buffer";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), None);
        actor.history_loaded.insert(tab_id.into(), 0);
        // 模拟已收到第一页（含下一页游标）：攒在缓冲里，不碰转录。
        actor.history_pages.insert(
            tab_id.into(),
            vec![
                serde_json::json!({"role": "user", "id": "u1", "content": "问题"}),
                serde_json::json!({"role": "assistant", "id": "a1", "content": "回答"}),
            ],
        );
        actor.history_cursors.insert(tab_id.into(), Some("p2".into()));
        actor.history_loaded.insert(tab_id.into(), 2);
        assert!(actor.transcripts[tab_id].messages.is_empty());
        // 末页到达：一次性合并两页并提交。
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({
                "messages": [{"role": "user", "id": "u2", "content": "追问"}],
                "totalMessages": 3
            }),
        );
        let ids = actor.transcripts[tab_id]
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["u1", "a1", "u2"]);
        assert!(actor.history_done.contains(tab_id));
        assert!(!actor.history_pages.contains_key(tab_id));
        assert_eq!(actor.history_loaded[tab_id], 3);
        assert!(!actor.transcripts[tab_id].history_loading);
    }

    #[test]
    fn live_frame_flushes_buffered_history_and_later_pages_append() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-flush";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), Some("p2".into()));
        actor.history_pages.insert(
            tab_id.into(),
            vec![serde_json::json!({"role": "user", "id": "u1", "content": "旧问题"})],
        );
        actor.history_loaded.insert(tab_id.into(), 1);
        // 攒页期间到达实时帧：先提交已攒页，再应用该帧。
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type": "message_end",
                "message": {"role": "user", "id": "live-1", "content": "实时消息"}
            }),
        );
        assert!(actor.history_flushed.contains(tab_id));
        assert!(!actor.history_pages.contains_key(tab_id));
        let ids = actor.transcripts[tab_id]
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["u1", "live-1"]);
        // 后续页退回逐页追加。
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({
                "messages": [{"role": "assistant", "id": "a2", "content": "后续页"}],
                "totalMessages": 3
            }),
        );
        let ids = actor.transcripts[tab_id]
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["u1", "live-1", "a2"]);
        assert!(actor.history_done.contains(tab_id));
    }

    #[test]
    fn history_restored_flag_survives_until_finish_history() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-history-restored";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.restored.insert(tab_id.into());
        actor.expecting_history.insert(tab_id.into());
        actor.history_cursors.insert(tab_id.into(), None);
        actor.history_loaded.insert(tab_id.into(), 0);
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({"messages": [{"role": "user", "content": "hi"}], "totalMessages": 1}),
        );
        assert!(actor.history_done.contains(tab_id));
        assert!(!actor.restored.contains(tab_id));
        assert!(!actor.expecting_history.contains(tab_id));
        // 收尾后迟到的页响应必须忽略，不能把旧历史再塞一遍。
        actor.restore_response(
            tab_id,
            &mut serde_json::json!({"messages": [{"role": "user", "content": "stale"}], "totalMessages": 1}),
        );
        assert_eq!(actor.history_loaded.get(tab_id).copied(), Some(1));
    }

    fn finished_ids(updates: &mut Receiver<Update>) -> Vec<String> {
        updates
            .try_iter()
            .filter_map(|update| match update {
                Update::TurnFinished { task_id } => Some(task_id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn prompt_response_failure_is_not_a_successful_turn() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-prompt-failed";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.pending.insert(
            "prompt-failed".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"prompt-failed", "type":"response", "ok":false,
                "payload": {"ok": false, "error": "模型拒绝请求"},
                "error": "模型拒绝请求"
            }),
        );
        let emitted: Vec<_> = updates.try_iter().collect();
        assert!(
            !emitted
                .iter()
                .any(|update| matches!(update, Update::TurnFinished { .. })),
            "{emitted:?}"
        );
        assert!(
            emitted.iter().any(|update| matches!(update,
                Update::RunState { running: false, error: Some(error), .. } if error ==
                "模型拒绝请求"
            )),
            "{emitted:?}"
        );
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some("模型拒绝请求")
        );
    }

    #[test]
    fn real_terminal_turn_finishes_once_and_ignores_non_terminal_frames() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        for frame in [
            serde_json::json!({"type": "agent_end", "isTerminal": false}),
            serde_json::json!({"type": "agent_end", "awaitingAsyncWork": true}),
        ] {
            apply_frame(&mut actor, tab_id, frame);
            assert!(finished_ids(&mut updates).is_empty());
        }
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), [tab_id]);
    }

    #[test]
    fn historical_terminal_frames_do_not_finish_a_live_turn() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-history";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.expecting_history.insert(tab_id.into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert!(finished_ids(&mut updates).is_empty());
        actor.finish_history(tab_id);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), [tab_id]);
    }

    #[test]
    fn finished_turn_uses_only_the_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .identities
            .insert(tab_id.into(), "real-session".into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), ["real-session"]);
    }

    #[test]
    fn non_terminal_agent_end_keeps_management_run_open() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        let tab_id = "gpui-new-pending";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.management_runs.insert(tab_id.into(), run_id.clone());
        for frame in [
            serde_json::json!({"type": "agent_end", "isTerminal": false}),
            serde_json::json!({"type": "agent_end", "awaitingAsyncWork": true}),
        ] {
            actor.apply_event(omp_core::host::Event::Frame {
                tab_id: tab_id.into(),
                frame: frame.to_string(),
            });
            assert!(actor.running[tab_id]);
            assert!(actor.management_runs.contains_key(tab_id));
            let state = crate::management::load_schedules(&dirs).unwrap();
            assert_eq!(
                state
                    .runs
                    .iter()
                    .find(|run| run.id == run_id)
                    .unwrap()
                    .status,
                crate::management::ScheduleRunStatus::Running
            );
        }
    }

    #[test]
    fn session_settled_closes_yielded_turn_and_finishes_management_run() {
        let (mut actor, dirs, _temp, mut updates) = actor_with_updates();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        let tab_id = "gpui-new-settled";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .identities
            .insert(tab_id.into(), "real-session".into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.management_runs.insert(tab_id.into(), run_id.clone());
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_start"}));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_end", "awaitingAsyncWork": true}),
        );
        assert!(actor.running[tab_id]);
        assert_eq!(finished_ids(&mut updates), [] as [&str; 0]);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "session_settled"}),
        );
        assert!(!actor.running[tab_id]);
        assert_eq!(finished_ids(&mut updates), ["real-session"]);
        assert!(!actor.management_runs.contains_key(tab_id));
        let state = crate::management::load_schedules(&dirs).unwrap();
        assert_eq!(
            state
                .runs
                .iter()
                .find(|run| run.id == run_id)
                .unwrap()
                .status,
            crate::management::ScheduleRunStatus::Succeeded
        );
    }

    #[test]
    fn ui_response_echoes_request_id_and_typed_answers() {
        let response: Value = serde_json::from_str(&ui_response(
            "ui-7",
            &serde_json::json!({"confirmed": true}),
        ))
        .unwrap();
        assert_eq!(response["type"], "extension_ui_response");
        assert_eq!(response["id"], "ui-7");
        assert_eq!(response["confirmed"], true);
        assert!(response.get("ok").is_none());
    }

    #[test]
    fn approvals_use_the_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor.session_created("gpui-new-1", &serde_json::json!({"sessionId": "real-1"}));
        updates.try_iter().for_each(drop);
        apply_frame(
            &mut actor,
            "gpui-new-1",
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "form-1",
                "method": "form",
                "html": "<form><input name='choice' value='recommended' checked></form>"
            }),
        );
        assert_eq!(actor.approvals["form-1"].task_id, "real-1");
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::Approval { task_id, received_at_ms, .. }
                if task_id == "real-1" && received_at_ms > 0
        )));
    }

    #[test]
    fn non_interactive_requests_are_acknowledged_without_approval() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-status";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        for (id, method) in [
            ("status-1", "setStatus"),
            ("widget-1", "setWidget"),
            ("notify-1", "notify"),
        ] {
            actor.apply_event(omp_core::host::Event::Frame {
                tab_id: tab_id.into(),
                frame: serde_json::json!({
                    "type": "extension_ui_request",
                    "id": id,
                    "method": method,
                    "statusKey": "test",
                    "message": "test",
                })
                .to_string(),
            });
            assert!(!actor.approvals.contains_key(id));
            assert!(!actor.transcripts[tab_id].awaiting_response);
        }
        let updates: Vec<Update> = updates.try_iter().collect();
        assert!(updates.iter().any(|update| matches!(
            update,
            Update::ExtensionStatus { request, .. } if request["statusKey"] == "test"
        )));
        assert!(updates.iter().any(|update| matches!(
            update,
            Update::ExtensionWidget { widget, .. } if widget["id"] == "widget-1"
        )));
        assert!(updates.iter().any(|update| matches!(
            update,
            Update::ExtensionNotice { text, .. } if text == "test"
        )));
    }

    #[test]
    fn cancel_frame_withdraws_pending_approval_and_unknown_methods_are_ignored() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-cancel";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "req-1",
                "method": "select",
                "title": "允许修改项目外文件？",
                "options": ["仅允许本次", "拒绝"]
            }),
        );
        assert!(actor.approvals.contains_key("req-1"));
        updates.try_iter().for_each(drop);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "cancel-1",
                "method": "cancel",
                "targetId": "req-1"
            }),
        );
        assert!(actor.approvals.is_empty());
        let cancelled: Vec<Update> = updates.try_iter().collect();
        assert!(cancelled.iter().any(|update| matches!(
            update,
            Update::ApprovalCancelled { request_id, .. } if request_id == "req-1"
        )));
        assert!(!cancelled
            .iter()
            .any(|update| matches!(update, Update::Approval { .. })));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "title-1",
                "method": "setTitle",
                "title": "x"
            }),
        );
        assert!(actor.approvals.is_empty());
        assert!(!updates
            .try_iter()
            .any(|update| matches!(update, Update::Approval { .. })));
    }

    #[test]
    fn prompt_to_missing_process_reports_failure_to_the_ui() {
        // 进程没注册时发提示词：必须回填可见错误，而不是只写日志。
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-missing-process";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        // 会话已就绪：提示词会直接发出去，于是碰到「进程没注册」。
        actor.ready_tabs.insert(tab_id.into());
        actor.history_done.insert(tab_id.into());
        let error = actor
            .handle(Command::Prompt {
                task_id: tab_id.into(),
                message: "你好".into(),
                model: None,
                thinking: None,
                images: Vec::new(),
                steer: false,
            })
            .unwrap_err();
        assert!(error.contains("没有运行中的会话"), "错误文本：{error}");
        // handle 内部已经回填过，run() 不应再推一次。
        assert!(actor.last_failure.is_some());
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { task_id: id, running: false, error: Some(text) }
                if id == tab_id && text.contains("没有运行中的会话")
        )));
        assert!(!actor.running[tab_id], "失败后必须解除运行态");
    }

    #[test]
    fn report_failure_pushes_run_state_error_for_unknown_session() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        actor.report_failure(Some("gpui-new-report"), "发送失败：测试");
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { task_id, running: false, error: Some(error) }
                if task_id == "gpui-new-report" && error.contains("发送失败")
        )));
    }

    #[test]
    fn set_model_timeout_keeps_the_prompt_alive() {
        // 切模型超时不应该把用户提示词丢掉：降级为按当前设置继续发。
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-deferred-timeout";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        let payload = serde_json::json!({"message": "你好", "streamingBehavior": "followUp"});
        actor.after_response.insert(
            "set-model-timeout".into(),
            DeferredPrompt {
                task_id: tab_id.into(),
                payload: payload.clone(),
                thinking: None,
            },
        );
        actor.pending.insert(
            "set-model-timeout".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_model".into(),
                deadline: Instant::now() - Duration::from_secs(1),
            },
        );
        actor.expire_requests();
        assert!(actor.after_response.is_empty(), "超时后延迟提示词要被处理");
        // 会话尚未 ready：提示词进入排队而不是被丢弃。
        let queued = actor
            .history_waiters
            .get(tab_id)
            .and_then(|items| items.last())
            .map(|(_, payload)| payload.clone());
        assert_eq!(queued, Some(payload), "提示词不能静默消失");
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::ReliabilityNotice { text, .. } if text.contains("请求超时")
        )));
    }

    #[test]
    fn lean_start_arguments_match_tauri_contract() {
        assert_eq!(
            lean_cli_flags(),
            vec!["--no-skills", "--no-extensions", "--no-lsp"]
        );
        assert_eq!(
            lean_allowed_tools(),
            vec!["read", "edit", "write", "bash", "grep", "glob"]
        );
        assert_eq!(
            trim_lean_injections("[askTool] use ask\nkeep persona\n[challengeGate] stop"),
            Some("keep persona".into())
        );
        assert_eq!(trim_lean_injections(""), None);
    }

    #[test]
    fn prompt_images_keep_omp_rpc_shape() {
        let (mut actor, _dirs, _temp) = actor();
        let tab_id = "gpui-new-images";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        let queued = actor
            .handle(Command::Prompt {
                task_id: tab_id.into(),
                message: "describe".into(),
                model: None,
                thinking: None,
                images: vec![PromptImage {
                    kind: "image",
                    mime_type: "image/png".into(),
                    data: "aGVsbG8=".into(),
                }],
                steer: false,
            })
            .unwrap();
        assert_eq!(queued, ());
        assert!(!actor
            .pending
            .values()
            .any(|request| request.command == "prompt"));
        let queued = actor
            .history_waiters
            .get(tab_id)
            .and_then(|items| items.last())
            .map(|(_, payload)| payload.clone())
            .unwrap();
        assert_eq!(
            queued["images"],
            serde_json::json!([{"type": "image", "mimeType": "image/png", "data": "aGVsbG8="}])
        );
    }

    #[test]
    fn set_model_records_choice_before_connection() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor
            .handle(Command::SetModel {
                task_id: "gpui-new-model-choice".into(),
                selector: "provider/model".into(),
                thinking: Some("高".into()),
            })
            .unwrap();
        assert_eq!(
            actor.selected_models["gpui-new-model-choice"],
            "provider/model"
        );
        assert_eq!(actor.model_choice_stats["provider/model"].0, 1);
    }

    #[test]
    fn goal_state_updates_use_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-state";
        actor
            .identities
            .insert(tab_id.into(), "real-goal-state".into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type":"goal_updated", "state":{"status":"paused"}
            }),
        );
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::Goal { task_id, state } if task_id == "real-goal-state" && state["status"] == "paused"
        )));
    }

    #[test]
    fn session_created_consumes_goal_after_real_id_exists() {
        let (mut actor, dirs, _temp) = actor();
        let tab_id = "gpui-new-goal";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", Some(100)).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor.session_created(tab_id, &serde_json::json!({"sessionId": "real-goal"}));
        // No live process: register_goal keeps the draft for retry rather than losing it.
        assert!(actor.pending_goals.contains_key(tab_id));
        assert_eq!(actor.identities[tab_id], "real-goal");
        assert!(actor.pending_goals[tab_id].request_id.is_none());
        assert_eq!(actor.identities[tab_id], "real-goal");
        assert!(path.exists());
    }

    #[test]
    fn failed_management_start_finishes_its_run() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        actor
            .handle(Command::Open {
                task_id: "gpui-new-failure".into(),
                cwd: dirs
                    .data_dir()
                    .join("missing-workspace")
                    .to_string_lossy()
                    .into_owned(),
                resume: String::new(),
                restore: false,
                approval_mode: Some("yolo".into()),
                run_id: Some(run_id.clone()),
                lean: false,
                model: None,
                resume_model: None,
            })
            .unwrap();
        assert!(!actor.management_runs.contains_key("gpui-new-failure"));
        let state = crate::management::load_schedules(&dirs).unwrap();
        let run = state.runs.iter().find(|run| run.id == run_id).unwrap();
        assert_eq!(run.status, crate::management::ScheduleRunStatus::Failed);
        assert_eq!(run.session_id, "gpui-new-failure");
        assert!(!run.error.is_empty());
    }

    #[test]
    fn missing_model_finishes_management_run_as_failed() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        let tab_id = "gpui-new-missing-model";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.management_runs.insert(tab_id.into(), run_id.clone());
        let error = actor
            .handle(Command::Prompt {
                task_id: tab_id.into(),
                message: "test".into(),
                model: Some("missing-model".into()),
                thinking: None,
                images: vec![],
                steer: false,
            })
            .unwrap_err();
        assert!(error.contains("missing-model"));
        assert!(!actor.management_runs.contains_key(tab_id));
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some(error.as_str())
        );
        let state = crate::management::load_schedules(&dirs).unwrap();
        let run = state.runs.iter().find(|run| run.id == run_id).unwrap();
        assert_eq!(run.status, crate::management::ScheduleRunStatus::Failed);
        assert_eq!(run.session_id, tab_id);
        assert_eq!(run.error, error);
    }

    #[test]
    fn session_created_registers_its_real_file_as_desktop_owned() {
        let (mut actor, dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-new-desktop-file";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.workspaces.insert(tab_id.into(), "F:/demo".into());
        let file = dirs
            .omp_dir()
            .unwrap()
            .join("sessions/2026-12-20T03-00-00-000Z_real-desktop.jsonl")
            .to_string_lossy()
            .into_owned();
        let frame = serde_json::json!({
            "state": {
                "sessionId": "real-desktop",
                "sessionName": "桌面会话",
                "sessionFile": file
            }
        });

        actor.session_created(tab_id, &frame);
        let desktop = omp_core::desktop_sessions::load(&dirs).unwrap();
        assert_eq!(
            desktop.files,
            vec![omp_core::desktop_sessions::normalize_path(&file)]
        );
        let created = updates
            .iter()
            .find_map(|update| match update {
                Update::SessionCreated { session, .. } => Some(session),
                _ => None,
            })
            .expect("必须发布 SessionCreated");
        assert_eq!(created.file, file);
        assert!(created.owned, "新会话不能因来源未登记而被过滤");

        actor.session_created(tab_id, &frame);
        assert_eq!(
            omp_core::desktop_sessions::load(&dirs).unwrap().files.len(),
            1,
            "重复状态帧必须幂等"
        );
    }

    #[test]
    fn session_created_without_a_file_still_publishes_the_session() {
        let (mut actor, dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-new-no-file";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.session_created(
            tab_id,
            &serde_json::json!({"sessionId": "real-no-file", "sessionName": "无文件会话"}),
        );

        assert!(omp_core::desktop_sessions::load(&dirs)
            .unwrap()
            .files
            .is_empty());
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionCreated { session, .. } if session.id == "real-no-file" && session.file.is_empty()
        )));
    }

    #[test]
    fn remote_target_parses_remote_project_keys_and_rejects_hermes() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        assert_eq!(
            remote_target_for_project(&dirs, "F:/demo").unwrap(),
            None
        );
        let (key, _) =
            omp_core::sidebar_state::add_remote_project(&dirs, "h1", "/srv/app", "omp", "演示")
                .unwrap();
        assert_eq!(
            remote_target_for_project(&dirs, &key).unwrap(),
            Some(("h1".into(), "/srv/app".into()))
        );
        assert!(remote_target_for_project(&dirs, "remote:h1").is_err());
        assert!(remote_target_for_project(&dirs, "remote:h1:relative").is_err());
        let (hermes_key, _) = omp_core::sidebar_state::add_remote_project(
            &dirs,
            "h1",
            "/srv/hermes",
            "hermes",
            "Hermes",
        )
        .unwrap();
        assert!(remote_target_for_project(&dirs, &hermes_key).is_err());
        omp_core::app_state::release_writer(&dirs);
    }

    #[test]
    fn session_identity_keeps_workspace_and_alias_maps_back() {
        let (mut actor, _, _temp) = actor();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor
            .workspaces
            .insert("gpui-new-1".into(), "F:/demo".into());
        actor.session_created(
            "gpui-new-1",
            &serde_json::json!({"sessionId": "real-1", "sessionName": "修复会话"}),
        );
        assert_eq!(
            actor.identities.get("gpui-new-1").map(String::as_str),
            Some("real-1")
        );
        assert_eq!(actor.alias_of("real-1").as_deref(), Some("gpui-new-1"));
        assert_eq!(actor.tab_id("real-1").as_deref(), Some("gpui-new-1"));
    }

    #[test]
    fn session_created_reports_real_id_alive_state() {
        let (mut actor, _, _temp, updates) = actor_with_updates();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor.session_created(
            "gpui-new-1",
            &serde_json::json!({"sessionId": "real-alive-1"}),
        );
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionAlive { task_id, alive: false } if task_id == "real-alive-1"
        )));
    }

    #[test]
    fn shutdown_resolves_real_id_to_tab_and_drops_stale_alias() {
        let (mut actor, _, _temp, updates) = actor_with_updates();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor.session_created("gpui-new-1", &serde_json::json!({"sessionId": "real-1"}));
        actor.handle(Command::Shutdown {
            task_id: "real-1".into(),
        });
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionAlive { task_id, alive: false } if task_id == "gpui-new-1"
        )));
        // 停止后 tab 与别名一并清理，真实 id 不能再反查到已移除的旧 tab，
        // 否则重启时的 Open 会被当成打开已有会话而跳过启动引擎。
        assert!(!actor.tabs.contains_key("gpui-new-1"));
        assert!(actor.alias_of("real-1").is_none());
    }

    #[test]
    fn shutdown_reports_session_not_alive() {
        let (mut actor, _, _temp, updates) = actor_with_updates();
        actor.handle(Command::Shutdown {
            task_id: "tab-stop-1".into(),
        });
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionAlive { task_id, alive: false } if task_id == "tab-stop-1"
        )));
    }

    #[test]
    fn 事件白名单包含等待过程与扩展错误九个帧类型() {
        for expected in [
            "extension_error",
            "advisor_catchup_start",
            "advisor_catchup_end",
            "advisor_yielded",
            "ttsr_triggered",
            "config_warnings_changed",
            "todo_auto_clear",
            "retry_fallback_applied",
            "retry_fallback_succeeded",
        ] {
            assert!(
                EVENT_FILTER.contains(&expected),
                "set_event_filter 订阅负载缺少 {expected}"
            );
        }
    }

    #[test]
    fn 扩展错误帧写入系统行并刷新失败三件套() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-ext-error";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"extension_error","error":"插件崩了","timestamp":1700000000000_i64}),
        );
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert_eq!(transcript.last_error.as_deref(), Some("插件崩了"));
        assert_eq!(transcript.last_error_status, Some(0));
        assert_eq!(transcript.last_failure_at, Some(1700000000000));
        assert!(transcript
            .messages
            .iter()
            .any(|message| message.role == "system" && message.text == "扩展错误：插件崩了"));
    }

    #[test]
    fn 引擎重试在桌面接管时静音且不打等待系统行() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-retry-takeover";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.reliability.retry_enabled = true;
        actor.reliability.retry_error_codes = vec![429];
        let mut transcript = Transcript::default();
        transcript.last_error_status = Some(429);
        actor.transcripts.insert(tab_id.into(), transcript);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":1000}),
        );
        assert!(actor.retry_takeover.contains(tab_id));
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert!(
            !transcript
                .messages
                .iter()
                .any(|message| message.text.contains("秒后自动重试")),
            "桌面接管时不得出现引擎退避文案"
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_retry_end","success":false,"finalError":"Retry cancelled"}),
        );
        assert!(!actor.retry_takeover.contains(tab_id));
    }

    #[test]
    fn 引擎重试与压缩降级帧产生系统行回执() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-system-lines";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.reliability.retry_enabled = false;
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_compaction_start","reason":"threshold"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_compaction_end","skipped":true,"errorMessage":"Nothing to compact"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_retry_start","attempt":2,"maxAttempts":3,"delayMs":2000}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"auto_retry_end","success":false,"finalError":"Retry cancelled"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"retry_fallback_applied","from":"p/a","to":"p/b"}),
        );
        let texts: Vec<String> = actor
            .transcripts
            .get(tab_id)
            .unwrap()
            .messages
            .iter()
            .filter(|message| message.role == "system")
            .map(|message| message.text.clone())
            .collect();
        for expected in [
            "上下文接近上限，引擎正在自动压缩…",
            "引擎检查后无需压缩：Nothing to compact",
            "请求失败，2 秒后自动重试（第 2/3 次）",
            "已取消引擎的自动重试",
            "模型降级：p/a → p/b",
        ] {
            assert!(texts.iter().any(|text| text == expected), "缺少系统行：{expected}");
        }
    }

    #[test]
    fn 重试在途标志在发出时置位并在回合结束复位() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-retry-in-flight";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.apply_reliability_action(tab_id, crate::reliability::ReliabilityAction::RetryNow);
        assert!(actor.transcripts.get(tab_id).unwrap().retry_in_flight);
        actor.active_turns.insert(tab_id.into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type":"agent_end","stopReason":"stop"}),
        );
        assert!(!actor.transcripts.get(tab_id).unwrap().retry_in_flight);
    }

    #[test]
    fn 切模型中取消等待中的重试并在应答后补发继续() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-retry-model-switch";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        let mut transcript = Transcript::default();
        transcript.apply_frame(&serde_json::json!({
            "type": "auto_retry_start",
            "attempt": 1,
            "maxAttempts": 3,
            "delayMs": 3000
        }));
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.retry_takeover.insert(tab_id.into());
        actor.nudge_deadlines.insert(tab_id.into(), (u64::MAX, 0, None));

        assert!(actor.cancel_retry_on_model_switch(tab_id));
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert!(!transcript.retrying);
        assert!(transcript.retry_deadline.is_none());
        assert!(!transcript.busy && !transcript.awaiting_response);
        assert!(!actor.retry_takeover.contains(tab_id));
        assert!(!actor.nudge_deadlines.contains_key(tab_id));
        assert!(
            !actor.cancel_retry_on_model_switch(tab_id),
            "无重试时不得重复取消"
        );

        // set_model 应答成功后用新模型补发 /retry。
        let request = "req-model-switch";
        actor.pending.insert(
            request.into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_model".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor.pending_model_switch.insert(
            request.into(),
            (tab_id.into(), None, false, "p/new".into()),
        );
        actor.retry_after_switch.insert(tab_id.into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "response", "id": request, "ok": true, "model": "p/new"}),
        );
        assert!(!actor.retry_after_switch.contains(tab_id));
        assert!(actor.transcripts.get(tab_id).unwrap().retry_in_flight);
        assert_eq!(
            actor.session_models.get(tab_id).map(String::as_str),
            Some("p/new")
        );
    }

    #[test]
    fn 切模型中中断在途的重试回合() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-retry-in-flight-switch";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        let mut transcript = Transcript::default();
        transcript.busy = true;
        transcript.awaiting_response = true;
        transcript.retry_in_flight = true;
        actor.transcripts.insert(tab_id.into(), transcript);
        assert!(actor.cancel_retry_on_model_switch(tab_id));
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert!(!transcript.retry_in_flight);
        assert!(!transcript.busy && !transcript.awaiting_response);
    }

    #[test]
    fn todo自动清空转发给界面且不改系统行() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-todo-clear";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"todo_auto_clear"}));
        let frames: Vec<Value> = updates
            .try_iter()
            .filter_map(|update| match update {
                Update::Frame { frame, .. } => Some(frame),
                _ => None,
            })
            .collect();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].get("type").and_then(Value::as_str), Some("todo_auto_clear"));
        assert!(actor.transcripts.get(tab_id).unwrap().messages.is_empty());
    }

    #[test]
    fn 远程会话进程退出保留历史并发出连接丢失() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-remote-exit";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.running.insert(tab_id.into(), true);
        actor.workspaces.insert(
            tab_id.into(),
            format!("{}host-1:/srv/app", omp_core::sidebar_state::REMOTE_PROJECT_PREFIX),
        );
        let mut transcript = Transcript::default();
        transcript.push_system_line("notice", "已有历史");
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.apply_event(omp_core::host::Event::Exit {
            tab_id: tab_id.into(),
            code: Some(1),
            detail: Some("ssh disconnected".into()),
        });
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(updates
            .iter()
            .any(|update| matches!(update, Update::ConnectionLost { task_id } if task_id == tab_id)));
        assert!(actor.tabs.contains_key(tab_id), "远程退出保留会话条目");
        let transcript = actor.transcripts.get(tab_id).unwrap();
        assert!(transcript.messages.iter().any(|message| message.text == "已有历史"));
        assert_eq!(
            transcript.last_error.as_deref(),
            Some(crate::connection_banner::DISCONNECTED_TEXT)
        );
    }

    #[test]
    fn session_created_migrates_selected_model_to_real_id() {
        let (mut actor, _dirs, _temp) = actor();
        actor
            .tabs
            .insert("gpui-new-model".into(), "gpui-new-model".into());
        actor.selected_models.insert(
            "gpui-new-model".into(),
            "workbuddy/cn:deepseek-v4.1-flash".into(),
        );
        actor.session_created(
            "gpui-new-model",
            &serde_json::json!({"state": {"sessionId": "real-model"}}),
        );
        assert_eq!(
            actor.selected_models.get("real-model").map(String::as_str),
            Some("workbuddy/cn:deepseek-v4.1-flash")
        );
        assert!(!actor.selected_models.contains_key("gpui-new-model"));
    }

    #[test]
    fn set_model_response_emits_switched_model_for_ui() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-switch";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.identities.insert(tab_id.into(), "real-switch".into());
        actor.pending.insert(
            "req-switch".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_model".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor.pending_model_switch.insert(
            "req-switch".into(),
            (tab_id.into(), None, false, "prov/a".into()),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "req-switch", "type": "response", "ok": true}),
        );
        assert!(actor.pending_model_switch.is_empty());
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::ModelSwitched { task_id, selector }
                if task_id == "real-switch" && selector == "prov/a"
        )));
    }

    #[test]
    fn agent_end失败回合先发运行态失败再发回合结束() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-failed-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        actor.reliability.retry_enabled = false;
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"agent_start"}));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type":"message_end",
                "message":{
                    "id":"a1","role":"assistant","content":"",
                    "stopReason":"error","errorMessage":"429 频率限制","status":429
                }
            }),
        );
        let _ = updates.try_iter().count();
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"agent_end","isTerminal":true}));
        let updates: Vec<_> = updates.try_iter().collect();
        let failed_at = updates
            .iter()
            .position(|update| {
                matches!(update, Update::RunState { error: Some(error), running: false, .. } if error.contains("429"))
            })
            .expect("失败回合应发出带错误的运行态");
        let finished_at = updates
            .iter()
            .position(|update| matches!(update, Update::TurnFinished { .. }))
            .expect("应发出回合结束");
        assert!(
            failed_at < finished_at,
            "失败运行态必须先于 TurnFinished，否则 Done 先落终态后 Failed 写不进去"
        );
    }

    #[test]
    fn agent_end用户中断回合不标运行态失败() {
        let (mut actor, _dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-aborted-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.transcripts.insert(tab_id.into(), Transcript::default());
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"agent_start"}));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type":"message_end",
                "message":{"id":"a1","role":"assistant","content":"","stopReason":"aborted"}
            }),
        );
        let _ = updates.try_iter().count();
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"agent_end","isTerminal":true}));
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(
            !updates
                .iter()
                .any(|update| matches!(update, Update::RunState { error: Some(_), .. })),
            "用户主动中断不算异常"
        );
    }
}
