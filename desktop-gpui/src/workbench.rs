use base64::Engine as _;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Timelike as _;
use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, MyIcon, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window,
};
use omp_core::catalog::SessionMeta;
use omp_core::session_transcript::Transcript;

use crate::app::StatusSnapshot;
use crate::session_actor::{Command, SessionActor, Update};
use crate::sidebar_model::path_label;

#[path = "workbench_impl_1.rs"]
mod impl_1;
#[path = "workbench_impl_2.rs"]
mod impl_2;
#[path = "workbench_impl_3.rs"]
mod impl_3;
#[path = "workbench_impl_4.rs"]
mod impl_4;
#[path = "workbench_impl_5.rs"]
mod impl_5;
#[path = "workbench_impl_6.rs"]
mod impl_6;
#[path = "workbench_impl_7.rs"]
mod impl_7;
#[path = "workbench_impl_8.rs"]
mod impl_8;
#[path = "workbench_fns.rs"]
mod fns;
#[path = "workbench_fns2.rs"]
mod fns2;
#[path = "workbench_fns3.rs"]
mod fns3;
#[cfg(test)]
#[path = "workbench_tests_a.rs"]
mod tests_a;
#[cfg(test)]
#[path = "workbench_tests_b.rs"]
mod tests_b;
pub(crate) use fns::*;
pub(crate) use fns2::*;
pub(crate) use fns3::*;

/// 弹窗渲染子模块（源码在 ui_request_dialog.rs）。
#[path = "ui_request_dialog.rs"]
pub(crate) mod ui_request_dialog;
pub(crate) use ui_request_dialog::*;

#[derive(Clone)]
pub enum UiEvent {
    OpenSidebar,
    OpenDiagnostics,
    CloseDiagnostics,
    RefreshCatalog,
    Stop,
    Send,
    /// 把当前输入框草稿保存为闲时任务。
    SaveIdleTask,
    UsePrompt(String),
    SetModel(String),
    /// 切换 omp 模型预设（预设名），透传 `/modelpreset switch <name>`。
    ModelPreset(String),
    /// 打开模型预设管理弹窗（保存当前为预设 / 删除预设）。
    ManageModelPresets,
    /// 用 `--restore` 恢复当前会话上次中断的轮次。
    RestoreSession,
    /// 打开后台任务 / 服务面板（`omp ps` daemon 单元）。
    OpenJobs,
    /// 让引擎把当前会话导出为 HTML 文件（RPC `export_html`）。
    ExportSessionHtml,
    SetThinking(String),
    SetMode(String),
    SetFastMode(bool),
    SetSlowMode(bool),
    RunAutoSwitch(String),
    NewSession,
    TurnFinished(String),
    Search,
    OpenUsage,
    OpenTerminal,
    OpenAgents,
    OpenPrompts,
    Attach,
    SelectProject(String),
    CreateProject,
    SelectBranch(String),
    AiBranchName(String),
    CommitGoal,
    CancelOptimize,
    ToggleLean,
    ToggleAutoSendPrompt,
    /// 字号快捷键：按当前作用域（应用 / 终端 / 会话）步进调整。
    FontSizeStep(f32),
    /// 字号快捷键：把当前作用域的字号复位到默认值。
    FontSizeReset,
    EditGoal,
    OptimizeDraft,
    RestoreDraft,
    OpenMemories,
    ToggleMore,
    RemoveAttachment(usize),
    RemoveImage(usize),
    AcceptCompletion(usize),
    CloseCompletion,
    NewBranch,
    OpenGit,
    OpenSettings,
    ToggleTheme,
    OpenStats,
    /// 打开右侧会话侧栏的指定标签（已开着同一个标签则关闭）。
    OpenSidePanel(SidePanel),
    CloseSidePanel,
    /// 底部终端坞开合。
    ToggleTerminalDock,
    /// 右上任务 HUD 折叠与展开。
    ToggleTaskHud,
    /// 信息栏（会话详情）开合。
    ToggleSessionDetails,
    /// 会话记忆面板。
    OpenMemoriesPanel,
    /// 子智能体控制台。
    OpenAgentConsole,
    /// 侧问。
    OpenBtw,
    /// 历史问题面板。
    OpenQuestionHistory,
    /// 全局命令面板（Ctrl+K）。
    OpenCommandPalette,
    /// 项目栏「运行中会话」跨项目面板。
    OpenLiveSessions,
    /// 会话统计：None 统计当前会话所在项目（顶栏入口），Some 是侧栏右键指定的项目。
    OpenSessionStats(Option<String>),
    /// 上下文面板。
    OpenContextPanel,
    /// 能力面板。
    OpenCapabilityPanel,
    /// 工作流面板。
    OpenFlowPanel,
    /// 队列合并弹窗。
    OpenQueueMerge,
    /// 反馈对话框。
    OpenFeedback,
    /// 关于对话框（应用版本、omp 版本、更新检查、发布页）。
    OpenAbout,
    /// 进程性能面板。
    OpenPerf,
    /// 新建远程项目对话框。
    OpenRemoteProject,
    /// 侧栏项目列表被外部改写后刷新。
    ReloadSidebarProjects,
    /// 会话目录有增删（如新建会话）时让侧栏立刻同步列表。
    SessionsChanged,
    /// 侧栏组头文件树钮：本机项目打开文件树标签。
    OpenFileTree,
    /// 侧栏组头文件树钮：远程项目跳进会话并在文件树里定位该文件。
    LocateFile(String),
    /// 通用 RPC 桥的结果，按 `tag` 认领。
    RpcResult {
        task_id: String,
        command: String,
        tag: String,
        result: Result<serde_json::Value, String>,
    },
    /// 面板关心的推送帧（侧问、子智能体），原样转发。
    Frame {
        task_id: String,
        frame: serde_json::Value,
    },
    /// RPC 协议版本与初始化降级项（诊断抽屉展示）。
    RpcDiagnostics {
        protocol_version: Option<u64>,
        degraded: Vec<String>,
    },
    /// 定位对话流里的某条消息（命令面板选中历史问题后）。
    JumpToMessage(String),
    /// 命令面板「选择工作区」：回到欢迎态并展开项目选择。
    PickProject,
    /// 侧栏「快捷键」气泡弹层的开合。
    ToggleShortcuts,
    OpenFolder,
    OpenInVsCode,
    ToggleInfoBar,
    OpenSessionDetails,
    ExportSession,
    ShareSession,
    OpenRunning,
    ModelSearchChanged(String),
    ManageModels,
    /// 跨会话等待界面确认：带会话标识与工作区，点击通知可直接打开。
    CrossSessionAwaitingUi {
        title: String,
        message: String,
        tab_id: String,
        cwd: String,
        request_id: String,
        method: String,
    },
    /// 会话进入等待确认（审批 / 待确认计划 / 确认请求）：右上角卡片与系统通知提醒。
    SessionAwaitingInput {
        task_id: String,
        title: String,
    },
}

impl my_gpui_kit::EventEmitter<UiEvent> for Workbench {}

/// 右侧会话侧栏的标签，顺序即「+」菜单与标签条里的规范顺序。
///
/// 对齐 Tauri `SIDE_PANEL_ORDER`（agents → terminal → files → changes → git → preview）：
/// 文件预览 / 浏览器预览拆成两个标签；底部终端坞仍由顶部工具栏「终端」独立开关。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidePanel {
    Agents,
    Terminal,
    Files,
    Changes,
    Git,
    Preview,
    Browser,
}

impl SidePanel {
    pub const ALL: [Self; 7] = [
        Self::Agents,
        Self::Terminal,
        Self::Files,
        Self::Changes,
        Self::Git,
        Self::Preview,
        Self::Browser,
    ];

