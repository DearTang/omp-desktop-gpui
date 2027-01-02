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

#[path = "session_actor_reliability.rs"]
mod reliability;
#[path = "session_actor_rpc.rs"]
mod rpc;
#[path = "session_actor_history.rs"]
mod history;
#[path = "session_actor_commands.rs"]
mod commands;
#[path = "session_actor_events.rs"]
mod actor_events;
#[cfg(test)]
#[path = "session_actor_tests_a.rs"]
mod tests_a;
#[cfg(test)]
#[path = "session_actor_tests_b.rs"]
mod tests_b;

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
    /// todo 待办补拉调度：tab → 到期时刻（400ms 防抖，合并连续帧）。
    todo_poll_due: HashMap<String, Instant>,
    /// 在途补拉请求：tab → 发出时刻（回包乱序保护，见 get_state 回包分支）。
    todo_poll_inflight: HashMap<String, Instant>,
    /// 各 tab 最近一次 todo 权威帧（todo 工具结果 / todo_updated / todo_auto_clear）到达时刻。
    todo_frame_at: HashMap<String, Instant>,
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
            todo_poll_due: HashMap::new(),
            todo_poll_inflight: HashMap::new(),
            todo_frame_at: HashMap::new(),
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
            self.tick_todo_polls();
        }
    }

    /// todo 待办补拉：todo 工具收尾 / turn_end / agent_end 后 400ms 防抖拉一次 get_state。
    ///
    /// 待办的权威状态在 get_state.todoPhases（进程内存态）里，没有推送帧能覆盖
    /// 原生 todo 工具调用以外的变更（/todo、set_todos 走 todo_updated 帧兜底），
    /// 所以回合与 todo 工具收尾后补拉一次，保证面板跟上引擎状态。
    fn tick_todo_polls(&mut self) {
        let now = Instant::now();
        let due: Vec<String> = self
            .todo_poll_due
            .iter()
            .filter(|(tab, at)| **at <= now && !self.todo_poll_inflight.contains_key(*tab))
            .map(|(tab, _)| tab.clone())
            .collect();
        for tab in due {
            self.todo_poll_due.remove(&tab);
            if self.send(&tab, "get_state", serde_json::json!({})).is_ok() {
                self.todo_poll_inflight.insert(tab.clone(), now);
            }
        }
    }

    /// 记录 todo 权威帧到达时刻（供回包乱序保护）并调度一次防抖补拉。
    fn schedule_todo_poll(&mut self, tab_id: &str) {
        self.todo_frame_at
            .insert(tab_id.to_owned(), Instant::now());
        self.todo_poll_due
            .insert(tab_id.to_owned(), Instant::now() + Duration::from_millis(400));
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
    "todo_updated",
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