    /// 会话界面状态（`SessionUiRegistry`）里的稳定键，对齐 Tauri `SidePanelKey`。
    pub fn key(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Terminal => "terminal",
            Self::Files => "files",
            Self::Changes => "changes",
            Self::Git => "git",
            Self::Preview => "preview",
            Self::Browser => "browser",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|panel| panel.key() == key)
    }

    /// 欢迎态（无会话）只允许项目级面板：本机 files/git/preview/browser，
    /// 远程只有 files/git（对齐 Tauri `WELCOME_SIDE_PANELS` / `REMOTE_WELCOME_SIDE_PANELS`）。
    pub fn allowed_in_welcome(self, remote: bool) -> bool {
        if remote {
            matches!(self, Self::Files | Self::Git)
        } else {
            matches!(self, Self::Files | Self::Git | Self::Preview | Self::Browser)
        }
    }

    /// 当前作用域下是否可用：欢迎态按项目级过滤；会话态远程作用域隐藏本地预览
    /// （对齐 Tauri `TaskSidePanel` 的 `remoteScope` 规则）。
    pub fn allowed_in_scope(self, remote: bool, welcome: bool) -> bool {
        if welcome {
            return self.allowed_in_welcome(remote);
        }
        if remote {
            return !matches!(self, Self::Preview | Self::Browser);
        }
        true
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Git => "Git",
            Self::Files => "文件",
            Self::Preview => "文件预览",
            Self::Browser => "浏览器预览",
            Self::Agents => "子智能体",
            Self::Terminal => "终端",
            Self::Changes => "会话变更",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Git => "Share",
            Self::Files => "FileTree",
            Self::Preview => "File",
            Self::Browser => "Monitor",
            Self::Agents => "Users",
            Self::Terminal => "Terminal",
            Self::Changes => "Edit",
        }
    }
}

/// 主副窗口占比下限（百分比，对齐 Tauri `SIDE_WINDOW_SPLIT_MIN`）。
pub const SIDE_WINDOW_SPLIT_MIN: f32 = 20.0;
/// 主副窗口占比上限（百分比，对齐 Tauri `SIDE_WINDOW_SPLIT_MAX`）。
pub const SIDE_WINDOW_SPLIT_MAX: f32 = 60.0;
/// 主副窗口占比默认值：副窗 30% → 主:副 = 7:3。
pub const SIDE_WINDOW_SPLIT_DEFAULT: f32 = 30.0;
/// 副窗口最小宽度（对齐 Tauri 网格 `minmax(320px, …)`）。
pub const SIDE_WINDOW_MIN_WIDTH: f32 = 320.0;
/// 主副窗口分隔条宽度（对齐 Tauri `.side-resizer` 的 5px 网格列）。
pub const SIDE_RESIZER_WIDTH: f32 = 5.0;
/// 会话态内容框单栏最小宽度（对齐 Tauri `min(960px, 100%)`）。
pub const SESSION_SHELL_MIN: f32 = 960.0;
/// 会话态双栏内容框上限（对齐 Tauri `--session-shell-max`）。
pub const SESSION_SHELL_MAX: f32 = 1680.0;
/// 欢迎态（无会话）在 `SessionUiRegistry` 里的占位键。
const WELCOME_SIDE_UI_KEY: &str = "__welcome__";

pub fn clamp_side_window_split(split: f32) -> f32 {
    if split.is_finite() {
        split
            .round()
            .clamp(SIDE_WINDOW_SPLIT_MIN, SIDE_WINDOW_SPLIT_MAX)
    } else {
        SIDE_WINDOW_SPLIT_DEFAULT
    }
}

/// 会话态内容框宽度（对齐 Tauri `.workbench-content-frame.is-session`）：
/// 单栏 70% 且不低于 960px（窄窗按 100% 封顶）；副窗打开时向外扩到
/// `max(70%, 1680px)`，给主列 + 副窗并排留出空间。
pub fn session_frame_width(main_width: f32, side_open: bool) -> f32 {
    let main_width = main_width.max(0.0);
    if side_open {
        (main_width * 0.70).max(SESSION_SHELL_MAX).min(main_width)
    } else {
        (main_width * 0.70).max(SESSION_SHELL_MIN).min(main_width)
    }
}

/// 副窗口宽度（像素）：按内容框宽度的 `split` 百分比分配，且不低于 320px；
/// 对应 Tauri 的 `minmax(0, 100-split fr) 5px minmax(320px, split fr)` 网格。
pub fn side_panel_width_px(frame_width: f32, split: f32) -> f32 {
    let available = (frame_width - SIDE_RESIZER_WIDTH).max(0.0);
    let split = clamp_side_window_split(split);
    (available * split / 100.0)
        .max(SIDE_WINDOW_MIN_WIDTH)
        .min(available)
}

/// 本地待发队列条目：raw 用于回填输入框，message 是已套用模式/附件的最终提示词。
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedPrompt {
    pub id: u64,
    pub raw: String,
    pub message: String,
    pub images: Vec<(String, String)>,
    /// 附件路径（展示与编辑用，发送时已拼进 message）。
    pub attachments: Vec<String>,
    pub(crate) lean: bool,
}

/// 行摘要：附件 / 图片计数，对齐 Tauri `omp.queueFiles` / `omp.queueImages`。
pub fn queue_item_summary(item: &QueuedPrompt) -> String {
    let mut parts = Vec::new();
    if !item.attachments.is_empty() {
        parts.push(format!("{} 个附件", item.attachments.len()));
    }
    if !item.images.is_empty() {
        parts.push(format!("{} 张图片", item.images.len()));
    }
    parts.join(" / ")
}

/// 一次 AI 整合分析：快照与 revision 用于方案过期校验；`oneshot` 有值表示已回退一次性只读会话。
#[derive(Clone, Debug)]
pub struct QueueMergeRun {
    /// 发起分析时的会话 id：轮询、取消与落盘都绑定它，切会话不串扰。
    pub task_id: String,
    pub snapshot: Vec<QueuedPrompt>,
    pub revision: u64,
    pub instruction: String,
    pub marker: String,
    pub started_ms: i64,
    pub oneshot: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub records: Vec<crate::btw_dialog::BtwRecord>,
}

impl QueueMergeRun {
    pub fn btw_record_id(&self) -> Option<String> {
        crate::queue_consolidation::btw_outcome(&self.records, &self.marker).1
    }
}

/// 服务端中止回合后回传的队列：插队消息在前，普通后续消息在后。
fn restored_queue_items(
    steering: Vec<String>,
    follow_up: Vec<String>,
    next_id: &mut u64,
) -> Vec<QueuedPrompt> {
    let mut restored = Vec::new();
    for text in steering.into_iter().chain(follow_up) {
        let id = *next_id;
        *next_id += 1;
        restored.push(QueuedPrompt {
            id,
            raw: text.clone(),
            message: text,
            images: Vec::new(),
            attachments: Vec::new(),
            lean: false,
        });
    }
    restored
}

/// 跨会话定位历史提问的待处理请求：等目标会话转录就绪后按用户消息时间 ±1000ms 命中。
#[derive(Clone, Debug, PartialEq)]
struct PendingPromptJump {
    session_id: String,
    timestamp: i64,
}

const PROMPT_JUMP_TOLERANCE_MS: i64 = 1000;

/// 按会话 id 打开但不在内存列表时的后台查盘状态：`ready` 置位后由 tick 取结果。
struct PendingSessionLookup {
    requested: String,
    /// 发起查找时的激活会话：回填时若已切走就不再抢焦点。
    base_active: Option<String>,
    ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    receiver: std::sync::mpsc::Receiver<(String, Option<SessionMeta>)>,
}

/// 欢迎页后台预热的新会话进程：用户点击发送时若条件未变就直接复用，
/// 把 omp 的启动耗时藏到输入提示词的时间里。
#[derive(Clone)]
struct PrewarmSession {
    /// 临时任务 id（actor 里 tab 的键）。
    id: String,
    cwd: String,
    lean: bool,
    approval_mode: Option<String>,
    /// 预热进程启动时带的模型（与当前所选不一致时不能复用，否则引擎用旧模型跑）。
    model: String,
    /// 预热期间若已收到 `SessionCreated`，暂存真实会话元数据，发送时再并入界面状态。
    session: Option<SessionMeta>,
}

impl PrewarmSession {
    fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.cwd,
            self.lean,
            self.approval_mode.as_deref().unwrap_or_default(),
            self.model
        )
    }
}

/// 运行胶囊的粘性窗口：回合运行信号翻假后仍保持 5s（对齐 Tauri `TURN_HOLD_MS`）。
pub const TURN_HOLD_MS: i64 = 5_000;

#[derive(Clone, Debug, Default)]
struct TurnHold {
    live: bool,
    hold_until: Option<i64>,
}

impl TurnHold {
    fn update(&mut self, live: bool, now_ms: i64) {
        if live {
            self.live = true;
            self.hold_until = None;
        } else if self.live {
            self.live = false;
            self.hold_until = Some(now_ms + TURN_HOLD_MS);
        }
    }

    fn active(&self, now_ms: i64) -> bool {
        self.live || self.hold_until.is_some_and(|until| now_ms < until)
    }
}

/// 在转录里按 `created_at ±1000ms` 找目标用户消息，命中返回消息 id。
pub fn match_prompt_jump(transcript: &Transcript, timestamp: i64) -> Option<String> {
    transcript
        .messages
        .iter()
        .find(|message| {
            message.role == "user"
                && (message.created_at - timestamp).abs() <= PROMPT_JUMP_TOLERANCE_MS
        })
        .map(|message| message.id.clone())
}

#[derive(Clone)]
struct PlanScanEntry {
    revision: u64,
    live: bool,
    len: usize,
    last_id: String,
    last_text_len: usize,
    anchor: Option<String>,
    confirmation: Option<String>,
}

pub struct Workbench {
    pub dirs: omp_core::host::AppDirs,
    pub status: StatusSnapshot,
    pub actor: SessionActor,
    pub sessions: Vec<SessionMeta>,
    pending_sessions: HashMap<String, SessionMeta>,
    pub active_id: Option<String>,
    pub active_cwd: Option<String>,
    pub main_width: f32,
    pub drafts: HashMap<String, String>,
    pub saved_drafts: crate::welcome_state::WelcomeDrafts,
    pub transcripts: HashMap<String, Transcript>,
    pub running: HashMap<String, bool>,
    /// 欢迎页后台预热中的新会话。
    prewarm: Option<PrewarmSession>,
    /// 已作废的预热临时 id：迟到的 SessionCreated 必须忽略，不能当真实会话加入侧栏。
    discarded_prewarms: std::collections::HashSet<String>,
    /// 最近一次预热失败的条件键，避免每帧重试刷屏。
    prewarm_failed_key: Option<String>,
    /// 新会话或正在恢复的会话尚未收到首个活动帧。
    starting_sessions: std::collections::HashSet<String>,
    /// 按会话隔离的本地待发队列（运行中 Enter 入队；停止回合不清空）。
    pub queues: HashMap<String, Vec<QueuedPrompt>>,
    next_queue_id: u64,
    pub failures: HashMap<String, String>,
    /// 已弹过右上角卡片的会话报错：同一文案不重复弹，错误清空或换新后重置。
    notified_errors: HashMap<String, String>,
    /// 会话运行状态持久化：启动选择器异常段、侧栏红点与已读水位同源。
    pub run_state: omp_core::session_run_state::RunStateStore,
    /// 远程会话进程退出后标记连接丢失（保留会话条目与历史）。
    pub connection_lost: std::collections::HashSet<String>,
    /// 会话级 MCP 开关待应用表（1s 轮询，空闲后重启会话落地）。
    mcp_pending: crate::mcp_pending::PendingMcpApply,
    mcp_pending_polled_at: Option<Instant>,
    pub approvals: Vec<crate::session_actor::PendingApproval>,
    /// 已打开并看过的计划锚点（轮末成功 assistant id），内存态，新计划可再次提醒。
    viewed_plans: HashMap<String, std::collections::HashSet<String>>,
    /// 跨项目待确认通知的最近边沿：审批/计划应答或进程关闭后允许再次提醒。
    cross_session_awaiting_edges: std::collections::HashSet<(String, String, String)>,
    /// 真实跨项目 tab 绑定；普通会话即使有进程也不能从跨项目通知打开。
    pub cross_sessions: std::collections::HashSet<String>,
    ask_timeouts: HashMap<String, AskTimeout>,
    ask_pages: HashMap<String, usize>,
    /// select 选中「Other」后暂存的自定义文本，下一条 input/editor 请求自动回填。
    pending_custom_answer: Option<String>,
    /// 多选「确认」走了 Other 链后待自动收卷的题目签名（Workbench::apply_update 收到同题即应答 done）。
    pending_multi_finish: Option<String>,
    pending_ask_clears: std::collections::HashSet<(String, usize)>,
    /// 弹窗键盘高亮游标：(请求 id, ask 页码) → 选项下标；↑↓←→ 移动，Enter/space 选中。
    dialog_cursor: std::collections::HashMap<(String, usize), usize>,
    ask_drafts: HashMap<
        String,
        Vec<(
            Rc<std::cell::RefCell<Vec<String>>>,
            Rc<std::cell::RefCell<String>>,
        )>,
    >,

    ask_timeout_enabled: bool,
    ask_timeout_minutes: i64,
    pub worktree_owners: omp_core::worktree_owners::WorktreeOwners,
    pub models: Vec<(String, String)>,
    pub catalog_models: Vec<omp_core::model_catalog::ModelInfo>,
    /// 模型选择器用的供应商展示元数据（models.yml 声明顺序）。
    pub model_providers: Vec<crate::welcome_state::ModelProviderMeta>,
    /// 模型选择器当前展开的供应商（右侧级联面板）。
    pub model_picker_active: Option<String>,
    pub model_choice_stats: BTreeMap<String, (u64, i64)>,
    catalog_loaded: bool,
    catalog_loading: bool,
    catalog_error: Option<String>,
    catalog_failed_at: Option<Instant>,
    pub model_options: HashMap<String, Vec<(String, String)>>,
    pub quick_prompts: Vec<(String, String)>,
    /// 快捷提示词来源（提示词文件 + 项目状态文件）的修改时间；变化时在 tick 里刷新。
    prompts_stamp: Option<(
        Option<std::time::SystemTime>,
        Option<std::time::SystemTime>,
    )>,
    pub selected_model: String,
    pub thinking: String,
    default_model: String,
    default_thinking: String,
    /// 会话 → 最近一次选择的模型 / 思考档（临时 id 会在真实 id 到达后迁移）。
    session_selected_models: HashMap<String, String>,
    session_thinking_choices: HashMap<String, String>,
    pub mode: String,
    default_mode: String,
    session_modes: HashMap<String, String>,
    /// 待确认计划自动切到「规划」前的模式；用户确认后恢复。
    plan_prev_modes: HashMap<String, String>,
    fast_modes: HashMap<String, bool>,
    fast_supported: HashMap<String, bool>,
    /// 用户主动切换极速模式后，等待 RPC 回包再弹成功/失败提示。
    pending_fast_toast: Option<bool>,
    slow_modes: HashMap<String, bool>,
    slow_supported: HashMap<String, bool>,
    slow_scopes: HashMap<String, String>,
    pub smart_plan_enabled: bool,
    /// 预置提示词点击后自动发送；关闭时只写入输入框。
    pub auto_send_prompt: bool,
    fast_mode_feature_enabled: bool,
    pub error: Option<String>,
    pub diagnostics: bool,
    pub sidebar_open: bool,
    pub composer: Option<Entity<my_gpui_kit::TextareaState>>,
    /// 当前已应用到 composer 的 auto_grow 行数范围 (min_rows, max_rows)。
    composer_rows: Option<(usize, usize)>,
    pub composer_subscription: Option<Subscription>,
    pub model_search_subscription: Option<Subscription>,
    pub approval_subscriptions: Vec<Subscription>,
    pub pending_clear: bool,
    pub pending_draft: Option<String>,
    pending_cursor: Option<usize>,
    pub prompt_history: omp_core::prompt_history::PromptHistory,
    /// 已发出待确认的用户消息：(提示词全文, 图片数, 输入框发出的草稿原文；非输入框发送为 None)。
    sent_prompts: HashMap<String, Vec<(String, usize, Option<String>)>>,
    programmatic_input: bool,
    pub management_changed: bool,
    pub lean: bool,
    pub selected_branch: Option<String>,
    pub selected_branch_mode: crate::project_ops::WorktreeMode,
    pub git: crate::project_ops::GitInspection,
    pub draft_persona: String,
    pub effective_persona: String,
    pub draft_goal: Option<String>,
    pub goal_token_budget: Option<u32>,
    pub attachments: Vec<std::path::PathBuf>,
    pub images: Vec<(String, String)>,
    pub original_prompt: Option<String>,
    pub completion: crate::welcome_state::WelcomeCompletion,
    pub completion_scroll: ScrollHandle,
    completion_epoch: u64,
    completion_cwd: String,
    pub optimizing: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Prompt 已投递、等待首个会话更新期间的发送中状态（发送键 loading/禁重）。
    pub sending: bool,
    turn_hold: TurnHold,
    turn_tick_active: bool,
    /// Ctrl+↑ 历史选择器当前高亮项（None = 关闭）。
    pub history_picker: Option<usize>,
    /// 会话目标状态（`Update::Goal` 的原始 JSON：enabled/mode/goal）。
    pub goal_state: Option<serde_json::Value>,
    goal_before_edit: Option<(Option<String>, Option<u32>)>,
    pub more_open: bool,
    pub model_query: String,
    pub model_search: Option<Entity<my_gpui_kit::InputState>>,
    pub model_thinking: HashMap<String, Vec<String>>,
    welcome_thinking_touched: bool,
    session_thinking_touched: HashMap<String, bool>,
    /// 右侧会话侧栏：`None` 表示关闭。
    pub side_panel: Option<SidePanel>,
    /// 右侧面板已打开的标签集合（按 `SidePanel::ALL` 顺序），与 `side_panel` 同步维护；
    /// 旧调用方直接写 `side_panel` 时靠 `sync_side_panel_tabs` 补齐。
    pub side_panel_tabs: Vec<SidePanel>,
    /// 主副窗口占比：右侧详情窗口占会话区的百分比（20–60，默认 30）。
    pub side_window_split: f32,
    /// 当前副窗口布局的内容框宽度（上次渲染时记录，供分隔条拖拽换算比例）。
    pub side_split_area_width: f32,
    /// 右侧面板状态当前归属的会话键（`active_id` 或欢迎态占位键）。
    side_ui_key: String,
    pub terminal_dock: bool,
    pub terminal_dock_height: f32,
    /// 字号快捷键的作用域分流：按鼠标最后落点区分应用 / 终端 / 会话。
    /// 鼠标当前悬停的区块：(会话消息流, 终端坞)。
    /// 两个标记独立维护，避免「从会话区移到终端坞」时两个 hover 回调的先后顺序影响结果。
    pub font_size_hover: (bool, bool),
    /// 会话正文字号（px），来自设置；快捷键与设置页共用。
    pub session_font_size: f32,
    /// 会话执行过程展示模式，来自设置。
    pub process_display: crate::process_display::ProcessDisplay,
    /// 详情块默认收起（设置默认 true）。
    pub details_default_collapsed: bool,
    /// 当前归属会话下「我的终端」标签快照：(标题, 是否仍在运行)，终端坞渲染时刷新。
    pub my_terminal_tabs: Vec<(String, bool)>,
    /// 任务 HUD 最近选中的 shell 运行 id / 子智能体 id。
    pub focused_hud_run: Option<String>,
    pub focused_hud_agent: Option<String>,
    /// 各会话的 `setStatus` 状态卡列表（键：会话 id）。
    pub extension_statuses: HashMap<String, Vec<serde_json::Value>>,
    pub palette_open: bool,
    pub live_sessions_open: bool,
    pub stats_open: bool,
    pub memories_open: bool,
    pub memories_for_session: bool,
    pub agent_console_open: bool,
    pub btw_open: bool,
    pub history_open: bool,
    /// 会话目录刷新中（侧栏刷新按钮转圈禁用）。
    pub refreshing: bool,
    /// 保活会话（内存态，不落盘）：不被自动回收与一键释放。
    pub keep_alive: std::collections::HashSet<String>,
    /// 进程存活的会话 id（含尚未拿到真实 id 的临时 tab id）。
    pub alive: std::collections::HashSet<String>,
    /// 上一轮 tick 里处于「等待输入」的会话集合：只在集合变化时触发重绘，
    /// 避免审批等待期间每秒全量重绘。
    awaiting_sessions: std::collections::HashSet<String>,
    /// 待确认计划扫描缓存（按 transcript revision + live 复用），避免流式 tick 重扫历史消息。
    plan_scan_cache: std::cell::RefCell<HashMap<String, PlanScanEntry>>,
    pub git_dialog: Option<my_gpui_kit::WeakEntity<crate::git_dialog::GitDialog>>,
    /// 从变更列表或文件树打开 Git 面板时预选的文件。
    pub git_preselect_path: Option<String>,
    /// 由壳层注入：侧栏宽度以外的持久化（会话侧栏宽、终端坞高）都写到这里。
    pub settings: Option<Entity<crate::settings::state::SettingsState>>,
    /// 由 render 创建并缓存，欢迎态与工具行共用同一个记忆面板。
    pub memories_panel: Option<Entity<crate::memories_panel::MemoriesPanel>>,
    /// 会话输入卡上方的文件变更胶囊（由 render 创建并缓存）。
    pub session_changes_pill: Option<Entity<crate::session_changes_pill::SessionChangesPill>>,
    /// 任务 HUD（由 render 创建并缓存）：子智能体详情从它合并当前会话的条目。
    pub task_hud: Option<Entity<crate::task_hud::TaskHud>>,
    /// 文件预览标签当前显示的文件与行号。
    pub preview_file: Option<(String, Option<usize>)>,
    pub context_open: bool,
    pub capability_open: bool,
    pub flow_open: bool,
    pub capability_all: bool,
    pub auto_compaction: bool,
    pub stats_project: Option<String>,
    pub session_stats: Option<crate::session_panels::SessionStatsSnapshot>,
    pub context_sources: Option<crate::session_panels::ContextSources>,
    pub context_breakdown: Option<crate::session_panels::ContextBreakdown>,
    /// 历史问题面板的 `get_tree` RPC 快照（优先于本地文件解析）。
    pub question_tree: Option<serde_json::Value>,
    /// 按会话缓存 `get_branch_messages` 的 (entryId, text)，用于把用户消息映射到树条目。
    branch_messages: HashMap<String, Vec<(String, String)>>,
    /// 等待 `get_branch_messages` 回包后执行的撤回/闲时动作。
    pending_branch_action: Option<PendingBranchAction>,
    /// `app-ui-navigate` 的 entryId，老 omp 不认识 navigate_tree 时回退 fork。
    navigate_fallback_entry: Option<String>,
    pub session_ledger: Option<omp_core::usage::SessionLedger>,
    ledger_file: String,
    ledger_completed_usage: usize,
    stats_epoch: u64,
    ledger_epoch: u64,
    auto_compaction_request: u64,
    /// (请求序号, 乐观更新前的值)：最新一次请求失败才回滚。
    auto_compaction_pending: Option<(u64, bool)>,
    pub clear_context_confirm: bool,
    /// 分享确认：待分享的会话文件路径与进行中标记。
    pub share_confirm: Option<String>,
    pub share_busy: bool,
    clear_context_busy: bool,
    pub extension_widgets: HashMap<String, Vec<serde_json::Value>>,
    pub queue_revision: u64,
    pub queue_edit_id: Option<u64>,
    pub queue_merge_open: bool,
    pub queue_groups: Vec<omp_core::queue_edit::QueueGroup>,
    pub queue_expected_revision: u64,
    pub queue_edit_error: Option<String>,
    pub(crate) queue_edit_loaded_id: Option<u64>,
    /// 队列编辑对话框里增删的图片 / 附件，保存时写回条目。
    pub queue_edit_images: Vec<(String, String)>,
    pub queue_edit_attachments: Vec<String>,
    /// AI 整合分析进行中（侧问阶段或一次性只读会话回退）。
    pub queue_merge: Option<QueueMergeRun>,
    pending_prompt_jump: Option<PendingPromptJump>,
    pub session_ui: omp_core::session_ui_state::SessionUiRegistry,
    /// 待命名的会话（首条消息已发出，标题还没定）：会话 id → 触发命名的原始消息。
    ///
    /// 只在「新会话的第一条消息」上挂一次；会话 id 会从临时 id 迁成真实 id，
    /// 所以键要用真实会话 id（`apply_session_created` 里迁移）。
    pending_auto_names: HashMap<String, String>,
    /// 「会话信息栏默认展开」设置（未手动切过的会话按它决定展开与否）。
    info_bar_default_expanded: bool,
    /// 会话显示名的内存覆盖（会话 id → 名字）：自动命名 / 手动改名都写这里。
    ///
    /// 磁盘目录里的 `title` 会被目录扫描覆盖回来，覆盖名必须单独存一份，
    /// 否则下一轮目录刷新标题就退回「未命名会话」。
    session_name_overrides: HashMap<String, String>,
    /// 临时会话 id → 真实会话 id：新会话在引擎报上真实 id 前用的是临时 id。
    session_id_aliases: HashMap<String, String>,
    pub temp_prompts: omp_core::temp_prompts::TempPromptStore,
    launch_lean: bool,
    pending_launch_id: Option<String>,
    last_catalog_refresh: Instant,
    /// 各会话最近一次收到帧/更新的毫秒时间戳，用于空闲退出判定。
    pub(crate) last_frame_at: HashMap<String, i64>,
    /// 控制层 RPC 请求的异步回包：(tag, 结果)，由控制循环取走并结束作业。
    control_rpc_results: Vec<(String, Result<serde_json::Value, String>)>,
    auto_compact: omp_core::auto_compact::AutoCompactState,
    last_auto_compact_check: Instant,
    /// 闲时任务上标计数：(待闲时执行量, 已执行未归档量)。
    pub idle_badges: (usize, usize),
    last_idle_badge_refresh: Instant,
    /// 「保存为闲时」等待确认是否同步停止当前会话；带 entry_id 时确认后会一并撤回。
    idle_save_confirm: Option<IdleSaveConfirm>,
    /// 按会话 id 打开时不在内存列表：后台查盘的结果回填状态。
    pending_session_lookup: Option<PendingSessionLookup>,
    /// git 探测按 cwd 缓存：切回同一工作区时不重复跑 git 子进程。
    git_cache: Option<(String, crate::project_ops::GitInspection)>,
    /// 后台 git 探测进行中的 cwd 与结果通道（open_session 热路径不阻塞界面）。
    git_pending: Option<(String, std::sync::mpsc::Receiver<crate::project_ops::GitInspection>)>,
    /// 上次成功写入 settings.json 的工作区（相同则不重复写盘）。
    last_persisted_workspace: Option<String>,
    /// 上次成功写入 settings.json 的欢迎草稿（相同则不重复写盘）。
    last_persisted_drafts: Option<crate::welcome_state::WelcomeDrafts>,
}

/// 「保存为闲时」弹窗载荷：问题文本与归属项目；带 entry_id 时表示「撤回并添加闲时」。
#[derive(Clone, Debug)]
struct IdleSaveConfirm {
    text: String,
    cwd: String,
    entry_id: Option<String>,
}

/// 等 `get_branch_messages` 回包后要执行的动作。
#[derive(Clone, Debug)]
enum PendingBranchAction {
    Recall { task_id: String, text: String },
    SaveIdle { text: String, cwd: String },
}

/// 闲时任务名：取问题首行，截断到 20 字。
fn idle_task_name(text: &str) -> String {
    let first = text.lines().find(|line| !line.trim().is_empty()).unwrap_or("").trim();
    let name: String = first.chars().take(20).collect();
    if name.is_empty() {
        "闲时任务".into()
    } else {
        name
    }
}

/// 当前 Unix 毫秒时间戳。
pub(crate) fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) async fn blocking_task<T>(
    cx: &my_gpui_kit::AsyncApp,
    task: impl FnOnce() -> T + Send + 'static,
) -> Option<T>
where
    T: Send + 'static,
{
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(task());
    });
    loop {
        match receiver.try_recv() {
            Ok(value) => return Some(value),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                log::error!("后台任务线程异常终止，未返回结果");
                return None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    }
}

/// IME 组合输入期间禁用工作台全局快捷键（Ctrl+K / Ctrl+N）。
fn workbench_shortcut_enabled(is_composing: bool) -> bool {
    !is_composing
}

/// 命令面板打开时是否响应关闭快捷键：Escape 始终响应，命令面板快捷键在 IME 组合态下忽略。
pub(crate) fn palette_close_shortcut(
    shortcuts: &std::collections::BTreeMap<String, String>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: &str,
    is_composing: bool,
) -> bool {
    key == "escape"
        || (workbench_shortcut_enabled(is_composing)
            && crate::shortcut_keys::shortcut_action(
                shortcuts,
                ctrl,
                alt,
                shift,
                key,
                is_composing,
            ) == Some(crate::shortcut_keys::ShortcutAction::OpenCommandPalette))
}

/// 工作台全局快捷键：Escape 关闭诊断、新建会话、打开命令面板（绑定来自设置，默认 Ctrl+N / Ctrl+K）。
/// IME 组合输入期间忽略新建会话 / 命令面板，Escape 不变。
pub(crate) fn workbench_shortcut_event(
    shortcuts: &std::collections::BTreeMap<String, String>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: &str,
    is_composing: bool,
) -> Option<UiEvent> {
    use crate::shortcut_keys::{shortcut_action, ShortcutAction};
    match shortcut_action(shortcuts, ctrl, alt, shift, key, is_composing) {
        Some(ShortcutAction::NewSession) => Some(UiEvent::NewSession),
        Some(ShortcutAction::OpenCommandPalette) => Some(UiEvent::OpenCommandPalette),
        _ if key == "escape" => Some(UiEvent::CloseDiagnostics),
        _ => None,
    }
}









impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_composer(window, cx);
        self.load_model_catalog(cx);
        self.sync_side_ui();
        if let Some(active) = self
            .active_id
            .as_ref()
            .and_then(|id| self.sessions.iter().find(|session| &session.id == id))
        {
            self.active_cwd = Some(active.cwd.clone());
        }
        if self.pending_draft.is_some() || self.pending_clear {
            if let Some(input) = &self.composer {
                let text = self.pending_draft.take();
                let clear = std::mem::take(&mut self.pending_clear);
                let cursor = self.pending_cursor.take();
                self.programmatic_input = true;
                input.update(cx, |input, cx| {
                    if let Some(text) = text {
                        input.set_value(text, window, cx);
                    } else if clear {
                        input.set_value("", window, cx);
                    }
                    if let Some(cursor) = cursor {
                        input.set_selected_range(cursor..cursor, cx);
                    }
                });
                self.programmatic_input = false;
                self.update_completion(cx);
            }
        }
        let p = my_gpui_kit::palette(cx);
        let active = self.active_id.is_some();
        // 欢迎态默认 2 行、会话态 3 行；最大行数统一受输入区 224px 高度限制。
        // auto_grow 由组件按实际折行数撑高，超过上限后内部滚动，避免外层写死高度裁字。
        let composer_rows = (
            if active { 3 } else { 2 },
            crate::welcome_view::COMPOSER_MAX_ROWS,
        );
        if self.composer_rows != Some(composer_rows) {
            if let Some(input) = &self.composer {
                input.update(cx, |input, cx| {
                    input.set_auto_grow(composer_rows.0, composer_rows.1, cx);
                });
            }
            self.composer_rows = Some(composer_rows);
        }
        let error = self
            .error
            .clone()
            .or_else(|| self.catalog_error.clone());
        let this = cx.entity();
        let weak = Rc::new(cx.weak_entity());
        let active_approval = self.active_approval().cloned();
        // 会话窗口的各面板按 key 缓存成实体；keyed state 只在连续渲染期间存活，所以必须每帧无条件创建。
        let memories_panel = window.use_keyed_state("memories-panel", cx, |_, cx| {
            crate::memories_panel::MemoriesPanel::new(this.clone(), cx)
        });
        self.memories_panel = Some(memories_panel.clone());
        let session_changes_pill = window.use_keyed_state("session-changes-pill", cx, |_, cx| {
            crate::session_changes_pill::SessionChangesPill::new(this.clone(), cx)
        });
        self.session_changes_pill = Some(session_changes_pill);
        let transcript_view = window.use_keyed_state("transcript-view", cx, |window, cx| {
            crate::transcript_view::TranscriptView::new(
                this.clone(),
                window.window_handle(),
                cx,
            )
        });
        let task_hud = window.use_keyed_state("task-hud", cx, |_, cx| {
            crate::task_hud::TaskHud::new(this.clone(), cx)
        });
        self.task_hud = Some(task_hud.clone());
        let side_panel_view = window.use_keyed_state("session-side-panel", cx, |_, cx| {
            crate::session_side_panel::SessionSidePanel::new(this.clone(), cx)
        });
        let terminal_dock = window.use_keyed_state("terminal-dock", cx, |_, cx| {
            crate::terminal_dock::TerminalDock::new(this.clone(), cx)
        });
        let session_info_bar = window.use_keyed_state("session-info-bar", cx, |_, cx| {
            crate::session_info_bar::SessionInfoBar::new(this.clone(), cx)
        });
        let live_sessions = window.use_keyed_state("live-sessions", cx, |_, cx| {
            crate::live_sessions::LiveSessions::new(this.clone(), cx)
        });
        let command_palette = window.use_keyed_state("command-palette", cx, |window, cx| {
            crate::command_palette::CommandPalette::new(this.clone(), window, cx)
        });
        let session_stats = window.use_keyed_state("session-stats", cx, |_, cx| {
            crate::session_stats::SessionStats::new(this.clone(), cx)
        });
        let agent_console = window.use_keyed_state("agent-console", cx, |_, cx| {
            crate::agent_panels::AgentConsole::new(this.clone(), cx)
        });
        let btw_dialog = window.use_keyed_state("btw-dialog", cx, |_, cx| {
            crate::btw_dialog::BtwDialog::new(this.clone(), cx)
        });
        let question_history = window.use_keyed_state("question-history", cx, |_, cx| {
            crate::question_history::QuestionHistoryDialog::new(this.clone(), cx)
        });
        let flow_panel = window.use_keyed_state("flow-panel", cx, |window, cx| {
            crate::flow_panel::FlowPanel::new(this.clone(), window, cx)
        });
        let workspace_weak = (*weak).clone();
        let mut overlays: Vec<my_gpui_kit::AnyElement> = Vec::new();
        // 需要盖在历史问题等高层弹窗之上的确认框单独收集，挂到根栈最后。
        let mut top_overlays: Vec<my_gpui_kit::AnyElement> = Vec::new();
        if self.clear_context_confirm {
            let weak_confirm = (*weak).clone();
            let weak_cancel = (*weak).clone();
            let weak_close = (*weak).clone();
            overlays.push(
                my_gpui_kit::MyDialog::new("clear-context-confirm", "清空上下文")
                    .danger(true)
                    .confirm_text("清空")
                    .cancel_text("取消")
                    .confirm_loading(self.clear_context_busy)
                    .child(div().child(
                        "清空后，后续请求不再携带当前上下文；会话 ID、标题、模型和可见历史记录保留。此操作不可撤销。",
                    ))
                    .on_confirm(move |_, cx| {
                        let _ = weak_confirm.update(cx, |wb, cx| wb.confirm_clear_context(cx));
                    })
                    .on_cancel(move |_, cx| {
                        let _ = weak_cancel.update(cx, |wb, cx| wb.cancel_clear_context(cx));
                    })
                    .on_close(move |_, cx| {
                        let _ = weak_close.update(cx, |wb, cx| wb.cancel_clear_context(cx));
                    })
                    .into_any_element(),
            );
        }
        if let Some(file) = self.share_confirm.clone() {
            let weak_ok = (*weak).clone();
            let weak_cancel = (*weak).clone();
            let weak_close = (*weak).clone();
            overlays.push(
                my_gpui_kit::MyDialog::new("share-confirm-dialog", "分享会话")
                    .open(true)
                    .confirm_text("确认分享")
                    .cancel_text("取消")
                    .confirm_loading(self.share_busy)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child("会话将上传到 omp 分享服务并生成加密链接（持有链接者可访问）；确认继续？")
                            .child(div().text_xs().child(file)),
                    )
                    .on_confirm(move |_, cx| {
                        let _ = weak_ok.update(cx, |wb, cx| wb.confirm_share(cx));
                    })
                    .on_cancel(move |_, cx| {
                        let _ = weak_cancel.update(cx, |wb, cx| wb.cancel_share(cx));
                    })
                    .on_close(move |_, cx| {
                        let _ = weak_close.update(cx, |wb, cx| wb.cancel_share(cx));
                    })
                    .into_any_element(),
            );
        }
        if let Some(confirm) = self.idle_save_confirm.clone() {
            let recall = confirm.entry_id.is_some();
            let weak_stop = (*weak).clone();
            let weak_save = (*weak).clone();
            let weak_close = (*weak).clone();
            top_overlays.push(
                my_gpui_kit::MyDialog::new("idle-save-confirm-dialog", "保存为闲时任务")
                    .open(true)
                    .confirm_text(if recall { "停止并撤回" } else { "停止并保存" })
                    // 无「取消」按钮：次要操作改为「仅保存」；X / Esc 关闭仍不保存。
                    .cancel_text(if recall { "仅保存（不撤回）" } else { "仅保存" })
                    .child(div().child(if recall {
                        "当前会话正在运行，是否停止并从当前会话撤回该问题，同时添加闲时任务？"
                    } else {
                        "当前会话正在运行，是否同步停止当前任务？"
                    }))
                    .on_confirm(move |_, cx| {
                        let _ = weak_stop.update(cx, |wb, cx| wb.confirm_idle_save(true, cx));
                    })
                    .on_cancel(move |_, cx| {
                        let _ = weak_save.update(cx, |wb, cx| wb.confirm_idle_save(false, cx));
                    })
                    .on_close(move |_, cx| {
                        let _ = weak_close.update(cx, |wb, cx| wb.cancel_idle_save(cx));
                    })
                    .into_any_element(),
            );
        }
        crate::queue_panel::render_edit_dialog(self, &workspace_weak, window, cx, &mut overlays);
        crate::queue_panel::render_merge_dialog(self, &workspace_weak, cx, &mut overlays);
        crate::queue_panel::render_image_preview(self, &workspace_weak, cx, &mut overlays);
        crate::transcript_view::render_image_lightbox(&transcript_view, &mut overlays, window, cx);
        // 主副窗口布局：按会话区宽度与 `side_window_split` 百分比分栏（对齐 Tauri）。
        // 欢迎态只允许项目级面板；会话态按规范顺序保留全部面板。
        let side_panel = self.effective_side_panel();
        let (frame_width, side_panel_width) = self.side_panel_layout();
        self.side_split_area_width = frame_width;
        let dock_height = self.terminal_dock_height.clamp(160.0, 640.0);
        let composer = self.composer(window, cx);
        let queue_panel = crate::queue_panel::render(self, &workspace_weak, cx);
        // 对话流右下角悬浮工具（对齐 Tauri TranscriptPane 的 .float-tools）：
        // 渲染模式、历史问题、侧问、回到底部。和任务 HUD 共用右侧悬浮栏，一顶一底不会互相遮挡。
        let history_open = self.history_open;
        let btw_open = self.btw_open;
        let (row_count, full_render, pinned) = {
            let view = transcript_view.read(cx);
            (view.row_count(), view.full_render_enabled(), view.is_pinned())
        };
        let float_button = |id: &'static str, icon: &'static str, label: &'static str, active: bool| {
            let color = if active { p.accent } else { p.text_secondary };
            div()
                .id(id)
                .test_support()
                .aria_label(label)
                .size(px(32.0))
                .rounded(px(999.0))
                .border_1()
                .border_color(if active { p.accent } else { p.border_subtle })
                .bg(p.bg_elevated)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |style| style.border_color(p.accent))
                .child(
                    MyIcon::new(icon)
                        .size(px(crate::ui_metrics::icon::BUTTON))
                        .color(color),
                )
        };
        let mut float_tools = div()
            .id("transcript-float-tools")
            .test_support()
            .flex()
            .flex_col()
            .items_center()
            .gap_2();
        if crate::transcript_float_bar::show_render_mode_toggle(row_count) {
            float_tools = float_tools.child(
                my_gpui_kit::MyTooltip::new(
                    "float-render-mode-tip",
                    "完整渲染便于屏幕阅读器与排障，但会显著增加内存占用；再次点击恢复虚拟化。",
                )
                .child(
                    float_button(
                        "transcript-render-mode",
                        if full_render { "List" } else { "View" },
                        "完整渲染",
                        full_render,
                    )
                    .on_click({
                        let view = transcript_view.clone();
                        move |_, _, cx| {
                            view.update(cx, |view, cx| view.toggle_full_render(cx));
                        }
                    }),
                ),
            );
        }
        float_tools = float_tools
            .child(
                my_gpui_kit::MyTooltip::new("float-history-tip", "历史问题").child(
                    float_button("float-history", "Clock", "历史问题", history_open).on_click({
                        let weak = weak.clone();
                        move |_, _, cx| {
                            if let Some(wb) = weak.upgrade() {
                                wb.update(cx, |wb, cx| wb.toggle_question_history(cx));
                            }
                        }
                    }),
                ),
            )
            .child(
                my_gpui_kit::MyTooltip::new("float-btw-tip", "侧问").child(
                    float_button("float-btw", "ChatDotRound", "侧问", btw_open).on_click({
                        let weak = weak.clone();
                        move |_, _, cx| {
                            if let Some(wb) = weak.upgrade() {
                                wb.update(cx, |wb, cx| wb.toggle_btw(cx));
                            }
                        }
                    }),
                ),
            );
        if !pinned {
            float_tools = float_tools.child(
                my_gpui_kit::MyTooltip::new("float-back-to-bottom-tip", "回到底部").child(
                    float_button("transcript-back-to-bottom", "ArrowDown", "回到底部", false)
                        .on_click({
                            let view = transcript_view.clone();
                            move |_, _, cx| {
                                view.update(cx, |view, cx| view.scroll_to_bottom(cx));
                            }
                        }),
                ),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg_base)
            .text_color(p.text_primary)
            .id("workbench-root")
            .on_key_down({
                let this = this.clone();
                let transcript_view = transcript_view.clone();
                move |event: &my_gpui_kit::KeyDownEvent, _window, cx| {
                    if this.read(cx).palette_open {
                        return;
                    }
                    let ctrl = event.keystroke.modifiers.control;
                    let key = event.keystroke.key.as_str();
                    if key == "escape" && transcript_view.read(cx).lightbox_open() {
                        transcript_view.update(cx, |view, cx| view.close_lightbox(cx));
                        cx.stop_propagation();
                        return;
                    }
                    // Ctrl+↑：打开历史选择器（对齐 Tauri 的修饰键分支）。
                    if ctrl && !event.keystroke.modifiers.shift && key == "up" {
                        this.update(cx, |wb, cx| wb.open_history_picker(cx));
                        cx.stop_propagation();
                        return;
                    }
                    // Ctrl+Enter：打断当前回合并立刻发送草稿。
                    if ctrl && key == "enter" {
                        this.update(cx, |wb, cx| wb.send_now(cx));
                    }
                }
            })
            .on_key_down({
                let this = this.clone();
                move |event: &my_gpui_kit::KeyDownEvent, window, cx| {
                    if this.read(cx).palette_open {
                        return;
                    }
                    let key = event.keystroke.key.as_str();
                    if this.read(cx).history_picker.is_some()
                        && matches!(key, "up" | "down" | "enter" | "escape")
                    {
                        this.update(cx, |this, cx| match key {
                            "up" => this.move_history_picker(-1, cx),
                            "down" => this.move_history_picker(1, cx),
                            "enter" => {
                                if let Some(index) = this.history_picker {
                                    this.apply_history_pick(index, cx);
                                }
                            }
                            _ => this.close_history_picker(cx),
                        });
                        cx.stop_propagation();
                        return;
                    }
                    if !this.read(cx).completion.is_none()
                        && matches!(key, "up" | "down" | "enter" | "escape")
                    {
                        this.update(cx, |this, cx| match key {
                            "up" => this.move_completion(-1, cx),
                            "down" => this.move_completion(1, cx),
                            "enter" => this.accept_completion(this.completion.index(), cx),
                            _ => this.close_completion(cx),
                        });
                        cx.stop_propagation();
                        return;
                    }
                    if matches!(key, "up" | "down")
                        && !event.keystroke.modifiers.alt
                        && !event.keystroke.modifiers.shift
                    {
                        let action = {
                            let wb = this.read(cx);
                            let (text, anchor, cursor) = match &wb.composer {
                                Some(input) => {
                                    let state = input.read(cx);
                                    let cursor = state.cursor();
                                    let anchor = state
                                        .selections()
                                        .into_iter()
                                        .find_map(|(range, _)| {
                                            (range.end > range.start).then_some(range.start)
                                        })
                                        .unwrap_or(cursor);
                                    (state.value().to_string(), anchor, cursor)
                                }
                                None => (wb.draft_text(), 0, 0),
                            };
                            crate::welcome_state::history_key_action(
                                &text,
                                (anchor, cursor),
                                key,
                                event.keystroke.modifiers.control,
                                event.keystroke.modifiers.alt,
                                event.keystroke.modifiers.shift,
                                event.keystroke.modifiers.platform,
                            )
                        };
                        let handled = match action {
                            Some(crate::welcome_state::HistoryKeyAction::Prev) => {
                                let moved =
                                    this.update(cx, |this, cx| this.history_step(-1, cx));
                                moved.then_some(())
                            }
                            Some(crate::welcome_state::HistoryKeyAction::Next) => {
                                let moved =
                                    this.update(cx, |this, cx| this.history_step(1, cx));
                                moved.then_some(())
                            }
                            Some(crate::welcome_state::HistoryKeyAction::Picker) => {
                                this.update(cx, |this, cx| this.open_history_picker(cx));
                                Some(())
                            }
                            None => None,
                        };
                        if handled.is_some() {
                            cx.stop_propagation();
                            return;
                        }
                    }
                    if key == "enter" && !event.keystroke.modifiers.shift {
                        let sent = this.update(cx, |this, cx| {
                            if this.can_send_enter(window, cx) {
                                this.send(cx);
                                true
                            } else {
                                false
                            }
                        });
                        if sent {
                            // 发送已消费 Enter，阻止按键继续冒泡成文本输入把内容写回输入框
                            cx.stop_propagation();
                        }
                    }
                }
            })
            .child(self.project_bar(window, cx, live_sessions.clone()))
            .when(
                active
                    && self
                        .active_id
                        .as_deref()
                        .and_then(|id| self.session_ui.peek(id))
                        .is_some_and(|state| state.info_open),
                |this| this.child(session_info_bar.clone()),
            )
            .child(
                div()
                    .id("workbench-content-frame")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .mx_auto()
                    .mb_2()
                    .w(px(frame_width))
                    .gap_2()
                    .p_2()
                    .flex()
                    .flex_col()
                    .when_some(error, |this, error| {
                        this.child(
                            div()
                                .px_4()
                                .py_2()
                                .bg(p.danger_fg)
                                .text_color(p.danger_text)
                                .text_sm()
                                .child(error),
                        )
                    })
                    .child(if active {
                        div()
                            .id("session-stage")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_row()
                            .child(
                                div()
                                    .id("session-main-column")
                                    .test_support()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .relative()
                                    .rounded(px(12.0))
                                    .border_1()
                                    .border_color(p.glass_border)
                                    .bg(p.surface_translucent_hover)
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        // 对话流区：状态条 + 消息流 + 右侧悬浮栏。
                                        // 悬浮栏的底边贴着对话流区底部（输入卡/队列之上），
                                        // HUD 过高时在栏内收缩滚动，不会压到状态条或输入卡。
                                        div()
                                            .id("session-transcript-area")
                                            .test_support()
                                            .flex_1()
                                            .min_h_0()
                                            .relative()
                                            .flex()
                                            .flex_col()
                                            .on_hover({
                                                let weak = weak.clone();
                                                move |hovered, _, cx| {
                                                    if let Some(wb) = weak.upgrade() {
                                                        wb.update(cx, |wb, _| {
                                                            wb.font_size_hover.0 = *hovered;
                                                        });
                                                    }
                                                }
                                            })
                                            .child(transcript_view.clone())
                                            .child(
                                                div()
                                                    // 不设 id/test_support：空白区不拦截消息流的滚动与点击。
                                                    .absolute()
                                                    .top(px(44.0))
                                                    .right(px(16.0))
                                                    .bottom(px(12.0))
                                                    .w(px(320.0))
                                                    .flex()
                                                    .flex_col()
                                                    .items_end()
                                                    .justify_between()
                                                    .gap_2()
                                                    .child(task_hud.clone())
                                                    .child(float_tools),
                                            ),
                                    )
                                    .children(self.session_changes_pill.clone())
                                    .child(queue_panel)
                                    .child(composer),
                            )
                            .children(side_panel.map(|_| {
                                div()
                                    .id("session-side-panel-slot")
                                    .test_support()
                                    .flex_shrink_0()
                                    .w(px(side_panel_width + SIDE_RESIZER_WIDTH))
                                    .h_full()
                                    .min_h_0()
                                    .child(side_panel_view.clone())
                            }))
                            .into_any_element()
                    } else {
                        // 欢迎态同样可开副窗（只有项目级面板），主列输入卡与副窗并排。
                        let welcome_card = div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(p.glass_border)
                            .bg(p.surface_translucent_hover)
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(self.welcome(window, cx));
                        div()
                            .id("welcome-stage")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_row()
                            .child(welcome_card)
                            .children(side_panel.map(|_| {
                                div()
                                    .id("session-side-panel-slot")
                                    .test_support()
                                    .flex_shrink_0()
                                    .w(px(side_panel_width + SIDE_RESIZER_WIDTH))
                                    .h_full()
                                    .min_h_0()
                                    .child(side_panel_view.clone())
                            }))
                            .into_any_element()
                    })
                    .when(self.terminal_dock, |this| {
                        this.child(
                            div()
                                .id("terminal-dock-slot")
                                .test_support()
                                .flex_shrink_0()
                                .h(px(dock_height))
                                .on_hover({
                                    let weak = weak.clone();
                                    move |hovered, _, cx| {
                                        if let Some(wb) = weak.upgrade() {
                                            wb.update(cx, |wb, _| {
                                                wb.font_size_hover.1 = *hovered;
                                            });
                                        }
                                    }
                                })
                                .child(terminal_dock.clone()),
                        )
                    }),
            )
            .children(overlays)
            .child(flow_panel.clone())
            .children(
                active_approval
                    .as_ref()
                    .map(|approval| self.render_approval(window, approval, &weak, cx)),
            )
            .when_some(
                active_approval
                    .as_ref()
                    .and_then(|approval| self.render_form_media_preview(approval, &weak, cx)),
                |this, preview| this.child(preview),
            )
            .child(memories_panel.clone())
            .when(self.palette_open, |this| {
                this.child(command_palette.clone())
            })
            .child(session_stats.clone())
            .child(agent_console.clone())
            .child(btw_dialog.clone())
            .child(question_history.clone())
            .children(top_overlays)
            .child(
                my_gpui_kit::MyDialog::new("main-diagnostics-dialog", "关于与诊断")
                    .size(my_gpui_kit::DialogSize::Lg)
                    .hide_footer(true)
                    .open(self.diagnostics)
                    .custom_width(px(520.0))
                    .on_close({
                        let weak = weak.clone();
                        move |_, cx| emit_to(weak.clone(), UiEvent::CloseDiagnostics, cx)
                    })
                    .child(
                        div()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                my_gpui_kit::MyFieldRow::new("应用版本")
                                    .child(div().text_sm().child(self.status.app_version)),
                            )
                            .child(
                                my_gpui_kit::MyFieldRow::new("omp 版本")
                                    .child(div().text_sm().child(self.status.omp_version.clone())),
                            )
                            .child(
                                my_gpui_kit::MyFieldRow::new("版本支持")
                                    .child(div().text_sm().child(self.status.support_text())),
                            )
                            .child(
                                my_gpui_kit::MyFieldRow::new("运行环境")
                                    .child(div().text_sm().child(self.status.health_text())),
                            )
                            .child(
                                my_gpui_kit::MyFieldRow::new("数据目录").child(
                                    div()
                                        .text_xs()
                                        .child(self.status.data_dir.display().to_string()),
                                ),
                            )
                            .child(
                                my_gpui_kit::MyFieldRow::new("日志目录").child(
                                    div()
                                        .text_xs()
                                        .child(self.status.log_dir.display().to_string()),
                                ),
                            )
                            .when_some(self.status.runtime_error.clone(), |this, error| {
                                this.child(
                                    my_gpui_kit::MyAlert::new("diagnostics-error", error)
                                        .title("诊断错误")
                                        .tone(my_gpui_kit::MyTone::Danger),
                                )
                            })
                            .child(
                                my_gpui_kit::MyButton::new("diagnostics-refresh")
                                    .label("刷新会话目录")
                                    .on_click({
                                        let weak = weak.clone();
                                        move |_, cx| {
                                            emit_to(weak.clone(), UiEvent::RefreshCatalog, cx)
                                        }
                                    }),
                            ),
                    ),
            )
    }
}
