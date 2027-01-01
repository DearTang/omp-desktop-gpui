use base64::Engine as _;
use std::collections::{BTreeMap, HashMap, HashSet};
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
) -> T
where
    T: Send + 'static,
{
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(Some(task()));
    });
    loop {
        match receiver.try_recv() {
            Ok(Some(value)) => return value,
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                panic!("后台任务未返回结果")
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

impl Workbench {
    pub fn new(dirs: omp_core::host::AppDirs, status: StatusSnapshot) -> Self {
        let t_new = std::time::Instant::now();
        let actor = SessionActor::new(dirs.clone());
        let settings = crate::settings::store::load(&dirs);
        let defaults = settings.clone().unwrap_or_default();
        let shared = crate::settings::store::load_shared_preferences(&dirs);
        let resolved_model = if shared.active_selector.trim().is_empty() {
            shared.default_model.clone()
        } else {
            shared.active_selector.trim().to_owned()
        };
        let initial_model = if resolved_model.is_empty() {
            "默认模型".to_owned()
        } else {
            resolved_model
        };
        let initial_thinking = shared
            .model_profiles
            .get(&initial_model)
            .and_then(|profile| profile.thinking_level.as_deref())
            .unwrap_or(&shared.default_thinking);
        let default_thinking = normalize_thinking_setting(&shared.default_thinking);
        // 首屏只读索引缓存（不校验文件新鲜度，避免首帧被全量 stat 阻塞）；
        // actor 的 LoadCatalog 在后台做校验/增量刷新并经 Update::Sessions 回填。
        // 没有可用索引时才退回同步扫描。
        let t = std::time::Instant::now();
        let (sessions, catalog_error) = match omp_core::catalog::cached_sessions(&dirs, 1000) {
            Some(sessions) => (sessions, None),
            None => match omp_core::catalog::list_sessions(&dirs, 1000, false) {
                Ok(sessions) => (sessions, None),
                Err(error) => (Vec::new(), Some(error)),
            },
        };
        log::info!("启动计时：Workbench sessions {}ms ({} 条)", t.elapsed().as_millis(), sessions.len());
        let projects = omp_core::sidebar_state::ProjectsState::load(&dirs).unwrap_or_default();
        let workspace_settings = omp_core::app_state::read_data_or_default(&dirs, "settings").ok();
        let active_cwd = workspace_settings
            .as_ref()
            .and_then(|value| value.get("activeWorkspace"))
            .and_then(serde_json::Value::as_str)
            .filter(|path| projects.projects.contains_key(*path))
            .map(str::to_owned)
            .or_else(|| {
                projects
                    .project_order
                    .iter()
                    .find(|path| {
                        projects
                            .projects
                            .get(*path)
                            .is_some_and(|meta| meta.archived_at.is_none() && meta.remote.is_none())
                    })
                    .cloned()
            })
            .or_else(|| {
                projects
                    .projects
                    .iter()
                    .find(|(_, meta)| meta.archived_at.is_none() && meta.remote.is_none())
                    .map(|(path, _)| path.clone())
            });
        let saved_drafts = crate::welcome_state::WelcomeDrafts::from_data(
            &omp_core::app_state::read_data_or_default(&dirs, "app").unwrap_or_default(),
        );
        let worktree_owners = omp_core::worktree_owners::WorktreeOwners::load(&dirs)
            .unwrap_or_default();
        let read_only = omp_core::app_state::is_read_only(&dirs);
        let run_state = omp_core::session_run_state::RunStateStore::load(&dirs).unwrap_or_default();
        let idle_badges = crate::management::load_schedules(&dirs)
            .map(|state| crate::management::idle_badge_counts(&state))
            .unwrap_or((0, 0));
        log::info!("启动计时：Workbench::new 合计 {}ms", t_new.elapsed().as_millis());
        let mut workbench = Self {
            dirs,
            status,
            actor,
            sessions,
            pending_sessions: HashMap::new(),
            active_id: None,
            active_cwd,
            main_width: 1020.0,
            drafts: HashMap::new(),
            saved_drafts,
            transcripts: HashMap::new(),
            running: HashMap::new(),
            prewarm: None,
            discarded_prewarms: std::collections::HashSet::new(),
            prewarm_failed_key: None,
            starting_sessions: Default::default(),
            awaiting_sessions: std::collections::HashSet::new(),
            plan_scan_cache: Default::default(),
            queues: HashMap::new(),
            next_queue_id: 1,
            failures: HashMap::new(),
            notified_errors: HashMap::new(),
            run_state,
            connection_lost: std::collections::HashSet::new(),
            mcp_pending: crate::mcp_pending::PendingMcpApply::default(),
            mcp_pending_polled_at: None,
            approvals: Vec::new(),
            viewed_plans: HashMap::new(),
            cross_session_awaiting_edges: std::collections::HashSet::new(),
            cross_sessions: std::collections::HashSet::new(),
            ask_timeouts: HashMap::new(),
            ask_pages: HashMap::new(),
            pending_custom_answer: None,
            pending_multi_finish: None,
            ask_drafts: HashMap::new(),

            pending_ask_clears: Default::default(),
            dialog_cursor: Default::default(),
            ask_timeout_enabled: settings
                .as_ref()
                .map(|values| values.ask_timeout_enabled)
                .unwrap_or_default(),
            ask_timeout_minutes: settings
                .as_ref()
                .map(|values| values.ask_timeout_minutes)
                .unwrap_or(5),
            worktree_owners,
            models: Vec::new(),
            catalog_models: Vec::new(),
            model_providers: Vec::new(),
            model_picker_active: None,
            model_choice_stats: defaults.reliability.model_choice_stats.clone(),
            catalog_loaded: false,
            catalog_loading: false,
            catalog_error: None,
            catalog_failed_at: None,
            model_options: HashMap::new(),
            quick_prompts: Vec::new(),
            prompts_stamp: None,
            selected_model: initial_model,
            thinking: normalize_thinking_setting(initial_thinking),
            default_model: shared.default_model.clone(),
            default_thinking,
            session_selected_models: HashMap::new(),
            session_thinking_choices: HashMap::new(),
            welcome_thinking_touched: false,
            session_thinking_touched: HashMap::new(),
            mode: default_mode_label(&defaults.chat_mode).into(),
            default_mode: defaults.chat_mode,
            session_modes: HashMap::new(),
            plan_prev_modes: HashMap::new(),
            fast_modes: HashMap::new(),
            fast_supported: HashMap::new(),
            pending_fast_toast: None,
            slow_modes: HashMap::new(),
            slow_supported: HashMap::new(),
            slow_scopes: HashMap::new(),
            smart_plan_enabled: defaults.smart_plan_enabled,
            auto_send_prompt: defaults.auto_send_prompt,
            fast_mode_feature_enabled: defaults.fast_mode_feature_enabled,
            error: catalog_error.or_else(|| read_only.then(omp_core::app_state::read_only_error)),
            diagnostics: false,
            sidebar_open: false,
            composer: None,
            composer_rows: None,
            composer_subscription: None,
            model_search_subscription: None,
            approval_subscriptions: Vec::new(),
            pending_clear: false,
            pending_draft: None,
            pending_cursor: None,
            completion_scroll: ScrollHandle::new(),
            prompt_history: omp_core::prompt_history::PromptHistory::default(),
            sent_prompts: HashMap::new(),
            programmatic_input: false,
            management_changed: false,
            lean: false,
            selected_branch: None,
            selected_branch_mode: crate::project_ops::WorktreeMode::Current,
            git: Default::default(),
            draft_persona: String::new(),
            effective_persona: String::new(),
            draft_goal: None,
            goal_token_budget: None,
            attachments: Vec::new(),
            images: Vec::new(),
            original_prompt: None,
            completion: Default::default(),
            completion_epoch: 0,
            completion_cwd: String::new(),
            optimizing: None,
            sending: false,
            turn_hold: TurnHold::default(),
            turn_tick_active: false,
            history_picker: None,
            goal_state: None,
            goal_before_edit: None,
            more_open: false,
            model_query: String::new(),
            model_search: None,
            model_thinking: HashMap::new(),
            side_panel: None,
            side_panel_tabs: Vec::new(),
            side_window_split: clamp_side_window_split(
                settings
                    .as_ref()
                    .map(|values| values.side_window_split)
                    .unwrap_or(SIDE_WINDOW_SPLIT_DEFAULT),
            ),
            side_split_area_width: 0.0,
            side_ui_key: WELCOME_SIDE_UI_KEY.to_string(),
            terminal_dock: false,
            terminal_dock_height: settings
                .as_ref()
                .map(|values| values.terminal_dock_height)
                .unwrap_or(240.0),
            font_size_hover: (false, false),
            session_font_size: settings
                .as_ref()
                .map(|values| values.session_font_size)
                .unwrap_or(14.0),
            process_display: settings
                .as_ref()
                .map(|values| crate::process_display::ProcessDisplay::parse(&values.process_display))
                .unwrap_or_default(),
            details_default_collapsed: settings
                .as_ref()
                .map(|values| values.details_default != "expanded")
                .unwrap_or(true),
            my_terminal_tabs: Vec::new(),
            focused_hud_run: None,
            focused_hud_agent: None,
            extension_statuses: HashMap::new(),
            palette_open: false,
            live_sessions_open: false,
            stats_open: false,
            memories_open: false,
            memories_for_session: false,
            agent_console_open: false,
            btw_open: false,
            history_open: false,
            refreshing: false,
            keep_alive: Default::default(),
            alive: Default::default(),
            git_dialog: None,
            git_preselect_path: None,
            settings: None,
            memories_panel: None,
            session_changes_pill: None,
            task_hud: None,
            preview_file: None,
            context_open: false,
            capability_open: false,
            flow_open: false,
            capability_all: false,
            auto_compaction: true,
            stats_project: None,
            session_stats: None,
            context_sources: None,
            context_breakdown: None,
            question_tree: None,
            session_ledger: None,
            ledger_file: String::new(),
            ledger_completed_usage: 0,
            stats_epoch: 0,
            ledger_epoch: 0,
            auto_compaction_request: 0,
            auto_compaction_pending: None,
            clear_context_confirm: false,
            clear_context_busy: false,
            extension_widgets: HashMap::new(),
            queue_revision: 0,
            queue_edit_id: None,
            queue_merge_open: false,
            queue_groups: Vec::new(),
            queue_expected_revision: 0,
            queue_edit_error: None,
            queue_edit_loaded_id: None,
            queue_edit_images: Vec::new(),
            queue_edit_attachments: Vec::new(),
            queue_merge: None,
            pending_prompt_jump: None,
            session_ui: omp_core::session_ui_state::SessionUiRegistry::new(20),
            pending_auto_names: HashMap::new(),
            info_bar_default_expanded: defaults.info_bar,
            session_name_overrides: HashMap::new(),
            session_id_aliases: HashMap::new(),
            temp_prompts: omp_core::temp_prompts::TempPromptStore::new(),
            launch_lean: false,
            pending_launch_id: None,
            last_catalog_refresh: Instant::now(),
            last_frame_at: HashMap::new(),
            control_rpc_results: Vec::new(),
            auto_compact: omp_core::auto_compact::AutoCompactState::new(),
            last_auto_compact_check: Instant::now(),
            idle_badges,
            last_idle_badge_refresh: Instant::now(),
            idle_save_confirm: None,
            branch_messages: HashMap::new(),
            pending_branch_action: None,
            navigate_fallback_entry: None,
            pending_session_lookup: None,
            git_cache: None,
            git_pending: None,
            last_persisted_workspace: None,
            last_persisted_drafts: None,
        };
        workbench.refresh_quick_prompts();
        workbench.restore_project_draft();
        workbench.refresh_git();
        workbench.reconcile_run_state();
        workbench
    }

    pub fn restore_project_draft(&mut self) {
        let draft = self
            .active_cwd
            .as_deref()
            .map(|cwd| self.saved_drafts.project(cwd))
            .unwrap_or_default();
        self.drafts.insert(
            format!("welcome:{}", self.active_cwd.clone().unwrap_or_default()),
            draft.text.clone(),
        );
        self.attachments = draft.attachments;
        self.draft_goal = draft.objective;
        self.goal_token_budget = draft.token_budget;
        self.pending_draft = Some(draft.text);
    }

    pub fn persist_welcome_drafts(&mut self) {
        let saved = self.saved_drafts.clone();
        // 草稿未变化时跳过整份 settings.json 的读改写。
        if self.last_persisted_drafts.as_ref() == Some(&saved) {
            return;
        }
        let dirs = self.dirs.clone();
        let stored = saved.clone();
        // 草稿自动保存失败不打断输入：只读态由启动提示与显式操作失败承担。
        if omp_core::app_state::update_data(&dirs, "settings", move |data| {
            saved.write_data(data);
            Ok(())
        })
        .is_ok()
        {
            self.last_persisted_drafts = Some(stored);
        }
    }

    pub fn load_model_catalog(&mut self, cx: &mut Context<Self>) {
        if self.catalog_loaded || self.catalog_loading {
            return;
        }
        if self
            .catalog_failed_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
        {
            return;
        }
        // 先用落盘缓存把模型名/下拉列表立刻铺上（`omp models` 实测要十几秒），
        // 随后仍跑一次实时目录覆盖，成功后写回缓存。
        if let Some(cached) = omp_core::model_catalog::read_models_cache(&self.dirs) {
            if self.catalog_models.is_empty() {
                self.apply_model_catalog_values(cached);
            }
        }
        self.catalog_loading = true;
        let dirs = self.dirs.clone();
        let cwd = self.active_cwd.clone().unwrap_or_default();
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = blocking_task(cx, move || {
                omp_core::model_catalog::list_models(&dirs, &cwd)
            })
            .await;
            if let Some(entity) = weak.upgrade() {
                let _ = entity.update(cx, |this, cx| {
                    this.catalog_loading = false;
                    match result {
                        Ok(models) => {
                            omp_core::model_catalog::write_models_cache(&this.dirs, &models);
                            this.catalog_loaded = true;
                            this.catalog_error = None;
                            this.catalog_failed_at = None;
                            this.apply_model_catalog(models);
                        }
                        Err(error) => {
                            // 实时目录失败但已有缓存时继续用缓存，不再让“选择模型”空着。
                            this.catalog_failed_at = Some(Instant::now());
                            this.catalog_error = Some(error);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn apply_model_catalog(&mut self, catalog: Vec<omp_core::model_catalog::ModelInfo>) {
        self.apply_model_catalog_values(catalog);
        // 目录到达时只按真实档位收敛当前显示，不写共享偏好也不触发会话切换。
        let selector = self.selected_model.trim().to_string();
        if !selector.is_empty() && selector != "默认模型" {
            self.thinking = self.normalize_thinking_for(&selector, &self.thinking);
        }
    }

    /// 模型管理页保存/排序后重读 models.yml：模型选择器立刻按新顺序展示。
    pub fn reload_model_providers(&mut self, cx: &mut Context<Self>) {
        let catalog = self.catalog_models.clone();
        self.apply_model_catalog_values(catalog);
        // 新增/改名/删除的模型不在旧目录里：失效目录缓存后重拉 `omp models`，
        // 否则新模型要等重启才出现在选择器里。
        self.catalog_loaded = false;
        self.catalog_failed_at = None;
        self.load_model_catalog(cx);
        cx.notify();
    }

    /// 只更新模型表与思考档位，不触发 `set_model` 的会话/落盘副作用（缓存预热用）。
    fn apply_model_catalog_values(&mut self, catalog: Vec<omp_core::model_catalog::ModelInfo>) {
        // omp 会把同名内置目录并进自定义供应商；按 models.yml 声明清单收紧，
        // 否则只声明 2 个模型的渠道会列出十几个内置模型。
        let providers = omp_core::model_catalog::load_providers(&self.dirs);
        self.model_providers = providers
            .iter()
            .flatten()
            .map(|provider| crate::welcome_state::ModelProviderMeta {
                id: provider.id.clone(),
                label: if provider.alias.trim().is_empty() {
                    provider.id.clone()
                } else {
                    provider.alias.trim().to_string()
                },
                model_ids: provider.models.iter().map(|model| model.id.clone()).collect(),
            })
            .collect();
        let catalog = match providers {
            Ok(providers) => omp_core::model_catalog::filter_declared_models(catalog, &providers),
            Err(_) => catalog,
        };
        self.catalog_models = catalog;
        self.models = self.catalog_menu();
        self.model_thinking = self
            .catalog_models
            .iter()
            .map(|model| {
                (
                    if model.selector.is_empty() {
                        model.id.clone()
                    } else {
                        model.selector.clone()
                    },
                    model.thinking_levels(),
                )
            })
            .collect();
    }

    pub fn remove_attachment(&mut self, index: usize) {
        if index < self.attachments.len() {
            self.attachments.remove(index);
            self.record_welcome_draft();
            self.persist_welcome_drafts();
        }
    }

    pub fn remove_image(&mut self, index: usize) {
        if index < self.images.len() {
            self.images.remove(index);
            self.record_welcome_draft();
            self.persist_welcome_drafts();
        }
    }

    /// 目录里的对话模型 → 欢迎页/输入栏模型菜单的 `(label, selector)`。
    fn catalog_menu(&self) -> Vec<(String, String)> {
        self.catalog_models
            .iter()
            .filter(|model| {
                let kind = model.kind.trim();
                kind.is_empty() || kind.eq_ignore_ascii_case("chat")
            })
            .map(|model| {
                (
                    if model.name.is_empty() {
                        model.id.clone()
                    } else {
                        model.name.clone()
                    },
                    if model.selector.is_empty() {
                        model.id.clone()
                    } else {
                        model.selector.clone()
                    },
                )
            })
            .collect()
    }

    /// 重建模型菜单：目录优先；目录未到时退回当前会话上报的 `(provider, id)` 清单。
    fn rebuild_models(&mut self) {
        if !self.catalog_models.is_empty() {
            self.models = self.catalog_menu();
            return;
        }
        self.models = self
            .active_id
            .as_ref()
            .and_then(|id| self.model_options.get(id))
            .map(|options| self.session_models(options))
            .unwrap_or_default();
    }

    /// 会话上报的 `(provider, id)` → 声明清单内的 `(label, selector)`，与目录选择器同形。
    fn session_models(&self, options: &[(String, String)]) -> Vec<(String, String)> {
        let providers = omp_core::model_catalog::load_providers(&self.dirs).unwrap_or_default();
        options
            .iter()
            .filter(|(provider, id)| omp_core::model_catalog::allows_model(&providers, provider, id))
            .map(|(provider, id)| {
                let selector = format!("{provider}/{id}");
                (selector.clone(), selector)
            })
            .collect()
    }

    fn top_effort_for(&self, selector: &str) -> Option<String> {
        if let Some(model) = self.catalog_models.iter().find(|model| {
            let key = if model.selector.is_empty() {
                model.id.as_str()
            } else {
                model.selector.as_str()
            };
            key == selector
        }) {
            let efforts = model
                .thinking
                .as_ref()
                .map(|spec| {
                    spec.efforts
                        .iter()
                        .filter_map(|level| omp_core::model_catalog::canonical_thinking_level(level))
                        .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if let Some(top) = efforts.last() {
                return Some(top.clone());
            }
            return None;
        }
        let levels = self.levels_for_model(selector);
        let is_full_fallback = levels.len() == omp_core::model_catalog::KNOWN_THINKING_LEVELS.len()
            && levels.iter().any(|level| level == "auto");
        if levels.len() > 1 && !is_full_fallback {
            levels.last().cloned()
        } else {
            None
        }
    }

    fn levels_for_model(&self, selector: &str) -> Vec<String> {
        if let Some(levels) = self.model_thinking.get(selector).filter(|levels| !levels.is_empty()) {
            return levels.clone();
        }
        if let Some(active) = &self.active_id {
            if let Some(transcript) = self.transcripts.get(active) {
                if transcript.model.as_deref() == Some(selector)
                    && !transcript.thinking_levels.is_empty()
                {
                    return transcript.thinking_levels.clone();
                }
            }
        }
        Vec::new()
    }

    fn normalize_thinking_for(&self, selector: &str, requested: &str) -> String {
        let levels = self.levels_for_model(selector);
        if levels.is_empty() {
            return omp_core::model_catalog::canonical_thinking_level(requested)
                .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
                .unwrap_or_else(|| "medium".into());
        }
        omp_core::model_catalog::normalize_thinking_level(requested, &levels)
    }

    fn prompt_thinking(&self) -> Option<String> {
        if self.lean {
            return Some("medium".into());
        }
        let options = self.thinking_options();
        if options.is_empty() {
            return None;
        }
        Some(omp_core::model_catalog::normalize_thinking_level(
            &self.thinking,
            &options,
        ))
    }

    pub fn set_model(&mut self, value: String) {
        self.select_model(value);
    }

    fn select_model(&mut self, value: String) {
        // 模型切换前越界守卫：上下文已超过当前窗口时先压缩，避免新模型一开轮就溢出。
        if let Some(task_id) = &self.active_id {
            let overflow = self.transcripts.get(task_id).is_some_and(|transcript| {
                omp_core::context_guard::session_context_overflow(
                    transcript.context_tokens,
                    transcript.context_window,
                )
            });
            if overflow {
                self.actor.send(Command::Rpc {
                    task_id: task_id.clone(),
                    command: "compact".into(),
                    params: serde_json::json!({}),
                    tag: omp_core::context_guard::COMPACT_TAG.into(),
                });
            }
        }
        let shared = crate::settings::store::load_shared_preferences(&self.dirs);
        let configured = shared
            .model_profiles
            .get(&value)
            .and_then(|profile| profile.thinking_level.as_deref());
        let touched = match &self.active_id {
            Some(task_id) => self.session_thinking_touched.contains_key(task_id),
            None => self.welcome_thinking_touched,
        };
        let requested = if let Some(configured) = configured {
            configured.to_owned()
        } else if !touched {
            self.top_effort_for(&value)
                .unwrap_or_else(|| self.thinking.clone())
        } else {
            self.thinking.clone()
        };
        let next_thinking = self.normalize_thinking_for(&value, &requested);
        self.selected_model = value.clone();
        self.thinking = next_thinking.clone();
        let stat = self.model_choice_stats.entry(value.clone()).or_default();
        stat.0 += 1;
        stat.1 = now_ms();
        let is_session = self.active_id.is_some();
        if let Some(task_id) = &self.active_id {
            self.session_selected_models
                .insert(task_id.clone(), value.clone());
            self.session_thinking_choices
                .insert(task_id.clone(), next_thinking.clone());
            self.actor.send(Command::SetModel {
                task_id: task_id.clone(),
                selector: value.clone(),
                thinking: Some(next_thinking),
            });
        } else {
            self.default_model = value.clone();
            self.default_thinking = next_thinking.clone();
            self.actor.send(Command::RecordModelChoice(value.clone()));
        }
        let selector = if value == "默认模型" { String::new() } else { value };
        let default_model = self.default_model.clone();
        let default_thinking = self.default_thinking.clone();
        let thinking = self.thinking.clone();
        if let Err(error) = crate::settings::store::update_shared_preferences(&self.dirs, |prefs| {
            if is_session {
                prefs.active_selector = selector.clone();
            } else {
                prefs.default_model = default_model;
                prefs.default_thinking = default_thinking;
                prefs.active_selector.clear();
            }
            if !selector.is_empty() {
                prefs
                    .model_profiles
                    .entry(selector)
                    .or_default()
                    .thinking_level = Some(thinking);
            }
        }) {
            log::warn!("保存共享模型偏好失败：{error}");
        }
    }

    pub fn set_thinking(&mut self, value: String, cx: &mut Context<Self>) -> bool {
        let Some(level) = omp_core::model_catalog::canonical_thinking_level(&value)
            .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
        else {
            return false;
        };
        let options = self.thinking_options();
        if !options.is_empty()
            && !options.iter().any(|option| option.eq_ignore_ascii_case(&level))
        {
            return false;
        }
        let level = if options.is_empty() {
            level
        } else {
            omp_core::model_catalog::normalize_thinking_level(&level, &options)
        };
        self.thinking = level.clone();
        if let Some(task_id) = self.active_id.clone() {
            self.session_thinking_choices
                .insert(task_id.clone(), level.clone());
            self.session_thinking_touched.insert(task_id.clone(), true);
            self.actor.send(Command::SetThinking { task_id, level: level.clone() });
        } else {
            self.default_thinking = level.clone();
            self.welcome_thinking_touched = true;
        }
        let selector = if self.selected_model == "默认模型" {
            String::new()
        } else {
            self.selected_model.clone()
        };
        let set_default = self.active_id.is_none();
        let default_thinking = self.default_thinking.clone();
        if let Err(error) = crate::settings::store::update_shared_preferences(&self.dirs, |prefs| {
            if set_default {
                prefs.default_thinking = default_thinking;
            }
            if !selector.is_empty() {
                prefs
                    .model_profiles
                    .entry(selector)
                    .or_default()
                    .thinking_level = Some(level);
            }
        }) {
            log::warn!("保存共享模型偏好失败：{error}");
        }
        cx.notify();
        true
    }

    pub fn select_new_branch(&mut self, branch: String) {
        self.selected_branch = Some(branch);
        self.selected_branch_mode = crate::project_ops::WorktreeMode::New;
    }

    fn sync_selected_branch_mode(&mut self) {
        let current = self.git.current_branch.as_deref().or_else(|| {
            self.git
                .branches
                .iter()
                .find(|entry| entry.current)
                .map(|entry| entry.name.as_str())
        });
        self.selected_branch_mode = match self.selected_branch.as_deref() {
            Some(branch) if Some(branch) == current => {
                crate::project_ops::WorktreeMode::Current
            }
            Some(branch)
                if self
                    .git
                    .branches
                    .iter()
                    .any(|entry| entry.current && entry.name == branch) =>
            {
                crate::project_ops::WorktreeMode::Current
            }
            Some(branch) if self.git.branches.iter().any(|entry| entry.name == branch) => {
                crate::project_ops::WorktreeMode::Existing
            }
            Some(_) => crate::project_ops::WorktreeMode::New,
            None => crate::project_ops::WorktreeMode::Current,
        };
    }

    pub fn select_branch(&mut self, branch: String) {
        let existing = self
            .git
            .branches
            .iter()
            .any(|entry| entry.name == branch);
        self.selected_branch = Some(branch.clone());
        self.sync_selected_branch_mode();
        if existing {
            self.remember_last_branch(&branch);
        }
    }

    /// 新会话分支名校验（对齐 Tauri GitBranchPicker.validateBranchName）。
    pub fn validate_new_branch(&self, branch: &str) -> Result<(), String> {
        crate::project_ops::valid_branch(branch)?;
        if self
            .git
            .occupied_branches
            .iter()
            .any(|name| name == branch)
        {
            return Err(
                "该分支已在其他 worktree 中检出，不能重复检出；可先到 worktree 列表移除或换一个分支"
                    .into(),
            );
        }
        if self.git.branches.iter().any(|entry| entry.name == branch) {
            return Err(format!("分支已存在：{branch}"));
        }
        Ok(())
    }

    fn project_last_branch(&self) -> String {
        let Some(cwd) = self.active_cwd.as_deref() else {
            return String::new();
        };
        let project = self.project_home(cwd);
        let Ok(state) = omp_core::sidebar_state::ProjectsState::load(&self.dirs) else {
            return String::new();
        };
        let normalized = omp_core::worktree_owners::normalize_owner_path(&project);
        state
            .projects
            .iter()
            .find(|(key, _)| omp_core::worktree_owners::normalize_owner_path(key) == normalized)
            .and_then(|(_, meta)| meta.last_branch.clone())
            .unwrap_or_default()
    }

    fn remember_last_branch(&self, branch: &str) {
        let branch = branch.trim();
        if branch.is_empty() || self.is_remote_active() {
            return;
        }
        let Some(cwd) = self.active_cwd.as_deref() else {
            return;
        };
        let project = self.project_home(cwd);
        if project.trim().is_empty() {
            return;
        }
        let Ok(mut state) = omp_core::sidebar_state::ProjectsState::load(&self.dirs) else {
            return;
        };
        let normalized = omp_core::worktree_owners::normalize_owner_path(&project);
        let existing = state
            .projects
            .iter()
            .find(|(key, _)| omp_core::worktree_owners::normalize_owner_path(key) == normalized)
            .map(|(key, _)| key.clone());
        if let Some(key) = existing {
            if let Some(meta) = state.projects.get_mut(&key) {
                meta.last_branch = Some(branch.to_owned());
            }
        } else {
            let mut meta = omp_core::sidebar_state::ProjectMeta {
                path: project.clone(),
                r#type: "dev".into(),
                ..Default::default()
            };
            meta.last_branch = Some(branch.to_owned());
            state.projects.insert(project.clone(), meta);
            if !state
                .project_order
                .iter()
                .any(|path| omp_core::worktree_owners::normalize_owner_path(path) == normalized)
            {
                state.project_order.push(project);
            }
        }
        if let Err(error) = state.save(&self.dirs) {
            log::warn!("保存项目上次分支失败：{error}");
        }
    }

    /// 会话/项目路径 → 源项目路径：worktree 目录归到源仓库根。
    pub(crate) fn project_home(&self, path: &str) -> String {
        self.worktree_owners
            .lookup(path)
            .unwrap_or_else(|| path.to_string())
    }

    /// 对齐到 ProjectsState 里已登记项目的原始键（吸收分隔符/大小写/verbatim 差异）。
    fn registered_project_path(
        &self,
        state: &omp_core::sidebar_state::ProjectsState,
        path: &str,
    ) -> String {
        let normalized = omp_core::worktree_owners::normalize_owner_path(path);
        state
            .projects
            .keys()
            .find(|key| omp_core::worktree_owners::normalize_owner_path(key) == normalized)
            .cloned()
            .unwrap_or_else(|| path.to_string())
    }

    pub(crate) fn is_session_live(&self, id: &str) -> bool {
        self.running.get(id).copied().unwrap_or(false)
            || self.starting_sessions.contains(id)
            || self.alive.contains(id)
    }

    pub fn remember_worktree_owner(&mut self, worktree_path: &str, source_cwd: &str) {
        let source_cwd = self.project_home(source_cwd);
        let mut owners = omp_core::worktree_owners::WorktreeOwners::load(&self.dirs)
            .unwrap_or_else(|_| self.worktree_owners.clone());
        if owners.remember(worktree_path, &source_cwd) {
            if let Err(error) = owners.save(&self.dirs) {
                log::warn!("保存 worktree 归属账本失败：{error}");
            }
        }
        self.worktree_owners = owners;
    }

    pub fn begin_goal_edit(&mut self) {
        if self.goal_before_edit.is_none() {
            self.goal_before_edit = Some((self.draft_goal.clone(), self.goal_token_budget));
        }
    }
    pub fn commit_goal(&mut self, objective: Option<String>, goal_token_budget: Option<u32>) {
        self.draft_goal = objective.filter(|value| !value.trim().is_empty());
        self.goal_token_budget = if self.draft_goal.is_some() {
            goal_token_budget.filter(|value| *value > 0)
        } else {
            None
        };
        self.goal_before_edit = None;
        self.record_welcome_draft();
    }
    pub fn cancel_goal_edit(&mut self) {
        if let Some((objective, goal_token_budget)) = self.goal_before_edit.take() {
            self.draft_goal = objective;
            self.goal_token_budget = goal_token_budget;
        }
    }
    pub fn cancel_optimize(&mut self) {
        if let Some(cancel) = &self.optimizing {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        }
        self.optimizing = None;
    }

    /// 当前激活项目是否为远程项目（键形如 `remote:<hostId>:<workspace>`）。
    pub fn is_remote_active(&self) -> bool {
        self.active_cwd.as_deref().is_some_and(|cwd| {
            cwd.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX)
        })
    }

    /// 同步刷新当前工作区的 git 探测；同一工作区命中缓存时不重复跑 git 子进程。
    pub fn refresh_git(&mut self) {
        if !self.is_remote_active() {
            if let (Some(cwd), Some((cached_cwd, cached))) =
                (&self.active_cwd, &self.git_cache)
            {
                if cached_cwd == cwd {
                    let inspection = cached.clone();
                    self.git_pending = None;
                    self.apply_git_inspection(inspection);
                    return;
                }
            }
        }
        self.refresh_git_force();
    }

    /// 强制重跑 git 探测并更新缓存（分支操作/工作树变更后调用）。
    pub fn refresh_git_force(&mut self) {
        let cwd = self.active_cwd.clone();
        // 远程项目的工作区不在本机，跳过本地 git 探测避免把无效路径当本机仓库。
        let inspection = if self.is_remote_active() {
            Default::default()
        } else {
            cwd.as_deref()
                .map(crate::project_ops::inspect_git)
                .unwrap_or_default()
        };
        if let Some(cwd) = cwd {
            self.git_cache = Some((cwd, inspection.clone()));
        }
        self.git_pending = None;
        self.apply_git_inspection(inspection);
    }

    /// 会话切换热路径：命中缓存立即应用，未命中交给后台线程，tick 回填后刷新界面。
    fn refresh_git_async(&mut self, cx: &mut Context<Self>) {
        if self.is_remote_active() {
            self.git_pending = None;
            self.apply_git_inspection(Default::default());
            return;
        }
        let Some(cwd) = self.active_cwd.clone() else {
            self.git_pending = None;
            self.apply_git_inspection(Default::default());
            return;
        };
        if let Some((cached_cwd, cached)) = &self.git_cache {
            if cached_cwd == &cwd {
                let inspection = cached.clone();
                self.git_pending = None;
                self.apply_git_inspection(inspection);
                return;
            }
        }
        if self
            .git_pending
            .as_ref()
            .is_some_and(|(pending, _)| pending == &cwd)
        {
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let probe_cwd = cwd.clone();
        std::thread::spawn(move || {
            let _ = sender.send(crate::project_ops::inspect_git(&probe_cwd));
        });
        self.git_pending = Some((cwd, receiver));
        // 未命中缓存时先清空旧工作区的分支，避免把上一个项目的分支显示成当前会话的。
        self.apply_git_inspection(Default::default());
        cx.notify();
    }

    /// 把探测结果落到 git / selected_branch（同步、缓存与后台回填共用）。
    fn apply_git_inspection(&mut self, inspection: crate::project_ops::GitInspection) {
        self.git = inspection;
        let current = self
            .git
            .current_branch
            .clone()
            .or_else(|| {
                self.git
                    .branches
                    .iter()
                    .find(|branch| branch.current)
                    .map(|branch| branch.name.clone())
            });
        self.selected_branch = if self.active_id.is_none() && !self.is_remote_active() {
            let stored = self.project_last_branch();
            crate::project_ops::resolve_new_session_branch(
                &self.git.branches,
                current.as_deref(),
                &stored,
                &self.git.occupied_branches,
            )
        } else {
            current
        };
        self.sync_selected_branch_mode();
    }

    pub fn personas(&self) -> Vec<(String, String)> {
        let Ok(root) = self.dirs.data_dir().join("ompdesktop").canonicalize() else {
            return Vec::new();
        };
        let Ok(state) = omp_core::prompt_data::load_personas(&root) else {
            return Vec::new();
        };
        state
            .get("personas")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|persona| {
                persona.get("enabled").and_then(serde_json::Value::as_bool) != Some(false)
            })
            .filter_map(|persona| {
                Some((
                    persona.get("id")?.as_str()?.to_owned(),
                    persona.get("name")?.as_str()?.to_owned(),
                ))
            })
            .collect()
    }

    pub fn persona_label(&self) -> String {
        let selected = if self.draft_persona.is_empty() {
            &self.effective_persona
        } else {
            &self.draft_persona
        };
        let effective;
        let id = if self.active_id.is_some() {
            effective = self.effective_persona_id();
            effective.as_str()
        } else {
            selected
        };
        if id.is_empty() {
            return "人格".into();
        }
        self.personas()
            .into_iter()
            .find(|(persona, _)| persona == id)
            .map(|(_, name)| format!("{name} ({id})"))
            .unwrap_or_else(|| id.to_owned())
    }

    pub fn active_fast_mode(&self) -> bool {
        self.active_id
            .as_ref()
            .and_then(|id| self.fast_modes.get(id))
            .copied()
            .unwrap_or(false)
    }

    /// 请求切换极速模式：记录待提示，等 RPC 回包后由 [`Update::FastMode`] 弹提示。
    pub fn request_fast_mode(&mut self, enabled: bool) {
        if let Some(task_id) = self.active_id.clone() {
            self.pending_fast_toast = Some(enabled);
            self.actor.send(Command::SetFastMode { task_id, enabled });
        }
    }

    /// 低优先级模式菜单项数据：(当前开合, 作用域提示)；仅 omp 上报当前模型支持时才有值。
    pub fn active_slow_mode(&self) -> Option<(bool, &'static str)> {
        let id = self.active_id.as_ref()?;
        if !self.slow_supported.get(id).copied().unwrap_or(false) {
            return None;
        }
        let scope = self.slow_scopes.get(id).map(String::as_str).unwrap_or("session");
        Some((
            self.slow_modes.get(id).copied().unwrap_or(false),
            crate::welcome_state::slow_mode_tip(scope),
        ))
    }

    pub fn thinking_options(&self) -> Vec<String> {
        self.levels_for_model(&self.selected_model)
    }

    pub fn thinking_options_for(&self, selector: &str) -> Vec<String> {
        let selector = if selector.trim().is_empty() {
            self.selected_model.as_str()
        } else {
            selector.trim()
        };
        self.levels_for_model(selector)
    }

    pub fn accept_completion(&mut self, index: usize, cx: &mut Context<Self>) {
        let selected = self.completion.value_at(index).map(str::to_owned);
        let is_file = matches!(self.completion, crate::welcome_state::WelcomeCompletion::File { .. });
        self.completion_epoch += 1;
        let Some(item) = selected else {
            self.completion = crate::welcome_state::WelcomeCompletion::None;
            cx.notify();
            return;
        };
        let replacement = if is_file {
            format!("@{item} ")
        } else {
            item
        };
        if let Some(input) = &self.composer {
            let state = input.read(cx);
            let current = state.value().to_string();
            let cursor = state.cursor();
            let (next, cursor) =
                crate::welcome_state::accept_completion(&current, cursor, &replacement);
            self.pending_cursor = Some(cursor);
            self.set_draft(next, cx);
        }
        self.completion = crate::welcome_state::WelcomeCompletion::None;
        self.completion_scroll.scroll_to_item(0);
        cx.notify();
    }

    pub fn move_completion(&mut self, delta: isize, cx: &mut Context<Self>) {
        let mut next = self.completion.index();
        crate::welcome_state::move_selection(&mut next, self.completion.len(), delta);
        self.completion.set_index(next);
        self.completion_scroll.scroll_to_item(next);
        cx.notify();
    }

    pub fn close_completion(&mut self, cx: &mut Context<Self>) {
        let was_open = !self.completion.is_none();
        self.completion_epoch += 1;
        self.completion = crate::welcome_state::WelcomeCompletion::None;
        if was_open {
            cx.notify();
        }
    }

    /// 补全菜单打开时由捕获阶段拦截 Up/Down/Enter；返回 true 表示已消费。
    pub fn completion_key_move(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if !self.completion_key_active(cx) {
            return false;
        }
        self.move_completion(delta, cx);
        true
    }

    pub fn completion_key_accept(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.completion_key_active(cx) {
            return false;
        }
        let index = self.completion.index();
        self.accept_completion(index, cx);
        true
    }

    fn completion_key_active(&self, cx: &Context<Self>) -> bool {
        if self.palette_open || self.history_picker.is_some() || self.completion.is_none() {
            return false;
        }
        !self
            .composer
            .as_ref()
            .is_some_and(|input| input.read(cx).is_composing())
    }

    pub fn update_completion(&mut self, cx: &mut Context<Self>) {
        self.update_completion_in(cx, crate::welcome_state::FILE_MENTION_DEBOUNCE_MS);
    }

    pub fn update_completion_in(&mut self, cx: &mut Context<Self>, debounce_ms: u64) {
        let Some(input) = &self.composer else {
            return;
        };
        let (text, cursor) = {
            let state = input.read(cx);
            (state.value().to_string(), state.cursor())
        };
        let cwd = self.active_cwd.clone().unwrap_or_default();
        if cwd != self.completion_cwd {
            self.close_completion(cx);
            self.completion_cwd = cwd.clone();
        }
        // 欢迎页尚无 active 会话时用预热会话上报的命令，避免技能清单缺失。
        let session_id = self
            .active_id
            .as_deref()
            .or_else(|| self.prewarm.as_ref().map(|prewarm| prewarm.id.as_str()));
        let reported = session_id
            .and_then(|id| self.transcripts.get(id))
            .map(|transcript| transcript.available_commands.clone())
            .unwrap_or_default();
        let commands = crate::welcome_state::merged_slash_commands(&reported);
        let before = text[..cursor.min(text.len())].to_owned();
        let slash = crate::welcome_state::slash_context(&before);
        let file = crate::welcome_state::file_context(&before);
        if slash.is_some() || file.is_none() || crate::welcome_state::is_remote_project_root(&cwd) {
            self.completion = crate::welcome_state::completion_with_commands(
                &text,
                cursor,
                &commands,
                |query| match cwd.is_empty() {
                    true => crate::welcome_state::search_files(
                        query,
                        crate::welcome_state::FILE_MENTION_MAX_ITEMS,
                    ),
                    false => crate::welcome_state::search_files_in(
                        std::path::Path::new(&cwd),
                        query,
                        crate::welcome_state::FILE_MENTION_MAX_ITEMS,
                    ),
                },
            );
            self.completion_epoch += 1;
            self.completion_scroll.scroll_to_item(0);
            cx.notify();
            return;
        }
        let query = file.map(|(_, query)| query).unwrap_or_default().to_owned();
        self.completion_epoch += 1;
        let epoch = self.completion_epoch;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(debounce_ms))
                .await;
            let root = if cwd.is_empty() {
                None
            } else {
                Some(std::path::PathBuf::from(&cwd))
            };
            let files = blocking_task(cx, move || {
                root.map(|root| {
                    crate::welcome_state::search_files_in(
                        &root,
                        &query,
                        crate::welcome_state::FILE_MENTION_MAX_ITEMS,
                    )
                })
                .unwrap_or_default()
            })
            .await;
            if let Some(entity) = weak.upgrade() {
                let _ = entity.update(cx, |this, cx| {
                    if this.completion_epoch == epoch
                        && this.active_cwd.clone().unwrap_or_default() == cwd
                    {
                        this.completion = crate::welcome_state::completion_with_commands(
                            &text,
                            cursor,
                            &commands,
                            |_| files.clone(),
                        );
                        this.completion_scroll.scroll_to_item(0);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
    fn merge_session_catalog(&mut self, mut disk: Vec<SessionMeta>) -> bool {
        disk.retain(|session| !self.is_hidden_prewarm_session(&session.id));
        self.pending_sessions
            .retain(|id, _| !disk.iter().any(|session| &session.id == id));
        disk.extend(self.pending_sessions.values().cloned());
        let previous = std::mem::replace(&mut self.sessions, disk);
        previous != self.sessions
    }

    /// 处理 SessionCreated 更新：已作废的预热忽略，预热中暂存，否则迁移会话状态。
    fn apply_session_created_update(
        &mut self,
        task_id: String,
        session: SessionMeta,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.discarded_prewarms.remove(&task_id) {
            // 已作废的预热会话：忽略迟到事件，并清掉它已带进来的运行态残留。
            self.alive.remove(&session.id);
            self.running.remove(&session.id);
            self.starting_sessions.remove(&session.id);
            self.transcripts.remove(&session.id);
            self.failures.remove(&session.id);
            self.notified_errors.remove(&session.id);
            self.model_options.remove(&session.id);
            self.pending_sessions.remove(&session.id);
            return false;
        }
        if self.active_id.is_none()
            && self
                .prewarm
                .as_ref()
                .is_some_and(|prewarm| prewarm.id == task_id)
        {
            // 预热会话先不暴露到侧栏/会话列表：用户还没发送，空会话不该出现。
            if let Some(prewarm) = self.prewarm.as_mut() {
                prewarm.session = Some(session);
            }
            return false;
        }
        self.apply_session_created(&task_id, &session, cx);
        true
    }

    fn apply_cross_session_started(
        &mut self,
        event: omp_core::cross_session::CrossSessionEvent,
    ) -> bool {
        let mut changed = false;
        if !event.tab_id.is_empty() {
            changed |= self.cross_sessions.insert(event.tab_id.clone());
        }
        if !event.tab_id.is_empty()
            && !self.sessions.iter().any(|entry| entry.id == event.tab_id)
        {
            self.sessions.push(SessionMeta {
                id: event.tab_id.clone(),
                title: if event.title.is_empty() {
                    event.cwd.clone()
                } else {
                    event.title.clone()
                },
                cwd: event.cwd.clone(),
                modified: crate::workbench::now_ms() as f64 / 1000.0,
                ..Default::default()
            });
            changed = true;
        }
        changed
    }

    fn apply_cross_session_awaiting(
        &mut self,
        event: omp_core::cross_session::CrossSessionEvent,
        cx: &mut Context<Self>,
    ) {
        let project = event.cwd.rsplit(['/', '\\']).next().unwrap_or(&event.cwd);
        let (title, message) = omp_core::cross_session::awaiting_ui_notice(&event, project);
        let edge = (
            event.tab_id.clone(),
            event.request_id.clone(),
            event.method.clone(),
        );
        if self.cross_session_awaiting_edges.insert(edge) {
            cx.emit(UiEvent::CrossSessionAwaitingUi {
                title,
                message,
                tab_id: event.tab_id,
                cwd: event.cwd,
                request_id: event.request_id,
                method: event.method,
            });
        }
    }

    /// 把临时 tab id 的会话状态迁移到真实会话 id（`Update::SessionCreated` 与预热复用时共用）。
    fn apply_session_created(
        &mut self,
        task_id: &str,
        session: &SessionMeta,
        cx: &mut Context<Self>,
    ) {
        let real_id = session.id.clone();
        if self.starting_sessions.remove(task_id) {
            self.starting_sessions.insert(real_id.clone());
        }
        if self.alive.remove(task_id) {
            self.alive.insert(real_id.clone());
        }
        if let Some(transcript) = self.transcripts.remove(task_id) {
            self.transcripts.insert(real_id.clone(), transcript);
        }
        if let Some(sent) = self.sent_prompts.remove(task_id) {
            self.sent_prompts.insert(real_id.clone(), sent);
        }
        if let Some(draft) = self.drafts.remove(task_id) {
            self.drafts.insert(real_id.clone(), draft);
        }
        if let Some(error) = self.failures.remove(task_id) {
            self.failures.insert(real_id.clone(), error);
        }
        if let Some(error) = self.notified_errors.remove(task_id) {
            self.notified_errors.insert(real_id.clone(), error);
        }
        if let Some(running) = self.running.remove(task_id) {
            self.running.insert(real_id.clone(), running);
        }
        if let Some(mode) = self.session_modes.remove(task_id) {
            self.session_modes.insert(real_id.clone(), mode);
        }
        if let Some(mode) = self.plan_prev_modes.remove(task_id) {
            self.plan_prev_modes.insert(real_id.clone(), mode);
        }
        if let Some(fast) = self.fast_modes.remove(task_id) {
            self.fast_modes.insert(real_id.clone(), fast);
        }
        if let Some(supported) = self.fast_supported.remove(task_id) {
            self.fast_supported.insert(real_id.clone(), supported);
        }
        if let Some(slow) = self.slow_modes.remove(task_id) {
            self.slow_modes.insert(real_id.clone(), slow);
        }
        if let Some(supported) = self.slow_supported.remove(task_id) {
            self.slow_supported.insert(real_id.clone(), supported);
        }
        if let Some(scope) = self.slow_scopes.remove(task_id) {
            self.slow_scopes.insert(real_id.clone(), scope);
        }
        if let Some(options) = self.model_options.remove(task_id) {
            self.model_options.insert(real_id.clone(), options);
        }
        if let Some(viewed) = self.viewed_plans.remove(task_id) {
            self.viewed_plans
                .entry(real_id.clone())
                .or_default()
                .extend(viewed);
        }
        let migrated_edges: Vec<_> = self
            .cross_session_awaiting_edges
            .iter()
            .filter(|(tab, _, _)| tab == task_id)
            .cloned()
            .collect();
        for (tab, request_id, method) in migrated_edges {
            self.cross_session_awaiting_edges
                .remove(&(tab, request_id.clone(), method.clone()));
            self.cross_session_awaiting_edges
                .insert((real_id.clone(), request_id, method));
        }
        if self.cross_sessions.remove(task_id) {
            self.cross_sessions.insert(real_id.clone());
        }
        if let Some(queue) = self.queues.remove(task_id) {
            self.queues.insert(real_id.clone(), queue);
        }
        self.prompt_history.migrate(task_id, &real_id);
        migrate_project_session_id(&self.dirs, task_id, &real_id);
        if let Some(model) = self.session_selected_models.remove(task_id) {
            self.session_selected_models.insert(real_id.clone(), model);
        }
        if let Some(thinking) = self.session_thinking_choices.remove(task_id) {
            self.session_thinking_choices.insert(real_id.clone(), thinking);
        }
        if let Some(touched) = self.session_thinking_touched.remove(task_id) {
            self.session_thinking_touched.insert(real_id.clone(), touched);
        }
        // 临时 id → 真实 id 的别名：自动命名的异步结果回来时可能已经迁移过。
        self.session_id_aliases
            .insert(task_id.to_owned(), real_id.clone());
        // 待命名的会话跟着真实 id 迁移：标题要写到真实会话 id 上。
        if let Some(message) = self.pending_auto_names.remove(task_id) {
            self.pending_auto_names.insert(real_id.clone(), message);
        }
        // 内存里的显示名覆盖也跟着迁移（临时 id → 真实 id）。
        if let Some(title) = self.session_name_overrides.remove(task_id) {
            self.session_name_overrides.insert(real_id.clone(), title);
        }
        for approval in &mut self.approvals {
            if approval.task_id == task_id {
                approval.task_id = real_id.clone();
            }
        }
        let mut sessions_changed = false;
        if task_id != real_id {
            let before = self.sessions.len();
            self.sessions.retain(|entry| entry.id != task_id);
            sessions_changed |= self.sessions.len() != before;
        }
        if !self.sessions.iter().any(|entry| entry.id == real_id) {
            self.sessions.push(session.clone());
            sessions_changed = true;
        }
        if sessions_changed {
            cx.emit(UiEvent::SessionsChanged);
        }
        self.pending_sessions
            .insert(session.id.clone(), session.clone());
        if self.run_state.rekey(task_id, &real_id) {
            self.persist_run_state();
        }
        if self.active_id.as_ref().map(String::as_str) == Some(task_id) {
            self.persist_side_ui();
            self.session_ui.migrate(task_id, &real_id);
            if self.side_ui_key == task_id {
                self.side_ui_key = real_id.clone();
            }
            self.active_id = Some(real_id);
            self.rebuild_models();
        }
    }

    /// 统计相关 RPC 回包：解析快照、开关失败回滚、清空结果提示，治理成功后补拉三项。
    fn apply_stats_rpc_result(
        &mut self,
        tag: &str,
        result: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        match tag {
            "session-stats" => {
                self.session_stats = result
                    .as_ref()
                    .ok()
                    .and_then(crate::session_panels::parse_session_stats);
            }
            "context-sources" => {
                if let Ok(payload) = result {
                    // 通用 RPC 回包不走 actor 的 get_state 同步分支：这里补一次快照合并，
                    // 让 planModeEnabled / modelPresets / compactionBoundaries 随刷新回填。
                    if let Some(task_id) = self.active_id.clone() {
                        if let Some(transcript) = self.transcripts.get_mut(&task_id) {
                            let state = payload.get("state").unwrap_or(payload);
                            transcript.apply_state_snapshot(state);
                        }
                    }
                    let sources = crate::session_panels::ContextSources::parse(payload);
                    if let Some(enabled) = sources.as_ref().and_then(|sources| sources.auto_compaction)
                    {
                        self.auto_compaction = enabled;
                    }
                    self.context_sources = sources;
                }
            }
            "context-breakdown" => {
                self.context_breakdown = result
                    .as_ref()
                    .ok()
                    .and_then(|payload| crate::session_panels::ContextBreakdown::parse(payload));
            }
            "question-tree" => {
                self.question_tree = result.as_ref().ok().cloned();
            }
            "export-html" => match result {
                Ok(payload) => {
                    let path = payload
                        .get("path")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if path.is_empty() {
                        my_gpui_kit::services::toast(
                            cx,
                            "已导出会话 HTML",
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(my_gpui_kit::services::FeedbackKind::Success),
                                ..Default::default()
                            },
                        );
                    } else {
                        my_gpui_kit::services::copy_text(cx, path.clone());
                        my_gpui_kit::services::toast(
                            cx,
                            format!("已导出会话 HTML：{path}（路径已复制）"),
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(my_gpui_kit::services::FeedbackKind::Success),
                                ..Default::default()
                            },
                        );
                    }
                }
                Err(error) => {
                    my_gpui_kit::services::toast_error(cx, format!("导出会话 HTML 失败：{error}"));
                }
            },
            "native-queue" => {
                if let Err(error) = result {
                    my_gpui_kit::services::toast_error(cx, format!("原生队列操作失败：{error}"));
                }
            }
            tag if tag.starts_with("auto-compaction:") => {
                // 回执带请求号：旧请求的结果直接丢弃，只有最新一次请求失败才回滚
                // （Tauri engineCompactionRequestId 同构）。
                if tag["auto-compaction:".len()..].parse().ok() == Some(self.auto_compaction_request)
                {
                    let error = result.as_ref().err();
                    if let Some((_, previous)) = self.auto_compaction_pending.take() {
                        if let Some(error) = error {
                            self.auto_compaction = previous;
                            my_gpui_kit::services::toast_error(cx, format!("动作失败：{error}"));
                        }
                    }
                }
            }
            "clear-context" => {
                self.clear_context_busy = false;
                let (message, failed) = match result {
                    Ok(payload) => (
                        format!(
                            "已清空 {} 条上下文消息",
                            payload
                                .get("droppedCount")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0)
                        ),
                        false,
                    ),
                    Err(error) => (format!("动作失败：{error}"), true),
                };
                my_gpui_kit::services::toast(
                    cx,
                    message,
                    my_gpui_kit::services::ToastOptions {
                        kind: Some(if failed {
                            my_gpui_kit::services::FeedbackKind::Error
                        } else {
                            my_gpui_kit::services::FeedbackKind::Success
                        }),
                        ..Default::default()
                    },
                );
            }
            _ => {}
        }
        if result.is_ok()
            && matches!(tag, "context-compact" | "context-handoff" | "clear-context")
        {
            self.refresh_context_sources(cx);
            self.schedule_session_stats(cx);
            self.refresh_session_ledger(cx);
        }
    }

    /// 会话运行态回填：失败时清掉「已发送」残留并把用户草稿还原回输入框。
    ///
    /// 这条路径是「新会话发消息后卡死」的收口：`sent_prompts` 非空会让
    /// `is_session_busy()` 恒真，后续输入只能进队列，看起来像界面死了。
    fn apply_run_state(
        &mut self,
        task_id: &str,
        running: bool,
        error: Option<String>,
    ) -> bool {
        if self
            .prewarm
            .as_ref()
            .is_some_and(|prewarm| prewarm.id == task_id)
        {
            if let Some(error) = error {
                log::warn!("预热会话启动失败：{error}");
                if let Some(key) = self.prewarm.as_ref().map(PrewarmSession::key) {
                    self.prewarm_failed_key = Some(key);
                }
                self.discard_prewarm(false);
            }
            return false;
        }
        let resolved_id = self.resolve_session_id(task_id).to_owned();
        let task_id = resolved_id.as_str();
        let mut changed = self.running.get(task_id).copied() != Some(running);
        if let Some(error) = error {
            changed |= self.starting_sessions.remove(task_id);
            changed |= self.failures.get(task_id) != Some(&error);
            let code = failure_code(&error);
            self.failures.insert(task_id.to_owned(), error.clone());
            if self.run_state.transition(
                task_id,
                omp_core::session_run_state::RunPhase::Failed,
                &error,
                code,
                now_unix_ms(),
            ) {
                self.persist_run_state();
                // 运行态转异常必须重绘：否则状态条/侧栏停在旧的「已完成」。
                changed = true;
            }
            // 启动/投递失败：清掉永远不会有回执的「已发送」记录，解除 busy 假象。
            let pending = self.sent_prompts.remove(task_id).unwrap_or_default();
            if pending.is_empty() {
                // 没有在途提示词：这次失败与用户输入无关，不要动输入框。
                self.running.insert(task_id.to_owned(), running);
                return changed;
            }
            changed = true;
            // 用户消息尚未进入转录：把草稿还原回输入框，避免静默丢失。
            let accepted = self.transcripts.get(task_id).is_some_and(|transcript| {
                transcript
                    .messages
                    .iter()
                    .any(|message| message.role == "user")
            });
            if !accepted {
                if let Some(draft) = pending.iter().find_map(|(_, _, draft)| draft.clone()) {
                    if !draft.is_empty() {
                        self.drafts.insert(task_id.to_owned(), draft.clone());
                        if self.active_id.as_deref() == Some(task_id) {
                            self.pending_draft = Some(draft);
                            self.pending_clear = false;
                        }
                        changed = true;
                    }
                }
            }
        }
        if running {
            // 新回合开始覆盖上一轮终态（自动重试 / 后台续跑不经过发送侧的 start_run），
            // 否则旧的 Failed 是终态，Running 与随后的 Done 都写不进去，红点会一直挂着。
            if !self.run_state.is_unfinished(task_id) {
                self.run_state.start_run(task_id, now_unix_ms());
            }
            if self.run_state.transition(
                task_id,
                omp_core::session_run_state::RunPhase::Running,
                "",
                0,
                now_unix_ms(),
            ) {
                self.persist_run_state();
            }
        }
        self.running.insert(task_id.to_owned(), running);
        changed
    }

    /// 会话关闭：清掉挂着的「已发送」提示词，否则会话永远被判忙。
    fn apply_closed(&mut self, task_id: &str) -> bool {
        let dropped = self.sent_prompts.remove(task_id).unwrap_or_default();
        let mut changed = !dropped.is_empty();
        // 只把用户手输的那条还原回输入框；自动预置提示词不污染输入框。
        if let Some(draft) = dropped.iter().find_map(|(_, _, draft)| draft.clone()) {
            if !draft.is_empty() {
                self.drafts.insert(task_id.to_owned(), draft.clone());
                if self.active_id.as_deref() == Some(task_id) {
                    self.pending_draft = Some(draft);
                    self.pending_clear = false;
                }
                changed = true;
            }
        }
        changed
    }

    fn persist_run_state(&self) {
        if let Err(error) = self.run_state.save(&self.dirs) {
            log::warn!("保存会话运行状态失败：{error}");
        }
    }

    /// 启动对账：未结束记录与磁盘会话对齐，补做尾部探测，清理过期失败。
    fn reconcile_run_state(&mut self) {
        let now = now_unix_ms();
        let live: Vec<String> = self
            .sessions
            .iter()
            .filter(|session| !session.file.is_empty())
            .map(|session| session.file.clone())
            .collect();
        let mut changed = !self.run_state.reconcile(&live, now).is_empty();
        for id in self.run_state.unfinished_ids() {
            let Some(session) = self.sessions.iter().find(|session| session.id == id) else {
                continue;
            };
            match omp_core::session_run_state::tail_incomplete(std::path::Path::new(&session.file)) {
                Some(true) => {
                    changed |= self.run_state.transition(
                        &id,
                        omp_core::session_run_state::RunPhase::Failed,
                        omp_core::session_run_state::INTERRUPTED_REASON,
                        0,
                        now,
                    );
                }
                Some(false) => {
                    changed |= self.run_state.transition(
                        &id,
                        omp_core::session_run_state::RunPhase::Done,
                        "",
                        0,
                        now,
                    );
                }
                None => {}
            }
        }
        changed |= self.run_state.prune_expired(now);
        if changed {
            self.persist_run_state();
        }
    }

    /// 失败/崩溃且未查看（24h 内）：启动选择器异常段与侧栏红点同源。
    pub fn is_abnormal_session(&self, id: &str) -> bool {
        self.run_state.is_abnormal(id, now_unix_ms())
    }

    /// 进入会话即视为已查看其失败状态（对齐 Tauri acknowledgeTaskFailure）。
    pub fn acknowledge_session(&mut self, id: &str) {
        if self.run_state.mark_seen(id, now_unix_ms()) {
            self.persist_run_state();
        }
    }

    /// 会话报错改走右上角卡片（替代原本常驻对话流顶部的红色横幅）：
    /// 仅当前会话弹出、同文案只弹一次、10 秒自动关闭；错误清空后允许再次弹出。
    fn notify_session_error(
        &mut self,
        task_id: &str,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(error) = error else {
            self.notified_errors.remove(task_id);
            return;
        };
        if self.active_id.as_deref() != Some(task_id) {
            return;
        }
        if self.notified_errors.get(task_id).map(String::as_str) == Some(error) {
            return;
        }
        self.notified_errors
            .insert(task_id.to_owned(), error.to_owned());
        my_gpui_kit::services::toast(
            cx,
            error.to_owned(),
            my_gpui_kit::services::ToastOptions {
                kind: Some(my_gpui_kit::services::FeedbackKind::Error),
                dedupe_key: Some("session-error".into()),
                duration_ms: Some(10_000),
                ..Default::default()
            },
        );
    }

    pub fn drain_updates(&mut self, cx: &mut Context<Self>) -> bool {
        let updates = self.actor.drain();
        if updates.is_empty() {
            return false;
        }
        let mut changed = false;
        for update in updates {
            match update {
                Update::Sessions(sessions) => {
                    changed |= self.merge_session_catalog(sessions) || self.error.is_some();
                    self.error = None;
                    changed |= self.refreshing;
                    self.refreshing = false;
                }
                Update::WorktreeOwners(entries) => {
                    let mut owners = omp_core::worktree_owners::WorktreeOwners::default();
                    owners.hydrate(&entries);
                    changed |= owners != self.worktree_owners;
                    self.worktree_owners = owners;
                }
                Update::FastMode {
                    task_id,
                    enabled,
                    supported,
                    error,
                } => {
                    changed |= self.fast_modes.get(&task_id).copied() != Some(enabled);
                    changed |= self.fast_supported.get(&task_id).copied() != Some(supported);
                    self.fast_modes.insert(task_id.clone(), enabled);
                    self.fast_supported.insert(task_id.clone(), supported);
                    if let Some(error) = error {
                        changed |= self.failures.get(&task_id) != Some(&error);
                        self.failures.insert(task_id.clone(), error.clone());
                        if self.pending_fast_toast.take().is_some() {
                            my_gpui_kit::services::toast_warning(cx, error);
                        }
                    } else {
                        if self.failures.contains_key(&task_id) {
                            self.failures.remove(&task_id);
                            changed = true;
                        }
                        if self.pending_fast_toast.take().is_some() {
                            my_gpui_kit::services::toast_info(cx, crate::welcome_state::fast_mode_toast(enabled));
                        }
                    }
                }
                Update::SlowMode {
                    task_id,
                    enabled,
                    supported,
                    scope,
                    error,
                } => {
                    changed |= self.slow_modes.get(&task_id).copied() != Some(enabled);
                    changed |= self.slow_supported.get(&task_id).copied() != Some(supported);
                    self.slow_modes.insert(task_id.clone(), enabled);
                    self.slow_supported.insert(task_id.clone(), supported);
                    if !scope.is_empty() {
                        changed |= self.slow_scopes.get(&task_id).map(String::as_str) != Some(scope.as_str());
                        self.slow_scopes.insert(task_id.clone(), scope);
                    }
                    if let Some(error) = error {
                        my_gpui_kit::services::toast_warning(cx, &error);
                    }
                }
                Update::DefaultModelChanged(selector) => {
                    changed |= self.selected_model != selector;
                    self.thinking = self.normalize_thinking_for(&selector, &self.thinking);
                    if let Some(task_id) = self.active_id.clone() {
                        self.session_selected_models
                            .insert(task_id, selector.clone());
                    }
                    self.selected_model = selector;
                }
                Update::ModelSwitched { task_id, selector } => {
                    let id = self.resolve_session_id(&task_id).to_owned();
                    changed |= self.session_selected_models.get(&id) != Some(&selector);
                    self.session_selected_models.insert(id.clone(), selector.clone());
                    if self.active_id.as_deref() == Some(id.as_str()) {
                        changed |= self.selected_model != selector;
                        self.thinking =
                            self.normalize_thinking_for(&selector, &self.thinking);
                        self.selected_model = selector;
                    }
                }
                Update::Models {
                    task_id,
                    models,
                    thinking,
                } => {
                    changed |= self.model_options.get(&task_id) != Some(&models);
                    self.model_options.insert(task_id.clone(), models);
                    if self.active_id.as_ref() == Some(&task_id) {
                        for (selector, levels) in thinking {
                            if !levels.is_empty() {
                                changed |= self.model_thinking.get(&selector) != Some(&levels);
                                self.model_thinking.insert(selector, levels);
                            }
                        }
                        let previous = self.models.clone();
                        self.rebuild_models();
                        changed |= self.models != previous;
                    }
                }
                Update::Transcript {
                    task_id,
                    transcript,
                } => {
                    self.last_frame_at.insert(task_id.clone(), now_unix_ms());
                    changed |= self.sync_session_model_state(&task_id, &transcript);
                    if self.active_id.as_deref() == Some(task_id.as_str()) {
                        self.sync_active_transcript(task_id.as_str(), &transcript, cx);
                    }
                    if !transcript.messages.is_empty()
                        || transcript.busy
                        || transcript.awaiting_response
                        || transcript.compacting
                        || transcript.retrying
                        || transcript.last_error.is_some()
                    {
                        changed |= self.starting_sessions.remove(&task_id);
                    }
                    // revision 只在转录实际变化时递增：不再对整份消息做深比较。
                    changed |= self
                        .transcripts
                        .get(&task_id)
                        .is_none_or(|previous| previous.revision != transcript.revision);
                    if let Some(error) = &transcript.last_error {
                        self.failures.insert(task_id.clone(), error.clone());
                    } else {
                        self.failures.remove(&task_id);
                    }
                    self.notify_session_error(&task_id, transcript.last_error.as_deref(), cx);
                    let watched_id = self
                        .active_id
                        .clone()
                        .or_else(|| self.prewarm.as_ref().map(|prewarm| prewarm.id.clone()));
                    let commands_changed = watched_id.as_deref() == Some(task_id.as_str())
                        && self
                            .transcripts
                            .get(&task_id)
                            .map_or(!transcript.available_commands.is_empty(), |previous| {
                                previous.available_commands != transcript.available_commands
                            });
                    self.transcripts.insert(task_id.clone(), transcript.clone());
                    if commands_changed {
                        self.update_completion(cx);
                    }
                    let live = transcript.busy
                        || transcript.awaiting_response
                        || transcript.retrying;
                    // `pending_plan` 只在会话空闲（!live）时可能为真，流式期间跳过全量消息扫描。
                    let pending = !live
                        && omp_core::plan_detect::pending_plan(&transcript.messages, live).is_some();
                    if pending {
                        if !self.plan_prev_modes.contains_key(&task_id) {
                            let current = self
                                .session_modes
                                .get(&task_id)
                                .cloned()
                                .unwrap_or_else(|| self.default_mode.clone());
                            if mode_code(&current) != "plan" {
                                self.plan_prev_modes.insert(task_id.clone(), current);
                                self.session_modes.insert(task_id.clone(), "plan".into());
                                if self.active_id.as_ref() == Some(&task_id) {
                                    self.mode = "规划".into();
                                    if let Some(overlay) = approval_mode("规划") {
                                        self.actor.send(Command::SetMode {
                                            task_id: task_id.clone(),
                                            mode: overlay.into(),
                                        });
                                    }
                                    self.sync_engine_plan_mode(task_id.as_str(), true);
                                }
                                my_gpui_kit::services::toast_info(cx, crate::welcome_state::PLAN_AUTO_ENTER_TOAST);
                                changed = true;
                            }
                        }
                    } else if let Some(previous) = self.plan_prev_modes.remove(&task_id) {
                        self.session_modes
                            .insert(task_id.clone(), mode_code(&previous).into());
                        if self.active_id.as_ref() == Some(&task_id) {
                            let label = default_mode_label(mode_code(&previous));
                            self.mode = label.into();
                            if let Some(overlay) = approval_mode(label) {
                                self.actor.send(Command::SetMode {
                                    task_id: task_id.clone(),
                                    mode: overlay.into(),
                                });
                            }
                            self.sync_engine_plan_mode(task_id.as_str(), false);
                        }
                        my_gpui_kit::services::toast_info(cx, crate::welcome_state::plan_auto_exit_toast(mode_code(&previous)));
                        changed = true;
                    }
                    if let Some(sent) = self.sent_prompts.get_mut(&task_id) {
                        sent.retain(|(message, _, _)| {
                            // 引擎回显的 user 文本可能已剥掉模式指令（也可能没剥），
                            // 两边都归一化后再比，否则这条待确认记录永远清不掉，
                            // 会话会被永久判成「忙」，待发送队列也就永远不自动出队。
                            let wanted = normalize_prompt_text(message);
                            !transcript.messages.iter().any(|entry| {
                                entry.role == "user"
                                    && normalize_prompt_text(&entry.text) == wanted
                            })
                        });
                    }
                    if self.sent_prompts.get(&task_id).is_some_and(Vec::is_empty) {
                        self.sent_prompts.remove(&task_id);
                    }
                    self.try_resolve_prompt_jump(cx);
                }
                Update::Goal { task_id, state } => {
                    if self.active_id.as_ref() == Some(&task_id) {
                        let inner = state.get("goal").filter(|value| !value.is_null());
                        if let Some(objective) = inner
                            .and_then(|goal| goal.get("objective"))
                            .and_then(serde_json::Value::as_str)
                        {
                            // 会话态目标优先覆盖欢迎草稿，卡片展示真实目标。
                            self.draft_goal = Some(objective.to_owned());
                        } else if let Some(objective) =
                            state.get("objective").and_then(serde_json::Value::as_str)
                        {
                            self.draft_goal = Some(objective.to_owned());
                        }
                        self.goal_state = Some(state);
                    }
                    changed = true;
                }
                Update::TurnFinished { task_id } => {
                    changed |= self.turn_finished(&task_id, cx);
                }
                Update::RunState {
                    task_id,
                    running,
                    error,
                } => {
                    changed |= self.apply_run_state(&task_id, running, error);
                }
                Update::QueueRestored {
                    task_id,
                    steering,
                    follow_up,
                } => {
                    let restored_notice = crate::queue_consolidation::stop_restored_notice(&steering, &follow_up);
                    let mut restored = restored_queue_items(steering, follow_up, &mut self.next_queue_id);
                    changed |= self.sent_prompts.remove(&task_id).is_some();
                    let queue = self.queues.entry(task_id).or_default();
                    restored.append(queue);
                    *queue = restored;
                    changed = true;
                    if let Some(text) = restored_notice {
                        my_gpui_kit::services::toast_success(cx, text);
                    }
                }
                Update::ExtensionWidget { task_id, widget } => {
                    let list = self.extension_widgets.entry(task_id).or_default();
                    crate::extension_widgets::apply_ext_widget(list, &widget);
                    changed = true;
                }
                Update::ExtensionStatus { task_id, request } => {
                    self.apply_extension_status(&task_id, &request);
                    changed = true;
                }
                Update::ExtensionNotice { text, .. } => self.notify_extension_notice(cx, text),
                Update::SessionAlive { task_id, alive } => {
                    // 临时 id 与真实 id 都可能在 alive 里：按别名双向清理，避免已结束会话永远存活。
                    if alive {
                        let id = self.resolve_session_id(&task_id).to_owned();
                        changed |= self.alive.insert(id);
                    } else {
                        changed |= self.alive.remove(&task_id);
                        if let Some(real) = self.session_id_aliases.get(&task_id) {
                            changed |= self.alive.remove(real);
                        }
                        if let Some((temp, _)) = self
                            .session_id_aliases
                            .iter()
                            .find(|(_, real)| **real == task_id)
                        {
                            changed |= self.alive.remove(temp);
                        }
                    }
                }
                Update::Closed { task_id } => {
                    let resolved_id = self.resolve_session_id(&task_id).to_owned();
                    self.connection_lost.remove(&task_id);
                    if self.matches_prewarm(&task_id) {
                        self.discard_prewarm(false);
                    }
                    changed |= self.starting_sessions.remove(&task_id);
                    self.cross_session_awaiting_edges
                        .retain(|(tab, _, _)| tab != &task_id);
                    self.cross_sessions.remove(&task_id);
                    self.session_ui.discard(&task_id);
                    self.pending_auto_names.remove(&task_id);
                    // 别名表以临时 id 为键、真实 id 为值，两边都要清。
                    self.session_id_aliases
                        .retain(|temp, real| temp != &task_id && real != &task_id);
                    self.temp_prompts.discard(&task_id);
                    self.extension_widgets.remove(&task_id);
                    self.extension_statuses.remove(&task_id);
                    changed |= self.alive.remove(&task_id);
                    changed |= self.pending_sessions.remove(&task_id).is_some();
                    changed |= self.queues.remove(&task_id).is_some();
                    changed |= self.plan_prev_modes.remove(&task_id).is_some();
                    changed |= self.running.get(&task_id).copied() == Some(true);
                    self.running.insert(task_id.clone(), false);
                    // 进程在回合未结束时退出 = 异常结束，下次启动由选择器置顶。
                    // 只有确实存在未结束记录时才记异常：正常关闭（已标 Stopped）、
                    // 从未发过消息的会话、预热/临时 id 都不能误报红点。
                    let run_key = if self.run_state.is_unfinished(&task_id) {
                        task_id.clone()
                    } else {
                        resolved_id
                    };
                    if self.run_state.is_unfinished(&run_key)
                        && self.run_state.transition(
                            &run_key,
                            omp_core::session_run_state::RunPhase::Crashed,
                            omp_core::session_run_state::INTERRUPTED_REASON,
                            0,
                            now_unix_ms(),
                        )
                    {
                        self.persist_run_state();
                        changed = true;
                    }
                    let closed_requests: std::collections::HashSet<_> = self
                        .approvals
                        .iter()
                        .filter(|approval| approval.task_id == task_id)
                        .map(approval_id)
                        .collect();
                    self.approvals
                        .retain(|approval| approval.task_id != task_id);
                    self.ask_timeouts
                        .retain(|request_id, _| !closed_requests.contains(request_id));
                    self.ask_drafts
                        .retain(|request_id, _| !closed_requests.contains(request_id));
                    self.ask_pages
                        .retain(|request_id, _| !closed_requests.contains(request_id));

                    changed |= !closed_requests.is_empty();
                    // 会话被关闭时还挂着的「已发送」提示词永远不会有回执：
                    // 清掉它们，否则 is_session_busy 恒真，会话再也发不出消息。
                    changed |= self.apply_closed(&task_id);
                }
                Update::ApprovalCancelled {
                    task_id,
                    request_id,
                } => {
                    if self
                        .approvals
                        .iter()
                        .any(|approval| approval.task_id == task_id && approval_id(approval) == request_id)
                    {
                        self.forget_approval(&task_id, &request_id);
                        changed = true;
                    }
                }
                Update::Approval {
                    task_id,
                    request,
                    received_at_ms,
                } => {
                    let request_id = approval_id(&crate::session_actor::PendingApproval {
                        task_id: task_id.clone(),
                        request: request.clone(),
                        received_at_ms,
                    });
                    let method = crate::ui_request::method_of(&request);
                    if matches!(method, "input" | "editor") {
                        if let Some(answer) = self.pending_custom_answer.take() {
                            self.respond_approval(
                                task_id,
                                request_id,
                                crate::ui_request::value_fields(answer),
                            );
                            changed = true;
                            continue;
                        }
                    } else {
                        self.pending_custom_answer = None;
                    }
                    // 多选链式收卷的最后一跳：Other 文本回填后 omp 重发的同一道 checkbox select 到达即自动应答收卷行；换了题就作废。
                    if let Some(key) = self.pending_multi_finish.take() {
                        let options = parse_select_options(&request);
                        if method == "select" && select_question_key(&request, &options) == key {
                            if let Some(done) = options.into_iter().find(|option| option.done) {
                                self.respond_approval(
                                    task_id.clone(),
                                    request_id.clone(),
                                    crate::ui_request::value_fields(done.value),
                                );
                                changed = true;
                                continue;
                            }
                        }
                    }
                    self.sync_ask_timeout(&request_id, &request);
                    if !self
                        .approvals
                        .iter()
                        .any(|approval| approval_id(approval) == request_id)
                    {
                        self.approvals
                            .push(crate::session_actor::PendingApproval {
                                task_id,
                                request,
                                received_at_ms,
                            });
                    }
                    changed = true;
                }
                Update::ManagementChanged => {
                    self.management_changed = true;
                    self.refresh_idle_badges();
                    changed = true;
                }
                Update::RpcResult {
                    task_id,
                    command,
                    tag,
                    result,
                } => {
                    if tag == "branch-messages" {
                        self.apply_branch_messages_result(&task_id, &result, cx);
                    } else if matches!(
                        tag.as_str(),
                        "app-ui-recall" | "app-ui-navigate" | "app-ui-idle-recall"
                    ) {
                        self.apply_navigate_tree_result(&task_id, &tag, &result, cx);
                    } else if matches!(tag.as_str(), "app-ui-branch" | "app-ui-fork") {
                        let cancelled = result
                            .as_ref()
                            .ok()
                            .and_then(|value| value.get("cancelled").and_then(serde_json::Value::as_bool))
                            .unwrap_or(false);
                        if result.is_ok() && !cancelled {
                            // 分支/fork 会换会话文件：刷新 get_state 与统计，让新会话身份/用量回填。
                            self.actor.send(Command::Rpc {
                                task_id: task_id.clone(),
                                command: "get_state".into(),
                                params: serde_json::json!({}),
                                tag: "context-sources".into(),
                            });
                            self.refresh_session_stats(cx);
                        }
                    }
                    if tag.starts_with("app-control-") {
                        if tag.starts_with("app-control-model-") {
                            if let Ok(value) = &result {
                                if let Some(model) = value
                                    .get("model")
                                    .or_else(|| value.get("selector"))
                                    .and_then(serde_json::Value::as_str)
                                {
                                    // 回包可能晚于标签页切换：按 RPC 的 task_id 归属会话，
                                    // 只有它仍是活动会话时才改当前选择。
                                    let base_thinking = self
                                        .session_thinking_choices
                                        .get(&task_id)
                                        .cloned()
                                        .unwrap_or_else(|| self.thinking.clone());
                                    let normalized =
                                        self.normalize_thinking_for(model, &base_thinking);
                                    if self.active_id.as_deref() == Some(task_id.as_str()) {
                                        self.selected_model = model.to_string();
                                        self.thinking = normalized.clone();
                                    }
                                    self.session_selected_models
                                        .insert(task_id.clone(), model.to_string());
                                    self.session_thinking_choices
                                        .insert(task_id.clone(), normalized);
                                }
                            }
                        }
                        self.control_rpc_results.push((tag.clone(), result.clone()));
                    }
                    if tag == omp_core::context_guard::COMPACT_TAG {
                        let outcome = omp_core::context_guard::compact_outcome(&result);
                        let message = omp_core::context_guard::compact_notice(&outcome);
                        let failed = matches!(
                            outcome,
                            omp_core::context_guard::CompactOutcome::Failed(_)
                        );
                        if failed {
                            self.auto_compact.mark_compact_failed(&task_id);
                        }
                        my_gpui_kit::services::toast(
                            cx,
                            message,
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(if failed {
                                    my_gpui_kit::services::FeedbackKind::Error
                                } else {
                                    my_gpui_kit::services::FeedbackKind::Info
                                }),
                                ..Default::default()
                            },
                        );
                    } else if tag == omp_core::context_guard::HANDOFF_TAG {
                        let message = omp_core::context_guard::handoff_notice(&result);
                        let failed = result.is_err();
                        my_gpui_kit::services::toast(
                            cx,
                            message,
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(if failed {
                                    my_gpui_kit::services::FeedbackKind::Error
                                } else {
                                    my_gpui_kit::services::FeedbackKind::Info
                                }),
                                ..Default::default()
                            },
                        );
                    }
                    self.apply_stats_rpc_result(&tag, &result, cx);
                    self.apply_queue_rpc_result(&task_id, &tag, &result, cx);
                    cx.emit(UiEvent::RpcResult {
                        task_id,
                        command,
                        tag,
                        result,
                    })
                }
                Update::Frame { task_id, frame } => {
                    self.last_frame_at.insert(task_id.clone(), now_unix_ms());
                    self.apply_queue_merge_frame(&task_id, &frame, cx);
                    cx.emit(UiEvent::Frame { task_id, frame })
                }
                Update::RpcDiagnostics {
                    protocol_version,
                    degraded,
                } => cx.emit(UiEvent::RpcDiagnostics {
                    protocol_version,
                    degraded,
                }),
                Update::ReliabilityNotice { task_id, text } => {
                    changed |= self.failures.get(&task_id) != Some(&text);
                    self.failures.insert(task_id, text);
                }
                Update::ConnectionLost { task_id } => {
                    changed |= self.connection_lost.insert(task_id.clone());
                    my_gpui_kit::services::toast_warning(cx, crate::connection_banner::DISCONNECTED_TEXT);
                }
                // 退出回退：会话列表换用回退后的模型，回退说明挂到失败提示（与可靠性提示同一出口）。
                Update::SessionFallback {
                    task_id,
                    model,
                    text,
                    ..
                } => {
                    if let Some(model) = model {
                        if let Some(session) = self
                            .sessions
                            .iter_mut()
                            .find(|session| session.id == task_id)
                        {
                            changed |= session.model != model;
                            session.model = model;
                        }
                    }
                    if !text.is_empty() {
                        changed |= self.failures.get(&task_id) != Some(&text);
                        self.failures.insert(task_id, text);
                    }
                }
                Update::RecoveryRestart { task_id } => {
                    self.restart_session_keep_history(
                        &task_id,
                        "会话已自动恢复：历史保留",
                        cx,
                    );
                }
                Update::SessionCreated { task_id, session } => {
                    changed |= self.apply_session_created_update(task_id, session, cx);
                }
                Update::CrossSessionStarted { event } => {
                    changed |= self.apply_cross_session_started(event);
                }
                Update::CrossSessionAwaitingUi { event } => {
                    self.apply_cross_session_awaiting(event, cx);
                }
            }
        }
        self.drain_pending_mcp(cx);
        changed |= self.drain_active_queue(cx);
        let now = now_unix_ms();
        let live = self.active_turn_live();
        let was_active = self.live_turn_active(now);
        self.turn_hold.update(live, now);
        if !live && self.sending {
            self.sending = false;
            changed = true;
        }
        if live {
            self.ensure_turn_tick(cx);
        }
        if self.live_turn_active(now) {
            changed = true;
        } else if was_active {
            changed = true;
        }
        if changed {
            cx.notify();
        }
        changed
    }

    fn sync_ask_timeout(&mut self, request_id: &str, request: &serde_json::Value) {
        if recommended_ask_fields(request).is_some() {
            self.ask_timeouts
                .entry(request_id.to_string())
                .or_insert_with(|| {
                    AskTimeout::new(request, self.ask_timeout_minutes, self.ask_timeout_enabled)
                });
        }
    }

    pub fn active_approval(&self) -> Option<&crate::session_actor::PendingApproval> {
        self.approvals.iter().find(|approval| match &self.active_id {
            Some(task_id) => &approval.task_id == task_id,
            None => true,
        })
    }

    pub fn effective_persona_id(&self) -> String {
        let session = self.active_session();
        let project = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        project
            .as_ref()
            .and_then(|state| {
                self.active_id
                    .as_ref()
                    .and_then(|id| state.session_personas.get(id))
                    .cloned()
            })
            .filter(|id| !id.is_empty())
            .or_else(|| {
                session.and_then(|session| {
                    let project_path = self.project_home(&session.cwd);
                    project.as_ref().and_then(|state| {
                        let project_path = self.registered_project_path(state, &project_path);
                        state.projects.get(&project_path).and_then(|meta| {
                            meta.expert_agent_names
                                .as_ref()
                                .and_then(|names| names.first())
                                .cloned()
                        })
                    })
                })
            })
            .unwrap_or_else(|| self.draft_persona.clone())
    }

    pub fn model_capabilities(&self, selector: &str) -> Vec<String> {
        self.catalog_models
            .iter()
            .find(|model| model.selector == selector)
            .map(|model| {
                let mut labels = Vec::new();
                if model.reasoning {
                    labels.push("推理".to_owned());
                }
                for (modality, label) in [
                    ("image", "图像"),
                    ("video", "视频"),
                    ("audio", "音频"),
                    ("file", "文件"),
                ] {
                    if model.input.iter().any(|kind| kind == modality) {
                        labels.push(label.to_owned());
                    }
                }
                if model.context_window > 0 {
                    labels.push(format!("上下文 {}K", model.context_window / 1000));
                }
                if model.max_tokens > 0 {
                    labels.push(format!("输出 {}K", model.max_tokens / 1000));
                }
                labels
            })
            .unwrap_or_default()
    }

    /// 按会话 id 打开会话；不在当前目录列表里时用磁盘索引补一条且不阻塞界面。
    pub fn open_session_by_id(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(session) = self
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .cloned()
        {
            self.open_session(&session, cx);
            return;
        }
        if self.is_looking_up_session(session_id) {
            // 同一个 id 的后台查找仍在飞行中：等 tick 回填后再打开。
            return;
        }
        let dirs = self.dirs.clone();
        let wanted = session_id.to_owned();
        let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_ready = ready.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let found = omp_core::catalog::list_sessions(&dirs, 500, false)
                .ok()
                .and_then(|sessions| sessions.into_iter().find(|session| session.id == wanted));
            let _ = sender.send((wanted, found));
            worker_ready.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        self.pending_session_lookup = Some(PendingSessionLookup {
            requested: session_id.to_owned(),
            base_active: self.active_id.clone(),
            ready,
            receiver,
        });
    }

    /// 是否正在后台查找某个会话 id（用于调用方区分「找不到」与「还在查」）。
    pub fn is_looking_up_session(&self, session_id: &str) -> bool {
        self.pending_session_lookup.as_ref().is_some_and(|pending| {
            pending.requested == session_id
                && !pending.ready.load(std::sync::atomic::Ordering::SeqCst)
        })
    }

    /// 启动选择器确认：依次打开选中会话，异常项各补发一条「继续」，最后激活第一条打开的会话。
    pub fn open_picked_sessions(&mut self, picks: &[(String, bool)], cx: &mut Context<Self>) {
        let mut first_opened: Option<String> = None;
        for (id, abnormal) in picks {
            self.open_session_by_id(id, cx);
            if self.active_id.as_deref() != Some(id.as_str()) {
                // 后台查盘还没回来：不算失败，等回填后打开。
                if self.is_looking_up_session(id) {
                    continue;
                }
                my_gpui_kit::services::toast_warning(cx, format!("打开会话失败：{id}"));
                continue;
            }
            first_opened.get_or_insert_with(|| id.clone());
            if *abnormal {
                self.submit_text("继续", cx);
            }
        }
        if let Some(first) = first_opened {
            if self.active_id.as_deref() != Some(first.as_str()) {
                self.open_session_by_id(&first, cx);
            }
        }
    }

    /// 跨会话定位历史提问：先切到目标会话，等它的转录恢复就绪后按 ±1000ms 定位并派发
    /// [`UiEvent::JumpToMessage`]；找不到会话或消息流里未命中时 toast 提示。
    pub fn request_prompt_jump(
        &mut self,
        session_id: String,
        timestamp: i64,
        cx: &mut Context<Self>,
    ) {
        self.pending_prompt_jump = Some(PendingPromptJump {
            session_id: session_id.clone(),
            timestamp,
        });
        if self.active_id.as_deref() != Some(session_id.as_str()) {
            self.open_session_by_id(&session_id, cx);
        }
        if self.active_id.as_deref() != Some(session_id.as_str()) {
            // 目标会话还在后台查盘：保留定位请求，打开后的转录更新会继续解析。
            if self.is_looking_up_session(&session_id) {
                return;
            }
            self.pending_prompt_jump = None;
            my_gpui_kit::services::toast_warning(cx, "未能在当前消息流里定位该提问");
            return;
        }
        self.try_resolve_prompt_jump(cx);
    }

    /// 目标会话转录就绪后解析待处理的定位请求；未就绪时保留，等下一帧 `Update::Transcript`。
    fn try_resolve_prompt_jump(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_prompt_jump.clone() else {
            return;
        };
        if self.starting_sessions.contains(&pending.session_id) {
            return;
        }
        let Some(transcript) = self.transcripts.get(&pending.session_id) else {
            return;
        };
        let hit = match_prompt_jump(transcript, pending.timestamp);
        self.pending_prompt_jump = None;
        match hit {
            Some(message_id) => cx.emit(UiEvent::JumpToMessage(message_id)),
            None => my_gpui_kit::services::toast_warning(cx, "未能在当前消息流里定位该提问"),
        }
    }

    /// 指定会话最近一轮是否以失败收尾（通知分级用）。
    pub fn turn_failed(&self, task_id: &str) -> bool {
        self.transcripts
            .get(task_id)
            .and_then(|transcript| transcript.last_stop_reason.as_deref())
            .is_some_and(omp_core::session_transcript::is_failure_stop_reason)
    }

    pub fn active_session(&self) -> Option<&SessionMeta> {
        self.active_id
            .as_ref()
            .and_then(|id| self.sessions.iter().find(|session| &session.id == id))
    }

    pub fn selection_info(&self, cx: &Context<Self>) -> Option<usize> {
        let input = self.composer.as_ref()?;
        let state = input.read(cx);
        let range = state.selected_range();
        Some(range.end.saturating_sub(range.start))
    }

    pub fn welcome_chip(
        &self,
        id: String,
        label: String,
        success: bool,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        div()
            .id(id)
            .test_support()
            .max_w(px(300.0))
            .px_2()
            .h(px(26.0))
            .flex_shrink_0()
            .items_center()
            .rounded(px(8.0))
            .bg(p.bg_elevated)
            .text_xs()
            .text_color(if success {
                p.success_text
            } else {
                p.text_secondary
            })
            .child(div().min_w_0().truncate().child(label))
            .into_any_element()
    }

    pub fn select_project(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.reset_queue_merge();
        let cwd = self.project_home(&cwd);
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        self.persist_workspace(&cwd);
        self.active_id = None;
        self.stats_project = None;
        self.sync_side_ui();
        self.active_cwd = Some(cwd);
        self.restore_project_draft();
        self.error = None;
        self.refresh_quick_prompts();
        self.refresh_git();
        self.lean = false;
        self.draft_persona.clear();
        self.effective_persona.clear();
        self.invalidate_prewarm();
        self.maybe_prewarm_new_session(cx);
        cx.notify();
    }

    /// 统一关闭命令面板：Esc、Ctrl+K、外点关闭和 App 级快捷键都走这里，
    /// 关闭后把焦点交还 composer，避免面板关掉后窗口没有键盘落点。
    pub fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        if let Some(composer) = self.composer.clone() {
            let focus = composer.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub fn show_welcome(&mut self, cwd: Option<String>, cx: &mut Context<Self>) {
        self.reset_queue_merge();
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        let cwd = cwd
            .or_else(|| self.active_cwd.clone())
            .map(|path| self.project_home(&path));
        if let Some(cwd) = &cwd {
            self.persist_workspace(cwd);
        }
        self.active_id = None;
        self.stats_project = None;
        self.sync_side_ui();
        self.active_cwd = cwd;
        self.restore_project_draft();
        self.error = None;
        self.refresh_git();
        self.lean = false;
        self.refresh_quick_prompts();
        self.maybe_prewarm_new_session(cx);
        cx.notify();
    }

    fn persist_workspace(&mut self, cwd: &str) {
        let cwd = self.project_home(cwd);
        // 同工作区重复切换不重写 settings.json。
        if self.last_persisted_workspace.as_deref() == Some(cwd.as_str()) {
            return;
        }
        let dirs = self.dirs.clone();
        let stored = cwd.clone();
        if let Err(error) = omp_core::app_state::update_data(&dirs, "settings", move |data| {
            let object = data
                .as_object_mut()
                .ok_or("settings.json 的 data 必须是对象")?;
            object.insert(
                "activeWorkspace".into(),
                serde_json::Value::String(cwd.clone()),
            );
            let recent = object
                .entry("recentWorkspaces")
                .or_insert_with(|| serde_json::json!([]));
            let recent = recent.as_array_mut().ok_or("recentWorkspaces 必须是数组")?;
            recent.retain(|value| value.as_str() != Some(cwd.as_str()));
            recent.insert(0, serde_json::Value::String(cwd));
            recent.truncate(8);
            Ok(())
        }) {
            log::warn!("保存当前项目失败：{error}");
        } else {
            self.last_persisted_workspace = Some(stored);
        }
    }

    fn save_welcome_draft(&mut self, cx: &Context<Self>) {
        if self.active_id.is_none() {
            if let (Some(cwd), Some(input)) = (&self.active_cwd, &self.composer) {
                self.drafts
                    .insert(format!("welcome:{cwd}"), input.read(cx).value().to_string());
                self.record_welcome_draft();
            }
        }
    }

    fn record_welcome_draft(&mut self) {
        let Some(cwd) = self.active_cwd.clone() else {
            return;
        };
        let text = self
            .drafts
            .get(&format!("welcome:{cwd}"))
            .cloned()
            .unwrap_or_default();
        self.saved_drafts.projects.insert(
            cwd,
            crate::welcome_state::WelcomeDraft {
                text,
                attachments: self.attachments.clone(),
                objective: self.draft_goal.clone(),
                token_budget: self.goal_token_budget,
            },
        );
    }

    pub fn project_display_name(&self, path: &str) -> String {
        let path = self.project_home(path);
        let state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        project_display_name(state.as_ref(), &path)
    }

    pub fn project_options(&self) -> Vec<(String, String)> {
        let state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        let align = |path: String| match &state {
            Some(state) => self.registered_project_path(state, &path),
            None => path,
        };
        let mut paths = self
            .sessions
            .iter()
            .map(|session| align(self.project_home(&session.cwd)))
            .collect::<Vec<_>>();
        if let Some(state) = &state {
            paths.extend(
                state
                    .projects
                    .iter()
                    .filter(|(_, meta)| meta.archived_at.is_none() && meta.remote.is_none())
                    .map(|(path, _)| path.clone()),
            );
        }
        paths.retain(|path| !self.worktree_owners.is_worktree_workspace(path));
        paths.sort();
        paths.dedup();
        paths
            .into_iter()
            .map(|path| {
                let label = state
                    .as_ref()
                    .and_then(|state| state.projects.get(&path))
                    .and_then(|meta| meta.name.clone())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| path_label(&path).to_string());
                (path, label)
            })
            .collect()
    }

    fn refresh_quick_prompts(&mut self) {
        let state = omp_core::prompt_data::load_prompts(&self.dirs.data_dir().join("ompdesktop"))
            .unwrap_or_default();
        let project_state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        let cwd = self.active_cwd.as_deref().map(|path| {
            let home = self.project_home(path);
            project_state
                .as_ref()
                .map(|state| self.registered_project_path(state, &home))
                .unwrap_or(home)
        });
        let scope = cwd
            .as_deref()
            .map(|path| {
                project_state
                    .as_ref()
                    .and_then(|state| state.projects.get(path).map(|meta| meta.r#type.clone()))
                    .unwrap_or_else(|| "dev".into())
            })
            .unwrap_or_else(|| "global".into());
        self.quick_prompts =
            crate::settings::prompts_view::welcome_prompts(&state, &scope, cwd.as_deref());
        self.prompts_stamp = Some(self.quick_prompts_stamp());
    }

    /// 提示词文件与项目状态文件的修改时间；设置页/侧栏/控制接口改动提示词后由 tick 感知。
    fn quick_prompts_stamp(
        &self,
    ) -> (
        Option<std::time::SystemTime>,
        Option<std::time::SystemTime>,
    ) {
        let prompts = std::fs::metadata(
            self.dirs
                .data_dir()
                .join("ompdesktop")
                .join(format!("{}.json", omp_core::prompt_data::PROMPTS_KEY)),
        )
        .and_then(|meta| meta.modified())
        .ok();
        let projects = omp_core::sidebar_state::ProjectsState::projects_path(&self.dirs)
            .ok()
            .and_then(|path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok());
        (prompts, projects)
    }

    fn pending_bindings_present(&self) -> bool {
        let root = self.dirs.data_dir().join("ompdesktop");
        let personas = omp_core::prompt_data::load_personas(&root).unwrap_or_default();
        if personas
            .get("personaBySession")
            .and_then(|sessions| sessions.get(omp_core::prompt_data::PENDING_SESSION_ID))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| !id.trim().is_empty())
        {
            return true;
        }
        let memories = omp_core::prompt_data::load_memories(&root).unwrap_or_default();
        memories
            .get("bySession")
            .and_then(|sessions| sessions.get(omp_core::prompt_data::PENDING_SESSION_ID))
            .is_some_and(|pending| {
                ["memories", "guardrails"].iter().any(|field| {
                    pending
                        .get(*field)
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|list| !list.is_empty())
                })
            })
    }

    /// 丢弃预热会话：记下要忽略的临时 id 与真实 id，清掉已写入的运行态残留。
    fn discard_prewarm(&mut self, shutdown: bool) {
        let Some(prewarm) = self.prewarm.take() else {
            return;
        };
        if self.discarded_prewarms.len() >= 64 {
            self.discarded_prewarms.clear();
        }
        self.discarded_prewarms.insert(prewarm.id.clone());
        self.alive.remove(&prewarm.id);
        self.running.remove(&prewarm.id);
        self.starting_sessions.remove(&prewarm.id);
        self.transcripts.remove(&prewarm.id);
        if let Some(session) = &prewarm.session {
            self.discarded_prewarms.insert(session.id.clone());
            self.alive.remove(&session.id);
            self.running.remove(&session.id);
            self.starting_sessions.remove(&session.id);
            self.transcripts.remove(&session.id);
            self.failures.remove(&session.id);
            self.notified_errors.remove(&session.id);
            self.model_options.remove(&session.id);
        }
        if shutdown {
            self.actor.send(Command::Shutdown {
                task_id: prewarm.id,
            });
        }
    }

    /// 预热会话尚未被用户采用：不暴露到运行中列表与磁盘合并结果。
    /// 临时 id 也要认：否则存活上限驱逐时会把预热进程当普通空闲会话关掉。
    pub(crate) fn is_hidden_prewarm_session(&self, id: &str) -> bool {
        self.discarded_prewarms.contains(id) || self.matches_prewarm(id)
    }

    /// id 是否命中当前预热会话（临时任务 id 或已上报的真实会话 id）。
    fn matches_prewarm(&self, id: &str) -> bool {
        self.prewarm.as_ref().is_some_and(|prewarm| {
            prewarm.id == id
                || prewarm
                    .session
                    .as_ref()
                    .is_some_and(|session| session.id == id)
        })
    }

    /// 关掉欢迎页后台预热进程（离开欢迎页、切换项目/人格或参数不再匹配时调用）。
    pub fn invalidate_prewarm(&mut self) {
        self.discard_prewarm(true);
    }

    /// 欢迎页当前所选的模型选择器；占位符「默认模型」与空串表示交给引擎默认。
    fn welcome_model_choice(&self) -> String {
        let model = self.selected_model.trim();
        if model.is_empty() || model == "默认模型" {
            String::new()
        } else {
            model.to_owned()
        }
    }

    /// 欢迎页空闲时后台启动一个新会话进程，用户发送时直接复用，缩短等待。
    pub fn maybe_prewarm_new_session(&mut self, cx: &mut Context<Self>) {
        if self.active_id.is_some() {
            return;
        }
        let Some(cwd) = self
            .active_cwd
            .clone()
            .map(|path| self.project_home(&path))
        else {
            return;
        };
        if cwd.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX) {
            return;
        }
        if self.selected_branch_mode != crate::project_ops::WorktreeMode::Current {
            return;
        }
        if self.status.install_state != crate::app::InstallState::Ready {
            return;
        }
        if !self
            .status
            .omp_executable
            .as_deref()
            .is_some_and(|exe| std::path::Path::new(exe).is_file())
        {
            return;
        }
        // 目标、已选人格与 @pending 绑定都会在启动时固化进进程参数/提示词：
        // 等用户真正发送时再启动，避免提前消费绑定或注入过期内容。
        if self.draft_goal.is_some()
            || !self.draft_persona.trim().is_empty()
            || self.pending_bindings_present()
        {
            return;
        }
        let mode_label = self.mode_label().to_string();
        let approval = approval_mode(&mode_label).map(str::to_owned);
        let lean = self.lean;
        let model = self.welcome_model_choice();
        let key = format!(
            "{cwd}|{lean}|{}|{model}",
            approval.as_deref().unwrap_or_default()
        );
        if let Some(current) = &self.prewarm {
            if current.key() == key {
                return;
            }
        }
        if self.prewarm_failed_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.invalidate_prewarm();
        let temp_id = format!("gpui-new-{}", next_id());
        self.actor.send(Command::Open {
            task_id: temp_id.clone(),
            cwd: cwd.clone(),
            resume: String::new(),
            restore: false,
            approval_mode: approval.clone(),
            run_id: None,
            lean,
            model: (!model.is_empty()).then_some(model.clone()),
            resume_model: None,
        });
        self.prewarm = Some(PrewarmSession {
            id: temp_id,
            cwd,
            lean,
            approval_mode: approval,
            model,
            session: None,
        });
        cx.notify();
    }

    pub fn take_control_rpc_results(&mut self) -> Vec<(String, Result<serde_json::Value, String>)> {
        std::mem::take(&mut self.control_rpc_results)
    }

    pub fn open_session(&mut self, session: &SessionMeta, cx: &mut Context<Self>) {
        if self.active_id.as_deref() != Some(session.id.as_str()) {
            self.reset_queue_merge();
        }
        self.invalidate_prewarm();
        self.persist_workspace(&session.cwd);
        self.mark_current_plan_viewed(&session.id);
        self.active_id = Some(session.id.clone());
        let session_error = self
            .transcripts
            .get(&session.id)
            .and_then(|transcript| transcript.last_error.clone());
        self.notify_session_error(&session.id, session_error.as_deref(), cx);
        self.acknowledge_session(&session.id);
        self.stats_project = None;
        self.sync_side_ui();
        self.session_modes
            .entry(session.id.clone())
            .or_insert_with(|| self.default_mode.clone());
        self.mode = default_mode_label(self.mode_for(&session.id)).into();
        let stored_model = self
            .session_selected_models
            .get(&session.id)
            .cloned()
            .or_else(|| self.transcripts.get(&session.id).and_then(|entry| entry.model.clone()))
            .unwrap_or_else(|| {
                if self.default_model.is_empty() {
                    "默认模型".into()
                } else {
                    self.default_model.clone()
                }
            });
        let stored_thinking = self
            .session_thinking_choices
            .get(&session.id)
            .cloned()
            .or_else(|| {
                self.transcripts
                    .get(&session.id)
                    .and_then(|entry| entry.thinking_level.clone())
            })
            .unwrap_or_else(|| self.default_thinking.clone());
        self.thinking = self.normalize_thinking_for(&stored_model, &stored_thinking);
        self.selected_model = stored_model;
        self.rebuild_models();
        // 从欢迎页切换过来时先记下欢迎页草稿（active_id 尚未赋值，仅此一次有效）。
        self.save_welcome_draft(cx);
        self.active_cwd = Some(session.cwd.clone());
        self.refresh_git_async(cx);
        self.pending_draft = Some(self.drafts.get(&session.id).cloned().unwrap_or_default());
        self.error = None;
        self.persist_welcome_drafts();
        // 需要 resume（非 live）或新会话时记入启动中，避免后续 submit_message 再发一次 resume；
        // 已 live 的会话只是切标签，不标启动中。
        if !self.is_session_live(&session.id) || !self.transcripts.contains_key(&session.id) {
            self.starting_sessions.insert(session.id.clone());
        }
        let approval = approval_mode(self.mode_label()).map(str::to_owned);
        let open_model = self.session_selected_models.get(&session.id).cloned();
        self.actor.send(Command::Open {
            task_id: session.id.clone(),
            cwd: session.cwd.clone(),
            resume: session.id.clone(),
            restore: false,
            approval_mode: approval,
            run_id: None,
            lean: session.lean,
            model: open_model,
            resume_model: (!session.model.trim().is_empty()).then(|| session.model.clone()),
        });
        cx.notify();
    }

    pub fn refresh_idle_badges(&mut self) -> bool {
        let badges = crate::management::load_schedules(&self.dirs)
            .map(|state| crate::management::idle_badge_counts(&state))
            .unwrap_or((0, 0));
        if badges != self.idle_badges {
            self.idle_badges = badges;
            true
        } else {
            false
        }
    }

    /// 当前运行中的任务数：所有忙碌会话（含普通会话、定时任务与闲时任务）。
    pub fn running_count(&self) -> usize {
        self.running
            .keys()
            .filter(|id| self.is_session_busy(id))
            .count()
    }

    pub fn open_management_command(
        &mut self,
        command: crate::management::ManagementCommand,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        self.open_management_command_with_focus(command, true, cx)
    }

    /// `focus=false`：后台发起（闲时任务自动发起），不切换当前活动会话与模式。
    pub fn open_management_command_with_focus(
        &mut self,
        command: crate::management::ManagementCommand,
        focus: bool,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let (name, cwd, prompt, model, thinking, mode, attachments, run_id) = match command {
            crate::management::ManagementCommand::StartSession {
                name,
                cwd,
                prompt,
                model,
                thinking,
                mode,
                attachments,
                run_id,
            } => (name, cwd, prompt, model, thinking, mode, attachments, run_id),
            crate::management::ManagementCommand::Skipped { reason, .. } => {
                return Err(reason);
            }
            crate::management::ManagementCommand::Failed { error, .. } => return Err(error),
        };
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let task_id = format!(
            "gpui-new-{}-{}",
            now_ms(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let message = if attachments.is_empty() {
            prompt
        } else {
            format!("{prompt}\n\n附件：\n{}", attachments.join("\n"))
        };
        self.actor.send(Command::Open {
            task_id: task_id.clone(),
            cwd: cwd.clone(),
            resume: String::new(),
            restore: false,
            approval_mode: Some(
                approval_mode(&mode).unwrap_or("always-ask").into(),
            ),
            run_id: (!run_id.is_empty()).then_some(run_id),
            lean: false,
            model: (!model.is_empty()).then_some(model.clone()),
            resume_model: None,
        });
        if mode_code(&mode) == "plan" {
            self.sync_engine_plan_mode(&task_id, true);
        }
        self.actor.send(Command::Prompt {
            task_id: task_id.clone(),
            message: plan_prompt(&mode, self.smart_plan_enabled, self.engine_plan_supported(), &message),
            model: (!model.is_empty()).then_some(model),
            thinking: (!thinking.is_empty()).then_some(thinking),
            images: Vec::new(),
            steer: false,
        });
        self.session_modes.insert(task_id.clone(), mode_code(&mode).into());
        if focus {
            self.active_id = Some(task_id.clone());
            self.active_cwd = Some(cwd);
            self.mode = default_mode_label(mode_code(&mode)).into();
            self.sync_side_ui();
        }
        self.running.insert(task_id.clone(), true);
        self.transcripts.insert(task_id.clone(), Default::default());
        self.mark_session_starting(&task_id);
        if self.run_state.start_run(&task_id, now_unix_ms()) {
            self.persist_run_state();
        }
        self.rename(task_id, name, cx);
        cx.notify();
        Ok(false)
    }

    pub fn new_session(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        self.persist_workspace(&cwd);
        if self.prewarm.is_some() {
            self.invalidate_prewarm();
        }
        let id = self
            .pending_launch_id
            .take()
            .unwrap_or_else(|| format!("gpui-new-{}", next_id()));
        // "默认模型" 是占位符不是显式选择：不能写进会话选择表，否则首个模型快照
        // 会因已有选择而跳过同步。
        if self.selected_model != "默认模型" {
            self.session_selected_models
                .insert(id.clone(), self.selected_model.clone());
        }
        self.session_thinking_choices
            .insert(id.clone(), self.thinking.clone());
        self.session_thinking_touched.remove(&id);
        self.active_id = Some(id.clone());
        self.rebuild_models();
        self.stats_project = None;
        self.sync_side_ui();
        self.session_modes
            .insert(id.clone(), self.default_mode.clone());
        self.mode = default_mode_label(&self.default_mode).into();
        self.active_cwd = Some(cwd.clone());
        self.pending_draft = Some(
            self.drafts
                .get(&format!("welcome:{cwd}"))
                .cloned()
                .unwrap_or_default(),
        );
        self.transcripts.entry(id.clone()).or_default();
        self.running.entry(id.clone()).or_insert(false);
        self.starting_sessions.insert(id.clone());
        let approval = approval_mode(self.mode_label()).map(str::to_owned);
        let open_model = self.session_selected_models.get(&id).cloned();
        self.actor.send(Command::Open {
            task_id: id,
            cwd,
            resume: String::new(),
            restore: false,
            approval_mode: approval,
            run_id: None,
            lean: self.launch_lean,
            model: open_model,
            resume_model: None,
        });
        self.launch_lean = false;
        self.lean = false;
        self.refresh_git();
        cx.notify();
    }

    pub(crate) fn mark_session_starting(&mut self, task_id: &str) {
        self.starting_sessions.insert(task_id.to_owned());
    }

    pub(crate) fn is_session_starting(&self, task_id: &str) -> bool {
        self.starting_sessions.contains(task_id)
    }

    pub fn can_send_enter(&self, window: &Window, cx: &Context<Self>) -> bool {
        if !self.approvals.is_empty() {
            return false;
        }
        let Some(input) = &self.composer else {
            return false;
        };
        let state = input.read(cx);
        state.focus_handle(cx).is_focused(window) && !state.is_composing()
    }

    pub fn send(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.composer else {
            return;
        };
        let message = input.read(cx).value().trim().to_string();
        if message.is_empty() {
            return;
        }
        self.submit_message(message, true, cx);
    }

    fn restore_failed_draft(
        &mut self,
        _message: String,
        _from_composer: bool,
        cx: &mut Context<Self>,
    ) {
        // 外部文本从未写入输入框，失败时不能覆盖用户正在编辑的草稿；错误由 self.error 展示。
        cx.notify();
    }

    /// 发送提示前拍一份工作区检查点（同步执行，非 Git 工作区静默跳过）。
    /// 必须早于 `Command::Prompt`：后台线程会和 agent 写文件并发，基线拍到改后/半写状态。
    fn snapshot_turn_checkpoint(&self, workspace: &str) {
        let store = omp_core::checkpoint_store::CheckpointStore::new(&self.dirs);
        let path = std::path::PathBuf::from(workspace);
        match store.snapshot(&path, now_unix_ms()) {
            Ok(meta) => log::info!(
                "检查点已创建 workspace={workspace} id={} dirty={}",
                meta.id,
                meta.dirty.len()
            ),
            Err(error) => log::debug!("检查点未创建 workspace={workspace} error={error}"),
        }
    }

    fn submit_message(&mut self, message: String, from_composer: bool, cx: &mut Context<Self>) {
        // 欢迎页（未建会话）发出的输入成功后不再回填到该项目的草稿。
        let welcome_cwd = self
            .active_id
            .is_none()
            .then(|| self.active_cwd.clone())
            .flatten();
        let Some(cwd) = self.active_cwd.clone() else {
            self.error = Some("当前没有可用项目目录，请先从项目栏选择项目".into());
            self.restore_failed_draft(message, from_composer, cx);
            return;
        };
        let lean = self.lean;
        if self.active_id.is_none() {
            let isolate = self.selected_branch_mode != crate::project_ops::WorktreeMode::Current;
            let launch_cwd = if isolate {
                let mode = self.selected_branch_mode;
                let branch = self.selected_branch.clone().unwrap_or_default();
                match crate::project_ops::create_worktree(&cwd, &branch, mode) {
                    Ok(created) => {
                        self.remember_worktree_owner(&created.workspace, &created.source_cwd);
                        my_gpui_kit::services::toast_info(cx, format!(
                            "已创建 worktree（分支 {}），会话在独立工作树中进行",
                            created.branch
                        ));
                        created.workspace
                    }
                    Err(error) => {
                        self.error = Some(format!("所选分支的工作树创建失败，会话未启动：{error}"));
                        self.restore_failed_draft(message, from_composer, cx);
                        return;
                    }
                }
            } else {
                cwd.clone()
            };
            let approval = approval_mode(&self.mode_label().to_string()).map(str::to_owned);
            let compatible = self.prewarm.as_ref().is_some_and(|prewarm| {
                prewarm.cwd == launch_cwd
                    && prewarm.lean == lean
                    && prewarm.approval_mode == approval
                    && prewarm.model == self.welcome_model_choice()
                    && self.draft_goal.is_none()
                    && self.draft_persona.trim().is_empty()
                    && !self.pending_bindings_present()
            });
            let warm = compatible
                .then(|| self.prewarm.take())
                .flatten()
                .map(|prewarm| (prewarm.id, prewarm.session));
            if let Some((warm_id, warm_session)) = warm {
                self.launch_lean = lean;
                self.pending_launch_id = Some(warm_id.clone());
                self.new_session(launch_cwd, cx);
                self.pending_draft = None;
                if let Some(session) = warm_session {
                    self.apply_session_created(&warm_id, &session, cx);
                }
            } else {
                self.invalidate_prewarm();
                let temp_id = format!("gpui-new-{}", next_id());
                if let Err(error) = crate::session_prompt::prepare_persona(
                    &self.dirs,
                    &temp_id,
                    &launch_cwd,
                    &self.draft_persona,
                ) {
                    self.error = Some(error);
                    self.restore_failed_draft(message, from_composer, cx);
                    return;
                }
                if let Some(goal) = &self.draft_goal {
                    if let Err(error) = crate::session_prompt::prepare_goal(
                        &self.dirs,
                        &temp_id,
                        goal,
                        self.goal_token_budget,
                    ) {
                        self.error = Some(error);
                        self.restore_failed_draft(message, from_composer, cx);
                        return;
                    }
                }
                self.launch_lean = lean;
                self.pending_launch_id = Some(temp_id);
                self.new_session(launch_cwd, cx);
                self.pending_draft = None;
            }
        }
        let id = self.active_id.clone().expect("新会话已创建");
        if !self
            .active_id
            .as_ref()
            .is_some_and(|id| id.starts_with("gpui-new-"))
            && self.active_session().is_none()
        {
            self.error = Some("当前会话不在目录中，请重新打开会话。".into());
            self.restore_failed_draft(message, from_composer, cx);
            return;
        }
        // 空闲释放后进程已结束：发送前先 resume 重开，Prompt 随后按顺序处理。
        if !id.starts_with("gpui-new-") && !self.is_session_live(&id) {
            if let Some(session) = self.active_session() {
                let cwd = session.cwd.clone();
                let resume = session.id.clone();
                let lean = session.lean;
                let resume_model = (!session.model.trim().is_empty()).then(|| session.model.clone());
                let approval = approval_mode(self.mode_label()).map(str::to_owned);
                self.starting_sessions.insert(id.clone());
                self.actor.send(Command::Open {
                    task_id: id.clone(),
                    cwd,
                    resume,
                    restore: false,
                    approval_mode: approval,
                    run_id: None,
                    lean,
                    model: self.session_selected_models.get(&id).cloned(),
                    resume_model,
                });
            }
        }
        // 直接键入「按计划执行」类确认文案时，静默恢复自动进入规划前的模式（对齐 Tauri approvePlanByTyping）。
        let pending_plan = self.transcripts.get(&id).is_some_and(|transcript| {
            let live = transcript.busy || transcript.awaiting_response || transcript.retrying;
            omp_core::plan_detect::pending_plan(&transcript.messages, live).is_some()
        });
        if crate::welcome_state::should_approve_plan_by_typing(
            pending_plan,
            self.is_session_busy(&id),
            false,
            self.is_remote_active(),
            &message,
        ) {
            self.leave_plan_mode(&id, true);
        }
        let history_key = self.history_key();
        self.prompt_history.push(&history_key, &message);
        let mode = self.mode_label().to_string();
        if let Some(overlay) = approval_mode(&mode) {
            self.actor.send(Command::SetMode {
                task_id: id.clone(),
                mode: overlay.into(),
            });
        }
        let prompt_message = self.compose_prompt(&message);
        if self.is_session_busy(&id) {
            // 入队时不拍：真正发送在 dispatch_prompt，那时才是对本轮的正确基线。
            let images = self.images.clone();
            self.enqueue_prompt(&id, message, prompt_message, images, cx);
            if from_composer {
                self.drafts.insert(id.clone(), String::new());
                self.clear_input_state();
            }
            cx.notify();
            return;
        }
        if from_composer {
            // 已发出的内容不能留在草稿里，否则切走再切回会被回填进输入框。
            self.drafts.insert(id.clone(), String::new());
        }
        // 新会话选了「规划」档：首条消息前先下发 `/plan on`（未就绪时会排在提示词之前）。
        let fresh_plan = id.starts_with("gpui-new-")
            && !self
                .transcripts
                .get(&id)
                .is_some_and(|transcript| transcript.plan_mode_enabled);
        if fresh_plan && self.mode_label() == "规划" {
            self.sync_engine_plan_mode(&id, true);
        }
        if let Some(cwd) = self.active_cwd.clone() {
            self.snapshot_turn_checkpoint(&cwd);
        }
        let images = self.collect_prompt_images();
        let image_count = self.images.len();
        self.actor.send(Command::Prompt {
            task_id: id.clone(),
            message: prompt_message.clone(),
            model: Some(self.selected_model.clone()),
            thinking: self.prompt_thinking(),
            images,
            steer: false,
        });
        if self.run_state.start_run(&id, now_unix_ms()) {
            self.persist_run_state();
        }
        // 新会话的首条消息：挂一次自动命名（标题还没定的会话才会挂上）。
        self.arm_auto_name(&id, &message, cx);
        self.sent_prompts
            .entry(id.clone())
            .or_default()
            .push((prompt_message, image_count, from_composer.then(|| message.clone())));
        self.sending = true;
        self.turn_hold.update(true, now_unix_ms());
        self.ensure_turn_tick(cx);
        // 发送后立刻清空输入框，不等首帧确认，避免已发送的提示词停留在输入框里；
        // 启动失败时由 RunState error 把草稿还原回来。
        if from_composer {
            self.clear_input_state();
            self.pending_draft = None;
            if let Some(cwd) = welcome_cwd.clone() {
                self.clear_project_welcome_draft(&cwd);
                // worktree 会话的启动目录与源项目不同，new_session 保存过一份启动目录草稿。
                if let Some(launch) = self.active_cwd.clone() {
                    if launch != cwd {
                        self.clear_project_welcome_draft(&launch);
                    }
                }
            }
        } else {
            self.images.clear();
            self.attachments.clear();
        }
        self.original_prompt = None;
        self.lean = false;
        cx.notify();
    }

    /// 主窗动作 / 流程入口 / 跨会话镜像 / 预置提示词：直接投递文本，等价于输入框发送链路。
    pub fn submit_text(&mut self, message: &str, cx: &mut Context<Self>) {
        let message = message.trim().to_string();
        if message.is_empty() {
            return;
        }
        // 斜杠切换模型 / 模型预设由引擎执行，交还帧同步：清掉该会话的显式选择，界面跟随引擎。
        if message == "/model"
            || message.starts_with("/model ")
            || message.starts_with("/modelpreset switch")
        {
            if let Some(task_id) = self.active_id.clone() {
                self.session_selected_models.remove(&task_id);
            }
        }
        self.submit_message(message, false, cx);
    }

    /// 上下文面板「压缩」：对当前活动会话发 `compact` RPC。
    pub fn compact_context(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        let busy = self.is_session_busy(&task_id);
        let compacting = self
            .transcripts
            .get(&task_id)
            .is_some_and(|transcript| transcript.compacting);
        if !omp_core::context_guard::can_compact(busy, compacting) {
            my_gpui_kit::services::toast_warning(cx, "当前会话正在运行，无法压缩上下文");
            return;
        }
        self.actor.send(Command::Rpc {
            task_id,
            command: "compact".into(),
            params: serde_json::json!({}),
            tag: omp_core::context_guard::COMPACT_TAG.into(),
        });
        cx.notify();
    }

    /// 上下文面板「交接」：对当前活动会话发 `handoff` RPC。
    pub fn handoff_context(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "handoff".into(),
            params: serde_json::json!({}),
            tag: omp_core::context_guard::HANDOFF_TAG.into(),
        });
        cx.notify();
    }

    /// 主窗动作回传：经活动会话（或首个会话）发送 RPC；无可用会话返回 false。
    pub fn send_app_control_rpc(&self, command: &str, params: serde_json::Value, tag: &str) -> bool {
        let Some(task_id) = self
            .active_id
            .clone()
            .or_else(|| self.sessions.first().map(|session| session.id.clone()))
        else {
            return false;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: command.to_string(),
            params,
            tag: tag.to_string(),
        });
        true
    }

    pub fn sync_ask_timeout_settings(&mut self, enabled: bool, minutes: i64) {
        self.ask_timeout_enabled = enabled;
        self.ask_timeout_minutes = minutes;
    }

    pub fn sync_default_settings(
        &mut self,
        mode: String,
        smart_plan: bool,
        fast_mode_feature: bool,
    ) {
        self.smart_plan_enabled = smart_plan;
        self.fast_mode_feature_enabled = fast_mode_feature;
        self.default_mode = mode;
        if self.active_id.is_none() {
            self.mode = default_mode_label(&self.default_mode).into();
        }
    }

    /// 设置页/壳层变更后同步到工作台（面板尺寸、自动发送等即时生效项）。
    pub fn sync_panel_settings(
        &mut self,
        values: &crate::settings::store::SettingsValues,
        cx: &mut Context<Self>,
    ) {
        self.ask_timeout_enabled = values.ask_timeout_enabled;
        self.ask_timeout_minutes = values.ask_timeout_minutes;
        self.side_window_split = clamp_side_window_split(values.side_window_split);
        self.terminal_dock_height = values.terminal_dock_height.clamp(160.0, 640.0);
        self.auto_send_prompt = values.auto_send_prompt;
        self.session_font_size = values.session_font_size;
        self.process_display = crate::process_display::ProcessDisplay::parse(&values.process_display);
        self.details_default_collapsed = values.details_default != "expanded";
        // 「会话信息栏默认展开」：只影响还没手动切过的会话（对齐 Tauri 的
        // `infoBarExpanded ?? settings.sessionInfoBarExpanded`）。
        self.info_bar_default_expanded = values.info_bar;
        let next_default_model = values.default_model.clone();
        let next_default_thinking = normalize_thinking_setting(&values.default_thinking);
        if self.default_model != next_default_model || self.default_thinking != next_default_thinking {
            self.default_model = next_default_model;
            self.default_thinking = next_default_thinking;
            if self.active_id.is_none() {
                self.selected_model = if self.default_model.is_empty() {
                    "默认模型".into()
                } else {
                    self.default_model.clone()
                };
                self.thinking =
                    self.normalize_thinking_for(&self.selected_model, &self.default_thinking);
            }
        }
        cx.notify();
    }

    /// 窗口重新激活时拉取另一版应用可能刚写入的共享模型偏好。
    pub fn refresh_shared_preferences(&mut self, cx: &mut Context<Self>) {
        let shared = crate::settings::store::load_shared_preferences(&self.dirs);
        self.default_model = shared.default_model.clone();
        self.default_thinking = normalize_thinking_setting(&shared.default_thinking);
        if self.active_id.is_none() {
            let resolved = if shared.active_selector.trim().is_empty() {
                self.default_model.clone()
            } else {
                shared.active_selector.trim().to_owned()
            };
            self.selected_model = if resolved.is_empty() {
                "默认模型".into()
            } else {
                resolved
            };
            let requested = shared
                .model_profiles
                .get(&self.selected_model)
                .and_then(|profile| profile.thinking_level.as_deref())
                .unwrap_or(&self.default_thinking);
            self.thinking = self.normalize_thinking_for(&self.selected_model, requested);
        }
        cx.notify();
    }

    /// 字号作用域判定：鼠标悬停在终端坞 → 终端；悬停在会话消息流 → 会话；其余 → 应用。
    ///
    /// 两个 hover 标记独立维护：「从会话区移到终端坞」时两个 hover 回调的触发顺序
    /// 不确定，只看标记能避免结果随顺序抖动。
    pub fn resolve_font_size_target(&self) -> crate::font_size::FontSizeTarget {
        let (session, terminal) = self.font_size_hover;
        if terminal {
            crate::font_size::FontSizeTarget::Terminal
        } else if session {
            crate::font_size::FontSizeTarget::Session
        } else {
            crate::font_size::FontSizeTarget::App
        }
    }

    /// 字号快捷键：按当前作用域（应用 / 终端 / 会话）调整字号，并持久化到 settings.json。
    ///
    /// `delta` 为像素步进（正数放大、负数缩小）；`reset` 为真时回到该作用域的默认值。
    pub fn adjust_font_size(
        &mut self,
        target: crate::font_size::FontSizeTarget,
        delta: f32,
        reset: bool,
        cx: &mut Context<Self>,
    ) {
        use crate::font_size::FontSizeTarget;
        let mut values = match self.settings.as_ref() {
            Some(settings) => settings.read(cx).values.clone(),
            None => crate::settings::store::load(&self.dirs).unwrap_or_default(),
        };
        let (message, _px) = match target {
            FontSizeTarget::App => {
                let scale = if reset {
                    crate::font_size::reset_app_scale()
                } else {
                    crate::font_size::step_app_scale(values.font_size_scale, delta)
                };
                values.font_size_scale = scale;
                my_gpui_kit::set_font_size_scale(cx, scale);
                (
                    format!(
                        "界面字号已调整为 {}px",
                        crate::font_size::app_scale_to_px(scale)
                    ),
                    crate::font_size::app_scale_to_px(scale),
                )
            }
            FontSizeTarget::Terminal => {
                let size = if reset {
                    crate::font_size::reset_terminal_size()
                } else {
                    crate::font_size::step_terminal_size(values.terminal_font_size, delta)
                };
                values.terminal_font_size = size;
                (format!("终端字号已调整为 {size}px"), size)
            }
            FontSizeTarget::Session => {
                let size = if reset {
                    crate::font_size::reset_session_size()
                } else {
                    crate::font_size::step_session_size(values.session_font_size, delta)
                };
                values.session_font_size = size;
                self.session_font_size = size;
                (format!("会话字号已调整为 {size}px"), size)
            }
        };
        // 持久化：有设置中心实体时走它的保存链路（会同步 apply_kit），否则直接落盘。
        if let Some(settings) = &self.settings {
            settings.update(cx, |settings, cx| {
                settings.set_font_values(
                    values.font_size_scale,
                    values.terminal_font_size,
                    values.session_font_size,
                    cx,
                );
            });
        } else if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
            log::warn!("保存字号失败：{error}");
        }
        my_gpui_kit::services::toast_info(cx, message);
        cx.notify();
    }

    /// 预置提示词「自动发送」开关：即时生效并持久化到 settings.json。
    pub fn toggle_auto_send_prompt(&mut self, cx: &mut Context<Self>) {
        let next = !self.auto_send_prompt;
        self.auto_send_prompt = next;
        if let Some(settings) = &self.settings {
            settings.update(cx, |settings, cx| {
                settings.on_event(
                    crate::settings::state::SettingsEvent::SetBool(
                        "chat.autoSendPrompt".into(),
                        next,
                    ),
                    cx,
                );
            });
        } else if let Ok(mut values) = crate::settings::store::load(&self.dirs) {
            values.auto_send_prompt = next;
            if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
                log::warn!("保存自动发送开关失败：{error}");
            }
        }
        cx.notify();
    }

    pub fn stop_ask_timeout(&mut self, request_id: &str) {
        let Some(timer) = self.ask_timeouts.get(request_id) else {
            return;
        };
        if !timer.eligible || timer.stopped() || timer.auto_submitted() {
            return;
        }
        let Some(approval) = self
            .approvals
            .iter()
            .find(|approval| approval_id(approval) == request_id)
        else {
            return;
        };
        let (questions, _) = parse_ask_questions(approval.request.get("questions"));
        let matches = self
            .ask_drafts
            .get(request_id)
            .is_some_and(|controls| ask_drafts_match_recommendation(&questions, controls));
        if !matches {
            if let Some(timer) = self.ask_timeouts.get_mut(request_id) {
                timer.stop_for_edit();
            }
        }
    }

    pub fn stop_ask_timeout_by_user(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if let Some(timer) = self.ask_timeouts.get_mut(request_id) {
            timer.stop_by_user();
        }
        cx.notify();
    }

    fn ask_timeout_view(&self, request_id: &str) -> (Duration, bool, bool, bool, bool) {
        self.ask_timeouts.get(request_id).map_or(
            (Duration::ZERO, false, false, false, false),
            |timer| {
                (
                    timer.remaining(),
                    timer.blocked(),
                    timer.stopped(),
                    timer.running(),
                    timer.auto_submitted(),
                )
            },
        )
    }

    pub fn tick_ask_timeouts(&mut self, cx: &mut Context<Self>) -> bool {
        self.ask_timeouts.retain(|request_id, _| {
            self.approvals
                .iter()
                .any(|approval| approval_id(approval) == *request_id)
        });
        self.ask_drafts.retain(|request_id, _| {
            self.approvals
                .iter()
                .any(|approval| approval_id(approval) == *request_id)
        });
        self.ask_pages.retain(|request_id, _| {
            self.approvals
                .iter()
                .any(|approval| approval_id(approval) == *request_id)
        });

        let active_requests: std::collections::HashSet<_> =
            self.approvals.iter().map(approval_id).collect();
        self.pending_ask_clears
            .retain(|(request_id, _)| active_requests.contains(request_id));
        let due: Vec<_> = self
            .ask_timeouts
            .iter_mut()
            .filter_map(|(request_id, timer)| {
                timer.tick();
                timer
                    .take_submission()
                    .map(|fields| (request_id.clone(), fields))
            })
            .collect();
        let mut changed = self.ask_timeouts.values().any(|timer| timer.running());
        for (request_id, fields) in due {
            if let Some(approval) = self
                .approvals
                .iter()
                .find(|approval| approval_id(approval) == request_id)
            {
                let task_id = approval.task_id.clone();
                self.respond_approval(task_id, request_id, fields);
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
        changed
    }

    /// 丢弃一条待确认请求在界面侧的队列与附属状态（应答/引擎取消共用），不触发回发。
    fn forget_approval(&mut self, task_id: &str, request_id: &str) {
        self.cross_session_awaiting_edges
            .retain(|(tab, req, _)| !(tab == task_id && req == request_id));
        self.ask_timeouts.remove(request_id);
        self.ask_drafts.remove(request_id);
        self.ask_pages.remove(request_id);
        self.pending_ask_clears.retain(|(id, _)| id != request_id);
        self.dialog_cursor.retain(|(key, _), _| key.as_str() != request_id);
        self.approvals.retain(|approval| {
            approval.task_id != task_id || approval_id(approval) != request_id
        });
    }

    pub fn respond_approval(
        &mut self,
        task_id: String,
        request_id: String,
        fields: serde_json::Value,
    ) {
        // 引擎 plan mode 审批弹窗选「按计划执行」：引擎已自行退出 plan，这里恢复客户端原档位。
        let plan_approved = self
            .approvals
            .iter()
            .find(|approval| approval_id(approval) == request_id)
            .is_some_and(|approval| {
                crate::ui_request::is_plan_approval_request(&approval.request)
                    && fields
                        .get("value")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(crate::ui_request::is_plan_approve_choice)
            });
        if plan_approved {
            self.leave_plan_mode(&task_id, false);
        }
        self.forget_approval(&task_id, &request_id);
        self.actor.send(Command::RespondUi {
            task_id,
            request_id,
            fields,
        });
    }

    fn mode_for(&self, id: &str) -> &str {
        self.session_modes
            .get(id)
            .map(String::as_str)
            .unwrap_or(&self.default_mode)
    }

    pub fn mode_label(&self) -> &str {
        match &self.active_id {
            Some(id) => default_mode_label(mode_code(self.mode_for(id))),
            None => default_mode_label(mode_code(&self.default_mode)),
        }
    }

    pub fn set_mode(&mut self, mode: String, cx: &mut Context<Self>) {
        self.mode = mode.clone();
        match &self.active_id {
            Some(task_id) => {
                if let Some(overlay) = approval_mode(&mode) {
                    self.plan_prev_modes.remove(task_id);
                    let code: String = mode_code(&mode).into();
                    let previous = self
                        .session_modes
                        .insert(task_id.clone(), code.clone());
                    self.actor.send(Command::SetMode {
                        task_id: task_id.clone(),
                        mode: overlay.into(),
                    });
                    let next_is_plan = code == "plan";
                    let prev_is_plan = previous
                        .as_deref()
                        .is_some_and(|value| mode_code(value) == "plan");
                    if next_is_plan != prev_is_plan {
                        self.sync_engine_plan_mode(task_id, next_is_plan);
                    }
                }
            }
            // 欢迎态没有会话可挂模式：选中的模式就是新会话的默认模式。
            None => self.default_mode = mode_code(&mode).into(),
        }
        cx.notify();
    }

    /// 引擎是否支持 `/plan`（19.8.3+）：支持时「规划」档即引擎 plan mode。
    fn engine_plan_supported(&self) -> bool {
        omp_core::omp_env::plan_mode_supported(self.status.omp_version.as_str())
    }

    /// 档位与引擎 plan mode 联动：进规划档发 `/plan on`，离开发 `/plan off`；旧引擎静默跳过。
    fn sync_engine_plan_mode(&self, task_id: &str, enabled: bool) {
        if self.engine_plan_supported() {
            self.actor.send(Command::SetPlanMode {
                task_id: task_id.to_string(),
                enabled,
            });
        }
    }

    /// 结束规划档：恢复自动进入前记录的档位（手动停在规划档则回到编辑），
    /// 并同步审批 overlay 与引擎 plan mode。`send_engine_off` 为 false 表示引擎已自行退出。
    fn leave_plan_mode(&mut self, task_id: &str, send_engine_off: bool) -> bool {
        let recorded = self.plan_prev_modes.remove(task_id);
        let previous = match recorded {
            Some(value) => Some(value),
            None if mode_code(self.mode_for(task_id)) == "plan" => Some("edit".to_string()),
            None => None,
        };
        let Some(previous) = previous else {
            return false;
        };
        let label = default_mode_label(mode_code(&previous));
        self.session_modes
            .insert(task_id.to_string(), mode_code(&previous).into());
        if self.active_id.as_deref() == Some(task_id) {
            self.mode = label.to_string();
        }
        if let Some(overlay) = approval_mode(label) {
            self.actor.send(Command::SetMode {
                task_id: task_id.to_string(),
                mode: overlay.into(),
            });
        }
        if send_engine_off {
            self.sync_engine_plan_mode(task_id, false);
        }
        true
    }

    /// prompt 历史按 tab 隔离：会话态用会话 id，欢迎态用 `welcome:<cwd>`。
    fn history_key(&self) -> String {
        self.active_id
            .clone()
            .or_else(|| {
                self.active_cwd
                    .as_ref()
                    .map(|cwd| format!("welcome:{cwd}"))
            })
            .unwrap_or_default()
    }

    /// ↑/↓ 召回历史（-1 更旧 / 1 更新）；返回 true 表示输入框内容已被改写。
    pub fn history_step(&mut self, direction: i32, cx: &mut Context<Self>) -> bool {
        let key = self.history_key();
        if key.is_empty() {
            return false;
        }
        let draft = self.draft_text();
        let limit = crate::settings::store::load(&self.dirs)
            .map(|values| values.recycle_prompt_history_limit as usize)
            .unwrap_or(50);
        match self.prompt_history.step(&key, direction, &draft, limit) {
            Some(text) => {
                self.set_draft(text, cx);
                true
            }
            None => false,
        }
    }

    fn history_limit(&self) -> usize {
        crate::settings::store::load(&self.dirs)
            .map(|values| values.recycle_prompt_history_limit as usize)
            .unwrap_or(50)
    }

    /// Ctrl+↑ 打开的 prompt 历史选择器（新→旧，按设置上限截断）。
    pub fn open_history_picker(&mut self, cx: &mut Context<Self>) {
        let entries = self
            .prompt_history
            .options(&self.history_key(), self.history_limit());
        if entries.is_empty() {
            return;
        }
        self.history_picker = Some(0);
        cx.notify();
    }

    pub fn history_picker_entries(&self) -> Vec<String> {
        self.prompt_history
            .options(&self.history_key(), self.history_limit())
    }

    pub fn move_history_picker(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(current) = self.history_picker else {
            return;
        };
        let len = self.history_picker_entries().len();
        let mut next = current;
        crate::welcome_state::move_selection(&mut next, len, delta);
        self.history_picker = Some(next);
        cx.notify();
    }

    pub fn close_history_picker(&mut self, cx: &mut Context<Self>) {
        if self.history_picker.take().is_some() {
            cx.notify();
        }
    }

    /// 历史选择器选中：写回草稿并退出历史游标（对齐 Tauri `applyHistoryPick`）。
    pub fn apply_history_pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let entries = self.history_picker_entries();
        let Some(text) = entries.get(index).cloned() else {
            self.close_history_picker(cx);
            return;
        };
        self.history_picker = None;
        self.prompt_history.reset_cursor(&self.history_key());
        self.set_draft(text, cx);
    }

    fn active_turn_live(&self) -> bool {
        self.active_id
            .as_ref()
            .is_some_and(|id| self.is_session_busy(id))
    }

    /// 运行胶囊是否可见：回合运行中或结束后 5s 粘性窗口内。
    pub fn live_turn_active(&self, now_ms: i64) -> bool {
        self.active_id.is_some() && (self.active_turn_live() || self.turn_hold.active(now_ms))
    }

    /// 运行中时每秒重绘一次，让胶囊耗时走动；回合结束自动退出。
    fn ensure_turn_tick(&mut self, cx: &mut Context<Self>) {
        if self.turn_tick_active {
            return;
        }
        self.turn_tick_active = true;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1000))
                    .await;
                let Some(alive) = weak
                    .update(cx, |wb, cx| {
                        let now = now_unix_ms();
                        wb.turn_hold.update(wb.active_turn_live(), now);
                        let active = wb.live_turn_active(now);
                        if !active {
                            wb.turn_tick_active = false;
                        }
                        cx.notify();
                        active
                    })
                    .ok()
                else {
                    break;
                };
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// 输入框禁用态（优化中/无目标）；已退出会话暂未建模，见迁移台账。
    pub fn composer_disabled(&self) -> bool {
        crate::welcome_state::composer_input_disabled(
            self.active_id.is_some() || self.active_cwd.is_some(),
            false,
            self.optimizing.is_some(),
        )
    }

    /// 发送键（禁用, 加载中）。
    pub fn send_button_state(&self) -> (bool, bool) {
        let draft = self.draft_text();
        crate::welcome_state::send_button_state(
            &draft,
            self.active_id.is_some() || self.active_cwd.is_some(),
            self.optimizing.is_some(),
            self.sending,
        )
    }

    /// 当前输入框里的草稿文本（欢迎态按项目、会话态按会话 id）。
    pub fn draft_text(&self) -> String {
        if let Some(id) = &self.active_id {
            return self.drafts.get(id).cloned().unwrap_or_default();
        }
        match &self.active_cwd {
            Some(cwd) => self
                .drafts
                .get(&format!("welcome:{cwd}"))
                .cloned()
                .unwrap_or_default(),
            None => String::new(),
        }
    }

    pub fn set_draft(&mut self, text: String, cx: &mut Context<Self>) {
        self.pending_draft = Some(text.clone());
        if let Some(id) = &self.active_id {
            self.drafts.insert(id.clone(), text);
        } else if let Some(cwd) = &self.active_cwd {
            self.drafts.insert(format!("welcome:{cwd}"), text);
        }
        self.record_welcome_draft();
        cx.notify();
    }

    /// 计划卡「确认执行」：写入输入框并走正常发送链路。
    pub fn confirm_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task_id) = self.active_id.clone() {
            self.leave_plan_mode(&task_id, true);
        }
        self.send_text("按计划执行", window, cx);
    }

    pub fn send_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = &self.composer {
            let text = text.to_owned();
            composer.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        self.send(cx);
    }

    /// 计划卡「调整建议」：预填前缀并聚焦输入框。
    pub fn focus_draft(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_draft(prefix.to_owned(), cx);
        if let Some(composer) = &self.composer {
            let handle = composer.read(cx).focus_handle(cx);
            handle.focus(window, cx);
        }
        cx.notify();
    }

    /// 计划分段批注：给某一块加一条批注条目（已存在不覆盖）。
    pub fn add_plan_note(
        &mut self,
        session: &str,
        plan_id: &str,
        block: usize,
        excerpt: &str,
        cx: &mut Context<Self>,
    ) {
        self.session_ui.mutate(session, |state| {
            let mut draft = state.plan_notes.get(plan_id).cloned().unwrap_or_default();
            if draft.blocks.contains_key(&block) {
                return;
            }
            draft.blocks.insert(
                block,
                omp_core::plan_annotations::PlanBlockNote {
                    block,
                    excerpt: excerpt.to_owned(),
                    note: String::new(),
                },
            );
            omp_core::plan_annotations::write_plan_notes(&mut state.plan_notes, plan_id, Some(draft));
        });
        cx.notify();
    }

    /// 更新某条块批注的正文；草稿或条目不存在时忽略（不复活已删条目）。
    pub fn set_plan_note_text(
        &mut self,
        session: &str,
        plan_id: &str,
        block: usize,
        note: String,
        cx: &mut Context<Self>,
    ) {
        self.session_ui.mutate(session, |state| {
            if let Some(draft) = state.plan_notes.get_mut(plan_id) {
                if let Some(entry) = draft.blocks.get_mut(&block) {
                    entry.note = note;
                }
            }
        });
        cx.notify();
    }

    /// 更新整份计划的全局意见。
    pub fn set_plan_global_note(
        &mut self,
        session: &str,
        plan_id: &str,
        note: String,
        cx: &mut Context<Self>,
    ) {
        self.session_ui.mutate(session, |state| {
            let mut draft = state.plan_notes.get(plan_id).cloned().unwrap_or_default();
            draft.global = note;
            omp_core::plan_annotations::write_plan_notes(&mut state.plan_notes, plan_id, Some(draft));
        });
        cx.notify();
    }

    /// 删除一条块批注。
    pub fn remove_plan_note(
        &mut self,
        session: &str,
        plan_id: &str,
        block: usize,
        cx: &mut Context<Self>,
    ) {
        self.session_ui.mutate(session, |state| {
            let Some(mut draft) = state.plan_notes.get(plan_id).cloned() else {
                return;
            };
            draft.blocks.remove(&block);
            omp_core::plan_annotations::write_plan_notes(&mut state.plan_notes, plan_id, Some(draft));
        });
        cx.notify();
    }

    /// 清空一份计划的全部批注草稿。
    pub fn clear_plan_notes(&mut self, session: &str, plan_id: &str, cx: &mut Context<Self>) {
        self.session_ui.mutate(session, |state| {
            state.plan_notes.remove(plan_id);
        });
        cx.notify();
    }

    /// 计划卡「按批注修订」：拼反馈正文发回模型，成功后清空草稿。
    pub fn send_plan_annotations(&mut self, session: &str, plan_id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self
            .session_ui
            .peek(session)
            .and_then(|state| state.plan_notes.get(plan_id))
            .cloned()
        else {
            return;
        };
        let notes: Vec<omp_core::plan_annotations::PlanBlockNote> =
            draft.blocks.values().cloned().collect();
        let feedback = omp_core::plan_annotations::build_plan_feedback(&notes, &draft.global);
        if feedback.is_empty() || self.active_cwd.is_none() {
            return;
        }
        // 批注反馈不携带输入框里尚未发送的附件与图片，发送后原样恢复。
        let attachments = std::mem::take(&mut self.attachments);
        let images = std::mem::take(&mut self.images);
        self.submit_message(feedback, false, cx);
        self.attachments = attachments;
        self.images = images;
        self.session_ui.mutate(session, |state| {
            state.plan_notes.remove(plan_id);
        });
        my_gpui_kit::services::toast_success(cx, "批注已发出，等模型出新一版计划");
        cx.notify();
    }

    pub fn add_images(&mut self, images: Vec<(String, String)>, cx: &mut Context<Self>) {
        if images.is_empty() {
            return;
        }
        self.images.extend(images);
        cx.notify();
    }

    pub fn add_attachments(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            let image = matches!(
                path.extension().and_then(|value| value.to_str()),
                Some("png" | "jpg" | "jpeg" | "gif" | "webp")
            );
            if image {
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                let name = path
                    .file_name()
                    .map(|value| value.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.images.push((
                    name,
                    base64::engine::general_purpose::STANDARD.encode(bytes),
                ));
            } else if !self.attachments.contains(&path) {
                self.attachments.push(path);
            }
        }
        self.record_welcome_draft();
        self.persist_welcome_drafts();
        cx.notify();
    }

    pub fn optimize_draft(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.composer else { return };
        let original = input.read(cx).value().to_string();
        if original.trim().is_empty()
            || original.trim_start().starts_with('/')
            || self.optimizing.is_some()
        {
            return;
        }
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        self.optimizing = Some(cancel);
        let dirs = self.dirs.clone();
        let cwd = self.active_cwd.clone().unwrap_or_default();
        let model = self.selected_model.clone();
        let weak = cx.weak_entity();
        let instruction = format!("请优化下面的任务提示词。保留原语言、目标、约束和技术细节，不执行任务，只返回优化后的提示词正文：\n\n{original}");
        cx.spawn(async move |_, cx| {
            let dirs = dirs.clone();
            let cwd = cwd.clone();
            let model = model.clone();
            let instruction = instruction.clone();
            let result = blocking_task(cx, move || {
                crate::oneshot::ask_cancellable(&dirs, &cwd, &model, &instruction, worker_cancel)
            })
            .await;
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |this, cx| {
                    this.optimizing = None;
                    match result {
                        Ok(text) => {
                            this.original_prompt = Some(original);
                            this.pending_draft = Some(text);
                        }
                        Err(error) => {
                            this.original_prompt = None;
                            if !error.contains("已取消") {
                                this.error = Some(error);
                            }
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub fn export_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.active_session().cloned() else {
            return;
        };
        let file = std::path::PathBuf::from(&session.file);
        if !file.is_file() {
            self.error = Some("会话文件不存在，无法导出".into());
            cx.notify();
            return;
        }
        let weak = cx.weak_entity();
        my_gpui_kit::ext::file_dialog::save_file(
            window,
            cx,
            my_gpui_kit::ext::SaveFileOptions::new()
                .suggested_name(format!("{}.jsonl", session.id))
                .prompt("导出会话"),
            move |path, _, cx| {
                if let (my_gpui_kit::ext::FileDialogOutcome::Picked(path), Some(entity)) = (path, weak.upgrade()) {
                    let result = std::fs::copy(&file, &path)
                        .map(|_| ())
                        .map_err(|error| error.to_string());
                    entity.update(cx, |this, cx| {
                        this.error = result.err();
                        cx.notify();
                    });
                }
            },
        );
    }

    pub fn share_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.active_session().cloned() else {
            return;
        };
        let weak = cx.weak_entity();
        my_gpui_kit::ext::file_dialog::save_file(
            window,
            cx,
            my_gpui_kit::ext::SaveFileOptions::new()
                .suggested_name(format!("{}-shared.jsonl", session.id))
                .prompt("导出可分享的会话副本"),
            move |path, _, cx| {
                if let (my_gpui_kit::ext::FileDialogOutcome::Picked(path), Some(entity)) = (path, weak.upgrade()) {
                    let source = std::path::PathBuf::from(&session.file);
                    let result = std::fs::read(&source)
                        .and_then(|bytes| std::fs::write(&path, bytes).map_err(Into::into));
                    entity.update(cx, |this, cx| {
                        this.error = result
                            .as_ref()
                            .err()
                            .map(|error: &std::io::Error| error.to_string());
                        cx.notify();
                    });
                }
            },
        );
    }

    /// 临时 id 与真实 id 在审批/计划查询中使用同一身份。
    pub(crate) fn resolve_session_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.session_id_aliases
            .get(id)
            .map(String::as_str)
            .unwrap_or(id)
    }

    /// 临时 tab id → 真实会话 id（占用面板按临时键记账，标签查询要跟着映射）。
    pub(crate) fn session_id_aliases(&self) -> &HashMap<String, String> {
        &self.session_id_aliases
    }

    /// 返回（待确认计划锚点, 确认请求锚点）；按 transcript revision + live 缓存。
    fn scan_pending(&self, id: &str) -> Option<(Option<String>, Option<String>)> {
        let transcript = self.transcripts.get(id)?;
        let live = transcript.busy || transcript.awaiting_response || transcript.retrying;
        let last = transcript.messages.last();
        let last_id = last.map(|message| message.id.clone()).unwrap_or_default();
        let last_text_len = last.map(|message| message.text.len()).unwrap_or(0);
        let mut cache = self.plan_scan_cache.borrow_mut();
        if let Some(entry) = cache.get(id) {
            if entry.revision == transcript.revision
                && entry.live == live
                && entry.len == transcript.messages.len()
                && entry.last_id == last_id
                && entry.last_text_len == last_text_len
            {
                return Some((entry.anchor.clone(), entry.confirmation.clone()));
            }
        }
        let anchor = omp_core::plan_detect::pending_plan(&transcript.messages, live)
            .map(|plan| plan.anchor_id);
        let confirmation = omp_core::plan_detect::pending_confirmation(&transcript.messages, live);
        if cache.len() >= 256 && !cache.contains_key(id) {
            cache.clear();
        }
        cache.insert(
            id.to_owned(),
            PlanScanEntry {
                revision: transcript.revision,
                live,
                len: transcript.messages.len(),
                last_id,
                last_text_len,
                anchor: anchor.clone(),
                confirmation: confirmation.clone(),
            },
        );
        Some((anchor, confirmation))
    }

    /// 审批一小时内的提醒不受运行态门控；过期仅隐藏，仍保留审批供用户应答。
    pub fn is_awaiting_input(&self, task_id: &str, now_ms: i64) -> bool {
        let id = self.resolve_session_id(task_id);
        if self.approvals.iter().any(|approval| {
            self.resolve_session_id(&approval.task_id) == id
                && now_ms.saturating_sub(approval.received_at_ms) < 60 * 60_000
        }) {
            return true;
        }
        if self.is_session_busy(id) {
            return false;
        }
        let Some((plan, confirmation)) = self.scan_pending(id) else {
            return false;
        };
        [plan, confirmation].into_iter().flatten().any(|anchor| {
            !self
                .viewed_plans
                .get(id)
                .is_some_and(|viewed| viewed.contains(&anchor))
        })
    }

    fn mark_current_plan_viewed(&mut self, id: &str) {
        let Some((plan, confirmation)) = self.scan_pending(id) else {
            return;
        };
        let anchors: Vec<String> = [plan, confirmation].into_iter().flatten().collect();
        if anchors.is_empty() {
            return;
        }
        self.viewed_plans
            .entry(id.to_owned())
            .or_default()
            .extend(anchors.iter().cloned());
        self.cross_session_awaiting_edges
            .retain(|(tab, request_id, method)| {
                !(tab == id && method == "plan" && anchors.contains(request_id))
            });
    }

    /// 跨项目会话必须同时有真实绑定和存活进程；绝不退回新建普通会话。
    pub fn open_cross_session(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        // 进程与 cross_sessions 以跨项目 tab 键（cross-N）登记；resolve_session_id 会把它映射成
        // 真实会话 id，所以存活判断同时接受原始键与解析后的 id。
        let resolved = self.resolve_session_id(tab_id).to_owned();
        let live = {
            let processes = omp_core::agent::shared_registry().processes();
            // apply_session_created 会把 cross_sessions 的键从 cross-N 迁到真实 id，
            // 但进程表始终以 cross-N 为键：成员判断与进程判断必须分开做，再靠别名桥接。
            let is_cross =
                self.cross_sessions.contains(tab_id) || self.cross_sessions.contains(&resolved);
            let has_process = processes.contains_key(tab_id)
                || processes.contains_key(&resolved)
                || self
                    .session_id_aliases
                    .iter()
                    .any(|(alias, real)| real == &resolved && processes.contains_key(alias));
            is_cross && has_process
        };
        if !live {
            my_gpui_kit::services::toast_warning(cx, "该跨项目会话已退出或不可用，无法打开");
            return;
        }
        let tab_id = resolved;
        if let Some(session) = self
            .sessions
            .iter()
            .find(|session| session.id == tab_id)
            .cloned()
        {
            self.open_session(&session, cx);
        } else {
            self.error = Some(format!("找不到跨项目会话 {tab_id}"));
            cx.notify();
        }
    }

    pub fn is_session_busy(&self, id: &str) -> bool {
        self.running.get(id).copied().unwrap_or(false)
            || self
                .transcripts
                .get(id)
                .is_some_and(|transcript| transcript.busy || transcript.awaiting_response)
            || self
                .sent_prompts
                .get(id)
                .is_some_and(|pending| !pending.is_empty())
    }

    /// 当前会话是否运行中（决定发送键显示停止按钮）。
    pub fn active_busy(&self) -> bool {
        self.active_id
            .as_deref()
            .is_some_and(|id| self.is_session_busy(id))
    }

    /// 任意会话在流式输出/等回包：应用层据此加快轮询，让增量帧及时落到界面。
    pub fn streaming_active(&self) -> bool {
        self.running.values().any(|busy| *busy)
            || self.transcripts.values().any(|transcript| {
                transcript.busy || transcript.awaiting_response || transcript.retrying
            })
            || self.sent_prompts.values().any(|pending| !pending.is_empty())
    }

    pub fn compose_prompt(&self, message: &str) -> String {
        let attachments: Vec<String> = self
            .attachments
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        self.compose_prompt_with(message, &attachments)
    }

    /// 按给定附件路径拼最终提示词（队列条目编辑后重新拼装用）。
    pub fn compose_prompt_with(&self, message: &str, attachments: &[String]) -> String {
        let mode = self.mode_label();
        let mut prompt = plan_prompt(&mode, self.smart_plan_enabled, self.engine_plan_supported(), message);
        if !attachments.is_empty() {
            prompt.push_str("\n\n附件：\n");
            for path in attachments {
                prompt.push_str(&format!("{path}\n"));
            }
        }
        prompt
    }

    fn collect_prompt_images(&self) -> Vec<crate::session_actor::PromptImage> {
        prompt_images_from(&self.images)
    }

    fn clear_input_state(&mut self) {
        self.images.clear();
        self.attachments.clear();
        self.original_prompt = None;
        self.lean = false;
        self.pending_clear = true;
    }

    /// 欢迎页已发出的输入不再保留：清掉内存与落盘草稿，避免下次进入同一项目的新建会话时回填。
    fn clear_project_welcome_draft(&mut self, cwd: &str) {
        self.drafts.remove(&format!("welcome:{cwd}"));
        if let Some(draft) = self.saved_drafts.projects.get_mut(cwd) {
            draft.text.clear();
            draft.attachments.clear();
        }
        self.persist_welcome_drafts();
    }

    pub(crate) fn enqueue_prompt(
        &mut self,
        id: &str,
        raw: String,
        message: String,
        images: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let queue_id = self.next_queue_id;
        self.next_queue_id += 1;
        let attachments = self
            .attachments
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        self.queues
            .entry(id.to_owned())
            .or_default()
            .push(QueuedPrompt {
                id: queue_id,
                raw,
                message,
                images,
                attachments,
                lean: self.lean,
            });
        self.queue_revision = self.queue_revision.wrapping_add(1);
        my_gpui_kit::services::toast_info(cx, "已加入待提交队列");
    }

    pub fn bump_queue_revision(&mut self) {
        self.queue_revision = self.queue_revision.wrapping_add(1);
    }

    /// 会话页「只看对话」：隐藏工具卡行，状态按会话记在 `SessionUiRegistry`。
    pub fn toggle_prose_only(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_id.clone() else {
            return;
        };
        self.session_ui.mutate(&id, |state| {
            state.prose_only = !state.prose_only;
        });
        cx.notify();
    }

    /// 悬浮工具「历史问题」：关着时广播打开事件（对话框重置缓存并重新拉取），开着时直接收起。
    pub fn toggle_question_history(&mut self, cx: &mut Context<Self>) {
        if self.history_open {
            self.history_open = false;
            cx.notify();
        } else {
            cx.emit(UiEvent::OpenQuestionHistory);
        }
    }

    /// 悬浮工具「侧问」：关着时广播打开事件，开着时直接收起。
    pub fn toggle_btw(&mut self, cx: &mut Context<Self>) {
        if self.btw_open {
            self.btw_open = false;
            cx.notify();
        } else {
            cx.emit(UiEvent::OpenBtw);
        }
    }

    /// 乐观切换并下发 set_auto_compaction；只有最新一次请求失败才回滚并提示（Tauri toggleEngineCompaction）。
    pub fn set_auto_compaction(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let previous = self.auto_compaction;
        self.auto_compaction = enabled;
        if let Some(task_id) = self.active_id.clone() {
            self.auto_compaction_request += 1;
            let request = self.auto_compaction_request;
            self.auto_compaction_pending = Some((request, previous));
            self.actor.send(Command::Rpc {
                task_id,
                command: "set_auto_compaction".into(),
                params: serde_json::json!({ "enabled": enabled }),
                tag: format!("auto-compaction:{request}"),
            });
        }
        cx.notify();
    }

    /// 清空上下文是否可用：本机、非精简模式、有活动会话、omp ≥ 19.4.1（Tauri clearContextSupported）。
    pub fn clear_context_supported(&self) -> bool {
        let lean = self.active_session().map_or(self.lean, |session| session.lean);
        self.active_id.is_some()
            && !lean
            && !self.is_remote_active()
            && crate::session_panels::clear_context_version_ok(&self.status.omp_version)
    }

    /// 清空上下文先交给父级确认框；回合进行中不允许。
    pub fn request_clear_context(&mut self, cx: &mut Context<Self>) {
        if !self.clear_context_supported() {
            return;
        }
        if self.active_id.as_deref().is_some_and(|id| self.is_session_busy(id)) {
            my_gpui_kit::services::toast_warning(cx, "当前会话正在运行，无法清空上下文");
            return;
        }
        self.clear_context_confirm = true;
        cx.notify();
    }

    pub fn cancel_clear_context(&mut self, cx: &mut Context<Self>) {
        self.clear_context_confirm = false;
        cx.notify();
    }

    pub fn confirm_clear_context(&mut self, cx: &mut Context<Self>) {
        self.clear_context_confirm = false;
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        self.clear_context_busy = true;
        self.actor.send(Command::Rpc {
            task_id,
            command: "clear_context".into(),
            params: serde_json::json!({}),
            tag: "clear-context".into(),
        });
        cx.notify();
    }

    /// 切换 omp 模型预设：透传 `/modelpreset switch <name>`。
    pub fn apply_model_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.submit_text(&format!("/modelpreset switch {name}"), cx);
        self.schedule_context_refresh(cx);
    }

    /// 斜杠命令（/modelpreset）不改实时帧推送状态：稍后补一次 get_state 回填。
    fn schedule_context_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(700))
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.refresh_context_sources(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 当前活动会话的模型预设（`get_state.modelPresets`）：(预设名, 当前生效预设)。
    pub fn active_model_presets(&self) -> (Vec<String>, Option<String>) {
        self.active_id
            .as_ref()
            .and_then(|id| self.transcripts.get(id))
            .and_then(|transcript| transcript.model_presets.as_ref())
            .map(|presets| (presets.names.clone(), presets.active.clone()))
            .unwrap_or_default()
    }

    /// 当前会话是否上报过 `get_state.modelPresets`（omp ≥ 19.9.0 才有预设管理）。
    pub fn model_presets_supported(&self) -> bool {
        self.active_id
            .as_ref()
            .and_then(|id| self.transcripts.get(id))
            .is_some_and(|transcript| transcript.model_presets.is_some())
    }

    /// 保存当前模型配置为预设：透传 `/modelpreset save <name>`。
    pub fn save_model_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.submit_text(&format!("/modelpreset save {name}"), cx);
        self.schedule_context_refresh(cx);
    }

    /// 删除模型预设：透传 `/modelpreset delete <name>`。
    pub fn delete_model_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.submit_text(&format!("/modelpreset delete {name}"), cx);
        self.schedule_context_refresh(cx);
    }

    /// 用 `omp --restore <会话文件>` 恢复当前会话上次中断的轮次与子代理。
    pub fn restore_active_session(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active_session().cloned() else {
            my_gpui_kit::services::toast_warning(cx, "当前没有可恢复的会话");
            return;
        };
        if self.running.get(&session.id).copied().unwrap_or(false)
            || self.is_session_busy(&session.id)
        {
            my_gpui_kit::services::toast_warning(cx, "会话正在运行中，无法恢复；请先停止本轮");
            return;
        }
        let target = if session.file.trim().is_empty() {
            session.id.clone()
        } else {
            session.file.clone()
        };
        if self.is_session_live(&session.id) {
            self.actor.send(Command::Shutdown {
                task_id: session.id.clone(),
            });
        }
        self.starting_sessions.insert(session.id.clone());
        let approval = approval_mode(self.mode_label()).map(str::to_owned);
        let open_model = self.session_selected_models.get(&session.id).cloned();
        self.actor.send(Command::Open {
            task_id: session.id.clone(),
            cwd: session.cwd.clone(),
            resume: target,
            restore: true,
            approval_mode: approval,
            run_id: None,
            lean: session.lean,
            model: open_model,
            resume_model: (!session.model.trim().is_empty()).then(|| session.model.clone()),
        });
        my_gpui_kit::services::toast_info(cx, "正在恢复上次中断的会话…");
        cx.notify();
    }

    /// 按用户消息文本匹配 `get_branch_messages` 的 entryId：先归一化文本，同文本按出现顺序对应。
    pub fn branch_entry_for_text(&self, task_id: &str, text: &str) -> Option<String> {
        let target = normalize_prompt_text(text);
        if target.is_empty() {
            return None;
        }
        let entries = self.branch_messages.get(task_id)?;
        let mut ordinal = 0usize;
        for (entry_id, candidate) in entries {
            if normalize_prompt_text(candidate) == target {
                if ordinal == 0 {
                    return Some(entry_id.clone());
                }
                ordinal -= 1;
            }
        }
        None
    }

    /// 拉取可分支的用户消息列表，作为用户消息 → tree entryId 的映射来源。
    pub fn request_branch_messages(&mut self, task_id: &str) {
        self.actor.send(Command::Rpc {
            task_id: task_id.to_string(),
            command: "get_branch_messages".into(),
            params: serde_json::json!({}),
            tag: "branch-messages".into(),
        });
    }

    /// 撤回一条用户消息：切活动叶子到该问题的父位置，原文回填输入框。
    pub fn recall_question(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        if self.is_session_busy(&task_id) {
            my_gpui_kit::services::toast_warning(cx, "等待当前回合结束后再撤回");
            return;
        }
        self.pending_branch_action = Some(PendingBranchAction::Recall {
            task_id: task_id.clone(),
            text: text.to_string(),
        });
        self.request_branch_messages(&task_id);
        cx.notify();
    }

    /// 同文件切分支：RPC `navigate_tree`，原路径留在会话树里可切回。
    pub fn navigate_tree_from_entry(&mut self, entry_id: &str, tag: &str, cx: &mut Context<Self>) {
        let entry_id = entry_id.trim();
        if entry_id.is_empty() {
            return;
        }
        let Some(task_id) = self.active_id.clone() else {
            my_gpui_kit::services::toast_warning(cx, "请先选择会话后再切换分支");
            return;
        };
        if tag == "app-ui-navigate" {
            self.navigate_fallback_entry = Some(entry_id.to_string());
        }
        self.actor.send(Command::Rpc {
            task_id,
            command: "navigate_tree".into(),
            params: serde_json::json!({ "entryId": entry_id }),
            tag: tag.to_string(),
        });
        cx.notify();
    }

    fn apply_branch_messages_result(
        &mut self,
        task_id: &str,
        result: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Ok(payload) = result else {
            match self.pending_branch_action.take() {
                Some(PendingBranchAction::SaveIdle { text, cwd }) => {
                    // 无活 omp 时拿不到可撤回列表：保留确认态，由用户决定是否仅保存。
                    self.idle_save_confirm = Some(IdleSaveConfirm {
                        text,
                        cwd,
                        entry_id: None,
                    });
                    my_gpui_kit::services::toast_warning(cx, "无法撤回，可仅保存为闲时任务");
                }
                _ => my_gpui_kit::services::toast_error(cx, "获取可撤回问题失败，请稍后重试"),
            }
            cx.notify();
            return;
        };
        let entries: Vec<(String, String)> = payload
            .get("messages")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let id = item.get("entryId")?.as_str()?;
                        let text = item.get("text")?.as_str()?;
                        Some((id.to_string(), text.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.branch_messages.insert(task_id.to_string(), entries);
        let Some(action) = self.pending_branch_action.take() else {
            return;
        };
        match action {
            PendingBranchAction::Recall { task_id: target, text } => {
                if let Some(entry_id) = self.branch_entry_for_text(&target, &text) {
                    self.navigate_tree_from_entry(&entry_id, "app-ui-recall", cx);
                } else {
                    my_gpui_kit::services::toast_warning(cx, "该问题暂不可撤回");
                }
            }
            PendingBranchAction::SaveIdle { text, cwd } => {
                if let Some(entry_id) = self.branch_entry_for_text(task_id, &text) {
                    self.actor.send(Command::Rpc {
                        task_id: task_id.to_string(),
                        command: "navigate_tree".into(),
                        params: serde_json::json!({ "entryId": entry_id }),
                        tag: "app-ui-idle-recall".into(),
                    });
                    self.idle_save_confirm = Some(IdleSaveConfirm {
                        text,
                        cwd,
                        entry_id: None,
                    });
                } else {
                    // 映射不到就不撤回，退化为纯保存。
                    self.insert_idle_result(&text, &cwd, cx, "已保存为闲时任务");
                }
            }
        }
        cx.notify();
    }

    fn apply_navigate_tree_result(
        &mut self,
        task_id: &str,
        tag: &str,
        result: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        let cancelled = result
            .as_ref()
            .ok()
            .and_then(|value| value.get("cancelled").and_then(serde_json::Value::as_bool))
            .unwrap_or(false);
        let payload = match result {
            Ok(payload) if !cancelled => payload,
            Err(error) if tag == "app-ui-navigate" && is_unknown_command(&error) => {
                // 老 omp 没有 navigate_tree：回退 fork（新建会话文件）。
                if let Some(entry_id) = self.navigate_fallback_entry.take() {
                    self.fork_from_entry(&entry_id, cx);
                }
                cx.notify();
                return;
            }
            _ => {
                if tag == "app-ui-navigate" {
                    self.navigate_fallback_entry = None;
                }
                if tag == "app-ui-idle-recall" {
                    // 撤回失败：不建闲时任务，避免同一问题重复排队。
                    self.idle_save_confirm = None;
                    let reason = result.as_ref().err().cloned().unwrap_or_else(|| "已取消".into());
                    my_gpui_kit::services::toast_error(cx, format!("撤回问题失败：{reason}"));
                } else if tag == "app-ui-recall" {
                    let reason = result.as_ref().err().cloned().unwrap_or_else(|| "已取消".into());
                    my_gpui_kit::services::toast_error(cx, format!("撤回问题失败：{reason}"));
                }
                cx.notify();
                return;
            }
        };
        if tag == "app-ui-navigate" {
            self.navigate_fallback_entry = None;
        }

        self.branch_messages.remove(task_id);
        self.actor.send(Command::ReloadHistory {
            task_id: task_id.to_string(),
            full: false,
        });
        self.actor.send(Command::Rpc {
            task_id: task_id.to_string(),
            command: "get_state".into(),
            params: serde_json::json!({}),
            tag: "context-sources".into(),
        });
        self.refresh_session_stats(cx);

        if tag == "app-ui-idle-recall" {
            if let Some(confirm) = self.idle_save_confirm.take() {
                self.insert_idle_result(&confirm.text, &confirm.cwd, cx, "已撤回并添加闲时任务");
            }
        } else if let Some(editor_text) = payload.get("editorText").and_then(serde_json::Value::as_str) {
            if !editor_text.trim().is_empty() {
                self.set_draft(editor_text.to_string(), cx);
            }
        }
        cx.notify();
    }

    fn insert_idle_result(&mut self, text: &str, cwd: &str, cx: &mut Context<Self>, ok_msg: &str) {
        match self.insert_idle_task(
            text,
            cwd,
            &self.idle_task_model(),
            &self.thinking.clone(),
            &self.mode_label().to_string(),
        ) {
            Ok(_) => {
                self.refresh_idle_badges();
                my_gpui_kit::services::toast_success(cx, ok_msg);
            }
            Err(error) => my_gpui_kit::services::toast_error(cx, format!("保存为闲时任务失败：{error}")),
        }
        cx.notify();
    }

    /// 从会话树条目开新分支：RPC `fork`（结果由 app-ui-fork 回包刷新状态）。
    pub fn fork_from_entry(&mut self, entry_id: &str, cx: &mut Context<Self>) {
        let entry_id = entry_id.trim();
        if entry_id.is_empty() {
            return;
        }
        let Some(task_id) = self.active_id.clone() else {
            my_gpui_kit::services::toast_warning(cx, "请先选择会话后再开分支");
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "fork".into(),
            params: serde_json::json!({ "entryId": entry_id }),
            tag: "app-ui-fork".into(),
        });
        cx.notify();
    }

    /// 拉取会话树（`get_tree`）：历史问题面板优先用它，失败回退本地文件解析。
    pub fn request_question_tree(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            self.question_tree = None;
            return;
        };
        self.question_tree = None;
        self.actor.send(Command::Rpc {
            task_id,
            command: "get_tree".into(),
            params: serde_json::json!({}),
            tag: "question-tree".into(),
        });
        cx.notify();
    }

    /// 让引擎导出当前会话 HTML（RPC `export_html`；不传 outputPath 时 omp 用默认文件名）。
    pub fn export_active_session_html(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            my_gpui_kit::services::toast(
                cx,
                "请先选择会话后再导出",
                my_gpui_kit::services::ToastOptions {
                    kind: Some(my_gpui_kit::services::FeedbackKind::Warning),
                    ..Default::default()
                },
            );
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "export_html".into(),
            params: serde_json::json!({}),
            tag: "export-html".into(),
        });
        cx.notify();
    }

    /// 从引擎原生队列移除一条（RPC `remove_queued_message`）。
    pub fn remove_native_queued(
        &mut self,
        kind: crate::queue_panel::NativeRowKind,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        let queue = match kind {
            crate::queue_panel::NativeRowKind::Steering => "steering",
            crate::queue_panel::NativeRowKind::FollowUp => "followUp",
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "remove_queued_message".into(),
            params: serde_json::json!({ "message": text, "queue": queue }),
            tag: "native-queue".into(),
        });
        cx.notify();
    }

    /// 把引擎原生队列里的一条提前（RPC `promote_queued_message`）。
    pub fn promote_native_queued(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "promote_queued_message".into(),
            params: serde_json::json!({ "message": text }),
            tag: "native-queue".into(),
        });
        cx.notify();
    }

    /// 能力面板的斜杠入口：/compact、/handoff 直接执行，其余填入输入框。
    pub fn run_slash_command(&mut self, command: &str, cx: &mut Context<Self>) {
        match command {
            "/compact" => self.compact_context(cx),
            "/handoff" => self.handoff_context(cx),
            _ => self.copy_capability_command(command.to_string(), cx),
        }
    }

    pub fn close_stats(&mut self, cx: &mut Context<Self>) {
        self.stats_open = false;
        self.stats_project = None;
        cx.notify();
    }

    /// `Some` 是侧栏项目右键指定的项目（可看非当前项目）；`None` 跟随当前会话所在项目（顶栏入口）。
    pub fn open_stats_for(&mut self, project: Option<String>, cx: &mut Context<Self>) {
        self.stats_project = project;
        self.stats_open = true;
        cx.notify();
    }

    /// 把会话帧里的真实模型 / 思考档 / 可用档位同步到工作台；用户刚做的选择在首次快照不被旧值覆盖。
    fn sync_session_model_state(&mut self, task_id: &str, transcript: &Transcript) -> bool {
        let previous = self.transcripts.get(task_id);
        let previous_model = previous.and_then(|entry| entry.model.as_deref());
        let previous_level = previous.and_then(|entry| entry.thinking_level.as_deref());
        let previous_levels = previous.map(|entry| entry.thinking_levels.as_slice());
        let model_changed = previous_model != transcript.model.as_deref();
        let level_changed = previous_level != transcript.thinking_level.as_deref();
        let levels_changed = previous_levels != Some(transcript.thinking_levels.as_slice());
        let active = self.active_id.as_deref() == Some(task_id);
        let mut changed = false;

        if let Some(model) = transcript.model.as_deref().filter(|model| !model.is_empty()) {
            // 用户在该会话里显式选过模型时以用户选择为准：切会话、重连恢复、在途旧快照
            // 都不能把选择拖回旧值；用户没选过才跟随引擎帧（/model 等外部切换会清掉选择）。
            let has_choice = self.session_selected_models.contains_key(task_id);
            if model_changed && !has_choice && active {
                changed |= self.selected_model != model;
                self.selected_model = model.to_owned();
            }
        }

        if let Some(level) = transcript
            .thinking_level
            .as_deref()
            .and_then(omp_core::model_catalog::canonical_thinking_level)
            .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
        {
            let first_snapshot = previous.is_none_or(|entry| entry.thinking_level.is_none());
            let has_choice = self.session_thinking_choices.contains_key(task_id);
            if level_changed && (!first_snapshot || !has_choice) {
                let normalized = if transcript.thinking_levels.is_empty() {
                    level
                } else {
                    omp_core::model_catalog::normalize_thinking_level(
                        &level,
                        &transcript.thinking_levels,
                    )
                };
                changed |= self
                    .session_thinking_choices
                    .get(task_id)
                    .map(String::as_str)
                    != Some(normalized.as_str());
                self.session_thinking_choices
                    .insert(task_id.to_owned(), normalized.clone());
                if active {
                    changed |= self.thinking != normalized;
                    self.thinking = normalized;
                }
            }
        }

        if !transcript.thinking_levels.is_empty() && levels_changed {
            changed = true;
            if active && transcript.model.as_deref() == Some(self.selected_model.as_str()) {
                let normalized =
                    omp_core::model_catalog::normalize_thinking_level(
                        &self.thinking,
                        &transcript.thinking_levels,
                    );
                changed |= self.thinking != normalized;
                self.thinking = normalized;
            }
        }
        changed
    }

    /// 活动会话的转录帧：换了账本文件就重读；回合开始把账本定时器切到 3s 快档；空闲帧 400ms 防抖补拉统计。
    fn sync_active_transcript(
        &mut self,
        task_id: &str,
        transcript: &Transcript,
        cx: &mut Context<Self>,
    ) {
        let mut file_changed = false;
        if let Some(session) = self.active_session() {
            if self.ledger_file != session.file {
                file_changed = true;
                self.refresh_session_ledger(cx);
                self.refresh_context_sources(cx);
            }
        }
        let mut completed_usage = 0usize;
        for message in &transcript.messages {
            if message.role == "assistant" && message.usage.is_some() && !message.streaming {
                completed_usage += 1;
            }
        }
        if file_changed {
            self.ledger_completed_usage = completed_usage;
        } else if completed_usage != self.ledger_completed_usage {
            self.ledger_completed_usage = completed_usage;
            self.refresh_session_ledger(cx);
        }
        // 回合刚开始就切快档，不等上一个 30s 慢档自然到期。
        if transcript.busy && !self.transcripts.get(task_id).is_some_and(|old| old.busy) {
            self.restart_ledger_timer(cx);
        }
        if !transcript.busy {
            self.schedule_session_stats(cx);
        }
    }

    /// 回合结束 omp 已落盘用量：与 Tauri agent_end 一样 400ms 防抖后补拉统计与账本，
    /// 否则 /compact 这类命令成功后的面板读数停在命令执行前。
    fn turn_finished(&mut self, task_id: &str, cx: &mut Context<Self>) -> bool {
        // 回合已终止，等待回显的发送记录无论是否文本匹配都不该再让会话保持忙碌。
        let cleared = self.sent_prompts.remove(task_id).is_some();
        let finished = self.run_state.transition(
            task_id,
            omp_core::session_run_state::RunPhase::Done,
            "",
            0,
            now_unix_ms(),
        );
        if finished {
            self.persist_run_state();
        }
        if self.active_id.as_deref() == Some(task_id) {
            self.schedule_session_stats(cx);
        }
        cx.emit(UiEvent::TurnFinished(task_id.to_string()));
        cleared || finished
    }

    /// 一轮结束后 400ms 防抖刷新统计（Tauri STATS_REFRESH_DELAY_MS）。
    fn schedule_session_stats(&mut self, cx: &mut Context<Self>) {
        self.stats_epoch += 1;
        let epoch = self.stats_epoch;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(STATS_DEBOUNCE_MS))
                .await;
            let _ = weak.update(cx, |wb, cx| {
                if wb.stats_epoch == epoch {
                    wb.refresh_session_stats(cx);
                    wb.refresh_session_ledger(cx);
                }
            });
        })
        .detach();
    }

    pub fn refresh_session_stats(&mut self, cx: &mut Context<Self>) {
        if let Some(task_id) = self.active_id.clone() {
            self.actor.send(Command::Rpc {
                task_id,
                command: "get_session_stats".into(),
                params: serde_json::json!({}),
                tag: "session-stats".into(),
            });
        }
        cx.notify();
    }

    /// get_state 回传 systemPrompt / dumpTools / autoCompactionEnabled：上下文六段拆分与开关真实值。
    pub fn refresh_context_sources(&mut self, cx: &mut Context<Self>) {
        if let Some(task_id) = self.active_id.clone() {
            self.actor.send(Command::Rpc {
                task_id: task_id.clone(),
                command: "get_state".into(),
                params: serde_json::json!({}),
                tag: "context-sources".into(),
            });
            // 19.9.0+ 才有 get_context_breakdown；旧版不发，避免无谓的错误回包。
            let supported = omp_core::omp_env::version_tuple(self.status.omp_version.as_str())
                .zip(omp_core::omp_env::version_tuple("19.9.0"))
                .is_some_and(|(current, min)| current >= min);
            if supported {
                self.actor.send(Command::Rpc {
                    task_id,
                    command: "get_context_breakdown".into(),
                    params: serde_json::json!({}),
                    tag: "context-breakdown".into(),
                });
            }
        }
    }

    /// 本会话账本（jsonl）在后台线程读取；切会话第一帧先清空旧读数，回来时会话已切走则丢弃。
    pub fn refresh_session_ledger(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active_session().cloned() else {
            self.session_ledger = None;
            self.ledger_file.clear();
            self.ledger_completed_usage = 0;
            return;
        };
        let file = session.file;
        if file.is_empty() {
            self.session_ledger = None;
            self.ledger_file.clear();
            self.ledger_completed_usage = 0;
            return;
        }
        if self.ledger_file != file {
            self.ledger_file = file.clone();
            self.session_ledger = None;
            self.ledger_completed_usage = 0;
            self.restart_ledger_timer(cx);
        }
        let path = std::path::PathBuf::from(&file);
        let task_id = self.active_id.clone();
        cx.spawn(async move |weak, cx| {
            let ledger =
                blocking_task(cx, move || omp_core::usage::session_ledger(&path)).await;
            let _ = weak.update(cx, |wb, cx| {
                if wb.active_id == task_id && wb.ledger_file == file {
                    wb.session_ledger = Some(ledger);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 上下文面板或统计弹窗打开期间的定时刷新：有进行中回合 3s，否则 30s（Tauri USAGE_REFRESH_MS）；都关着只续定时器不读盘。
    fn restart_ledger_timer(&mut self, cx: &mut Context<Self>) {
        let interval = ledger_interval_ms(self.active_id.as_deref().is_some_and(|id| self.is_session_busy(id)));
        self.ledger_epoch += 1;
        let epoch = self.ledger_epoch;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(interval))
                .await;
            let _ = weak.update(cx, |wb, cx| {
                if wb.ledger_epoch == epoch && wb.active_id.is_some() {
                    wb.refresh_session_ledger(cx);
                    if wb.context_open {
                        wb.refresh_session_stats(cx);
                        wb.refresh_context_sources(cx);
                    } else if wb.stats_open {
                        // 回合进行中的 message_end：Tauri 逐帧拉统计，这里由快档定时器兜底。
                        wb.refresh_session_stats(cx);
                    }
                    wb.restart_ledger_timer(cx);
                }
            });
        })
        .detach();
    }

    pub fn copy_capability_command(&mut self, command: String, cx: &mut Context<Self>) {
        self.set_draft(command, cx);
    }

    /// 能力面板 MCP 启停：写回对应层级 mcp.json，新会话生效。
    pub fn toggle_mcp_server(
        &mut self,
        name: &str,
        scope: &str,
        cwd: Option<&str>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        match omp_core::mcp_config::set_server_enabled(&self.dirs, cwd, scope, name, enabled) {
            Ok(()) => {
                if let Some(task_id) = self.active_id.clone() {
                    self.mcp_pending.mark(&task_id);
                    self.mcp_pending_polled_at = Some(Instant::now());
                    my_gpui_kit::services::toast_info(cx, "已记录：本次回合结束后自动生效");
                } else {
                    my_gpui_kit::services::toast_success(cx, format!(
                        "已{} MCP 服务 {name}（下次会话生效）",
                        if enabled { "启用" } else { "禁用" }
                    ));
                }
            }
            Err(error) => my_gpui_kit::services::toast_error(cx, error),
        }
        cx.notify();
    }

    /// 每 1s 检查待应用的 MCP 改动：会话已关丢弃、忙则下一拍、空闲则重启会话使其生效。
    fn drain_pending_mcp(&mut self, cx: &mut Context<Self>) {
        if self.mcp_pending.is_empty() {
            return;
        }
        let now = Instant::now();
        if self
            .mcp_pending_polled_at
            .is_some_and(|last| now.duration_since(last).as_millis() < crate::mcp_pending::MCP_PENDING_POLL_MS as u128)
        {
            return;
        }
        self.mcp_pending_polled_at = Some(now);
        let ids = self.mcp_pending.snapshot();
        let states: Vec<Option<bool>> = ids
            .iter()
            .map(|task_id| {
                let exists = self.sessions.iter().any(|session| &session.id == task_id)
                    || self.pending_sessions.contains_key(task_id)
                    || self.transcripts.contains_key(task_id);
                if !exists {
                    return None;
                }
                let busy = self.running.get(task_id).copied().unwrap_or(false)
                    || self
                        .transcripts
                        .get(task_id)
                        .is_some_and(|transcript| transcript.busy || transcript.awaiting_response);
                Some(busy)
            })
            .collect();
        let mut index = 0usize;
        let ready = self.mcp_pending.drain(|task_id| {
            let position = ids.iter().position(|id| id == task_id).unwrap_or(index);
            index += 1;
            states.get(position).copied().flatten()
        });
        for task_id in ready {
            // ≥19.9.0：RPC 侧 `/mcp reload` 会真实重连 MCP，空闲会话直接发斜杠命令；旧版退回重启。
            if crate::mcp_pending::hot_reload_supported(&self.status.omp_version) {
                self.actor.send(Command::Prompt {
                    task_id: task_id.clone(),
                    message: "/mcp reload".into(),
                    model: None,
                    thinking: None,
                    images: Vec::new(),
                    steer: false,
                });
                my_gpui_kit::services::toast_success(cx, "MCP 配置已应用：已重载 MCP 服务");
            } else {
                self.restart_session_keep_history(&task_id, "MCP 配置已应用：会话已重启，历史保留", cx);
            }
        }
    }

    /// 关闭后按原会话重开（历史保留）：MCP 改动应用与自动恢复判定共用。
    fn restart_session_keep_history(&mut self, task_id: &str, notice: &str, cx: &mut Context<Self>) {
        let session = self
            .sessions
            .iter()
            .find(|session| session.id == task_id)
            .cloned()
            .unwrap_or_else(|| SessionMeta {
                id: task_id.to_owned(),
                cwd: self.active_cwd.clone().unwrap_or_default(),
                ..Default::default()
            });
        // 主动重启记 Stopped：否则随后的 Closed 会把未完成回合记成 Crashed 红点。
        if self.run_state.is_unfinished(task_id)
            && self.run_state.transition(
                task_id,
                omp_core::session_run_state::RunPhase::Stopped,
                "",
                0,
                now_unix_ms(),
            )
        {
            self.persist_run_state();
        }
        self.actor.send(Command::Shutdown {
            task_id: task_id.to_owned(),
        });
        self.actor.send(Command::Open {
            task_id: task_id.to_owned(),
            cwd: session.cwd.clone(),
            resume: task_id.to_owned(),
            restore: false,
            approval_mode: approval_mode(self.mode_label()).map(str::to_owned),
            run_id: None,
            lean: session.lean,
            model: self.session_selected_models.get(task_id).cloned(),
            resume_model: (!session.model.trim().is_empty()).then(|| session.model.clone()),
        });
        my_gpui_kit::services::toast_success(cx, notice);
    }

    /// 合并按钮可用：多于一条、未在编辑 / 确认方案 / 分析中、且没有正在派发的发送。
    pub fn can_merge_queue(&self) -> bool {
        self.active_queue().len() > 1
            && self.queue_edit_id.is_none()
            && !self.queue_merge_open
            && self.queue_merge.is_none()
            && !self.queue_sending()
    }

    /// 队列正在派发（刚发出的提示词尚未被会话接收）：此时不启动整合分析。
    pub fn queue_sending(&self) -> bool {
        self.active_id
            .as_ref()
            .is_some_and(|id| {
                self.sent_prompts
                    .get(id)
                    .is_some_and(|pending| !pending.is_empty())
            })
            || !self.approvals.is_empty()
    }

    /// 当前会话的 omp 原生队列（引擎侧排队的插话 / 追问）。
    pub fn native_queue(&self) -> Option<&omp_core::session_transcript::NativeQueue> {
        self.active_id
            .as_ref()
            .and_then(|id| self.transcripts.get(id))
            .and_then(|transcript| transcript.native_queue.as_ref())
    }

    pub fn queued_count(&self) -> usize {
        self.active_id
            .as_ref()
            .and_then(|id| self.transcripts.get(id))
            .map(|transcript| transcript.queued_count as usize)
            .unwrap_or(0)
    }

    /// AI 整合：优先走当前会话的侧问（复用进程与上下文），忙则回退一次性只读会话。
    pub fn open_queue_merge(&mut self, cx: &mut Context<Self>) {
        if !self.can_merge_queue() {
            return;
        }
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        let snapshot: Vec<QueuedPrompt> = self.active_queue().to_vec();
        let tasks: Vec<crate::queue_consolidation::ConsolidationTask> = snapshot
            .iter()
            .map(|item| crate::queue_consolidation::ConsolidationTask {
                id: item.id.to_string(),
                text: item.raw.clone(),
                attachments: item.attachments.clone(),
            })
            .collect();
        let instruction = match crate::queue_consolidation::instruction(&tasks) {
            Ok(instruction) => instruction,
            Err(failure) => {
                my_gpui_kit::services::toast_error(cx, failure.toast());
                cx.notify();
                return;
            }
        };
        let marker = crate::queue_consolidation::marker(
            now_ms(),
            &format!("{:x}", self.next_queue_id.wrapping_mul(2654435761) & 0xffffff),
        );
        self.queue_edit_error = None;
        self.queue_merge = Some(QueueMergeRun {
            task_id: task_id.clone(),
            revision: self.queue_revision,
            snapshot,
            instruction: instruction.clone(),
            marker: marker.clone(),
            started_ms: now_ms(),
            oneshot: None,
            records: Vec::new(),
        });
        self.actor.send(Command::Rpc {
            task_id: task_id.clone(),
            command: "btw".into(),
            params: serde_json::json!({"question": format!("{instruction}\n\n{marker}")}),
            tag: crate::queue_consolidation::TAG_BTW.into(),
        });
        self.poll_queue_merge(cx);
    }

    /// 侧问阶段每 200ms 拉一次历史，直到记录完成或超时（对齐 Tauri BTW_POLL_MS）。
    fn poll_queue_merge(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self
            .queue_merge
            .as_ref()
            .filter(|run| run.oneshot.is_none())
            .map(|run| run.task_id.clone())
        else {
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "get_btw_history".into(),
            params: serde_json::Value::Null,
            tag: crate::queue_consolidation::TAG_HISTORY.into(),
        });
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(
                    crate::queue_consolidation::BTW_POLL_MS,
                ))
                .await;
            let _ = weak.update(cx, |wb, cx| wb.tick_queue_merge(cx));
        })
        .detach();
    }

    /// 轮询到点：侧问阶段超时则取消侧问并提示，否则继续拉取。
    fn tick_queue_merge(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.queue_merge.as_ref() else {
            return;
        };
        if run.oneshot.is_some() {
            return;
        }
        if now_ms() - run.started_ms >= crate::queue_consolidation::QUEUE_CONSOLIDATION_TIMEOUT_MS {
            self.cancel_btw();
            self.finish_queue_merge(crate::queue_consolidation::Notice::Timeout, cx);
            return;
        }
        self.poll_queue_merge(cx);
    }

    fn cancel_btw(&mut self) {
        let Some(run) = self.queue_merge.as_ref() else {
            return;
        };
        let task_id = run.task_id.clone();
        let mut params = serde_json::Map::new();
        if let Some(record_id) = run.btw_record_id() {
            params.insert("recordId".into(), serde_json::Value::String(record_id));
        }
        self.actor.send(Command::Rpc {
            task_id,
            command: "btw_cancel".into(),
            params: serde_json::Value::Object(params),
            tag: crate::queue_consolidation::TAG_CANCEL.into(),
        });
    }

    /// 切换会话/项目时清空队列整合与编辑状态，并取消绑定在旧会话上的分析。
    fn reset_queue_merge(&mut self) {
        if let Some(cancel) = self
            .queue_merge
            .as_ref()
            .and_then(|run| run.oneshot.clone())
        {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        } else if self.queue_merge.is_some() {
            self.cancel_btw();
        }
        self.queue_merge = None;
        self.queue_merge_open = false;
        self.queue_groups.clear();
        self.queue_expected_revision = 0;
        self.queue_edit_error = None;
        self.queue_edit_id = None;
        self.queue_edit_loaded_id = None;
    }

    /// 合并分析的 RPC 应答：侧问被拒（已有侧问在跑）回退一次性只读会话，历史用于推进状态。
    fn apply_queue_rpc_result(
        &mut self,
        task_id: &str,
        tag: &str,
        result: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        use crate::queue_consolidation::{Notice, TAG_BTW, TAG_HISTORY};
        if self.active_id.as_deref() != Some(task_id)
            || self
                .queue_merge
                .as_ref()
                .is_none_or(|run| run.task_id != task_id)
        {
            return;
        }
        match (tag, result) {
            (TAG_BTW, Err(error)) => {
                if crate::queue_consolidation::btw_busy_error(error) {
                    self.fallback_queue_merge_oneshot(cx);
                } else {
                    log::warn!("队列整合侧问失败 task={task_id}: {error}");
                    self.finish_queue_merge(Notice::Failed, cx);
                }
            }
            (TAG_HISTORY, Ok(payload)) => {
                if let Some(run) = self.queue_merge.as_mut() {
                    run.records = crate::btw_dialog::parse_history(payload);
                }
                self.advance_queue_merge(cx);
            }
            _ => {}
        }
    }

    /// 侧问帧（btw_record / btw_delta）直接归并到分析记录，完成即可推进。
    fn apply_queue_merge_frame(&mut self, task_id: &str, frame: &serde_json::Value, cx: &mut Context<Self>) {
        if self.active_id.as_deref() != Some(task_id) {
            return;
        }
        let Some(run) = self.queue_merge.as_mut() else {
            return;
        };
        if run.oneshot.is_some() || !crate::btw_dialog::merge_frame(&mut run.records, frame) {
            return;
        }
        self.advance_queue_merge(cx);
    }

    fn advance_queue_merge(&mut self, cx: &mut Context<Self>) {
        use crate::queue_consolidation::{BtwOutcome, Notice};
        let Some(run) = self.queue_merge.as_ref() else {
            return;
        };
        let outcome = crate::queue_consolidation::btw_outcome(&run.records, &run.marker);
        match outcome.0 {
            BtwOutcome::Pending => {}
            BtwOutcome::Complete => {
                let answer = run
                    .records
                    .iter()
                    .find(|record| record.question.contains(&run.marker))
                    .map(|record| record.latest_answer().to_string())
                    .unwrap_or_default();
                self.finish_queue_merge_with(&answer, cx);
            }
            BtwOutcome::Cancelled | BtwOutcome::Failed => {
                self.finish_queue_merge(Notice::Failed, cx);
            }
        }
    }

    /// 已有侧问在跑：不抢占用户的侧问通道，改用不落盘的一次性只读会话。
    fn fallback_queue_merge_oneshot(&mut self, cx: &mut Context<Self>) {
        use crate::queue_consolidation::{ONESHOT_ALLOWED_TOOLS, ONESHOT_CLI_FLAGS};
        let Some(task_id) = self
            .queue_merge
            .as_ref()
            .filter(|run| run.oneshot.is_none())
            .map(|run| run.task_id.clone())
        else {
            return;
        };
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Some(run) = self.queue_merge.as_mut() {
            run.oneshot = Some(cancel.clone());
        }
        let dirs = self.dirs.clone();
        let cwd = self
            .active_session()
            .map(|session| session.cwd.clone())
            .or_else(|| self.active_cwd.clone())
            .unwrap_or_else(|| ".".into());
        let model = self.selected_model.clone();
        let (instruction, started_ms) = match self.queue_merge.as_ref() {
            Some(run) => (run.instruction.clone(), run.started_ms),
            None => return,
        };
        cx.spawn(async move |weak, cx| {
            let answer = blocking_task(cx, move || {
                crate::oneshot::ask_cancellable_with(
                    &dirs,
                    &cwd,
                    &model,
                    &instruction,
                    "minimal",
                    ONESHOT_CLI_FLAGS.iter().map(|flag| flag.to_string()).collect(),
                    ONESHOT_ALLOWED_TOOLS.iter().map(|tool| tool.to_string()).collect(),
                    cancel,
                )
            })
            .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.finish_queue_merge_oneshot(&task_id, started_ms, answer, cx)
            });
        })
        .detach();
    }

    fn finish_queue_merge_oneshot(
        &mut self,
        task_id: &str,
        started_ms: i64,
        answer: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.queue_merge.as_ref() else {
            return;
        };
        if run.oneshot.is_none() || run.started_ms != started_ms || run.task_id != task_id {
            return;
        }
        match answer {
            Ok(answer) => self.finish_queue_merge_with(&answer, cx),
            Err(error) => {
                log::warn!("队列整合一次性会话失败 task={task_id}: {error}");
                self.finish_queue_merge(crate::queue_consolidation::classify_oneshot_error(&error), cx);
            }
        }
    }

    /// 模型回答 → 分组 → 打开确认对话框；解析失败不动原队列。
    fn finish_queue_merge_with(&mut self, answer: &str, cx: &mut Context<Self>) {
        let Some(run) = self.queue_merge.take() else {
            return;
        };
        let source_ids: Vec<String> = run.snapshot.iter().map(|item| item.id.to_string()).collect();
        match crate::queue_consolidation::parse(answer, &source_ids) {
            Ok(groups) => {
                let texts: HashMap<u64, String> = run
                    .snapshot
                    .iter()
                    .map(|item| (item.id, item.raw.clone()))
                    .collect();
                self.queue_groups = crate::queue_consolidation::to_queue_groups(&groups, &texts);
                self.queue_expected_revision = run.revision;
                self.queue_edit_error = None;
                self.queue_merge_open = true;
            }
            Err(failure) => {
                self.queue_merge = Some(run);
                self.finish_queue_merge(
                    if failure == crate::queue_consolidation::Failure::TooLarge {
                        crate::queue_consolidation::Notice::TooLarge
                    } else {
                        crate::queue_consolidation::Notice::Failed
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn finish_queue_merge(&mut self, notice: crate::queue_consolidation::Notice, cx: &mut Context<Self>) {
        self.queue_merge = None;
        if let Some(text) = notice.clone().text() {
            my_gpui_kit::services::toast(
                cx,
                text,
                my_gpui_kit::services::ToastOptions {
                    kind: Some(match notice {
                        crate::queue_consolidation::Notice::Done(_) => {
                            my_gpui_kit::services::FeedbackKind::Success
                        }
                        crate::queue_consolidation::Notice::Cancelled => {
                            my_gpui_kit::services::FeedbackKind::Info
                        }
                        _ => my_gpui_kit::services::FeedbackKind::Error,
                    }),
                    ..Default::default()
                },
            );
        }
        cx.notify();
    }

    /// 用户取消分析：一次性会话置取消旗标，侧问阶段取消对应记录。
    pub fn cancel_queue_merge(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self
            .queue_merge
            .as_ref()
            .and_then(|run| run.oneshot.clone())
        {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        } else if self.queue_merge.is_some() {
            self.cancel_btw();
        }
        self.finish_queue_merge(crate::queue_consolidation::Notice::Cancelled, cx);
    }

    /// 关闭方案对话框：队列不动，方案保留在 `queue_groups` 供再次打开时复用。
    pub fn close_queue_merge(&mut self, cx: &mut Context<Self>) {
        self.queue_merge_open = false;
        self.queue_edit_error = None;
        cx.notify();
    }

    /// 方案对话框里的本地上移 / 下移：只改方案，不动队列 revision。
    pub fn move_queue_group(&mut self, index: usize, delta: isize, cx: &mut Context<Self>) {
        match omp_core::queue_edit::move_group(&mut self.queue_groups, index, delta) {
            Ok(()) => self.queue_edit_error = None,
            Err(error) => self.queue_edit_error = Some(error),
        }
        cx.notify();
    }

    pub fn split_queue_group(&mut self, index: usize, cx: &mut Context<Self>) {
        match omp_core::queue_edit::split_group(&mut self.queue_groups, index) {
            Ok(()) => self.queue_edit_error = None,
            Err(error) => self.queue_edit_error = Some(error),
        }
        cx.notify();
    }

    pub fn merge_queue_adjacent(&mut self, index: usize, cx: &mut Context<Self>) {
        if index + 1 >= self.queue_groups.len() {
            self.queue_edit_error = Some("没有可合并的下一组".into());
            cx.notify();
            return;
        }
        let next = self.queue_groups.remove(index + 1);
        let current_id = self.queue_groups[index].id.clone();
        let next_id = next.id.clone();
        {
            let current = &mut self.queue_groups[index];
            current.items.extend(next.items);
            current.after.extend(next.after);
            current.after.retain(|dep| dep != &current_id && dep != &next_id);
        }
        // 被合并掉的 next 组若被其它组依赖，改指向合并后的组，避免悬空引用。
        for group in self.queue_groups.iter_mut() {
            if group.id == current_id {
                continue;
            }
            for dep in group.after.iter_mut() {
                if dep == &next_id {
                    *dep = current_id.clone();
                }
            }
        }
        self.queue_edit_error = None;
        cx.notify();
    }

    /// 应用整合方案：按分组顺序重建队列（成员图片 / 附件合并到首项），队列已变化则拒绝。
    pub fn apply_queue_merge(&mut self, cx: &mut Context<Self>) {
        match omp_core::queue_edit::apply_merge(
            &self.queue_groups,
            self.queue_revision,
            self.queue_expected_revision,
        ) {
            Ok(merged) => {
                if let Some(active) = self.active_id.clone() {
                    let current: Vec<QueuedPrompt> =
                        self.queues.get(&active).cloned().unwrap_or_default();
                    let mut merged_items: Vec<QueuedPrompt> = Vec::new();
                    for (first_id, text) in &merged {
                        let Some(group) = self.queue_groups.iter().find(|group| {
                            group.items.first().is_some_and(|item| item.id == *first_id)
                        }) else {
                            continue;
                        };
                        if let Some(original) = current.iter().find(|item| item.id == *first_id) {
                            let mut images: Vec<(String, String)> = Vec::new();
                            let mut attachments: Vec<String> = Vec::new();
                            for member in &group.items {
                                for item in current.iter().filter(|item| item.id == member.id) {
                                    for (name, data) in &item.images {
                                        if !images.iter().any(|(existing, _)| existing == name) {
                                            images.push((name.clone(), data.clone()));
                                        }
                                    }
                                    for attachment in &item.attachments {
                                        if !attachments.contains(attachment) {
                                            attachments.push(attachment.clone());
                                        }
                                    }
                                }
                            }
                            merged_items.push(QueuedPrompt {
                                id: original.id,
                                raw: text.clone(),
                                message: self.compose_prompt_with(text, &attachments),
                                images,
                                attachments,
                                lean: original.lean,
                            });
                        } else {
                            // 首项已被自动出队消耗：不重发其文本，保留组内仍在队列的成员原样。
                            for member in &group.items {
                                if let Some(item) = current.iter().find(|item| item.id == member.id) {
                                    merged_items.push(item.clone());
                                }
                            }
                        }
                    }
                    // 未被任何分组覆盖的剩余条目兜底保留，避免队列数据丢失。
                    for item in &current {
                        if !merged_items.iter().any(|kept| kept.id == item.id)
                            && !self
                                .queue_groups
                                .iter()
                                .any(|group| group.items.iter().any(|m| m.id == item.id))
                        {
                            merged_items.push(item.clone());
                        }
                    }
                    self.queues.insert(active, merged_items);
                }
                self.queue_revision = self.queue_revision.wrapping_add(1);
                self.queue_expected_revision = self.queue_revision;
                self.queue_merge_open = false;
                self.queue_edit_error = None;
                my_gpui_kit::services::toast_success(cx, crate::queue_consolidation::Notice::Done(self.queue_groups.len()).text().unwrap_or_default());
            }
            Err(error) => {
                let stale = error == "队列已变化，请刷新后重试";
                self.queue_edit_error = Some(error);
                if stale {
                    my_gpui_kit::services::toast_error(cx, crate::queue_consolidation::Notice::Stale.text().unwrap_or_default());
                }
            }
        }
        cx.notify();
    }

    pub fn active_queue(&self) -> &[QueuedPrompt] {
        self.active_id
            .as_ref()
            .and_then(|id| self.queues.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn dispatch_prompt(&mut self, id: &str, item: QueuedPrompt, steer: bool) {
        let cwd = self
            .sessions
            .iter()
            .find(|session| session.id == id)
            .map(|session| session.cwd.clone())
            .or_else(|| self.active_cwd.clone())
            .unwrap_or_default();
        if !cwd.trim().is_empty() {
            self.snapshot_turn_checkpoint(&cwd);
        }
        let images = prompt_images_from(&item.images);
        let count = item.images.len();
        self.actor.send(Command::Prompt {
            task_id: id.to_owned(),
            message: item.message.clone(),
            model: Some(self.selected_model.clone()),
            thinking: self.prompt_thinking(),
            images,
            steer,
        });
        self.sent_prompts
            .entry(id.to_owned())
            .or_default()
            .push((item.message, count, None));
        if self.run_state.start_run(id, now_unix_ms()) {
            self.persist_run_state();
        }
    }

    fn abort_and_prompt_message(
        &mut self,
        id: &str,
        message: String,
        images: Vec<(String, String)>,
        draft: Option<String>,
    ) {
        let command_images = prompt_images_from(&images);
        let count = images.len();
        self.actor.send(Command::AbortAndPrompt {
            task_id: id.to_owned(),
            message: message.clone(),
            images: command_images,
        });
        self.sent_prompts
            .entry(id.to_owned())
            .or_default()
            .push((message, count, draft));
        if self.run_state.start_run(id, now_unix_ms()) {
            self.persist_run_state();
        }
    }

    /// Ctrl+Enter：忙时打断当前回合并立刻发送；输入框为空则立即执行队首。
    pub fn send_now(&mut self, cx: &mut Context<Self>) {
        let text = self
            .composer
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let Some(id) = self.active_id.clone() else {
            self.send(cx);
            return;
        };
        if text.is_empty() {
            self.run_next_queued_now(cx);
            return;
        }
        if !self.is_session_busy(&id) {
            self.send(cx);
            return;
        }
        if self.active_session().is_none() && !id.starts_with("gpui-new-") {
            self.error = Some("当前会话不在目录中，请重新打开会话。".into());
            cx.notify();
            return;
        }
        let message = self.compose_prompt(&text);
        let images = self.images.clone();
        // 已发出的内容不能留在草稿里，否则切走再切回会被回填进输入框。
        self.drafts.insert(id.clone(), String::new());
        self.abort_and_prompt_message(&id, message, images, Some(text));
        self.clear_input_state();
        cx.notify();
    }

    fn run_next_queued_now(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_id.clone() else {
            return;
        };
        let Some(item) = self.queues.get_mut(&id).and_then(|queue| {
            if queue.is_empty() {
                None
            } else {
                Some(queue.remove(0))
            }
        }) else {
            return;
        };
        self.run_queued_item(&id, item, cx);
    }

    fn run_queued_item(&mut self, id: &str, item: QueuedPrompt, cx: &mut Context<Self>) {
        if self.is_session_busy(id) {
            let message = item.message.clone();
            let images = item.images.clone();
            self.abort_and_prompt_message(id, message, images, None);
        } else {
            self.dispatch_prompt(id, item, false);
        }
        cx.notify();
    }

    fn drain_active_queue(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active_id.clone() else {
            return false;
        };
        self.drain_session_queue(&id, cx)
    }

    /// 自动出队：会话空闲时把队首发出去。
    ///
    /// 只在「本会话没有待确认的在途消息」时才发：一条消息发出去到引擎回显之间
    /// `sent_prompts` 一直非空，那段时间里再发一条会挤进同一个回合。
    fn drain_session_queue(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.is_session_busy(id) || !self.approvals.is_empty() {
            return false;
        }
        let Some(item) = self.queues.get_mut(id).and_then(|queue| {
            if queue.is_empty() {
                None
            } else {
                Some(queue.remove(0))
            }
        }) else {
            return false;
        };
        self.dispatch_prompt(id, item, false);
        self.bump_queue_revision();
        cx.notify();
        true
    }

    /// 所有会话的待发送队列自动出队（含非当前会话）。
    ///
    /// 切走的会话队列也排队等着：用户回到那个会话时看到「一直卡着」的消息，
    /// 就是因为出队只挂在当前会话上。这里按会话空闲逐个排空。
    pub fn drain_queues(&mut self, cx: &mut Context<Self>) -> bool {
        let ids: Vec<String> = self.queues.keys().cloned().collect();
        let mut changed = false;
        for id in ids {
            changed |= self.drain_session_queue(&id, cx);
        }
        changed
    }

    /// 原地改写待发队列条目的原始文本并重算最终提示词（供主窗动作 sessions.queue.update）。
    pub fn update_queued_text(&mut self, id: u64, raw: &str, cx: &mut Context<Self>) -> bool {
        let Some(active) = self.active_id.clone() else {
            return false;
        };
        let Some(attachments) = self
            .queues
            .get(&active)
            .and_then(|queue| queue.iter().find(|item| item.id == id))
            .map(|item| item.attachments.clone())
        else {
            return false;
        };
        let message = self.compose_prompt_with(raw, &attachments);
        if let Some(item) = self
            .queues
            .get_mut(&active)
            .and_then(|queue| queue.iter_mut().find(|item| item.id == id))
        {
            item.raw = raw.to_string();
            item.message = message;
        }
        self.bump_queue_revision();
        cx.notify();
        true
    }

    pub fn remove_queued(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(active) = self.active_id.clone() {
            if let Some(queue) = self.queues.get_mut(&active) {
                queue.retain(|item| item.id != id);
            }
            self.bump_queue_revision();
            cx.notify();
        }
    }

    /// 清空当前会话的本地待发队列。
    pub fn clear_queue(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_id.clone() else {
            return;
        };
        let Some(queue) = self.queues.get_mut(&active) else {
            return;
        };
        if queue.is_empty() {
            return;
        }
        queue.clear();
        self.queue_edit_id = None;
        self.queue_edit_error = None;
        self.queue_merge_open = false;
        self.cancel_queue_merge(cx);
        self.bump_queue_revision();
        cx.notify();
    }

    /// 拖动重排当前会话的待发队列：把 `id` 移到 `target_id` 的位置
    /// （原来在目标之前则插到目标之后，反之插到目标之前）。
    pub fn move_queued_to(&mut self, id: u64, target_id: u64, cx: &mut Context<Self>) {
        if id == target_id {
            return;
        }
        let Some(active) = self.active_id.clone() else {
            return;
        };
        let Some(queue) = self.queues.get_mut(&active) else {
            return;
        };
        let Some(from) = queue.iter().position(|item| item.id == id) else {
            return;
        };
        let Some(target_index) = queue.iter().position(|item| item.id == target_id) else {
            return;
        };
        let item = queue.remove(from);
        let mut to = queue
            .iter()
            .position(|item| item.id == target_id)
            .unwrap_or(queue.len());
        if from < target_index {
            to += 1;
        }
        queue.insert(to, item);
        self.bump_queue_revision();
        cx.notify();
    }

    pub fn edit_queued(&mut self, id: u64, cx: &mut Context<Self>) {
        let exists = self.active_queue().iter().any(|item| item.id == id);
        if !exists {
            return;
        }
        self.queue_edit_id = Some(id);
        self.queue_edit_error = None;
        self.queue_edit_loaded_id = None;
        let item = self
            .active_queue()
            .iter()
            .find(|item| item.id == id)
            .cloned();
        let (images, attachments) = match item {
            Some(item) => (item.images, item.attachments),
            None => (Vec::new(), Vec::new()),
        };
        self.queue_edit_images = images;
        self.queue_edit_attachments = attachments;
        cx.notify();
    }

    pub fn remove_queue_edit_image(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.queue_edit_images.len() {
            self.queue_edit_images.remove(index);
        }
        cx.notify();
    }

    pub fn remove_queue_edit_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.queue_edit_attachments.len() {
            self.queue_edit_attachments.remove(index);
        }
        cx.notify();
    }

    /// 队列编辑框里追加附件：图片扩展名读成 base64（与主输入框一致），其余按路径引用。
    pub fn add_queue_edit_attachment(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            if crate::welcome_view::is_image_path(&path) {
                match crate::welcome_view::read_image_base64(&path) {
                    Ok((name, data)) => {
                        if !self.queue_edit_images.iter().any(|(existing, _)| *existing == name) {
                            self.queue_edit_images.push((name, data));
                        }
                    }
                    Err(error) => {
                        my_gpui_kit::services::toast_error(cx, error);
                    }
                }
            } else if !self
                .queue_edit_attachments
                .iter()
                .any(|existing| std::path::Path::new(existing) == path.as_path())
            {
                self.queue_edit_attachments.push(path.to_string_lossy().into_owned());
            }
        }
        cx.notify();
    }

    pub fn save_queue_edit(&mut self, raw: &str, cx: &mut Context<Self>) {
        let Some(id) = self.queue_edit_id else {
            return;
        };
        let text = match omp_core::queue_edit::queue_edit_value(raw) {
            Ok(text) => text,
            Err(error) => {
                self.queue_edit_error = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(active) = self.active_id.clone() else {
            return;
        };
        let images = self.queue_edit_images.clone();
        let attachments = self.queue_edit_attachments.clone();
        let message = self.compose_prompt_with(&text, &attachments);
        let updated = if let Some(item) = self
            .queues
            .get_mut(&active)
            .and_then(|queue| queue.iter_mut().find(|item| item.id == id))
        {
            item.raw = text;
            item.attachments = attachments;
            item.images = images;
            item.message = message;
            true
        } else {
            false
        };
        if !updated {
            self.queue_edit_error = Some("该消息已不在队列中（可能已发送或被移除）".into());
            cx.notify();
            return;
        }
        self.queue_edit_id = None;
        self.queue_edit_error = None;
        self.bump_queue_revision();
        cx.notify();
    }

    /// 关闭编辑对话框：图片 / 附件的编辑副本一并丢弃，队列不动。
    pub fn close_queue_edit(&mut self, cx: &mut Context<Self>) {
        self.queue_edit_id = None;
        self.queue_edit_error = None;
        self.queue_edit_loaded_id = None;
        self.queue_edit_images.clear();
        self.queue_edit_attachments.clear();
        cx.notify();
    }

    pub fn run_queued_now(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(active) = self.active_id.clone() else {
            return;
        };
        let Some(item) = self
            .queues
            .get_mut(&active)
            .and_then(|queue| queue.iter().position(|item| item.id == id))
            .map(|index| self.queues.get_mut(&active).unwrap().remove(index))
        else {
            return;
        };
        self.run_queued_item(&active, item, cx);
    }

    /// 新建会话「发起闲时」：把当前草稿存为闲时任务并清空草稿。
    pub fn save_draft_as_idle_task(&mut self, cx: &mut Context<Self>) {
        let text = self.draft_text().trim().to_string();
        if text.is_empty() {
            my_gpui_kit::services::toast_warning(cx, "草稿为空，无法发起闲时任务");
            return;
        }
        let Some(cwd) = self.active_cwd.clone() else {
            my_gpui_kit::services::toast_warning(cx, "当前没有可用项目目录");
            return;
        };
        let model = if self.selected_model == "默认模型" {
            String::new()
        } else {
            self.selected_model.clone()
        };
        let thinking = self.thinking.clone();
        let mode = self.mode_label().to_string();
        match self.insert_idle_task(&text, &cwd, &model, &thinking, &mode) {
            Ok(_) => {
                self.set_draft(String::new(), cx);
                self.refresh_idle_badges();
                my_gpui_kit::services::toast_success(cx, "已加入闲时任务");
            }
            Err(error) => my_gpui_kit::services::toast_error(cx, format!("发起闲时任务失败：{error}")),
        }
        cx.notify();
    }

    /// 会话问题 / 历史问题「保存为闲时」：会话忙碌时先确认是否同步停止当前任务。
    /// 带 `recall` 时表示「撤回并添加闲时」：先撤回该问题，撤回成功后再写入闲时任务。
    pub fn request_save_idle(&mut self, text: String, cx: &mut Context<Self>) {
        self.request_save_idle_with_recall(text, false, cx);
    }

    pub fn request_save_idle_with_recall(
        &mut self,
        text: String,
        recall: bool,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let Some(cwd) = self
            .active_cwd
            .clone()
            .or_else(|| self.active_session().map(|session| session.cwd.clone()))
        else {
            my_gpui_kit::services::toast_warning(cx, "当前没有可用项目目录");
            return;
        };
        // 从历史问题面板触发时先收起面板，确认弹窗才能显示在最上层。
        self.history_open = false;
        let busy = self
            .active_id
            .as_deref()
            .is_some_and(|id| self.is_session_busy(id));
        if busy {
            self.idle_save_confirm = Some(IdleSaveConfirm {
                text,
                cwd,
                entry_id: recall.then(String::new),
            });
            cx.notify();
            return;
        }
        if recall {
            if let Some(task_id) = self.active_id.clone() {
                self.pending_branch_action = Some(PendingBranchAction::SaveIdle { text, cwd });
                self.request_branch_messages(&task_id);
                cx.notify();
                return;
            }
        }
        self.insert_idle_result(&text, &cwd, cx, "已保存为闲时任务");
    }

    pub fn confirm_idle_save(&mut self, stop: bool, cx: &mut Context<Self>) {
        let Some(confirm) = self.idle_save_confirm.take() else {
            return;
        };
        if confirm.entry_id.is_some() {
            if let Some(task_id) = self.active_id.clone() {
                if !stop {
                    // 仅保存：不撤回，也不停止当前会话。
                    self.insert_idle_result(&confirm.text, &confirm.cwd, cx, "已保存为闲时任务");
                    return;
                }
                self.stop(cx);
                self.pending_branch_action = Some(PendingBranchAction::SaveIdle {
                    text: confirm.text,
                    cwd: confirm.cwd,
                });
                self.request_branch_messages(&task_id);
                cx.notify();
                return;
            }
        }
        self.insert_idle_result(&confirm.text, &confirm.cwd, cx, "已保存为闲时任务");
        if stop {
            self.stop(cx);
        }
    }

    pub fn cancel_idle_save(&mut self, cx: &mut Context<Self>) {
        self.idle_save_confirm = None;
        cx.notify();
    }

    fn idle_task_model(&self) -> String {
        if self.selected_model == "默认模型" {
            String::new()
        } else {
            self.selected_model.clone()
        }
    }

    fn insert_idle_task(
        &self,
        text: &str,
        cwd: &str,
        model: &str,
        thinking: &str,
        mode: &str,
    ) -> Result<String, String> {
        let payload = serde_json::json!({
            "task": {
                "name": idle_task_name(text),
                "cwd": cwd,
                "prompt": text,
                "model": model,
                "thinking": thinking,
                "mode": mode,
            }
        });
        let result = crate::control::execute_data(&self.dirs, "idle_tasks.save", &payload, "")?;
        Ok(result
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string())
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = &self.active_id {
            self.actor.send(Command::Stop {
                task_id: id.clone(),
            });
            if self.run_state.is_unfinished(id)
                && self.run_state.transition(
                    id,
                    omp_core::session_run_state::RunPhase::Stopped,
                    "",
                    0,
                    now_unix_ms(),
                )
            {
                self.persist_run_state();
            }
        }
        cx.notify();
    }

    pub fn rename(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.set_session_name(id, name, cx);
    }

    /// 落会话名：内存覆盖、侧栏持久状态、会话列表、引擎四处同步，并让侧栏重读。
    fn set_session_name(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            self.session_name_overrides.remove(&id);
        } else {
            self.session_name_overrides.insert(id.clone(), name.clone());
        }
        if let Ok(mut state) = omp_core::sidebar_state::ProjectsState::load(&self.dirs) {
            if name.is_empty() {
                state.session_names.remove(&id);
            } else {
                state.session_names.insert(id.clone(), name.clone());
            }
            if let Err(error) = state.save(&self.dirs) {
                log::warn!("保存会话名失败：{error}");
            }
        }
        if !name.is_empty() {
            if let Some(session) = self.sessions.iter_mut().find(|session| session.id == id) {
                session.title = name.clone();
            }
        }
        self.actor.send(Command::Rename {
            task_id: id,
            name,
        });
        cx.emit(UiEvent::SessionsChanged);
        cx.notify();
    }

    /// 会话显示名：内存覆盖优先，其次磁盘目录里的标题。
    pub fn session_display_title(&self, session: &SessionMeta) -> String {
        self.session_name_overrides
            .get(&session.id)
            .map(|title| title.trim())
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| session.title.clone())
    }

    /// 会话信息栏（转录区顶部那一条）是否展开。
    ///
    /// 三态：手动切过就按手动值，没切过就按「会话信息栏默认展开」设置。
    pub fn info_bar_expanded(&self, session: &str) -> bool {
        self.session_ui
            .peek(session)
            .and_then(|state| state.info_bar_expanded)
            .unwrap_or(self.info_bar_default_expanded)
    }

    /// 点击顶栏会话名：展开 / 收起当前会话的信息栏。
    pub fn toggle_info_bar(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_id.clone() else {
            return;
        };
        let next = !self.info_bar_expanded(&id);
        self.session_ui
            .mutate(&id, |state| state.info_bar_expanded = Some(next));
        cx.notify();
    }

    /// 引擎给新会话的默认名（`session_info_update` 里没带名字时的兜底）。
    ///
    /// 它不是用户起的名：自动命名要把它当「还没名字」处理，否则新会话永远停在
    /// 「新会话」而不会按首条消息生成标题。
    const ENGINE_DEFAULT_TITLE: &'static str = "新会话";

    /// 会话是否还没有真正的名字（磁盘标题为空或仍是引擎默认名）。
    fn session_is_unnamed(session: &SessionMeta) -> bool {
        let title = session.title.trim();
        title.is_empty() || title == Self::ENGINE_DEFAULT_TITLE
    }

    /// 新会话的首条消息：挂一次自动命名。
    ///
    /// 命名时机对齐 Tauri：先把「待命名」标志位同步认领（避免总结冷启动期间
    /// 用户又发一条，两路各写一次标题互相覆盖），再异步问模型。
    ///
    /// 整条消息只有斜杠命令时不需要问模型：命令本身就是会话名。
    fn arm_auto_name(&mut self, id: &str, message: &str, cx: &mut Context<Self>) {
        if self.pending_auto_names.contains_key(id) {
            return;
        }
        // 已经有名字的会话不重命名（历史会话 / 用户手动改过名）。
        if let Some(session) = self.sessions.iter().find(|session| session.id == id) {
            if !Self::session_is_unnamed(session) {
                return;
            }
        }
        // 内存覆盖里已有名字（刚命名过）也不重命名。
        if self
            .session_name_overrides
            .get(id)
            .is_some_and(|title| !title.trim().is_empty())
        {
            return;
        }
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return;
        }
        // 先认领：同一会话只命名一次。
        self.pending_auto_names.insert(id.to_owned(), trimmed.to_owned());
        if crate::session_namer::is_command_only_message(trimmed) {
            let title = crate::session_namer::derive_title(trimmed, None);
            self.apply_auto_name(id, title, cx);
            return;
        }
        // 命令 + 普通词：命令片段剔除后再交给模型总结。
        let (body, _) = crate::session_namer::strip_slash_commands(trimmed);
        if body.is_empty() {
            let title = crate::session_namer::derive_title(trimmed, None);
            self.apply_auto_name(id, title, cx);
            return;
        }
        let model = self.selected_model.clone();
        let cwd = self
            .active_session()
            .map(|session| session.cwd.clone())
            .or_else(|| self.active_cwd.clone())
            .unwrap_or_else(|| ".".into());
        let dirs = self.dirs.clone();
        let instruction = crate::session_namer::build_instruction(&body);
        let weak = cx.weak_entity();
        // 闭包是 'static 的：id / trimmed 得先转成拥有所有权的副本。
        let id = id.to_owned();
        let trimmed = trimmed.to_owned();
        cx.spawn(async move |_, cx| {
            // 总结失败 / 超时 / 无模型：回落截取式命名，不打断用户流程。
            let summarized = if model.trim().is_empty() {
                None
            } else {
                blocking_task(cx, move || {
                    crate::oneshot::ask_cancellable_with(
                        &dirs,
                        &cwd,
                        &model,
                        &instruction,
                        "minimal",
                        crate::session_namer::NAME_CLI_FLAGS
                            .iter()
                            .map(|flag| flag.to_string())
                            .collect(),
                        crate::session_namer::NAME_ALLOWED_TOOLS
                            .iter()
                            .map(|tool| tool.to_string())
                            .collect(),
                        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    )
                })
                .await
                .ok()
            };
            let title = crate::session_namer::derive_title(
                &trimmed,
                summarized.as_deref(),
            );
            let _ = weak.update(cx, |wb, cx| {
                wb.apply_auto_name(&id, title, cx);
            });
        })
        .detach();
    }

    /// 落会话名：写回侧栏覆盖名 + 通知引擎改名（写进会话文件）。
    fn apply_auto_name(&mut self, id: &str, title: String, cx: &mut Context<Self>) {
        // 异步总结回来时会话可能已经从临时 id 迁成真实 id：写到真实 id 上。
        let id = self
            .session_id_aliases
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_owned());
        self.pending_auto_names.remove(&id);
        if title.trim().is_empty() {
            return;
        }
        self.set_session_name(id, title, cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.actor.send(Command::LoadCatalog);
        self.last_catalog_refresh = Instant::now();
        self.refreshing = true;
        cx.notify();
    }

    pub fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let mut changed = self.drain_updates(cx);
        // 提示词数据或项目业务类型在设置/侧栏/控制接口里改动后，刷新快捷提示词条。
        if self.prompts_stamp != Some(self.quick_prompts_stamp()) {
            self.refresh_quick_prompts();
            changed = true;
            cx.notify();
        }
        // 按 id 打开会话的后台查盘回填：找到就打开，找不到报错。
        let lookup_done = self
            .pending_session_lookup
            .as_ref()
            .is_some_and(|pending| pending.ready.load(std::sync::atomic::Ordering::SeqCst));
        if lookup_done {
            if let Some(pending) = self.pending_session_lookup.take() {
                match pending.receiver.try_recv() {
                    Ok((_, Some(session))) if self.active_id == pending.base_active => {
                        self.open_session(&session, cx)
                    }
                    Ok((_, Some(_))) => {}
                    Ok((requested, None)) if self.active_id == pending.base_active => {
                        self.error = Some(format!("找不到会话 {requested}"));
                        cx.notify();
                    }
                    Ok((_, None)) => {}
                    Err(_) => self.pending_session_lookup = Some(pending),
                }
            }
        }
        // 后台 git 探测回填：结果属于当前工作区才应用并触发重绘。
        let git_result = self.git_pending.as_ref().and_then(|(pending, receiver)| {
            receiver
                .try_recv()
                .ok()
                .map(|inspection| (pending.clone(), inspection))
        });
        if let Some((pending_cwd, inspection)) = git_result {
            self.git_pending = None;
            self.git_cache = Some((pending_cwd.clone(), inspection.clone()));
            if self.active_cwd.as_deref() == Some(pending_cwd.as_str()) {
                self.apply_git_inspection(inspection);
                changed = true;
                cx.notify();
            }
        }
        self.emit_cross_session_plan_notices(cx);
        // 审批一小时有效期与忙闲状态变化均通过同一轮询刷新侧栏提醒；
        // 只在集合变化时触发重绘，审批等待期间不每秒全量重绘。
        let awaiting: std::collections::HashSet<String> = self
            .sessions
            .iter()
            .filter(|session| self.is_awaiting_input(&session.id, now_ms))
            .map(|session| session.id.clone())
            .collect();
        if awaiting != self.awaiting_sessions {
            let newly: Vec<String> = awaiting
                .iter()
                .filter(|id| !self.awaiting_sessions.contains(*id))
                .cloned()
                .collect();
            self.awaiting_sessions = awaiting;
            changed = true;
            for id in newly {
                // 跨项目会话有引擎 awaiting-ui 事件与 CrossSessionAwaitingUi 提醒，不重复弹卡片。
                if self.cross_sessions.contains(&id)
                    || self
                        .cross_sessions
                        .iter()
                        .any(|raw| self.resolve_session_id(raw) == id.as_str())
                {
                    continue;
                }
                let title = self
                    .sessions
                    .iter()
                    .find(|session| session.id == id)
                    .map(|session| {
                        let title = session.title.trim();
                        if title.is_empty() {
                            session.id.clone()
                        } else {
                            title.to_string()
                        }
                    })
                    .unwrap_or_else(|| id.clone());
                cx.emit(UiEvent::SessionAwaitingInput { task_id: id, title });
            }
        }
        changed |= self.tick_ask_timeouts(cx);
        // 待发送队列自动出队：回合结束后把队首依次发出去。
        // 不只在 `drain_updates` 里做——那一轮可能没有新帧（会话安静），
        // 队列就会一直卡着不发。
        changed |= self.drain_queues(cx);
        if self.last_catalog_refresh.elapsed() >= Duration::from_secs(30) {
            self.actor.send(Command::LoadCatalog);
            self.last_catalog_refresh = Instant::now();
        }
        if self.last_idle_badge_refresh.elapsed() >= Duration::from_secs(30) {
            self.last_idle_badge_refresh = Instant::now();
            changed |= self.refresh_idle_badges();
        }
        if self.last_auto_compact_check.elapsed()
            >= Duration::from_millis(omp_core::auto_compact::CHECK_INTERVAL_MS as u64)
        {
            self.last_auto_compact_check = Instant::now();
            self.run_auto_compact(cx);
        }
        self.load_model_catalog(cx);
        changed
    }

    fn emit_cross_session_plan_notices(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.cross_sessions.iter().cloned().collect();
        for raw_id in ids {
            let id = self.resolve_session_id(&raw_id).to_owned();
            if self.is_session_busy(&id) {
                continue;
            }
            let Some(anchor_id) = self
                .scan_pending(&id)
                .and_then(|(plan, confirmation)| plan.or(confirmation))
            else {
                continue;
            };
            if self
                .viewed_plans
                .get(&id)
                .is_some_and(|viewed| viewed.contains(&anchor_id))
            {
                continue;
            }
            let edge = (id.clone(), anchor_id.clone(), "plan".to_string());
            if !self.cross_session_awaiting_edges.insert(edge) {
                continue;
            }
            let session = self.sessions.iter().find(|session| session.id == id);
            let cwd = session.map(|session| session.cwd.clone()).unwrap_or_default();
            let title = session.map(|session| session.title.clone()).unwrap_or_default();
            let project = cwd.rsplit(['/', '\\']).next().unwrap_or(&cwd).to_string();
            let event = omp_core::cross_session::CrossSessionEvent {
                tab_id: id.clone(),
                cwd: cwd.clone(),
                title,
                request_id: anchor_id,
                method: "plan".into(),
            };
            let (notice_title, message) =
                omp_core::cross_session::awaiting_ui_notice(&event, &project);
            cx.emit(UiEvent::CrossSessionAwaitingUi {
                title: notice_title,
                message,
                tab_id: id,
                cwd,
                request_id: event.request_id,
                method: event.method,
            });
        }
    }

    /// 30 秒一轮：越界压缩 → 空闲退出 → 存活会话上限驱逐（对应 `useAutoCompact.ts`）。
    fn run_auto_compact(&mut self, cx: &mut Context<Self>) {
        if self.running.is_empty() {
            return;
        }
        let settings = crate::settings::store::load(&self.dirs).unwrap_or_default();
        let now_ms = now_unix_ms();
        let auto_settings = omp_core::auto_compact::AutoCompactSettings {
            idle_exit_enabled: settings.idle_exit,
            idle_exit_minutes: settings.idle_exit_minutes,
            max_live_sessions: settings.max_sessions.max(2) as usize,
        };
        let armed = omp_core::auto_compact::live_limit_armed(
            omp_core::perf::last_working_set(),
            settings.memory_threshold_gb.max(0) as u64,
        );
        // 空闲退出只评估进程仍存活的会话：不在 alive 里的历史 id 即使残留帧时间也不能重复弹卡片。
        let live_ids: Vec<String> = self
            .alive
            .iter()
            .filter(|id| self.running.contains_key(*id))
            .map(|id| self.resolve_session_id(id).to_owned())
            .collect();
        let sessions: Vec<omp_core::auto_compact::AutoCompactSession> = live_ids
            .iter()
            .map(|id| {
                let transcript = self.transcripts.get(id);
                let title = transcript
                    .map(|transcript| transcript.session_name.clone())
                    .filter(|name| !name.is_empty())
                    .or_else(|| {
                        self.sessions
                            .iter()
                            .find(|session| &session.id == id)
                            .map(|session| session.title.clone())
                    })
                    .unwrap_or_else(|| id.clone());
                omp_core::auto_compact::AutoCompactSession {
                    tab_id: id.clone(),
                    title,
                    busy: self.is_session_busy(id),
                    keep_alive: self.keep_alive.contains(id),
                    mirrored: false,
                    remote: false,
                    context_tokens: transcript.and_then(|transcript| transcript.context_tokens),
                    context_window: transcript.and_then(|transcript| transcript.context_window),
                    last_frame_at_ms: self.last_frame_at.get(id).copied().unwrap_or(0),
                    has_queued: self
                        .queues
                        .get(id)
                        .is_some_and(|queue| !queue.is_empty()),
                }
            })
            .collect();
        let actions = self.auto_compact.evaluate(now_ms, &auto_settings, &sessions);
        for action in actions {
            match action {
                omp_core::auto_compact::AutoCompactAction::CompactOverflow { tab_id } => {
                    self.actor.send(Command::Rpc {
                        task_id: tab_id,
                        command: "compact".into(),
                        params: serde_json::json!({}),
                        tag: omp_core::context_guard::COMPACT_TAG.into(),
                    });
                }
                omp_core::auto_compact::AutoCompactAction::IdleExit {
                    tab_id,
                    title,
                    idle_minutes,
                } => {
                    self.shutdown_session(&tab_id);
                    my_gpui_kit::services::toast_info(cx, format!("会话「{title}」空闲 {idle_minutes} 分钟，已退出"));
                }
            }
        }
        crate::live_sessions::enforce_live_limit(self, auto_settings.max_live_sessions, armed);
    }

    /// 可释放的空闲会话：存活、不忙、未保活（与 Tauri `idleLiveSessions` 同口径，当前打开的也释放）。
    pub(crate) fn idle_session_ids(&self) -> Vec<String> {
        self.sessions
            .iter()
            .map(|session| session.id.clone())
            .filter(|id| {
                self.is_session_live(id)
                    && !self.is_session_busy(id)
                    && !self.keep_alive.contains(id)
            })
            .collect()
    }

    /// 一键释放空闲的后台会话进程。
    /// 返回实际释放的数量；会话历史保留，再点会话或发送消息即 resume 重开。
    pub(crate) fn release_idle_sessions(&mut self) -> usize {
        let idle = self.idle_session_ids();
        for id in &idle {
            self.shutdown_session(id);
        }
        idle.len()
    }

    /// 结束一个存活会话进程并清理内存态（空闲退出 / 存活上限驱逐）。
    pub(crate) fn shutdown_session(&mut self, id: &str) {
        // 预热进程被关掉时必须同步清掉 prewarm，否则发送时会复用已死的预热 id。
        if self.matches_prewarm(id) {
            self.discard_prewarm(false);
        }
        self.actor.send(Command::Shutdown {
            task_id: id.to_owned(),
        });
        // alive 可能按临时 id 或真实 id 记账：两套键一起清，否则被驱逐的会话会一直留在 alive。
        let keys = [id.to_owned(), self.resolve_session_id(id).to_owned()];
        // 被关掉的进程不会再写盘：未落盘的 pending 会话立即摘掉，避免侧栏留下点不开的「新会话」。
        self.pending_sessions.remove(&keys[0]);
        self.pending_sessions.remove(&keys[1]);
        for key in &keys {
            self.running.remove(key);
            self.queues.remove(key);
            self.keep_alive.remove(key);
            self.starting_sessions.remove(key);
            self.last_frame_at.remove(key);
            self.alive.remove(key);
        }
        // 主动停止记 Stopped：否则随后的 Closed 会把未完成回合计成 Crashed（红点）。
        // 只更新已存在的未结束记录：从未发过消息的会话不能被写成永久 Stopped 记录。
        let mut changed = false;
        for key in &keys {
            if self.run_state.is_unfinished(key) {
                changed |= self.run_state.transition(
                    key,
                    omp_core::session_run_state::RunPhase::Stopped,
                    "",
                    0,
                    now_unix_ms(),
                );
            }
        }
        if changed {
            self.persist_run_state();
        }
    }

    fn ensure_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.is_none() {
            let input: Entity<my_gpui_kit::TextareaState> =
                window.use_keyed_state("workbench-composer-state", cx, |window, cx| {
                    my_gpui_kit::TextareaState::new(window, cx)
                        .auto_grow(2, crate::welcome_view::COMPOSER_MAX_ROWS)
                });
            input.update(cx, |input, cx| {
                input.set_placeholder(
                    my_gpui_kit::SharedString::from(
                        "输入消息，Enter 发送，Shift+Enter 换行，/ 查看命令，@ 引用文件",
                    ),
                    window,
                    cx,
                );
                input.set_submit_on_enter(true, cx);
            });
            let subscription = cx.subscribe(
                &input,
                |this,
                 input: Entity<my_gpui_kit::TextareaState>,
                 event: &my_gpui_kit::component::input::InputEvent,
                 cx: &mut Context<Self>| {
                    // 只有用户编辑才是草稿；PressEnter/焦点事件不写草稿：Enter 发送后输入框
                    // 尚未重绘清空时，PressEnter 会把已发送文本重新写回 drafts。
                    if this.programmatic_input
                        || !matches!(event, my_gpui_kit::component::input::InputEvent::Change)
                    {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
                    let history_key = this.history_key();
                    this.prompt_history.exit(&history_key);
                    this.update_completion(cx);
                    if let Some(id) = &this.active_id {
                        this.drafts.insert(id.clone(), value.clone());
                    } else if let Some(cwd) = &this.active_cwd {
                        this.drafts.insert(format!("welcome:{cwd}"), value);
                    }
                    this.record_welcome_draft();
                    this.persist_welcome_drafts();
                },
            );
            let search: Entity<my_gpui_kit::InputState> =
                window.use_keyed_state("workbench-model-search-state", cx, |window, cx| {
                    my_gpui_kit::InputState::new(window, cx)
                });
            let search_entity = search.clone();
            let search_subscription = cx.subscribe(
                &search,
                move |this, _, _: &my_gpui_kit::component::input::InputEvent, cx| {
                    this.model_query = search_entity.read(cx).value().to_string();
                    cx.notify();
                },
            );
            self.model_search = Some(search);
            self.model_search_subscription = Some(search_subscription);
            self.composer = Some(input);
            self.composer_subscription = Some(subscription);
        }
    }

    fn project_bar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        live_sessions: Entity<crate::live_sessions::LiveSessions>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let active = self.active_id.is_some();
        let session = self.active_session().cloned();
        let project = session
            .as_ref()
            .map(|session| self.project_display_name(&session.cwd))
            .or_else(|| {
                self.active_cwd
                    .as_ref()
                    .map(|path| self.project_display_name(path))
            })
            .unwrap_or_else(|| "选择项目后开始".into());
        let title = session
            .as_ref()
            .map(|session| self.session_display_title(session))
            .unwrap_or_default();
        // 会话名药丸的箭头方向：展开时朝下（收起），收起时朝上（展开）。
        let info_bar_expanded = self
            .active_id
            .as_deref()
            .map(|id| self.info_bar_expanded(id))
            .unwrap_or(true);
        let branch = self.selected_branch.clone().unwrap_or_default();
        let in_worktree = session
            .as_ref()
            .is_some_and(|session| self.worktree_owners.is_worktree_workspace(&session.cwd));
        let lean = session
            .as_ref()
            .map(|session| session.lean)
            .unwrap_or(self.lean);
        let weak = Rc::new(cx.weak_entity());
        let tools: [(&str, &str, &str, UiEvent); 3] = [
            ("topbar-git", "Share", "Git 管理", UiEvent::OpenGit),
            (
                "topbar-terminal",
                "Terminal",
                "终端",
                UiEvent::ToggleTerminalDock,
            ),
            (
                "topbar-stats",
                "DataLine",
                "会话统计",
                UiEvent::OpenSessionStats(None),
            ),
        ];
        // 分支 chip 与精简徽标同一形态：worktree 检出或精简启动时用强调色。
        let chip = |id: &'static str,
                    highlight: bool,
                    icon: &'static str,
                    text: String,
                    badge: Option<&'static str>,
                    tip: String| {
            let mut content = div()
                .h(px(26.0))
                .max_w(px(260.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(8.0))
                .border_1()
                .border_color(if highlight { p.accent } else { p.bg_elevated })
                .bg(if highlight {
                    p.accent_subtle
                } else {
                    p.bg_elevated
                })
                .text_xs()
                .text_color(if highlight {
                    p.accent
                } else {
                    p.text_secondary
                })
                .child(MyIcon::new(icon).size(px(crate::ui_metrics::icon::INLINE)))
                .child(div().min_w_0().truncate().child(text));
            if let Some(badge) = badge {
                content = content.child(
                    div()
                        .px_1()
                        .rounded(px(4.0))
                        .bg(p.accent)
                        .text_color(p.accent_fg)
                        .text_xs()
                        .child(badge),
                );
            }
            my_gpui_kit::MyTooltip::new(id, tip).child(content)
        };
        div()
            .h(px(44.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    // 项目名 / 芯片（可点，不在拖动区里）
                    .child(if active {
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(360.0))
                            .h(px(26.0))
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded(px(8.0))
                            .bg(p.bg_elevated)
                            .text_xs()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child(MyIcon::new("FolderOpened").size(px(crate::ui_metrics::icon::INLINE)))
                            .child(div().min_w_0().truncate().child(project))
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(360.0))
                            .child(self.project_menu("project-select", &weak, cx))
                            .into_any_element()
                    })
                    .when(!branch.is_empty(), |this| {
                        this.child(chip(
                            "topbar-branch-chip",
                            in_worktree,
                            "Share",
                            branch.clone(),
                            in_worktree.then_some("worktree"),
                            if in_worktree {
                                format!(
                                    "本会话在独立 worktree 中检出分支 {branch}，主检出目录未改动"
                                )
                            } else {
                                branch.clone()
                            },
                        ))
                    })
                    .when(lean, |this| {
                        this.child(chip(
                            "topbar-lean-chip",
                            true,
                            "Lightning",
                            "精简".into(),
                            None,
                            "本会话以精简模式启动，注入的上下文更少".into(),
                        ))
                    })
                    // 可拖动区域：只盖空白处。把窗口拖动的区域不能包住可点击控件
                    // （Windows 上整块被当成标题栏，控件收不到点击）。
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .window_control_area(my_gpui_kit::WindowControlArea::Drag),
                    )
                    .child(if active {
                        let weak = weak.clone();
                        // 单击展开/收起信息栏，双击确保展开（会话详情）；MyButton 拿不到点击次数，所以用底层按钮。
                        my_gpui_kit::component::button::Button::new("topbar-session-name")
                            .h(px(26.0))
                            .max_w(px(360.0))
                            .px_2()
                            .rounded(px(8.0))
                            .text_sm()
                            .accessibility_label(if title.is_empty() {
                                "未命名会话".to_string()
                            } else {
                                title.clone()
                            })
                            .on_click(move |event, _, cx| {
                                let event_kind = if event.click_count() >= 2 {
                                    UiEvent::ToggleSessionDetails
                                } else {
                                    UiEvent::ToggleInfoBar
                                };
                                emit_to(weak.clone(), event_kind, cx)
                            })
                            .child(div().min_w_0().truncate().child(if title.is_empty() {
                                "未命名会话".to_string()
                            } else {
                                title.clone()
                            }))
                            .child(MyIcon::new(if info_bar_expanded {
                                "ChevronDown"
                            } else {
                                "ChevronUp"
                            })
                            .size(px(crate::ui_metrics::icon::CHEVRON))
                            .color(p.text_tertiary))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    // 右侧空白同样是拖动区（空白处无控件可点）。
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .window_control_area(my_gpui_kit::WindowControlArea::Drag),
                    ),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(div().h_full().flex().items_center().child(live_sessions))
                    .child({
                        let mut menu =
                            my_gpui_kit::MyDropdown::new("topbar-open-with", "打开方式")
                                .width(px(180.0))
                                .placement(my_gpui_kit::DropdownPlacement::BottomEnd)
                                .trigger(
                                    div()
                                        .h(px(26.0))
                                        .px_1()
                                        .flex()
                                        .items_center()
                                        .gap_0p5()
                                        .rounded(px(8.0))
                                        .hover(|this| this.bg(p.bg_elevated))
                                        .child(
                                            MyIcon::new("FolderOpened")
                                                .size(px(crate::ui_metrics::icon::BUTTON))
                                                .color(p.text_secondary),
                                        )
                                        .child(
                                            MyIcon::new("ChevronDown")
                                                .size(px(crate::ui_metrics::icon::CHEVRON))
                                                .color(p.text_disabled),
                                        ),
                                );
                        menu = menu.item(
                            my_gpui_kit::MyDropdownItem::new("资源管理器")
                                .icon("FolderOpened")
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| emit_to(weak.clone(), UiEvent::OpenFolder, cx)
                                }),
                        );
                        menu.item(my_gpui_kit::MyDropdownItem::new("VS Code").on_click({
                            let weak = weak.clone();
                            move |_, cx| emit_to(weak.clone(), UiEvent::OpenInVsCode, cx)
                        }))
                        .into_any_element()
                    })
                    // 上下文与能力面板由会话状态条承载，顶栏只保留通用工具入口。
                    .children(tools.into_iter().map(|(id, icon, label, event)| {
                        let weak = weak.clone();
                        my_gpui_kit::MyIconButton::new(id, icon)
                            .accessibility_label(label)
                            .tooltip(label)
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .on_click(move |_, cx| emit_to(weak.clone(), event.clone(), cx))
                            .into_any_element()
                    })),
            )
            .child(
                my_gpui_kit::MyWindowControls::new("main-window")
                    .height(px(44.0))
                    .icon_size(px(16.0))
                    .on_maximize(|window, _| my_gpui_shell::toggle_maximize(window))
                    .on_close(|window, cx| {
                        // 对齐 Tauri 版：关闭按钮只隐藏到托盘，托盘「退出」才结束进程。
                        if !crate::window_host::hide_to_tray(window) {
                            omp_core::host::quiesce_all();
                            cx.quit();
                        }
                    }),
            )
    }

    fn project_menu(
        &self,
        id: &str,
        weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let label = self
            .active_cwd
            .as_ref()
            .map(|path| self.project_display_name(path))
            .unwrap_or_else(|| "选择项目".into());
        let p = my_gpui_kit::palette(cx);
        let mut menu = my_gpui_kit::MyDropdown::new(id, label.clone())
            .width(px(240.0))
            .searchable("搜索项目")
            .trigger(
                my_gpui_kit::component::button::Button::new(format!("{id}-picker-action"))
                    .h(px(26.0))
                    .max_w(px(520.0))
                    .px_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .text_xs()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .accessibility_label(label.clone())
                    .child(MyIcon::new("FolderOpened").size(px(crate::ui_metrics::icon::INLINE)))
                    .child(div().min_w_0().truncate().child(label))
                    .child(
                        MyIcon::new("ChevronDown")
                            .size(px(crate::ui_metrics::icon::CHEVRON))
                            .color(p.text_disabled),
                    ),
            );
        for (path, label) in self.project_options() {
            let weak = weak.clone();
            let selected = path.clone();
            menu = menu.item(
                my_gpui_kit::MyDropdownItem::new(label).on_click(move |_, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |wb, cx| wb.select_project(selected.clone(), cx));
                    }
                }),
            );
        }
        let remote_weak = weak.clone();
        menu = menu.item(
            my_gpui_kit::MyDropdownItem::new("新建远程项目").on_click(move |_, cx| {
                if let Some(entity) = remote_weak.upgrade() {
                    entity.update(cx, |_, cx| cx.emit(UiEvent::OpenRemoteProject));
                }
            }),
        );
        let _ = cx;
        menu
    }

    fn welcome(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = Rc::new(cx.weak_entity());
        crate::welcome_view::render_welcome(self, &weak, window, cx)
    }

    fn composer(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = Rc::new(cx.weak_entity());
        crate::welcome_view::render_session_composer(self, &weak, window, cx)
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

pub fn greeting() -> &'static str {
    greeting_for_hour(chrono::Local::now().hour())
}

fn greeting_for_hour(hour: u32) -> &'static str {
    match hour {
        0..=5 => "夜深了，继续攻克问题",
        6..=11 => "早上好呀，新的一天开始啦",
        12..=17 => "下午好，保持节奏",
        _ => "晚上好，收个尾再休息",
    }
}

fn approval_fields_input(_method: &str, value: String) -> serde_json::Value {
    crate::ui_request::value_fields(value)
}
pub(crate) fn mode_code(mode: &str) -> &'static str {
    match mode {
        "规划" | "plan" => "plan",
        "确认" | "confirm" => "confirm",
        "完全" | "full" => "full",
        _ => "edit",
    }
}

pub fn approval_mode(mode: &str) -> Option<&'static str> {
    match mode {
        "规划" | "确认" => Some("always-ask"),
        "编辑" => Some("write"),
        "完全" => Some("yolo"),
        _ => None,
    }
}
/// 测试用的会话状态快照（各测试模块共用）。
#[cfg(test)]
fn ask_test_status() -> StatusSnapshot {
    StatusSnapshot {
        app_version: "test",
        omp_version: "test".into(),
        omp_executable: None,
        install_state: crate::InstallState::Missing,
        omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
        omp_recommended_version: None,
        omp_minimum_version: None,
        data_dir: std::path::PathBuf::from("data"),
        log_dir: std::path::PathBuf::from("logs"),
        architecture: "x86_64",
        runtime_arch: "x86_64",
        runtime_error: None,
    }
}

/// 测试宿主目录（进程内共享）。
#[cfg(test)]
fn ask_test_host() -> &'static tempfile::TempDir {
    static HOST: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "ask-timeout-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs);
        temp
    })
}

/// 测试用的工作台宿主（各测试模块共用）。
#[cfg(test)]
fn ask_test_workbench(
    cx: &mut my_gpui_kit::TestAppContext,
) -> (
    my_gpui_kit::Entity<Workbench>,
    my_gpui_kit::AnyWindowHandle,
    tempfile::TempDir,
) {
    ask_test_host();
    let temp = tempfile::tempdir().unwrap();
    let dirs = omp_core::host::AppDirs::new(
        "ask-timeout-window",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    assert!(omp_core::app_state::initialize(&dirs));
    let values = crate::settings::store::SettingsValues {
        ask_timeout_enabled: true,
        ask_timeout_minutes: 1,
        ..Default::default()
    };
    crate::settings::store::save(&dirs, &values).unwrap();
    cx.update(|app| my_gpui_kit::init(app));
    let entity_cell = Rc::new(std::cell::RefCell::new(None));
    let build = entity_cell.clone();
    let window: my_gpui_kit::AnyWindowHandle = cx
        .open_window(
            my_gpui_kit::size(my_gpui_kit::px(1100.0), my_gpui_kit::px(760.0)),
            |window, cx| {
                let entity = cx.new(|_| Workbench::new(dirs, ask_test_status()));
                *build.borrow_mut() = Some(entity.clone());
                my_gpui_kit::component::Root::new(entity, window, cx)
            },
        )
        .into();
    let entity = entity_cell.borrow().clone().unwrap();
    (entity, window, temp)
}

#[cfg(test)]
mod default_tests {
    use super::*;

    #[test]
    fn greeting_covers_every_time_boundary() {
        assert_eq!(greeting_for_hour(0), "夜深了，继续攻克问题");
        assert_eq!(greeting_for_hour(5), "夜深了，继续攻克问题");
        assert_eq!(greeting_for_hour(6), "早上好呀，新的一天开始啦");
        assert_eq!(greeting_for_hour(11), "早上好呀，新的一天开始啦");
        assert_eq!(greeting_for_hour(12), "下午好，保持节奏");
        assert_eq!(greeting_for_hour(17), "下午好，保持节奏");
        assert_eq!(greeting_for_hour(18), "晚上好，收个尾再休息");
        assert_eq!(greeting_for_hour(23), "晚上好，收个尾再休息");
    }

    #[test]
    fn prompt_keeps_slash_commands_verbatim() {
        let command = "/skill:demo --flag value";
        assert_eq!(plan_prompt("规划", true, false, command), command);
    }

    #[test]
    fn smart_plan_only_augments_non_plan_modes() {
        assert!(plan_prompt("编辑", true, false, "改一下").contains("先判断任务复杂度"));
        assert!(!plan_prompt("规划", true, false, "改一下").contains("先判断任务复杂度"));
        assert!(!plan_prompt("编辑", false, false, "改一下").contains("先判断任务复杂度"));
    }

    #[test]
    fn engine_plan_mode_drops_client_plan_directive() {
        // 支持 /plan 的引擎：规划档由引擎接管，不再注入客户端提示词前缀。
        assert_eq!(plan_prompt("规划", true, true, "改一下"), "改一下");
        assert_eq!(plan_prompt("plan", false, true, "改一下"), "改一下");
        // 旧引擎退回原口径。
        assert!(plan_prompt("规划", true, false, "改一下").contains("先输出完整实施计划"));
        // 其他档位不受影响。
        assert!(plan_prompt("编辑", false, true, "改一下").contains("允许直接编辑文件"));
    }

    #[test]
    fn default_mode_and_explicit_mode_use_stable_codes() {
        assert_eq!(mode_code("规划"), "plan");
        assert_eq!(mode_code("确认"), "confirm");
        assert_eq!(mode_code("编辑"), "edit");
        assert_eq!(mode_code("完全"), "full");
        assert_eq!(default_mode_label(mode_code("规划")), "规划");
    }

    #[test]
    fn strip_mode_directives_hides_generated_gpui_and_legacy_prompts() {
        let gpui = plan_prompt("完全", true, false, "测试");
        assert_eq!(strip_mode_directives(&gpui), "测试");
        let plan = plan_prompt("规划", false, false, "改一下");
        assert_eq!(strip_mode_directives(&plan), "改一下");
        let legacy = "【完全访问】以下为对话模式设定。\n\n【智能计划】旧指令\n\n测试正文";
        assert_eq!(strip_mode_directives(legacy), "测试正文");
        let mixed = format!("【智能计划】旧指令\n\n{gpui}");
        assert_eq!(strip_mode_directives(&mixed), "测试");
    }

    #[test]
    fn strip_mode_directives_preserves_commands_middle_text_and_attachments() {
        assert_eq!(strip_mode_directives("/skill:demo"), "/skill:demo");
        let middle = "前面\n[完全访问档：直接执行任务与必要命令，不再请求确认。]\n正文";
        assert_eq!(strip_mode_directives(middle), middle);
        let only_directive = "【完全访问】只有指令\n\n";
        assert_eq!(strip_mode_directives(only_directive), only_directive);
        let partial = "【完全访问】没有空行结尾";
        assert_eq!(strip_mode_directives(partial), partial);
        let attachment = plan_prompt("完全", false, false, "测试\n\n附件：\nC:/tmp/a.txt");
        assert_eq!(
            strip_mode_directives(&attachment),
            "测试\n\n附件：\nC:/tmp/a.txt"
        );
    }

    #[test]
    fn normalize_prompt_text_matches_with_and_without_directives() {
        // 引擎回显可能带指令也可能不带；归一化后两者要相等。
        let with = plan_prompt("完全", true, false, "你好");
        let without = "你好";
        assert_eq!(normalize_prompt_text(&with), normalize_prompt_text(without));
        assert_eq!(normalize_prompt_text(&with), "你好");
        // 首尾空白不参与比对。
        assert_eq!(normalize_prompt_text("  你好  "), "你好");
    }

    #[my_gpui_kit::test]
    fn run_state_error_clears_sent_prompts_and_restores_the_draft(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            let task_id = "gpui-new-busy";
            workbench.active_id = Some(task_id.into());
            workbench.transcripts.insert(task_id.into(), Transcript::default());
            workbench.drafts.insert(task_id.into(), "你好".into());
            workbench
                .sent_prompts
                .insert(task_id.into(), vec![("你好".into(), 0, Some("你好".into()))]);
            workbench.running.insert(task_id.into(), true);
            assert!(workbench.is_session_busy(task_id), "发送态挂起时会话是忙的");

            workbench.apply_run_state(task_id, false, Some("发送失败：没有运行中的会话".into()));

            assert!(!workbench.is_session_busy(task_id), "失败后必须解除忙状态");
            assert_eq!(
                workbench.failures.get(task_id).map(String::as_str),
                Some("发送失败：没有运行中的会话")
            );
            assert_eq!(workbench.pending_draft.as_deref(), Some("你好"), "草稿要还原回输入框");
            assert!(!workbench.pending_clear);
        });
    }

    #[my_gpui_kit::test]
    fn turn_finished_clears_sent_prompts_even_without_echo_match(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            let task_id = "gpui-new-turn-end";
            workbench.active_id = Some(task_id.into());
            let mut transcript = Transcript::default();
            transcript.messages.push(omp_core::session_transcript::TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "引擎改写后的文本".into(),
                ..Default::default()
            });
            workbench.transcripts.insert(task_id.into(), transcript);
            workbench
                .sent_prompts
                .insert(task_id.into(), vec![("原始发送文本".into(), 0, Some("原始发送文本".into()))]);
            workbench.running.insert(task_id.into(), true);
            assert!(workbench.is_session_busy(task_id), "回合未结束时会话是忙的");

            workbench.running.insert(task_id.into(), false);
            assert!(
                workbench.turn_finished(task_id, cx),
                "回合结束必须清掉未匹配回显的发送记录"
            );

            assert!(workbench.sent_prompts.get(task_id).is_none());
            assert!(!workbench.is_session_busy(task_id), "回合结束后必须解除忙状态");
        });
    }

    #[my_gpui_kit::test]
    fn closed_clears_sent_prompts_and_restores_user_input_only(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            let task_id = "gpui-new-closed";
            workbench.active_id = Some(task_id.into());
            workbench.drafts.insert(task_id.into(), "你好".into());
            workbench
                .sent_prompts
                .insert(task_id.into(), vec![("你好".into(), 0, Some("你好".into()))]);
            assert!(workbench.is_session_busy(task_id));

            workbench.apply_closed(task_id);

            assert!(!workbench.is_session_busy(task_id), "会话关闭后必须解除忙状态");
            assert_eq!(workbench.pending_draft.as_deref(), Some("你好"));

            // 自动预置提示词不污染输入框。
            workbench.pending_draft = None;
            workbench
                .sent_prompts
                .insert(task_id.into(), vec![("预置提示词".into(), 0, None)]);
            workbench.apply_closed(task_id);
            assert!(workbench.pending_draft.is_none(), "自动提示词不应回填输入框");
        });
    }

}

impl Workbench {}

pub fn default_mode_label(mode: &str) -> &'static str {
    match mode {
        "plan" => "规划",
        "confirm" => "确认",
        "full" => "完全",
        _ => "编辑",
    }
}

const DIRECTIVE_PLAN: &str =
    "先输出完整实施计划，列出步骤、涉及文件、验证命令与风险，等待用户确认后再修改代码。";
const DIRECTIVE_CONFIRM: &str = "涉及写入、删除或危险命令前必须逐项请求确认；只读操作可直接执行。";
const DIRECTIVE_EDIT: &str = "允许直接编辑文件；危险命令仍须确认。";
const DIRECTIVE_FULL: &str = "完全访问档：直接执行任务与必要命令，不再请求确认。";
const DIRECTIVE_DEFAULT: &str = "按默认模式执行。";
const DIRECTIVE_SMART_PLAN: &str =
    "先判断任务复杂度；复杂任务先给出实施计划并等待确认，简单任务直接执行。";
const MODE_DIRECTIVES: [&str; 5] = [
    DIRECTIVE_PLAN,
    DIRECTIVE_CONFIRM,
    DIRECTIVE_EDIT,
    DIRECTIVE_FULL,
    DIRECTIVE_DEFAULT,
];
const LEGACY_DIRECTIVE_MARKERS: [&str; 5] = [
    "【计划模式】",
    "【变更前确认】",
    "【完全访问】",
    "【模式恢复】",
    "【智能计划】",
];

pub fn plan_prompt(mode: &str, smart_plan: bool, engine_plan: bool, message: &str) -> String {
    if message.trim_start().starts_with('/') {
        return message.to_string();
    }
    let mode = default_mode_label(mode_code(mode));
    // 引擎已接管计划模式：plan mode 自带只读与计划上下文，不再注入客户端指令前缀。
    if mode == "规划" && engine_plan {
        return message.to_string();
    }
    let directive = match mode {
        "规划" => DIRECTIVE_PLAN,
        "确认" => DIRECTIVE_CONFIRM,
        "编辑" => DIRECTIVE_EDIT,
        "完全" => DIRECTIVE_FULL,
        _ => DIRECTIVE_DEFAULT,
    };
    let mut parts = vec![format!("[{directive}]")];
    if smart_plan && mode != "规划" {
        parts.push(DIRECTIVE_SMART_PLAN.into());
    }
    parts.push(message.into());
    parts.join("\n")
}

/// 去掉 GPUI / 旧 Tauri 会话开头的模式指令段；只用于展示与历史，发送内容不变。
pub fn strip_mode_directives(text: &str) -> &str {
    let mut current = text.trim_start();
    let mut stripped = false;
    loop {
        let mut next = None;
        for directive in MODE_DIRECTIVES {
            if let Some(rest) = current
                .strip_prefix('[')
                .and_then(|value| value.strip_prefix(directive))
                .and_then(|value| value.strip_prefix("]\n"))
            {
                next = Some(strip_smart_plan_line(rest));
                break;
            }
        }
        if next.is_none() {
            if let Some(marker) = LEGACY_DIRECTIVE_MARKERS
                .iter()
                .find(|marker| current.starts_with(**marker))
            {
                let rest = &current[marker.len()..];
                match rest.find("\n\n") {
                    Some(blank) => next = Some(&rest[blank + 2..]),
                    None => return text,
                }
            }
        }
        let Some(rest) = next else { break };
        current = rest;
        stripped = true;
    }
    if stripped && !current.trim().is_empty() {
        current
    } else {
        text
    }
}

fn is_unknown_command(error: &str) -> bool {
    error.contains("Unknown command:")
}

/// 归一化提示词文本：剥掉模式指令与首尾空白。
///
/// 用于「发出的消息」与「转录里的 user 消息」比对：引擎回显时可能带上也可能没带
/// 模式指令，附件清单的换行也可能不同，只有归一化后比对才稳。
pub fn normalize_prompt_text(text: &str) -> String {
    strip_mode_directives(text).trim().to_string()
}

fn strip_smart_plan_line(rest: &str) -> &str {
    let Some(tail) = rest.strip_prefix(DIRECTIVE_SMART_PLAN) else {
        return rest;
    };
    if tail.is_empty() {
        tail
    } else {
        tail.strip_prefix('\n').unwrap_or(rest)
    }
}
fn prompt_images_from(images: &[(String, String)]) -> Vec<crate::session_actor::PromptImage> {
    images
        .iter()
        .filter_map(|(name, data)| {
            let mime = match std::path::Path::new(name)
                .extension()
                .and_then(|value| value.to_str())
            {
                Some("png") => "image/png",
                Some("jpg" | "jpeg") => "image/jpeg",
                Some("gif") => "image/gif",
                Some("webp") => "image/webp",
                _ => return None,
            };
            Some(crate::session_actor::PromptImage {
                kind: "image",
                mime_type: mime.into(),
                data: data.clone(),
            })
        })
        .collect()
}

#[cfg(test)]
mod form_tests {
    use super::*;
    #[test]
    fn legacy_ask_form_submits_single_choice_as_string_and_multi_as_array() {
        let (fields, error) = parse_form_html("<form><fieldset><legend>数据库</legend><label><input type='radio' name='database' value='PostgreSQL' checked> PostgreSQL</label><label><input type='radio' name='database' value='SQLite'> SQLite</label></fieldset><fieldset><legend>能力</legend><label><input type='checkbox' name='capabilities' value='cache'> 缓存</label><label><input type='checkbox' name='capabilities' value='queue' checked> 队列</label></fieldset></form>");
        assert!(error.is_none());
        assert_eq!(fields.len(), 2);
        assert!(!fields[0].multiple);
        assert!(fields[1].multiple);
        let single = FormChoiceState::new(&fields[0]);
        single.single.set(1);
        assert_eq!(
            form_choice_value(&fields[0], &single),
            serde_json::Value::String("PostgreSQL".into())
        );
        let multi = FormChoiceState::new(&fields[1]);
        assert_eq!(
            form_choice_value(&fields[1], &multi),
            serde_json::json!(["queue"])
        );
    }

    #[test]
    fn parses_text_textarea_hidden_and_select_values() {
        let (fields, error) = parse_form_html("<form><label>目标</label><input name='goal' value='ship'><textarea name='notes'>a&amp;b</textarea><input type='hidden' name='id' value='42'><select name='mode'><option value='fast'>快速</option><option value='safe' selected>安全</option></select></form>");
        assert!(error.is_none());
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0].value, "ship");
        assert_eq!(fields[1].value, "a&b");
        assert!(fields[1].multiline);
        assert!(fields[2].hidden);
        assert_eq!(fields[2].value, "42");
        assert_eq!(fields[3].options[1].value, "safe");
        assert!(fields[3].options[1].checked);
    }
    #[test]
    fn radio_group_and_checkbox_array_keep_values() {
        let (fields, _) = parse_form_html("<input type='radio' name='mode' value='a' checked><input type='radio' name='mode' value='b'><input type='checkbox' name='tags' value='x' checked><input type='checkbox' name='tags' value='y' checked>");
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].options.len(), 2);
        assert!(fields[0].options[0].checked);
        assert!(!fields[0].multiple);
        assert!(fields[1].multiple);
        assert_eq!(
            fields[1]
                .options
                .iter()
                .filter(|option| option.checked)
                .count(),
            2
        );
    }
    #[test]
    fn select_multiple_and_disabled_default() {
        let (fields, _) = parse_form_html("<select name='mode'><option disabled>禁用</option><option value='a'>A</option></select><select name='tags' multiple><option value='x' selected>X</option><option value='y'>Y</option></select>");
        assert!(fields[0].options[1].checked);
        assert!(!fields[0].options[0].checked);
        assert!(fields[1].multiple);
    }
    #[test]
    fn unsupported_file_and_password_are_never_submitted() {
        let (fields, _) = parse_form_html("<input type='file' name='upload'><input type='password' name='password'><input type='submit' name='send'>");
        assert_eq!(fields.len(), 2);
        assert!(fields
            .iter()
            .all(|field| field.kind == FormKind::Unsupported));
    }
    #[test]
    fn malformed_and_oversized_html_do_not_panic() {
        assert!(parse_form_html("<input name='x' value='unterminated")
            .1
            .is_some());
        let (fields, error) = parse_form_html(&format!(
            "<input name='x' value='{}'>",
            "a".repeat(FORM_HTML_MAX)
        ));
        assert!(fields.is_empty());
        assert!(error.unwrap().contains("512"));
        let (_, error) = parse_form_html(&"<div>".repeat(FORM_DEPTH_MAX + 1));
        assert!(error.is_some());
        let (_, error) = parse_form_html(&"<input name='x'>".repeat(FORM_TAGS_MAX + 1));
        assert!(error.is_some());
    }
    #[test]
    fn labels_entities_and_other_are_preserved() {
        let (fields, _) = parse_form_html("<label> A &amp; <span>B</span> </label><input name='x' value='&quot;q&quot;'><input type='radio' name='choice' value='a'><input type='radio' name='choice' value='b'>");
        assert_eq!(fields[0].label, "A & B");
        assert_eq!(fields[0].value, "\"q\"");
        assert!(fields[1].other);
    }
    #[test]
    fn text_values_and_hidden_defaults_match_web_contract() {
        let (fields, _) = parse_form_html("<input type='number' name='count' value='2'><textarea name='notes'>hello</textarea><input type='hidden' name='id' value='42'>");
        assert_eq!(form_text_value(&fields[0], "2"), serde_json::json!(2));
        assert_eq!(
            form_text_value(&fields[1], "hello"),
            serde_json::json!("hello")
        );
        assert!(fields[2].hidden);
        assert_eq!(fields[2].value, "42");
    }
    #[test]
    fn choice_values_match_web_contract() {
        let (fields, _) = parse_form_html("<input type='radio' name='mode' value='a' checked><input type='radio' name='mode' value='b'><input type='checkbox' name='tags' value='x' checked><input type='checkbox' name='tags' value='y'>");
        let mut radio = FormChoiceState::new(&fields[0]);
        radio.single.set(2);
        radio.custom.get_mut().push_str("自定义");
        assert_eq!(
            form_choice_value(&fields[0], &radio),
            serde_json::json!("自定义")
        );
        let mut check = FormChoiceState::new(&fields[1]);
        check.multi.get_mut().push(1);
        check.custom.get_mut().push_str("extra");
        assert_eq!(
            form_choice_value(&fields[1], &check),
            serde_json::json!(["x", "y", "extra"])
        );
        let empty = FormChoiceState::new(&fields[1]);
        assert_eq!(
            form_choice_value(&fields[1], &empty),
            serde_json::json!(["x"])
        );
    }
}
#[cfg(test)]
mod approval_tests {
    use super::*;
    #[test]
    fn dialog_title_stays_single_line_and_truncates_long_text() {
        let title = "允许修改项目外文件「g:/tmp/strip-usage-dialog.mjs」？";
        assert_eq!(single_line_dialog_title(title, 80), title);
        let truncated = single_line_dialog_title(title, 20);
        assert!(truncated.ends_with('…'));
        assert!(truncated.chars().count() <= 21);
        assert!(!single_line_dialog_title("第一行\n第二行", 80).contains('\n'));
    }
    fn ask_input() -> serde_json::Value {
        serde_json::json!({"questions": [{"id": "one", "question": "方向？", "help": "选一个", "options": [{"label": "左"}, "右"]}, {"id": "two", "question": "功能？", "multi": true, "options": ["A", "B"]}]})
    }
    #[test]
    fn cancellation_payloads_match_every_contract() {
        for method in ["confirm", "select", "input", "editor", "ask", "form"] {
            assert_eq!(
                approval_cancel_fields(method),
                serde_json::json!({"cancelled": true})
            );
        }
        assert_eq!(
            approval_fields_input("input", "x".into()),
            serde_json::json!({"value": "x"})
        );
        assert_eq!(
            approval_fields_input("editor", "x".into()),
            serde_json::json!({"value": "x"})
        );
    }
    #[test]
    fn ask_parses_multiple_questions_labels_and_help() {
        let (questions, _) = parse_ask_questions(Some(&ask_input()));
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[0].id, "one");
        assert_eq!(questions[0].label, "方向？");
        assert_eq!(questions[0].help, "选一个");
        assert_eq!(
            questions[1]
                .options
                .iter()
                .map(|option| option.label.as_str())
                .collect::<Vec<_>>(),
            ["A", "B"]
        );
        assert!(questions[1].multi);
    }
    #[test]
    fn ask_payload_uses_ids_labels_and_custom_input() {
        let (questions, _) = parse_ask_questions(Some(&ask_input()));
        let custom = Rc::new(std::cell::RefCell::new(String::new()));
        let selected = Rc::new(std::cell::RefCell::new(vec!["左".into()]));
        let answers = approval_ask_fields(
            &questions,
            &[
                (selected.clone(), custom.clone()),
                (
                    Rc::new(std::cell::RefCell::new(vec![])),
                    Rc::new(std::cell::RefCell::new(" 自由文本 ".into())),
                ),
            ],
        );
        assert_eq!(
            answers,
            serde_json::json!({"answers": [{"id": "one", "selectedOptions": ["左"]}, {"id": "two", "selectedOptions": [], "customInput": "自由文本"}]})
        );
    }
    fn ask_timeout_request() -> serde_json::Value {
        serde_json::json!({"questions": [
            {"id": "q1", "question": "方向", "options": ["左", "右"], "recommended": 1},
            {"id": "q2", "question": "功能", "multi": true, "options": ["A", "B"], "recommended": 0}
        ]})
    }

    #[test]
    fn ask_timeout_requires_every_question_to_have_a_valid_recommendation() {
        assert!(recommended_ask_fields(&ask_timeout_request()).is_some());
        for request in [
            serde_json::json!({"questions": []}),
            serde_json::json!({"questions": [{"id": "q", "options": ["A"]}]}),
            serde_json::json!({"questions": [{"id": "q", "options": ["A"], "recommended": 1}]}),
            serde_json::json!({"questions": [{"id": "q", "options": ["A"], "recommended": -1}]}),
        ] {
            assert!(recommended_ask_fields(&request).is_none());
        }
    }

    #[test]
    fn ask_timeout_payload_contains_only_recommended_options() {
        let fields = recommended_ask_fields(&ask_timeout_request()).unwrap();
        assert_eq!(
            fields,
            serde_json::json!({"answers": [
                {"id": "q1", "selectedOptions": ["右"]},
                {"id": "q2", "selectedOptions": ["A"]}
            ]})
        );
    }

    #[test]
    fn ask_timeout_stops_on_user_intent_and_submits_once() {
        let request = ask_timeout_request();
        let mut timer = AskTimeout::new(&request, 5, true);
        assert_eq!(timer.remaining(), Duration::from_secs(300));
        timer.tick();
        assert_eq!(timer.remaining(), Duration::from_secs(299));
        timer.stop_for_edit();
        assert!(timer.stopped());
        timer.tick();
        assert!(timer.take_submission().is_none());

        let mut timer = AskTimeout::new(&request, 5, true);
        timer.stop_by_user();
        assert!(timer.stopped());
        assert!(timer.take_submission().is_none());

        let mut timer = AskTimeout::new(&request, 5, true);
        for _ in 0..300 {
            timer.tick();
        }
        assert!(timer.take_submission().is_some());
        assert!(timer.take_submission().is_none());
        assert!(timer.auto_submitted());
    }

    #[test]
    fn ask_timeout_never_starts_for_disabled_non_ask_or_blocked_requests() {
        assert!(
            AskTimeout::new(&serde_json::json!({"method": "select"}), 5, true)
                .remaining()
                .is_zero()
        );
        assert_eq!(
            AskTimeout::new(&ask_timeout_request(), 0, true).remaining(),
            Duration::from_secs(60)
        );
        let blocked = serde_json::json!({"questions": [{"id": "q", "options": ["A"]}]});
        assert!(AskTimeout::new(&blocked, 5, true).remaining().is_zero());
        assert!(AskTimeout::new(&ask_timeout_request(), 5, false)
            .remaining()
            .is_zero());
    }

    #[test]
    fn automatic_ask_uses_recommendation_or_explicit_fallback() {
        let request = serde_json::json!({
            "questions": [
                {"id": "q1", "question": "选择", "options": ["A", "B"], "recommended": 1},
                {"id": "q2", "question": "继续", "options": ["是", "否"]}
            ]
        });
        let fields = automatic_ask_fields(&request).unwrap();
        assert_eq!(fields["answers"][0]["id"], "q1");
        assert_eq!(
            fields["answers"][0]["selectedOptions"],
            serde_json::json!(["B"])
        );
        assert!(fields["answers"][0].get("customInput").is_none());
        assert_eq!(fields["answers"][1]["id"], "q2");
        assert_eq!(
            fields["answers"][1]["selectedOptions"],
            serde_json::json!([])
        );
        assert!(fields["answers"][1]["customInput"]
            .as_str()
            .unwrap()
            .contains("最佳判断"));
        assert!(automatic_ask_fields(&serde_json::json!({"questions": []})).is_none());
    }

    #[test]
    fn legacy_ask_form_timeout_uses_only_preselected_choices() {
        let request = serde_json::json!({
            "method": "form",
            "html": "<form><fieldset><legend>方向？</legend><label><input type='radio' name='one' value='左'></label><label><input type='radio' name='one' value='右' checked> 右</label></fieldset><fieldset><legend>功能？</legend><label><input type='checkbox' name='two' value='A'></label><label><input type='checkbox' name='two' value='B' checked> B</label></fieldset></form>"
        });
        let fields = recommended_ask_fields(&request).unwrap();
        assert_eq!(
            fields,
            serde_json::json!({"data": {"one": "右", "two": ["B"]}})
        );
        let mut timer = AskTimeout::new(&request, 1, true);
        for _ in 0..60 {
            timer.tick();
        }
        assert_eq!(timer.take_submission(), Some(fields));

        for html in [
            "<form><input name='text' value='不能自动提交'></form>",
            "<form><input type='radio' name='choice' value='A'></form>",
            "<form><input type='radio' name='choice' value='A' checked><input type='file' name='upload'></form>",
            "<form><select name='choice'><option value='A' selected>A</option><option value='B'>B</option></select></form>",
        ] {
            assert!(recommended_ask_fields(&serde_json::json!({
                "method": "form",
                "html": html
            }))
            .is_none());
        }
    }

    #[test]
    fn automatic_form_uses_defaults_and_requires_mandatory_text() {
        let request = serde_json::json!({
            "html": "<form><input name='goal' value='ship'><input name='note'><select name='mode'><option value='safe' selected>安全</option><option value='fast'>快速</option></select></form>"
        });
        let fields = automatic_form_fields(&request).unwrap();
        assert_eq!(fields["data"]["goal"], "ship");
        assert_eq!(fields["data"]["note"], "");
        assert_eq!(fields["data"]["mode"], "safe");
        let required = serde_json::json!({
            "html": "<form><input name='goal' required></form>"
        });
        assert!(automatic_form_fields(&required).is_none());
        assert!(automatic_form_fields(&serde_json::json!({"html": "<form></form>"})).is_none());
    }

    #[test]
    fn ask_multi_and_other_sentinel() {
        let (questions, _) = parse_ask_questions(Some(
            &serde_json::json!({"questions": [{"id": "q", "question": "多选", "multi": true, "options": ["A", "Other (type your own)", "B"]}]}),
        ));
        assert_eq!(
            questions[0]
                .options
                .iter()
                .map(|option| option.label.as_str())
                .collect::<Vec<_>>(),
            ["A", "B"]
        );
        assert!(questions[0].multi);
    }
    #[test]
    fn select_object_options_keep_values_labels_and_descriptions() {
        let options = parse_select_options(
            &serde_json::json!({"options": ["plain", {"label": "显示名", "value": "wire-value", "description": "说明"}, {"label": "名称", "id": "id-value"}], "optionDetails": [{"description": "plain detail"}]}),
        );
        assert_eq!(options[0].label, "plain");
        assert_eq!(options[0].value, "plain");
        assert_eq!(options[0].description.as_deref(), Some("plain detail"));
        assert_eq!(options[1].label, "显示名");
        assert_eq!(options[1].value, "wire-value");
        assert_eq!(options[1].description.as_deref(), Some("说明"));
        assert_eq!(options[2].value, "id-value");
    }
    #[test]
    fn select_checked_indices_and_done_row_keep_raw_value() {
        let request = serde_json::json!({"selectionMarker": "checkbox", "checkedIndices": [1], "options": ["A", {"label": "B", "value": "b"}, "\u{1b}[32m✓ Done selecting\u{1b}[0m"]});
        let options = parse_select_options(&request);
        assert_eq!(options[1].value, "b");
        assert!(options[2].done);
        assert_eq!(select_checked_indices(&request, options.len()), [1]);
        assert_eq!(clean_select_label(&options[2].label), "✓ Done selecting");
        assert_eq!(options[2].value, "\u{1b}[32m✓ Done selecting\u{1b}[0m");
        assert!(is_select_done_label("Next →"));
    }
    #[test]
    fn secret_requests_are_masked_only_by_explicit_flag() {
        assert_eq!(
            approval_input_secret(&serde_json::json!({"secret": true})),
            true
        );
        assert_eq!(
            approval_input_secret(&serde_json::json!({"secret": false})),
            false
        );
        assert_eq!(approval_input_secret(&serde_json::json!({})), false);
    }
    #[test]
    fn ask_recommended_and_empty_answer_validation() {
        let (questions, _) = parse_ask_questions(Some(
            &serde_json::json!({"questions": [{"id": "one", "question": "方向？", "recommended": 1, "options": ["左", "右"]}, {"id": "two", "question": "功能？", "multi": true, "options": ["A", "B"]}]}),
        ));
        assert_eq!(questions[0].recommended, Some(1));
        assert_eq!(questions[1].recommended, None);
        let recommended = Rc::new(std::cell::RefCell::new(vec!["右".into()]));
        let empty = Rc::new(std::cell::RefCell::new(String::new()));
        let empty_multi = Rc::new(std::cell::RefCell::new(String::new()));
        let mut controls = vec![
            (recommended.clone(), empty.clone()),
            (
                Rc::new(std::cell::RefCell::new(vec!["A".into()])),
                empty_multi,
            ),
        ];
        assert!(validate_ask_answers(&questions, &controls).is_ok());
        let answers = approval_ask_fields(&questions, &controls);
        assert_eq!(
            answers["answers"][0]["selectedOptions"],
            serde_json::json!(["右"])
        );
        controls[0] = (
            Rc::new(std::cell::RefCell::new(vec![])),
            Rc::new(std::cell::RefCell::new(String::new())),
        );
        assert!(validate_ask_answers(&questions, &controls).is_err());
        let custom = Rc::new(std::cell::RefCell::new(" 自定义 ".into()));
        assert!(validate_ask_answers(
            &questions,
            &[
                (recommended, Rc::new(std::cell::RefCell::new(String::new()))),
                (Rc::new(std::cell::RefCell::new(vec![])), custom)
            ]
        )
        .is_ok());
    }

    fn plain_form_field(name: &str, multiline: bool) -> FormField {
        FormField {
            name: name.into(),
            label: name.into(),
            value: String::new(),
            kind: FormKind::Text,
            input_type: "text".into(),
            options: Vec::new(),
            multiple: false,
            multiline,
            numeric: false,
            hidden: false,
            disabled: false,
            required: false,
            other: false,
            placeholder: String::new(),
        }
    }

    fn choice_form_field(name: &str, option_count: usize, other: bool) -> FormField {
        FormField {
            name: name.into(),
            label: name.into(),
            value: String::new(),
            kind: FormKind::Choice,
            input_type: "radio".into(),
            options: (0..option_count)
                .map(|index| FormOption {
                    label: format!("选项{index}"),
                    value: format!("v{index}"),
                    checked: false,
                    disabled: false,
                })
                .collect(),
            multiple: false,
            multiline: false,
            numeric: false,
            hidden: false,
            disabled: false,
            required: false,
            other,
            placeholder: String::new(),
        }
    }

    fn page_names<'a>(pages: &[Vec<usize>], fields: &'a [FormField]) -> Vec<Vec<&'a str>> {
        pages
            .iter()
            .map(|page| page.iter().map(|index| fields[*index].name.as_str()).collect())
            .collect()
    }

    fn paginate(fields: &[FormField]) -> Vec<Vec<usize>> {
        let visible: Vec<usize> = (0..fields.len()).collect();
        paginate_form_fields(fields, &visible)
    }

    #[test]
    fn paginate_form_fields_follows_tauri_row_budget() {
        let light = vec![
            plain_form_field("a", false),
            plain_form_field("b", false),
            plain_form_field("c", false),
            plain_form_field("d", false),
        ];
        assert_eq!(
            page_names(&paginate(&light), &light),
            vec![vec!["a", "b"], vec!["c", "d"]]
        );

        let three = &light[..3];
        assert_eq!(page_names(&paginate(three), three), vec![vec!["a", "b", "c"]]);

        let mixed = vec![
            plain_form_field("a", false),
            plain_form_field("b", false),
            plain_form_field("note", true),
            plain_form_field("c", false),
            plain_form_field("d", false),
        ];
        assert_eq!(
            page_names(&paginate(&mixed), &mixed),
            vec![vec!["a", "b"], vec!["note"], vec!["c", "d"]]
        );

        let heavy = vec![
            plain_form_field("a", false),
            choice_form_field("many", 5, false),
            choice_form_field("four", 4, false),
            choice_form_field("other", 3, true),
            plain_form_field("b", false),
        ];
        assert_eq!(
            page_names(&paginate(&heavy), &heavy),
            vec![vec!["a"], vec!["many"], vec!["four"], vec!["other", "b"]]
        );
    }

    #[test]
    fn parse_form_media_keeps_img_and_sanitized_svg() {
        let media = parse_form_media(
            "<p>说明 &amp; 引用</p><img src=\"https://a/b.png?x=1&amp;y=2\" alt=\"图\">\
             <svg viewBox=\"0 0 10 10\" onload=\"alert(1)\"><script>bad()</script>\
             <foreignObject><div>x</div></foreignObject><circle r=\"1\"/></svg>",
        );
        assert_eq!(media.len(), 2);
        assert_eq!(media[0].kind, "img");
        assert_eq!(media[0].src, "https://a/b.png?x=1&y=2");
        assert_eq!(media[0].alt, "图");
        assert_eq!(media[1].kind, "svg");
        let svg = sanitize_svg(&media[1].src);
        assert!(svg.contains("<svg") && svg.contains("<circle"));
        assert!(!svg.contains("script") && !svg.contains("onload") && !svg.contains("foreignObject"));
        assert_eq!(parse_form_media("<p>纯文本</p>").len(), 0);
    }

    #[test]
    fn select_cursor_uses_initial_index_and_keeps_continuation_frame() {
        let request = serde_json::json!({"initialIndex": 2, "options": ["a", "b", "c"]});
        assert_eq!(select_initial_cursor(&request, 3), 2);
        assert_eq!(select_initial_cursor(&serde_json::json!({"initialIndex": 9}), 3), 0);
        assert_eq!(select_initial_cursor(&serde_json::json!({}), 3), 0);
        assert_eq!(select_cursor(Some(1), 2, 3), 1);
        assert_eq!(select_cursor(Some(5), 2, 3), 2);
        assert_eq!(select_cursor(None, 2, 3), 2);

        let first = serde_json::json!({"selectionMarker": "checkbox", "message": "选哪些？", "options": ["A", "B"], "checkedIndices": [0]});
        let next_frame = serde_json::json!({"selectionMarker": "checkbox", "message": "选哪些？", "options": ["A", "B"], "checkedIndices": [0, 1], "id": "new-id"});
        let different_question = serde_json::json!({"selectionMarker": "checkbox", "message": "另一题", "options": ["A", "B"], "checkedIndices": [0]});
        let different_options = serde_json::json!({"selectionMarker": "checkbox", "message": "选哪些？", "options": ["A", "C"], "checkedIndices": [0]});
        let key = |value: &serde_json::Value| {
            select_question_key(value, &parse_select_options(value))
        };
        assert_eq!(key(&first), key(&next_frame));
        assert_ne!(key(&first), key(&different_question));
        assert_ne!(key(&first), key(&different_options));
    }

    #[test]
    fn required_choice_field_rejects_empty_and_accepts_choice_or_other() {
        let mut field = choice_form_field("pick", 2, true);
        field.required = true;
        let state = Rc::new(FormChoiceState::new(&field));
        assert!(form_choice_missing_required(&field, &state));
        state.single.set(1);
        assert!(!form_choice_missing_required(&field, &state));
        state.single.set(3);
        assert!(!form_choice_missing_required(&field, &state), "选中 Other 即算已答（同 Tauri draft.choice）");
        state.single.set(0);
        assert!(form_choice_missing_required(&field, &state));
        *state.custom.borrow_mut() = "自填".into();
        assert!(!form_choice_missing_required(&field, &state));
    }
}

fn welcome_quick_action(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    event: UiEvent,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &my_gpui_kit::App,
) -> impl IntoElement {
    let weak = weak.clone();
    let p = my_gpui_kit::palette(cx);
    div().id(id).test_support().h(px(36.0)).child(
        my_gpui_kit::component::button::Button::new(format!("{id}-action"))
            .size_full()
            .px_3()
            .flex()
            .items_center()
            .gap_1()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.glass_border)
            .bg(p.glass_bg)
            .text_xs()
            .text_color(p.text_secondary)
            .accessibility_label(label)
            .on_click(move |_, _, cx| emit_to(weak.clone(), event.clone(), cx))
            .child(MyIcon::new(icon).size(px(crate::ui_metrics::icon::INLINE)))
            .child(label),
    )
}

fn migrate_project_session_id(dirs: &omp_core::host::AppDirs, temporary: &str, real: &str) {
    let path = match omp_core::sidebar_state::ProjectsState::projects_path(dirs) {
        Ok(path) => path,
        Err(error) => {
            log::warn!("迁移会话项目状态失败：{error}");
            return;
        }
    };
    if let Err(error) = omp_core::app_state::update_direct_json(dirs, &path, |data| {
        for field in [
            "sessionNames",
            "sessionPersonas",
            "pinnedSessions",
            "sessionLabels",
        ] {
            if let Some(map) = data
                .get_mut(field)
                .and_then(serde_json::Value::as_object_mut)
            {
                if let Some(value) = map.remove(temporary) {
                    map.insert(real.into(), value);
                }
            }
        }
        Ok(())
    }) {
        log::warn!("迁移会话项目状态失败：{error}");
    }
}

pub(crate) fn project_display_name(
    state: Option<&omp_core::sidebar_state::ProjectsState>,
    path: &str,
) -> String {
    state
        .and_then(|state| {
            let normalized = omp_core::desktop_sessions::normalize_path(path);
            state
                .projects
                .iter()
                .find(|(key, _)| omp_core::desktop_sessions::normalize_path(key) == normalized)
                .and_then(|(_, meta)| meta.name.clone())
        })
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| path_label(path).to_string())
}

fn emit_to(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    event: UiEvent,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |_, cx| cx.emit(event));
    }
}

/// 右侧面板标题条最多直接展示的标签数，其余收进溢出菜单。
pub const SIDE_PANEL_VISIBLE_TABS: usize = 3;

/// 把已打开标签切成「直接可见」与「溢出菜单」两份：当前标签始终可见。
pub fn split_side_panel_tabs(
    tabs: &[SidePanel],
    active: SidePanel,
    max_visible: usize,
) -> (Vec<SidePanel>, Vec<SidePanel>) {
    let limit = max_visible.max(1);
    if tabs.len() <= limit || !tabs.contains(&active) {
        return (tabs.to_vec(), Vec::new());
    }
    let mut visible: Vec<SidePanel> = tabs
        .iter()
        .copied()
        .filter(|panel| *panel != active)
        .take(limit - 1)
        .collect();
    visible.push(active);
    let overflow = tabs
        .iter()
        .copied()
        .filter(|panel| !visible.contains(panel))
        .collect();
    (visible, overflow)
}

impl Workbench {
    fn side_ui_key_for_active(&self) -> String {
        self.active_id
            .clone()
            .unwrap_or_else(|| WELCOME_SIDE_UI_KEY.to_string())
    }

    /// 把当前右侧面板状态写进 `SessionUiRegistry` 的指定会话键。
    fn persist_side_ui_to(&mut self, key: &str) {
        if key.is_empty() {
            return;
        }
        let mut panels = self.side_panel_tabs.clone();
        if let Some(panel) = self.side_panel {
            if !panels.contains(&panel) {
                panels.push(panel);
            }
        }
        panels.sort_by_key(|panel| {
            SidePanel::ALL
                .iter()
                .position(|item| item == panel)
                .unwrap_or(usize::MAX)
        });
        panels.dedup();
        let tabs = panels
            .iter()
            .map(|panel| panel.key().to_string())
            .collect::<Vec<_>>();
        let active = self.side_panel.map(|panel| panel.key().to_string());
        let state = self.session_ui.get_or_insert(key);
        if state.side_tabs == tabs && state.side_tab == active {
            return;
        }
        state.side_tabs = tabs;
        state.side_tab = active;
    }

    fn persist_side_ui(&mut self) {
        let key = self.side_ui_key.clone();
        self.persist_side_ui_to(&key);
    }

    fn restore_side_ui_from(&mut self, key: &str) {
        let state = self.session_ui.get_or_insert(key).clone();
        self.side_panel_tabs = state
            .side_tabs
            .iter()
            .filter_map(|key| SidePanel::from_key(key))
            .collect();
        self.side_panel = state.side_tab.as_deref().and_then(SidePanel::from_key);
        self.sort_side_panel_tabs();
        if let Some(panel) = self.side_panel {
            if !self.side_panel_tabs.contains(&panel) {
                self.side_panel_tabs.push(panel);
                self.sort_side_panel_tabs();
            }
        }
    }

    /// 切会话/回欢迎态时同步右侧面板状态：旧会话状态存回注册表，新会话恢复自己的。
    pub fn sync_side_ui(&mut self) {
        let key = self.side_ui_key_for_active();
        if key == self.side_ui_key {
            return;
        }
        self.persist_side_ui();
        self.side_ui_key = key;
        let current = self.side_ui_key.clone();
        self.restore_side_ui_from(&current);
    }

    /// 欢迎态只允许项目级面板；远程会话隐藏本地预览。当前激活标签不可用时退回第一个可用已开标签。
    pub fn effective_side_panel(&self) -> Option<SidePanel> {
        let remote = self.is_remote_active();
        let welcome = self.active_id.is_none();
        if let Some(panel) = self.side_panel {
            if panel.allowed_in_scope(remote, welcome) {
                return Some(panel);
            }
        }
        self.side_panel_tabs
            .iter()
            .copied()
            .find(|panel| panel.allowed_in_scope(remote, welcome))
    }

    /// 当前主副窗口布局：(内容框宽度, 副窗口宽度)。副窗口关闭时宽度为 0。
    pub fn side_panel_layout(&self) -> (f32, f32) {
        let side_open = self.effective_side_panel().is_some();
        let frame_width = if self.active_id.is_some() {
            session_frame_width(self.main_width, side_open)
        } else {
            // 欢迎态内容框铺满主区（对齐 Tauri `.workbench-content-frame` 默认 width:100%）。
            self.main_width.max(0.0)
        };
        let side_width = if side_open {
            side_panel_width_px(frame_width, self.side_window_split)
        } else {
            0.0
        };
        (frame_width, side_width)
    }

    /// 打开文件预览：HTML / 视频直接交系统默认程序，其余类型在预览面板内按类型渲染。
    pub fn open_preview_file(&mut self, path: String, cx: &mut Context<Self>) {
        let kind = crate::file_tree_panel::preview_kind(&path, false);
        let exists = std::path::Path::new(&path).is_file();
        self.preview_file = Some((path.clone(), None));
        self.open_side_panel(SidePanel::Preview);
        if exists
            && matches!(
                kind,
                crate::file_tree_panel::PreviewKind::Html | crate::file_tree_panel::PreviewKind::Video
            )
        {
            if let Err(error) = crate::file_tree_panel::open_with_default_app(&path) {
                my_gpui_kit::services::toast_error(cx, error);
            }
        }
        cx.notify();
    }

    /// 打开并激活右侧面板标签：加入已打开集合（按 `SidePanel::ALL` 顺序去重）并设为当前标签。
    pub fn open_side_panel(&mut self, panel: SidePanel) {
        self.sync_side_ui();
        if !self.side_panel_tabs.contains(&panel) {
            self.side_panel_tabs.push(panel);
            self.sort_side_panel_tabs();
        }
        self.side_panel = Some(panel);
        self.persist_side_ui();
    }

    fn sort_side_panel_tabs(&mut self) {
        let rank = |panel: SidePanel| {
            SidePanel::ALL
                .iter()
                .position(|item| *item == panel)
                .unwrap_or(usize::MAX)
        };
        self.side_panel_tabs.sort_by_key(|panel| rank(*panel));
        self.side_panel_tabs.dedup();
    }

    /// 让已打开集合跟上直接写 `side_panel` 的旧调用方：当前标签不在集合里就补进去。
    pub fn sync_side_panel_tabs(&mut self) {
        self.sync_side_ui();
        let mut changed = false;
        if let Some(panel) = self.side_panel {
            if !self.side_panel_tabs.contains(&panel) {
                self.side_panel_tabs.push(panel);
                self.sort_side_panel_tabs();
                changed = true;
            }
        }
        if changed {
            self.persist_side_ui();
        }
    }

    /// 关闭单个标签：关的是当前标签时优先激活右邻，其次左邻；集合空了就收起侧栏。
    pub fn close_side_panel_tab(&mut self, panel: SidePanel) {
        self.sync_side_ui();
        self.sync_side_panel_tabs();
        let Some(index) = self.side_panel_tabs.iter().position(|item| *item == panel) else {
            return;
        };
        self.side_panel_tabs.remove(index);
        if self.side_panel == Some(panel) {
            self.side_panel = self
                .side_panel_tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|left| self.side_panel_tabs.get(left)))
                .copied();
        }
        self.persist_side_ui();
    }

    /// 关闭整个右侧面板窗口：清空已打开集合并收起。
    pub fn close_side_panel_window(&mut self) {
        self.sync_side_ui();
        self.side_panel_tabs.clear();
        self.side_panel = None;
        self.persist_side_ui();
    }

    /// 选中任务 HUD 里的一条 shell 运行：记下选中项并打开「终端」侧栏查看输出
    /// （对齐 Tauri 的右侧终端标签；底部终端坞由顶部工具栏「终端」独立开关）。
    pub fn select_hud_terminal_run(&mut self, id: impl Into<String>) {
        self.focused_hud_run = Some(id.into());
        self.open_side_panel(SidePanel::Terminal);
    }

    /// 选中任务 HUD 里的一个子智能体：记下选中项并打开「子智能体」侧栏。
    pub fn select_hud_agent(&mut self, id: impl Into<String>) {
        self.focused_hud_agent = Some(id.into());
        self.open_side_panel(SidePanel::Agents);
    }

    /// 扩展 `setStatus` 状态入账：按会话 task_id 归一后存入状态卡表。
    pub(crate) fn apply_extension_status(&mut self, task_id: &str, request: &serde_json::Value) {
        let list = self.extension_statuses.entry(task_id.to_string()).or_default();
        crate::extension_widgets::apply_ext_status(list, request);
    }

    /// 扩展 `notify` 提示：只出 info 级 toast，不计入失败横幅。
    pub(crate) fn notify_extension_notice(&self, cx: &mut Context<Self>, text: String) {
        my_gpui_kit::services::toast_info(cx, text);
    }

    /// 停止当前会话里运行中的 shell 工具：发 omp 的 `abort_bash` RPC。
    /// omp 只支持会话粒度中止，不能停单条命令（与 Tauri 版 `session.abortBash()` 同口径）。
    pub fn stop_running_terminal(&self) -> Result<(), String> {
        let task_id = self
            .active_id
            .clone()
            .ok_or_else(|| "没有活动会话，无法停止终端".to_string())?;
        self.actor.send(Command::Rpc {
            task_id,
            command: "abort_bash".into(),
            params: serde_json::json!({}),
            tag: "hud-stop-terminal".into(),
        });
        Ok(())
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default()
}

/// 从失败消息里提取 HTTP 状态码（如 `HTTP 429`），没有则返回 0。
fn failure_code(error: &str) -> u32 {
    let mut rest = error;
    while let Some(index) = rest.find("HTTP ") {
        rest = &rest[index + 5..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(code) = digits.parse::<u32>() {
            if (100..600).contains(&code) {
                return code;
            }
        }
    }
    0
}
fn normalize_thinking_setting(value: &str) -> String {
    omp_core::model_catalog::canonical_thinking_level(value)
        .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
        .unwrap_or_else(|| "medium".into())
}

fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn batch_candidates(sessions: &[SessionMeta], running: &HashMap<String, bool>) -> Vec<String> {
    sessions
        .iter()
        .filter(|session| !running.get(&session.id).copied().unwrap_or(false))
        .map(|session| session.id.clone())
        .collect()
}

pub fn usage_today(stats: &omp_core::usage::UsageStats, today: &str) -> (u64, u64, f64, u64) {
    stats
        .buckets
        .iter()
        .filter(|bucket| bucket.date == today)
        .fold(
            (0, 0, 0.0, 0),
            |(total, messages, cost, reasoning), bucket| {
                (
                    total.saturating_add(bucket.total),
                    messages.saturating_add(bucket.messages),
                    cost + bucket.cost,
                    reasoning.saturating_add(bucket.reasoning),
                )
            },
        )
}

/// 统计刷新防抖（Tauri STATS_REFRESH_DELAY_MS）。
const STATS_DEBOUNCE_MS: u64 = 400;

/// 本会话账本刷新间隔：运行中 1s（增量读新增行），空闲 30s。
fn ledger_interval_ms(busy: bool) -> u64 {
    if busy { 1_000 } else { 30_000 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::test::TestWindowExt as _;
    use my_gpui_kit::AnyWindowHandle;

    #[my_gpui_kit::test]
    fn branch_entry_for_text_matches_normalized_text_in_order(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _cx| {
            wb.branch_messages.insert(
                "s1".into(),
                vec![
                    ("e1".into(), format!("[{DIRECTIVE_FULL}]\n重复问题")),
                    ("e2".into(), "其他问题".into()),
                    ("e3".into(), "  重复问题  ".into()),
                ],
            );
            assert_eq!(wb.branch_entry_for_text("s1", "重复问题").as_deref(), Some("e1"));
            assert_eq!(wb.branch_entry_for_text("s1", "其他问题").as_deref(), Some("e2"));
            assert_eq!(wb.branch_entry_for_text("s1", "不存在").as_deref(), None);
            assert_eq!(wb.branch_entry_for_text("s2", "重复问题").as_deref(), None);
        });
    }

    #[test]
    fn is_unknown_command_detects_legacy_omp() {
        assert!(is_unknown_command("Unknown command: navigate_tree"));
        assert!(!is_unknown_command("session_busy"));
    }

    #[my_gpui_kit::test]
    fn plan_annotations_roundtrip(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::TranscriptMessage;
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some("C:/work".into());
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                cwd: "C:/work".into(),
                ..Default::default()
            });
            let mut transcript = Transcript::default();
            transcript.session_id = "s1".into();
            transcript.messages = vec![
                TranscriptMessage {
                    id: "u1".into(),
                    role: "user".into(),
                    text: "帮我做个计划".into(),
                    ..Default::default()
                },
                TranscriptMessage {
                    id: "a1".into(),
                    role: "assistant".into(),
                    text: "## 实施计划\n\n- 第一步\n- 第二步".into(),
                    ..Default::default()
                },
            ];
            wb.transcripts.insert("s1".into(), transcript);
            wb.attachments.push(std::path::PathBuf::from("C:/work/note.txt"));

            wb.add_plan_note("s1", "a1", 2, "- 第二步", cx);
            wb.add_plan_note("s1", "a1", 2, "- 第二步", cx);
            let draft = wb
                .session_ui
                .peek("s1")
                .and_then(|state| state.plan_notes.get("a1"))
                .cloned()
                .unwrap();
            assert_eq!(draft.blocks.len(), 1, "重复点同一块不重复建条目");
            assert_eq!(draft.blocks.get(&2).unwrap().excerpt, "- 第二步");

            wb.set_plan_note_text("s1", "a1", 2, "拆成两步".into(), cx);
            wb.set_plan_global_note("s1", "a1", "整体再简练".into(), cx);
            wb.send_plan_annotations("s1", "a1", cx);

            let sent = wb.sent_prompts.get("s1").cloned().unwrap_or_default();
            assert_eq!(sent.len(), 1);
            assert!(
                sent[0].0.contains("1. 关于「- 第二步」：拆成两步"),
                "{}",
                sent[0].0
            );
            assert!(
                sent[0].0.contains("整份计划的补充意见：整体再简练"),
                "{}",
                sent[0].0
            );
            assert!(
                !sent[0].0.contains("附件："),
                "批注反馈不带输入框附件: {}",
                sent[0].0
            );
            assert_eq!(wb.attachments.len(), 1, "发送后输入框附件原样恢复");
            assert!(
                wb.session_ui
                    .peek("s1")
                    .map_or(true, |state| state.plan_notes.get("a1").is_none()),
                "发送后草稿清空"
            );
        });
    }

    fn last_toast(
        cx: &my_gpui_kit::App,
    ) -> Option<(String, my_gpui_kit::services::FeedbackKind)> {
        my_gpui_kit::services::overlay_state(cx)
            .read(cx)
            .toasts
            .last()
            .map(|toast| (toast.message.clone(), toast.kind))
    }

    #[my_gpui_kit::test]
    fn idle_exit_skips_closed_sessions_with_stale_frame_time(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        let dirs = cx.update(|cx| entity.read(cx).dirs.clone());
        let mut values = crate::settings::store::SettingsValues {
            idle_exit: true,
            ..Default::default()
        };
        values.ask_timeout_minutes = 1;
        values.sidebar_width = 300.0;
        values.terminal_font_size = 13.0;
        values.terminal_line_height = 1.2;
        values.terminal_bg_opacity = 1.0;
        values.side_window_split = 50.0;
        values.terminal_dock_height = 332.0;
        values.output_language = "auto".into();
        values.accent = "teal".into();
        values.gc_scope = "all".into();
        values.log_retention = "7d".into();
        values.language = "zh".into();
        values.chat_mode = "full".into();
        values.usage_theme = "compact".into();
        values.terminal_cursor_style = "block".into();
        crate::settings::store::save(&dirs, &values).unwrap();
        entity.update(cx, |wb, _| {
            wb.running.insert("closed-idle".into(), false);
            wb.last_frame_at
                .insert("closed-idle".into(), now_unix_ms() - 120 * 60_000);
        });
        entity.update(cx, |wb, cx| wb.run_auto_compact(cx));
        cx.update(|cx| {
            assert!(last_toast(cx).is_none(), "已关闭会话不应再弹出空闲退出卡片");
        });
        entity.update(cx, |wb, _| wb.alive.insert("closed-idle".into()));
        entity.update(cx, |wb, cx| wb.run_auto_compact(cx));
        cx.update(|cx| {
            assert_eq!(
                last_toast(cx).map(|(message, _)| message),
                Some("会话「closed-idle」空闲 30 分钟，已退出".to_string())
            );
        });
    }

    #[my_gpui_kit::test]
    fn idle_save_from_history_and_transcript_shows_confirm_and_saves(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        // 关闭动效：弹窗入场动画会平移面板，导致测试按布局坐标点击错位。
        cx.update(|cx| cx.set_reduce_motion(true));
        let dirs = cx.update(|cx| entity.read(cx).dirs.clone());
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("s-idle".into());
            workbench.active_cwd = Some("F:/demo".into());
            workbench.sessions.push(omp_core::catalog::SessionMeta {
                id: "s-idle".into(),
                title: "闲时测试".into(),
                cwd: "F:/demo".into(),
                ..Default::default()
            });
            let mut transcript = omp_core::session_transcript::Transcript::default();
            transcript.session_id = "s-idle".into();
            transcript
                .messages
                .push(omp_core::session_transcript::TranscriptMessage {
                    id: "u1".into(),
                    role: "user".into(),
                    text: "把这个任务保存为闲时".into(),
                    created_at: 100,
                    ..Default::default()
                });
            workbench.transcripts.insert("s-idle".into(), transcript);
            workbench.running.insert("s-idle".into(), true);
        });
        cx.run_until_parked();
        // 1) 会话内用户消息的最新一条：忙碌时弹「停止并撤回 / 仅保存（不撤回）」；
        // 测试宿主没有活 omp 子进程，撤回链路会退化为纯保存，确认弹窗随之关闭。
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-save-u1").is_some());
            window.click("idle-save-u1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert!(
                wb.idle_save_confirm.is_some(),
                "会话内消息按钮应设置确认状态"
            );
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-save-confirm-dialog").is_some());
            window.click("dialog-confirm-idle-save-confirm-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        // 测试宿主无活 omp，撤回链路失败后确认弹窗降级为纯保存；手动抽干 actor 回包。
        entity.update(cx, |wb, cx| {
            wb.tick(cx);
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            if window.try_find("idle-save-confirm-dialog").is_some() {
                window.click("dialog-cancel-idle-save-confirm-dialog", cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
        // 2) 历史问题面板：点击图标同样弹确认，收起历史面板，选择「仅保存」不停止会话
        entity.update(cx, |workbench, _| {
            workbench.running.insert("s-idle".into(), true);
            workbench.history_open = true;
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("history-dialog").is_some());
            assert!(window.try_find("history-idle-u1-100").is_some());
            window.click("history-idle-u1-100", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert!(!wb.history_open, "从历史面板点保存为闲时后应收起历史面板");
            assert!(wb.idle_save_confirm.is_some(), "忙碌会话应弹出停止确认");
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-save-confirm-dialog").is_some());
            assert!(
                window.try_find("idle-save-only").is_none(),
                "「仅保存」应位于底部按钮区而非正文中间"
            );
            window.click("dialog-cancel-idle-save-confirm-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert!(wb.idle_save_confirm.is_none());
            assert!(wb.is_session_busy("s-idle"), "仅保存不应停止会话");
        });
        let state = crate::management::load_schedules(&dirs).unwrap();
        assert_eq!(state.idle_tasks.len(), 2);
        assert_eq!(state.idle_tasks[1].prompt, "把这个任务保存为闲时");
        // 3) 空闲会话直接保存，不弹确认
        entity.update(cx, |workbench, cx| {
            workbench.running.insert("s-idle".into(), false);
            workbench.request_save_idle("空闲直接保存".into(), cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(entity.read(cx).idle_save_confirm.is_none());
            assert_eq!(
                last_toast(cx).map(|(message, _)| message),
                Some("已保存为闲时任务".to_string())
            );
        });
        assert_eq!(
            crate::management::load_schedules(&dirs)
                .unwrap()
                .idle_tasks
                .len(),
            3
        );
    }

    fn awaiting_test_workbench(cx: &mut my_gpui_kit::TestAppContext) -> my_gpui_kit::Entity<Workbench> {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity
    }

    fn plan_messages(anchor: &str) -> Vec<omp_core::session_transcript::TranscriptMessage> {
        vec![
            omp_core::session_transcript::TranscriptMessage {
                id: "user-plan".into(),
                role: "user".into(),
                text: "做方案".into(),
                ..Default::default()
            },
            omp_core::session_transcript::TranscriptMessage {
                id: anchor.into(),
                role: "assistant".into(),
                text: "## 实施计划\n1. 改 A".into(),
                ..Default::default()
            },
        ]
    }

    fn add_pending_plan(workbench: &mut Workbench, id: &str, anchor: &str) {
        workbench.transcripts.insert(
            id.to_owned(),
            Transcript {
                messages: plan_messages(anchor),
                ..Default::default()
            },
        );
    }

    fn add_approval(workbench: &mut Workbench, id: &str, received_at_ms: i64) {
        workbench.approvals.push(crate::session_actor::PendingApproval {
            task_id: id.to_owned(),
            request: serde_json::json!({"id": format!("request-{id}"), "method": "ask"}),
            received_at_ms,
        });
    }

    fn add_confirmation_request(workbench: &mut Workbench, id: &str, anchor: &str) {
        workbench.transcripts.insert(
            id.to_owned(),
            Transcript {
                messages: vec![
                    omp_core::session_transcript::TranscriptMessage {
                        id: "user-confirm".into(),
                        role: "user".into(),
                        text: "改一下".into(),
                        ..Default::default()
                    },
                    omp_core::session_transcript::TranscriptMessage {
                        id: anchor.into(),
                        role: "assistant".into(),
                        text: "# 最终方案\n改 A\n确认后开始实施。".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
    }

    #[my_gpui_kit::test]
    fn live_limit_protects_active_across_alias_and_clears_evicted_alive(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("real-active".into());
            workbench
                .session_id_aliases
                .insert("temp-active".into(), "real-active".into());
            workbench
                .session_id_aliases
                .insert("temp-old".into(), "real-old".into());
            workbench.alive.insert("temp-active".into());
            workbench.alive.insert("temp-old".into());
            let evicted = crate::live_sessions::enforce_live_limit(workbench, 1, true);
            assert_eq!(evicted, vec!["temp-old".to_owned()]);
            assert!(workbench.alive.contains("temp-active"));
            assert!(!workbench.alive.contains("temp-old"));
            assert!(!workbench.alive.contains("real-old"));
        });
    }

    #[my_gpui_kit::test]
    fn shutdown_marks_stopped_so_closed_is_not_abnormal(cx: &mut my_gpui_kit::TestAppContext) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.alive.insert("temp-run".into());
            workbench.running.insert("temp-run".into(), true);
            workbench.pending_sessions.insert(
                "temp-run".into(),
                omp_core::catalog::SessionMeta {
                    id: "temp-run".into(),
                    ..Default::default()
                },
            );
            workbench.run_state.transition(
                "temp-run",
                omp_core::session_run_state::RunPhase::Running,
                "",
                0,
                now_unix_ms(),
            );
            workbench.shutdown_session("temp-run");
            assert!(!workbench.alive.contains("temp-run"));
            assert!(!workbench.pending_sessions.contains_key("temp-run"));
            assert!(!workbench.running.get("temp-run").copied().unwrap_or(false));
            // 主动停止后再来的 Closed 不能把会话判成 Crashed（红点）。
            assert!(!workbench.run_state.transition(
                "temp-run",
                omp_core::session_run_state::RunPhase::Crashed,
                omp_core::session_run_state::INTERRUPTED_REASON,
                0,
                now_unix_ms(),
            ));
            assert!(!workbench.is_abnormal_session("temp-run"));
        });
    }

    #[my_gpui_kit::test]
    fn shutdown_of_untracked_session_does_not_create_stopped_record(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.shutdown_session("never-run");
            assert!(!workbench.run_state.is_unfinished("never-run"));
            assert!(
                workbench.run_state.transition(
                    "never-run",
                    omp_core::session_run_state::RunPhase::Running,
                    "",
                    0,
                    now_unix_ms(),
                ),
                "无运行记录的会话不应被写成永久 Stopped"
            );
        });
    }

    #[my_gpui_kit::test]
    fn apply_run_state_resolves_temp_tab_alias(cx: &mut my_gpui_kit::TestAppContext) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench
                .session_id_aliases
                .insert("temp-run".into(), "real-run".into());
            workbench.run_state.transition(
                "real-run",
                omp_core::session_run_state::RunPhase::Running,
                "",
                0,
                now_unix_ms(),
            );
            workbench.apply_run_state("temp-run", true, None);
            assert!(
                !workbench.run_state.is_unfinished("temp-run"),
                "临时 tab id 不得在 run_state 里新建孤儿记录"
            );
        });
    }

    #[my_gpui_kit::test]
    fn cross_session_created_replaces_temp_entry_in_sessions(cx: &mut my_gpui_kit::TestAppContext) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.sessions.push(SessionMeta {
                id: "cross-1".into(),
                ..Default::default()
            });
            workbench.apply_session_created(
                "cross-1",
                &SessionMeta {
                    id: "real-1".into(),
                    ..Default::default()
                },
                cx,
            );
            let ids: Vec<&str> = workbench
                .sessions
                .iter()
                .map(|session| session.id.as_str())
                .collect();
            assert!(ids.contains(&"real-1"));
            assert!(!ids.contains(&"cross-1"), "临时跨项目条目应在真实会话到达后移除");
        });
    }

    #[my_gpui_kit::test]
    fn approval_reminder_expires_at_one_hour_but_approval_remains(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            add_approval(workbench, "approval", 10_000);
            assert!(workbench.is_awaiting_input("approval", 10_000 + 60 * 60_000 - 1));
            assert!(!workbench.is_awaiting_input("approval", 10_000 + 60 * 60_000));
            assert_eq!(workbench.approvals.len(), 1);
        });
    }

    #[my_gpui_kit::test]
    fn approval_reminder_ignores_busy_and_follows_id_aliases(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.sessions.push(SessionMeta {
                id: "real-approval".into(),
                ..Default::default()
            });
            add_approval(workbench, "real-approval", 100);
            workbench
                .transcripts
                .insert("real-approval".into(), Transcript { busy: true, ..Default::default() });
            workbench.session_id_aliases.insert("temp-approval".into(), "real-approval".into());
            assert!(workbench.is_session_busy("real-approval"));
            assert!(workbench.is_awaiting_input("temp-approval", 101));
            workbench.respond_approval(
                "real-approval".into(),
                "request-real-approval".into(),
                serde_json::json!({}),
            );
            assert!(!workbench.is_awaiting_input("temp-approval", 101));
        });
    }

    #[my_gpui_kit::test]
    fn plan_reminder_uses_anchor_and_reappears_for_new_plan(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            add_pending_plan(workbench, "plan", "anchor-1");
            let plan = omp_core::plan_detect::pending_plan(
                &workbench.transcripts["plan"].messages,
                false,
            )
            .unwrap();
            assert_eq!(plan.anchor_id, "anchor-1");
            assert!(workbench.is_awaiting_input("plan", 0));
            workbench.mark_current_plan_viewed("plan");
            assert!(!workbench.is_awaiting_input("plan", 0));
            add_pending_plan(workbench, "plan", "anchor-2");
            assert!(workbench.is_awaiting_input("plan", 0));
            workbench.transcripts.get_mut("plan").unwrap().busy = true;
            assert!(!workbench.is_awaiting_input("plan", 0));
        });
    }

    #[my_gpui_kit::test]
    fn confirmation_request_counts_as_awaiting_input_until_viewed(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            add_confirmation_request(workbench, "confirm", "anchor-confirm");
            assert!(workbench.is_awaiting_input("confirm", 0));
            workbench.mark_current_plan_viewed("confirm");
            assert!(!workbench.is_awaiting_input("confirm", 0));
            add_confirmation_request(workbench, "confirm-busy", "anchor-busy");
            workbench.transcripts.get_mut("confirm-busy").unwrap().busy = true;
            assert!(!workbench.is_awaiting_input("confirm-busy", 0));
        });
    }

    #[my_gpui_kit::test]
    fn plan_viewed_state_migrates_with_session_id(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            add_pending_plan(workbench, "temp-plan", "anchor-1");
            workbench.mark_current_plan_viewed("temp-plan");
            workbench.apply_session_created(
                "temp-plan",
                &SessionMeta {
                    id: "real-plan".into(),
                    cwd: "F:/plan".into(),
                    ..Default::default()
                },
                cx,
            );
            assert!(!workbench.is_awaiting_input("real-plan", 0));
            assert!(!workbench.is_awaiting_input("temp-plan", 0));
            assert!(workbench.viewed_plans.contains_key("real-plan"));
        });
    }

    #[my_gpui_kit::test]
    fn opening_session_marks_current_plan_viewed(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.sessions.push(SessionMeta {
                id: "open-plan".into(),
                cwd: "F:/plan".into(),
                ..Default::default()
            });
            add_pending_plan(workbench, "open-plan", "anchor-open");
            workbench.open_session_by_id("open-plan", cx);
            assert!(workbench.viewed_plans["open-plan"].contains("anchor-open"));
            assert!(!workbench.is_awaiting_input("open-plan", 0));
        });
    }

    #[my_gpui_kit::test]
    fn cross_session_started_and_plan_notice_deduplicate(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        let events: Rc<std::cell::RefCell<Vec<(String, String, String, String)>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::CrossSessionAwaitingUi {
                    tab_id,
                    request_id,
                    method,
                    message,
                    ..
                } = event
                {
                    captured.borrow_mut().push((
                        tab_id.clone(),
                        request_id.clone(),
                        method.clone(),
                        message.clone(),
                    ));
                }
            })
        });
        entity.update(cx, |workbench, _| {
            add_pending_plan(workbench, "cross-plan", "anchor-cross");
            workbench.apply_cross_session_started(
                omp_core::cross_session::CrossSessionEvent {
                    tab_id: "cross-plan".into(),
                    cwd: "F:/other".into(),
                    title: "其他项目".into(),
                    request_id: String::new(),
                    method: String::new(),
                },
            );
            assert!(workbench.cross_sessions.contains("cross-plan"));
            add_pending_plan(workbench, "normal-plan", "anchor-normal");
        });
        entity.update(cx, |workbench, cx| {
            workbench.emit_cross_session_plan_notices(cx);
        });
        assert_eq!(events.borrow().len(), 1);
        assert_eq!(events.borrow()[0].0, "cross-plan");
        assert_eq!(events.borrow()[0].2, "plan");
        assert!(events.borrow()[0].3.contains("待确认计划"));
        assert!(!events.borrow().iter().any(|event| event.0 == "normal-plan"));

        entity.update(cx, |workbench, cx| {
            workbench.emit_cross_session_plan_notices(cx);
        });
        assert_eq!(events.borrow().len(), 1, "同一计划不能重复提醒");
        entity.update(cx, |workbench, cx| {
            workbench.mark_current_plan_viewed("cross-plan");
            workbench.emit_cross_session_plan_notices(cx);
        });
        assert_eq!(events.borrow().len(), 1, "已查看计划不能再次提醒");

        entity.update(cx, |workbench, cx| {
            add_pending_plan(workbench, "cross-plan", "anchor-cross-2");
            workbench.emit_cross_session_plan_notices(cx);
        });
        assert_eq!(events.borrow().len(), 2, "新计划必须重新提醒");
        assert_eq!(events.borrow()[1].1, "anchor-cross-2");
    }

    #[my_gpui_kit::test]
    fn opening_unknown_cross_session_never_spawns(cx: &mut my_gpui_kit::TestAppContext) {
        let entity = awaiting_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.open_cross_session("cross-unknown", cx);
            assert!(!workbench.sessions.iter().any(|session| session.id == "cross-unknown"));
            assert!(!omp_core::agent::shared_registry().processes().contains_key("cross-unknown"));
            assert!(last_toast(cx).is_some());
        });
    }

    #[my_gpui_kit::test]
    fn cross_session_awaiting_toast_deduplicates_by_request_edge(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let entity = awaiting_test_workbench(cx);
        let events: Rc<std::cell::RefCell<Vec<(String, String, String, String)>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::CrossSessionAwaitingUi {
                    tab_id,
                    request_id,
                    method,
                    message,
                    ..
                } = event
                {
                    captured.borrow_mut().push((
                        tab_id.clone(),
                        request_id.clone(),
                        method.clone(),
                        message.clone(),
                    ));
                }
            })
        });
        entity.update(cx, |workbench, cx| {
            add_approval(workbench, "cross-1", 0);
            let event = omp_core::cross_session::CrossSessionEvent {
                tab_id: "cross-1".into(),
                cwd: "F:/other".into(),
                title: "其他项目".into(),
                request_id: "request-1".into(),
                method: "ask".into(),
            };
            workbench.apply_cross_session_awaiting(event.clone(), cx);
            workbench.apply_cross_session_awaiting(event.clone(), cx);
        });
        assert_eq!(events.borrow().len(), 1);
        entity.update(cx, |workbench, cx| {
            workbench.apply_cross_session_awaiting(
                omp_core::cross_session::CrossSessionEvent {
                    tab_id: "cross-1".into(),
                    cwd: "F:/other".into(),
                    title: "其他项目".into(),
                    request_id: "request-2".into(),
                    method: "ask".into(),
                },
                cx,
            );
        });
        assert_eq!(events.borrow().len(), 2, "不同 request id 必须产生新通知");
        entity.update(cx, |workbench, cx| {
            workbench.apply_cross_session_awaiting(
                omp_core::cross_session::CrossSessionEvent {
                    tab_id: "cross-1".into(),
                    cwd: "F:/other".into(),
                    title: "其他项目".into(),
                    request_id: "request-1".into(),
                    method: "ask".into(),
                },
                cx,
            );
        });
        assert_eq!(events.borrow().len(), 2, "重复请求边沿不能再次通知");
    }

    fn stats_test_session(workbench: &mut Workbench, busy: bool) {
        let session = SessionMeta {
            id: "stats-session".into(),
            title: "统计".into(),
            cwd: "F:/demo".into(),
            owned: true,
            ..Default::default()
        };
        workbench.sessions.push(session.clone());
        workbench
            .transcripts
            .insert(session.id.clone(), Transcript { busy, ..Default::default() });
        workbench.active_id = Some(session.id);
    }

    #[my_gpui_kit::test]
    fn auto_compaction_toggle_is_optimistic_and_rolls_back_on_failure(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            stats_test_session(workbench, false);
            workbench.auto_compaction = false;
            workbench.set_auto_compaction(true, cx);
            assert!(workbench.auto_compaction, "乐观更新");
            assert_eq!(workbench.auto_compaction_pending, Some((1, false)));
            // 连点两次：旧请求的失败回执不能碰新请求的回滚槽。
            workbench.set_auto_compaction(false, cx);
            workbench.apply_stats_rpc_result("auto-compaction:1", &Err("engine 不支持".into()), cx);
            assert!(!workbench.auto_compaction, "旧请求失败不回滚");
            assert_eq!(workbench.auto_compaction_pending, Some((2, true)));
            assert!(last_toast(cx).is_none());
            workbench.apply_stats_rpc_result("auto-compaction:2", &Err("engine 不支持".into()), cx);
            assert!(workbench.auto_compaction, "最新请求失败回滚");
            assert!(workbench.auto_compaction_pending.is_none());
            assert_eq!(
                last_toast(cx),
                Some((
                    "动作失败：engine 不支持".into(),
                    my_gpui_kit::services::FeedbackKind::Error
                ))
            );
            workbench.set_auto_compaction(true, cx);
            workbench.apply_stats_rpc_result("auto-compaction:3", &Ok(serde_json::json!({})), cx);
            assert!(workbench.auto_compaction, "成功保持新值");
        });
    }

    #[my_gpui_kit::test]
    fn leave_plan_mode_restores_previous_or_edit_mode(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _cx| {
            workbench.status.omp_version = "omp/19.9.0".into();
            assert!(workbench.engine_plan_supported());
            workbench.active_id = Some("plan-session".into());
            workbench.mode = "规划".into();
            workbench.session_modes.insert("plan-session".into(), "plan".into());
            workbench
                .plan_prev_modes
                .insert("plan-session".into(), "confirm".into());
            // 自动进入规划后审批：恢复原档位并清掉记录。
            assert!(workbench.leave_plan_mode("plan-session", true));
            assert_eq!(workbench.mode, "确认");
            assert_eq!(
                workbench.session_modes.get("plan-session").map(String::as_str),
                Some("confirm")
            );
            assert!(workbench.plan_prev_modes.is_empty());
            // 手动停在规划档且无记录：审批后回到编辑档。
            workbench.session_modes.insert("plan-session".into(), "plan".into());
            assert!(workbench.leave_plan_mode("plan-session", false));
            assert_eq!(workbench.mode, "编辑");
            // 非规划档且无记录：无操作。
            assert!(!workbench.leave_plan_mode("plan-session", false));
            // 旧引擎版本：不支持引擎 plan mode，规划档退回提示词前缀。
            workbench.status.omp_version = "omp/19.8.2".into();
            assert!(!workbench.engine_plan_supported());
        });
    }

    #[my_gpui_kit::test]
    fn mode_label_normalizes_stored_labels_and_codes(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _cx| {
            workbench.active_id = Some("mode-session".into());
            for (stored, expected) in [("规划", "规划"), ("plan", "规划"), ("完全", "完全"), ("full", "完全")] {
                workbench
                    .session_modes
                    .insert("mode-session".into(), stored.into());
                assert_eq!(workbench.mode_label(), expected, "stored={stored}");
            }
        });
    }

    #[my_gpui_kit::test]
    fn leave_plan_mode_accepts_label_previous_mode(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _cx| {
            workbench.active_id = Some("plan-session".into());
            workbench.session_modes.insert("plan-session".into(), "plan".into());
            workbench
                .plan_prev_modes
                .insert("plan-session".into(), "确认".into());
            assert!(workbench.leave_plan_mode("plan-session", false));
            assert_eq!(workbench.mode, "确认");
            assert_eq!(
                workbench.session_modes.get("plan-session").map(String::as_str),
                Some("confirm")
            );
        });
    }

    #[my_gpui_kit::test]
    fn clear_context_goes_through_parent_confirm_and_reports_failure(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            stats_test_session(workbench, true);
            assert!(
                !workbench.clear_context_supported(),
                "omp 版本未知（< 19.4.1）不开放清空上下文"
            );
            workbench.status.omp_version = "omp/19.8.0".into();
            workbench.request_clear_context(cx);
            assert!(!workbench.clear_context_confirm, "运行中不弹确认");
            workbench.transcripts.get_mut("stats-session").unwrap().busy = false;
            workbench.request_clear_context(cx);
            assert!(workbench.clear_context_confirm, "先交父级确认");
            workbench.cancel_clear_context(cx);
            assert!(!workbench.clear_context_confirm);
            workbench.request_clear_context(cx);
            workbench.confirm_clear_context(cx);
            assert!(!workbench.clear_context_confirm && workbench.clear_context_busy);
            workbench.apply_stats_rpc_result("clear-context", &Err("不支持".into()), cx);
            assert!(!workbench.clear_context_busy, "失败也清 busy");
            assert_eq!(
                last_toast(cx),
                Some((
                    "动作失败：不支持".into(),
                    my_gpui_kit::services::FeedbackKind::Error
                ))
            );
            workbench.apply_stats_rpc_result(
                "session-stats",
                &Ok(serde_json::json!({ "toolCalls": 3 })),
                cx,
            );
            assert_eq!(workbench.session_stats.as_ref().map(|stats| stats.tool_calls), Some(3));
            assert_eq!((ledger_interval_ms(true), ledger_interval_ms(false)), (1_000, 30_000));
            assert_eq!(STATS_DEBOUNCE_MS, 400);
        });
    }

    #[my_gpui_kit::test]
    fn sidebar_project_stats_opens_for_non_active_project(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.active_cwd = Some("F:/demo".into());
            workbench.open_stats_for(Some("F:/other".into()), cx);
            assert!(workbench.stats_open);
            assert_eq!(workbench.stats_project.as_deref(), Some("F:/other"));
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("session-stats-dialog").is_some());
            assert!(window.try_find("session-stats-project").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn topbar_stats_follows_active_project_and_resets_on_switch(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            stats_test_session(workbench, false);
            // 侧栏看过项目 X 之后，顶栏入口（None）必须回到当前会话所在项目。
            workbench.open_stats_for(Some("F:/other".into()), cx);
            workbench.close_stats(cx);
            assert_eq!(workbench.stats_project, None, "关闭统计复位项目");
            workbench.open_stats_for(Some("F:/other".into()), cx);
            workbench.open_stats_for(None, cx);
            assert!(workbench.stats_open);
            assert_eq!(workbench.stats_project, None, "顶栏入口不复用侧栏项目");
            workbench.open_stats_for(Some("F:/other".into()), cx);
            workbench.show_welcome(Some("F:/demo".into()), cx);
            assert_eq!(workbench.stats_project, None, "切换项目复位");
            workbench.open_stats_for(Some("F:/other".into()), cx);
            let session = workbench.sessions[0].clone();
            workbench.open_session(&session, cx);
            assert_eq!(workbench.stats_project, None, "切换会话复位");
        });
    }

    #[my_gpui_kit::test]
    fn turn_finished_and_busy_start_reschedule_stats_and_ledger(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            stats_test_session(workbench, false);
            let (stats_epoch, ledger_epoch) = (workbench.stats_epoch, workbench.ledger_epoch);
            workbench.turn_finished("other-session", cx);
            assert_eq!(workbench.stats_epoch, stats_epoch, "非活动会话结束不刷新");
            workbench.turn_finished("stats-session", cx);
            assert_eq!(workbench.stats_epoch, stats_epoch + 1, "回合结束 400ms 防抖刷新");
            let busy = Transcript {
                busy: true,
                ..Default::default()
            };
            workbench.sync_active_transcript("stats-session", &busy, cx);
            assert_eq!(workbench.ledger_epoch, ledger_epoch + 1, "回合开始切 3s 快档");
            assert_eq!(workbench.stats_epoch, stats_epoch + 1, "忙时由快档定时器负责");
            workbench.transcripts.insert("stats-session".into(), busy.clone());
            workbench.sync_active_transcript("stats-session", &busy, cx);
            assert_eq!(workbench.ledger_epoch, ledger_epoch + 1, "持续忙不重复换挡");
        });
    }

    fn add_ask_approval(
        entity: &my_gpui_kit::Entity<Workbench>,
        cx: &mut my_gpui_kit::TestAppContext,
        request_id: &str,
    ) {
        entity.update(cx, |workbench, _| {
            let request = serde_json::json!({
                "id": request_id,
                "method": "ask",
                "questions": [{"id": "q", "question": "方向？", "options": ["左", "右"], "recommended": 1}]
            });
            workbench.approvals.push(crate::session_actor::PendingApproval {
                task_id: "session".into(),
                request: request.clone(),
                received_at_ms: 0,
            });
            workbench.sync_ask_timeout(request_id, &request);
        });
    }

    #[my_gpui_kit::test]
    fn welcome_send_without_agent_keeps_the_composer_draft(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_cwd = Some("F:/demo".into());
            workbench.pending_draft = Some("你好".into());
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("welcome-composer").is_some());
        })
        .unwrap();
        entity.update(cx, |workbench, cx| workbench.send(cx));
        // 应用里由侧栏 1s tick 驱动 drain_updates；测试轮询排空直到失败回执到达。
        for _ in 0..50 {
            cx.run_until_parked();
            let restored = entity.update(cx, |workbench, cx| {
                workbench.tick(cx);
                workbench.pending_draft.is_some()
            });
            if restored {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-composer").is_none());
            assert!(window.try_find("session-composer").is_some());
        })
        .unwrap();
        let (active, input, welcome_draft, saved_draft) = cx.update(|cx| {
            let workbench = entity.read(cx);
            let input = workbench.composer.as_ref().unwrap();
            (
                workbench.active_id.clone(),
                input.read(cx).value().to_string(),
                workbench.drafts.get("welcome:F:/demo").cloned(),
                workbench.saved_drafts.project("F:/demo").text,
            )
        });
        assert!(active.is_some());
        assert_eq!(input, "你好");
        assert_eq!(welcome_draft, None, "已发出的欢迎页输入不能留在内存草稿");
        assert!(saved_draft.is_empty(), "已发出的欢迎页输入不能留在落盘草稿");
    }

    #[my_gpui_kit::test]
    fn welcome_draft_is_scoped_per_project(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.active_cwd = Some("F:/a".into());
            workbench.pending_draft = Some("项目A草稿".into());
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        entity.update(cx, |workbench, cx| {
            workbench.select_project("F:/b".into(), cx);
            assert_eq!(
                workbench.drafts.get("welcome:F:/a").map(String::as_str),
                Some("项目A草稿"),
                "切走前保存 A 的未发送草稿"
            );
            assert_eq!(
                workbench.drafts.get("welcome:F:/b").map(String::as_str),
                Some(""),
                "另一项目不继承 A 的草稿"
            );
            assert!(workbench.saved_drafts.project("F:/b").text.is_empty());
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        entity.update(cx, |workbench, cx| {
            workbench.select_project("F:/a".into(), cx);
            assert_eq!(
                workbench.drafts.get("welcome:F:/a").map(String::as_str),
                Some("项目A草稿"),
                "回到 A 仍能看到未发送的草稿"
            );
        });
    }

    #[my_gpui_kit::test]
    fn incompatible_prewarm_is_discarded_and_late_session_ignored(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_cwd = Some("F:/demo".into());
            workbench.prewarm = Some(PrewarmSession {
                id: "gpui-new-warm-stale".into(),
                cwd: "F:/other".into(),
                lean: false,
                approval_mode: Some("write".into()),
                model: String::new(),
                session: None,
            });
            workbench.alive.insert("real-prewarm-stale".into());
        });
        entity.update(cx, |workbench, cx| workbench.submit_text("预热消息", cx));
        entity.update(cx, |workbench, cx| {
            assert!(workbench.prewarm.is_none());
            assert!(workbench.discarded_prewarms.contains("gpui-new-warm-stale"));
            let late = SessionMeta {
                id: "real-prewarm-stale".into(),
                title: "新会话".into(),
                cwd: "F:/other".into(),
                ..Default::default()
            };
            assert!(
                !workbench.apply_session_created_update(
                    "gpui-new-warm-stale".into(),
                    late,
                    cx
                )
            );
            assert!(!workbench.alive.contains("real-prewarm-stale"));
            assert!(!workbench
                .sessions
                .iter()
                .any(|session| session.id == "real-prewarm-stale"));
            assert!(!workbench.pending_sessions.contains_key("real-prewarm-stale"));
        });
    }

    #[my_gpui_kit::test]
    fn session_created_keeps_catalog_model_menu(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.catalog_models = vec![omp_core::model_catalog::ModelInfo {
                id: "auto/deepseek-v4.1-flash".into(),
                provider: "magpie".into(),
                name: "DeepSeek".into(),
                selector: "magpie/auto/deepseek-v4.1-flash".into(),
                kind: "chat".into(),
                context_window: 0,
                max_tokens: 0,
                reasoning: false,
                input: Vec::new(),
                thinking: None,
                extra: Default::default(),
            }];
            workbench.active_id = Some("gpui-new-model".into());
            workbench
                .model_options
                .insert("gpui-new-model".into(), vec![("magpie".into(), "auto/deepseek-v4.1-flash".into())]);
            workbench.apply_session_created(
                "gpui-new-model",
                &SessionMeta {
                    id: "real-model".into(),
                    title: "新会话".into(),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(
                workbench.models,
                vec![(
                    "DeepSeek".to_string(),
                    "magpie/auto/deepseek-v4.1-flash".to_string()
                )]
            );
        });
    }

    #[my_gpui_kit::test]
    fn session_created_without_catalog_uses_provider_selector(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.catalog_models.clear();
            workbench.active_id = Some("gpui-new-model".into());
            workbench
                .model_options
                .insert("gpui-new-model".into(), vec![("magpie".into(), "auto/deepseek-v4.1-flash".into())]);
            workbench.apply_session_created(
                "gpui-new-model",
                &SessionMeta {
                    id: "real-model".into(),
                    title: "新会话".into(),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(
                workbench.models,
                vec![(
                    "magpie/auto/deepseek-v4.1-flash".to_string(),
                    "magpie/auto/deepseek-v4.1-flash".to_string()
                )]
            );
        });
    }

    #[my_gpui_kit::test]
    fn prewarm_session_is_adopted_without_reopening(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_cwd = Some("F:/demo".into());
            workbench.prewarm = Some(PrewarmSession {
                id: "gpui-new-warm-test".into(),
                cwd: "F:/demo".into(),
                lean: false,
                approval_mode: Some("write".into()),
                model: String::new(),
                session: None,
            });
        });
        entity.update(cx, |workbench, cx| workbench.submit_text("预热消息", cx));
        let (active, prewarm, draft) = cx.update(|cx| {
            let workbench = entity.read(cx);
            (
                workbench.active_id.clone(),
                workbench.prewarm.is_some(),
                workbench.drafts.get("gpui-new-warm-test").cloned(),
            )
        });
        assert_eq!(active.as_deref(), Some("gpui-new-warm-test"));
        assert!(!prewarm, "复用预热会话后不应保留旧预热记录");
        assert!(
            draft.as_deref().is_none_or(str::is_empty),
            "已发出的消息不应留在草稿里：{draft:?}"
        );
    }

    #[my_gpui_kit::test]
    fn prewarm_survives_live_limit_and_shutdown_discards_it(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.prewarm = Some(PrewarmSession {
                id: "gpui-new-warm-live".into(),
                cwd: "F:/demo".into(),
                lean: false,
                approval_mode: Some("write".into()),
                model: String::new(),
                session: Some(SessionMeta {
                    id: "real-warm-live".into(),
                    title: "新会话".into(),
                    cwd: "F:/demo".into(),
                    ..Default::default()
                }),
            });
            workbench.alive.insert("gpui-new-warm-live".into());
            let evicted = crate::live_sessions::enforce_live_limit(workbench, 0, true);
            assert!(
                evicted.is_empty(),
                "预热会话不应被存活上限驱逐：{evicted:?}"
            );
            assert!(workbench.prewarm.is_some());
            assert!(workbench.alive.contains("gpui-new-warm-live"));
            workbench.shutdown_session("gpui-new-warm-live");
            assert!(
                workbench.prewarm.is_none(),
                "关掉预热进程后 prewarm 状态必须清掉"
            );
            assert!(workbench.discarded_prewarms.contains("gpui-new-warm-live"));
            assert!(workbench.discarded_prewarms.contains("real-warm-live"));
        });
    }

    #[my_gpui_kit::test]
    fn ask_timeout_window_preserves_countdown_and_draft_across_frames(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_ask_approval(&entity, cx, "ask-render");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("ask-timeout-status").is_some());
            assert!(window.try_find("ask-custom-control-0").is_some());
        })
        .unwrap();
        let before = cx.update(|cx| {
            entity
                .read(cx)
                .ask_timeouts
                .get("ask-render")
                .unwrap()
                .remaining()
        });
        assert_eq!(before, Duration::from_secs(60));
        entity.update(cx, |workbench, cx| workbench.tick_ask_timeouts(cx));
        assert_eq!(
            cx.update(|cx| {
                entity
                    .read(cx)
                    .ask_timeouts
                    .get("ask-render")
                    .unwrap()
                    .remaining()
            }),
            Duration::from_secs(59)
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("ask-timeout-stop-ask-render").is_some());
            window.click("ask-timeout-stop-ask-render", cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("ask-timeout-stop-ask-render").is_none());
            assert!(window.try_find("ask-timeout-status").is_some());
        })
        .unwrap();
    }

    fn add_dialog_request(
        entity: &my_gpui_kit::Entity<Workbench>,
        cx: &mut my_gpui_kit::TestAppContext,
        request: serde_json::Value,
    ) {
        entity.update(cx, |workbench, _| {
            workbench.approvals.push(crate::session_actor::PendingApproval {
                task_id: "session".into(),
                request,
                received_at_ms: 0,
            });
        });
    }

    fn render_active_window(
        cx: &mut my_gpui_kit::TestAppContext,
        window: AnyWindowHandle,
        first: bool,
    ) {
        cx.update_window(window, |_, window, cx| {
            if first {
                window.activate_window();
            }
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn sent_prompt_leaves_no_draft_after_switch_round_trip(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let session = |id: &str| SessionMeta {
            id: id.into(),
            title: id.into(),
            cwd: "F:/demo".into(),
            ..Default::default()
        };
        entity.update(cx, |workbench, _| {
            workbench.sessions = vec![session("s1"), session("s2")];
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        entity.update(cx, |workbench, cx| workbench.open_session(&session("s1"), cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let input = entity.read(cx).composer.clone().unwrap();
            input.update(cx, |state, cx| {
                state.set_value("第一条", window, cx);
                state.focus_handle(cx).focus(window, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(window, "enter");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
        entity.update(cx, |workbench, cx| workbench.open_session(&session("s2"), cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        entity.update(cx, |workbench, cx| workbench.open_session(&session("s1"), cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        let (value, draft) = cx.update(|cx| {
            let workbench = entity.read(cx);
            (
                workbench.composer.as_ref().unwrap().read(cx).value().to_string(),
                workbench.drafts.get("s1").cloned(),
            )
        });
        assert_eq!(draft.as_deref(), Some(""), "已发出的内容不能留在草稿表");
        assert_eq!(value, "", "切回会话后输入框应为空");
    }

    #[my_gpui_kit::test]
    fn dialog_select_respects_initial_index_and_keyboard_cursor(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let request = serde_json::json!({
            "id": "sel-init",
            "method": "select",
            "selectionMarker": "checkbox",
            "message": "选哪些？",
            "options": ["A", "B", "C"],
            "initialIndex": 1
        });
        add_dialog_request(&entity, cx, request.clone());
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.run_until_parked();
        cx.simulate_keystrokes(window, "down");
        cx.run_until_parked();
        let key = select_question_key(&request, &parse_select_options(&request));
        let cursor = cx.update(|cx| entity.read(cx).dialog_cursor.get(&(key, 0)).copied());
        assert_eq!(cursor, Some(2), "首帧应落在 initialIndex=1，下移后到 2");
    }

    #[my_gpui_kit::test]
    fn dialog_ask_multi_shows_hint(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "ask-hint",
                "method": "ask",
                "questions": [{"id": "q", "question": "方向？", "multi": true, "options": ["左", "右"]}]
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("ask-multi-hint").is_some(), "多选 ask 应显示多选提示");
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn dialog_ask_multi_arrow_moves_and_selects(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let request = serde_json::json!({
            "id": "ask-arrow",
            "method": "ask",
            "questions": [{
                "id": "q",
                "question": "方向？",
                "multi": true,
                "options": ["左", "右"]
            }]
        });
        add_dialog_request(&entity, cx, request.clone());
        entity.update(cx, |workbench, _| {
            workbench.sync_ask_timeout("ask-arrow", &request);
        });
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                entity
                    .read(cx)
                    .dialog_cursor
                    .get(&("ask-arrow".to_string(), 0))
                    .copied()
                    .unwrap_or(0),
                0,
                "初始高亮应在第一项"
            );
        });
        cx.simulate_keystrokes(window, "down");
        cx.run_until_parked();
        cx.update(|cx| {
            let workbench = entity.read(cx);
            let selected = workbench
                .ask_drafts
                .get("ask-arrow")
                .unwrap()[0]
                .0
                .borrow()
                .clone();
            assert_eq!(selected, vec!["右".to_string()], "多选下移即选中");
            assert_eq!(
                workbench
                    .dialog_cursor
                    .get(&("ask-arrow".to_string(), 0))
                    .copied(),
                Some(1),
                "多选下移后游标应在第二项"
            );
        });
        // 逐帧断言：上移回第一项并同步选中，空格保持当前项不越界。
        cx.simulate_keystrokes(window, "up");
        cx.run_until_parked();
        cx.update(|cx| {
            let workbench = entity.read(cx);
            assert_eq!(
                workbench
                    .dialog_cursor
                    .get(&("ask-arrow".to_string(), 0))
                    .copied(),
                Some(0),
                "上移应回到第一项"
            );
            assert_eq!(
                workbench.ask_drafts.get("ask-arrow").unwrap()[0]
                    .0
                    .borrow()
                    .clone(),
                vec!["左".to_string()],
                "移动即选中同一项"
            );
        });
        cx.simulate_keystrokes(window, "space");
        cx.run_until_parked();
        cx.update(|cx| {
            let workbench = entity.read(cx);
            assert_eq!(
                workbench
                    .dialog_cursor
                    .get(&("ask-arrow".to_string(), 0))
                    .copied(),
                Some(0),
                "空格不应移动游标"
            );
            assert_eq!(
                workbench.ask_drafts.get("ask-arrow").unwrap()[0]
                    .0
                    .borrow()
                    .clone(),
                vec!["左".to_string()],
                "空格确认当前高亮项"
            );
        });
    }

    #[my_gpui_kit::test]
    fn dialog_form_required_hint_does_not_block_submit(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "form-required",
                "method": "form",
                "html": "<form><input name='goal' required><input name='note'></form>"
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            assert!(window.try_find("form-incomplete-hint-form-required").is_some());
            window.click("dialog-confirm-approval-form-required", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            cx.update(|cx| entity.read(cx).approvals.is_empty()),
            "必填提示不应阻止提交"
        );
    }

    #[my_gpui_kit::test]
    fn dialog_form_paginates_and_renders_media(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "form-paged",
                "method": "form",
                "html": "<form><img src='https://a/b.png' alt='图'><svg viewBox='0 0 1 1'><circle r='1'/></svg>\
                    <input name='a'><input name='b'><input name='c'><input name='d'><input name='e'></form>"
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            assert!(window.try_find("form-media-0").is_some());
            assert!(window.try_find("form-media-1").is_some());
            assert!(window.try_find("form-pager-form-paged").is_some());
            window.click("dialog-confirm-approval-form-paged", cx);
        })
        .unwrap();
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            window.click("dialog-confirm-approval-form-paged", cx);
        })
        .unwrap();
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            window.click("dialog-confirm-approval-form-paged", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(cx.update(|cx| entity.read(cx).approvals.is_empty()));
    }

    #[my_gpui_kit::test]
    fn task_hud_chips_gate_on_content_and_turn(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let todo_message = |id: &str, status: &str| omp_core::session_transcript::TranscriptMessage {
            id: id.into(),
            role: "assistant".into(),
            tool_name: Some("TodoWrite".into()),
            tool_status: Some("success".into()),
            tool_args: Some(serde_json::json!({"todos":[{"content":"写测试","status": status}]})),
            ..Default::default()
        };
        let user_message = |id: &str| omp_core::session_transcript::TranscriptMessage {
            id: id.into(),
            role: "user".into(),
            text: "补充信息".into(),
            ..Default::default()
        };
        entity.update(cx, |wb, _| {
            wb.active_id = Some("hud-session".into());
            wb.running.insert("hud-session".into(), false);
            wb.transcripts.insert(
                "hud-session".into(),
                Transcript {
                    messages: vec![todo_message("t1", "pending")],
                    ..Default::default()
                },
            );
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_some());
            assert!(window.try_find("task-hud-chip-terminal").is_none());
            assert!(window.try_find("task-hud-chip-agents").is_none());
        })
        .unwrap();
        // 未完成任务遇到补充信息的 user 消息：待办保留。
        entity.update(cx, |wb, _| {
            wb.transcripts
                .get_mut("hud-session")
                .unwrap()
                .messages
                .push(user_message("u1"));
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_some(), "未完成待办应保留");
        })
        .unwrap();
        // 上一轮全完成后再来下一轮 user 消息：清空。
        entity.update(cx, |wb, _| {
            let messages = &mut wb.transcripts.get_mut("hud-session").unwrap().messages;
            messages[0] = todo_message("t1", "completed");
            messages.push(user_message("u2"));
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_none(), "完成后下一轮应清空");
        })
        .unwrap();
        // 当前轮重新写 todo：重新出现。
        entity.update(cx, |wb, _| {
            wb.transcripts
                .get_mut("hud-session")
                .unwrap()
                .messages
                .push(todo_message("t2", "pending"));
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_some(), "当前轮新待办应重新出现");
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn task_hud_clears_todos_on_auto_clear_frame(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("hud-clear".into());
            wb.running.insert("hud-clear".into(), false);
            wb.transcripts.insert(
                "hud-clear".into(),
                Transcript {
                    messages: vec![omp_core::session_transcript::TranscriptMessage {
                        id: "t1".into(),
                        role: "assistant".into(),
                        tool_name: Some("TodoWrite".into()),
                        tool_status: Some("success".into()),
                        tool_args: Some(serde_json::json!({
                            "todos": [{"content": "写测试", "status": "in_progress"}]
                        })),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-chip-proc").is_some());
        })
        .unwrap();
        entity.update(cx, |_, cx| {
            cx.emit(UiEvent::Frame {
                task_id: "hud-clear".into(),
                frame: serde_json::json!({"type": "todo_auto_clear"}),
            });
        });
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("task-hud-chip-proc").is_none(),
                "todo_auto_clear 帧应清空待办"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn task_hud_requests_subagents_only_after_session_alive(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("hud-wait".into());
            wb.running.insert("hud-wait".into(), false);
        });
        render_active_window(cx, window, true);
        // 进程尚未注册：不发 get_subagents，也就不会出现「没有运行中的会话」错误。
        for _ in 0..5 {
            entity.update(cx, |wb, cx| {
                wb.tick(cx);
            });
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-error").is_none());
        })
        .unwrap();
        // 会话就绪后应发出一次请求；测试环境没有真实进程，回执错误恰好证明请求已发出。
        entity.update(cx, |wb, cx| {
            wb.alive.insert("hud-wait".into());
            cx.notify();
        });
        let mut requested = false;
        for _ in 0..50 {
            cx.run_until_parked();
            entity.update(cx, |wb, cx| {
                wb.tick(cx);
            });
            render_active_window(cx, window, false);
            requested = cx
                .update_window(window, |_, window, _| {
                    window.try_find("task-hud-error").is_some()
                })
                .unwrap();
            if requested {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(requested, "会话就绪后应发出 get_subagents 请求");
    }

    #[my_gpui_kit::test]
    fn task_hud_syncs_todos_and_subagents_across_concurrent_sessions(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let todo = |id: &str, phases: serde_json::Value| omp_core::session_transcript::TranscriptMessage {
            id: id.into(),
            role: "assistant".into(),
            tool_name: Some("todo".into()),
            tool_status: Some("success".into()),
            todo_phases: Some(phases),
            ..Default::default()
        };
        let tasks = |items: &[(&str, &str)]| {
            serde_json::json!([{
                "name": "Core",
                "tasks": items
                    .iter()
                    .map(|(content, status)| serde_json::json!({"content": content, "status": status}))
                    .collect::<Vec<_>>()
            }])
        };
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s1".into());
            wb.transcripts.insert(
                "s1".into(),
                Transcript {
                    messages: vec![todo("t1", tasks(&[("a", "in_progress"), ("b", "pending")]))],
                    ..Default::default()
                },
            );
            wb.transcripts.insert(
                "s2".into(),
                Transcript {
                    messages: vec![todo(
                        "t2",
                        tasks(&[
                            ("x", "completed"),
                            ("y", "pending"),
                            ("z", "pending"),
                            ("w", "pending"),
                        ]),
                    )],
                    ..Default::default()
                },
            );
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-todo-1").is_some());
            assert!(window.try_find("task-hud-todo-2").is_none(), "活动会话只显示自己的待办");
        })
        .unwrap();

        // 执行中 todo 进度变化（新增条目）应随 transcript 更新实时刷新。
        entity.update(cx, |wb, cx| {
            wb.transcripts.get_mut("s1").unwrap().messages.push(todo(
                "t1b",
                tasks(&[("a", "completed"), ("b", "in_progress"), ("c", "pending")]),
            ));
            cx.notify();
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("task-hud-todo-2").is_some(),
                "执行中更新的待办应实时出现在面板"
            );
        })
        .unwrap();

        // 并发会话各自推送子智能体帧：两边的状态都要保留，不能只记活动会话。
        entity.update(cx, |_, cx| {
            cx.emit(UiEvent::Frame {
                task_id: "s1".into(),
                frame: serde_json::json!({"type":"subagent_lifecycle","payload":{"id":"a1","agent":"scout","status":"started"}}),
            });
            cx.emit(UiEvent::Frame {
                task_id: "s2".into(),
                frame: serde_json::json!({"type":"subagent_lifecycle","payload":{"id":"b1","agent":"reviewer","status":"started"}}),
            });
        });
        cx.run_until_parked();
        let agent_counts = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.update(|cx| {
                let wb = entity.read(cx);
                let hud = wb.task_hud.as_ref().expect("task hud").read(cx);
                (hud.agents_for("s1").len(), hud.agents_for("s2").len())
            })
        };
        assert_eq!(agent_counts(cx), (1, 1), "并发会话的子智能体状态都应保留");

        // 切到 s2：显示 s2 的 4 条待办；再切回 s1：子智能体条目不能丢。
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s2".into());
            cx.notify();
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-todo-3").is_some(), "切到 s2 应显示其待办");
        })
        .unwrap();
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s1".into());
            cx.notify();
        });
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("task-hud-todo-2").is_some());
            assert!(window.try_find("task-hud-todo-3").is_none());
        })
        .unwrap();
        assert_eq!(agent_counts(cx), (1, 1), "切回会话后子智能体条目应保留");
    }

    #[my_gpui_kit::test]
    fn dialog_select_multi_space_picks_and_done_submits(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let request = serde_json::json!({
            "id": "sel-multi",
            "method": "select",
            "selectionMarker": "checkbox",
            "message": "选哪些？",
            "options": ["A", "B", {"label": "Done selecting", "value": "__done__"}],
            "initialIndex": 1
        });
        add_dialog_request(&entity, cx, request.clone());
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.simulate_keystrokes(window, "space");
        cx.run_until_parked();
        assert!(
            cx.update(|cx| entity.read(cx).approvals.is_empty()),
            "多选 space 应提交当前高亮项"
        );
        let mut next = request.clone();
        next["id"] = serde_json::json!("sel-multi-2");
        next["checkedIndices"] = serde_json::json!([1]);
        add_dialog_request(&entity, cx, next);
        render_active_window(cx, window, false);
        let key = select_question_key(&request, &parse_select_options(&request));
        assert_eq!(
            cx.update(|cx| entity.read(cx).dialog_cursor.get(&(key, 0)).copied()),
            Some(1),
            "同题续帧应保留高亮游标"
        );
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            window.click("dialog-confirm-approval-sel-multi-2", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            cx.update(|cx| entity.read(cx).approvals.is_empty()),
            "确认应收卷提交"
        );
    }

    #[my_gpui_kit::test]
    fn dialog_approval_mcp_chip_renders_for_origin_line(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "mcp-approval",
                "method": "select",
                "message": "Allow tool: mcp__srv__search\nOrigin: MCP server tool srv",
                "options": ["Allow", "Deny"]
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("approval-tool-chip").is_some());
            assert!(window.try_find("approval-mcp-chip").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn dialog_form_media_preview_opens_on_thumbnail_click(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "form-preview",
                "method": "form",
                "html": "<form><img src='https://a/b.png' alt='图'><input name='a' required></form>"
            }),
        );
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, cx| {
            window.click("form-media-0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("form-media-preview-form-preview").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn dialog_cursor_drops_previous_request_keys(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let old = serde_json::json!({
            "id": "old-sel",
            "method": "select",
            "message": "旧题",
            "options": ["A", "B"]
        });
        add_dialog_request(&entity, cx, old.clone());
        cx.run_until_parked();
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.simulate_keystrokes(window, "down");
        cx.run_until_parked();
        let old_key = select_question_key(&old, &parse_select_options(&old));
        assert!(cx.update(|cx| entity.read(cx).dialog_cursor.contains_key(&(old_key.clone(), 0))));
        entity.update(cx, |workbench, _| workbench.approvals.clear());
        add_dialog_request(
            &entity,
            cx,
            serde_json::json!({
                "id": "new-sel",
                "method": "select",
                "message": "新题",
                "options": ["C", "D"]
            }),
        );
        render_active_window(cx, window, false);
        assert!(
            cx.update(|cx| entity
                .read(cx)
                .dialog_cursor
                .keys()
                .all(|(key, _)| key != &old_key)),
            "旧请求的游标键应被清理"
        );
    }

    #[my_gpui_kit::test]
    fn ask_timeout_window_keeps_recommendation_running_and_stops_on_edit(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_ask_approval(&entity, cx, "ask-edit");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("ask-ask-edit-0-1", cx);
        })
        .unwrap();
        assert!(!cx.update(|cx| {
            entity
                .read(cx)
                .ask_timeouts
                .get("ask-edit")
                .unwrap()
                .stopped()
        }));
        entity.update(cx, |workbench, _| {
            let controls = workbench.ask_drafts.get_mut("ask-edit").unwrap();
            controls[0].0.borrow_mut().clear();
        });
        entity.update(cx, |workbench, _| workbench.stop_ask_timeout("ask-edit"));
        assert!(cx.update(|cx| {
            entity
                .read(cx)
                .ask_timeouts
                .get("ask-edit")
                .unwrap()
                .stopped()
        }));
        for _ in 0..60 {
            entity.update(cx, |workbench, cx| workbench.tick_ask_timeouts(cx));
        }
        assert!(cx.update(|cx| {
            entity
                .read(cx)
                .approvals
                .iter()
                .any(|approval| approval_id(approval) == "ask-edit")
        }));
    }

    #[my_gpui_kit::test]
    fn ask_timeout_form_window_renders_and_stops_without_reentering(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            let request = serde_json::json!({
                "id": "form-render",
                "method": "form",
                "html": "<form><fieldset><legend>方向？</legend><label><input type='radio' name='q' value='左'></label><label><input type='radio' name='q' value='右' checked> 右</label></fieldset></form>"
            });
            workbench.approvals.push(crate::session_actor::PendingApproval {
                task_id: "session".into(),
                request: request.clone(),
                received_at_ms: 0,
            });
            workbench.sync_ask_timeout("form-render", &request);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("ask-timeout-status").is_some());
            window.click("ask-timeout-stop-form-render", cx);
        })
        .unwrap();
        assert!(cx.update(|cx| {
            entity
                .read(cx)
                .ask_timeouts
                .get("form-render")
                .unwrap()
                .stopped()
        }));
    }

    #[my_gpui_kit::test]
    fn ask_timeout_window_submits_once_when_expired(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        add_ask_approval(&entity, cx, "ask-due");
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        for _ in 0..60 {
            entity.update(cx, |workbench, cx| workbench.tick_ask_timeouts(cx));
        }
        assert!(!cx.update(|cx| {
            entity
                .read(cx)
                .approvals
                .iter()
                .any(|approval| approval_id(approval) == "ask-due")
        }));
        assert!(!cx.update(|cx| entity.read(cx).ask_timeouts.contains_key("ask-due")));
        entity.update(cx, |workbench, cx| workbench.tick_ask_timeouts(cx));
        assert!(!cx.update(|cx| {
            entity
                .read(cx)
                .approvals
                .iter()
                .any(|approval| approval_id(approval) == "ask-due")
        }));
    }

    #[test]
    fn restored_queue_orders_steering_before_follow_up() {
        let mut next_id = 7;
        let items = restored_queue_items(
            vec!["插队".into()],
            vec!["后续一".into(), "后续二".into()],
            &mut next_id,
        );
        assert_eq!(
            items.iter().map(|item| item.raw.as_str()).collect::<Vec<_>>(),
            ["插队", "后续一", "后续二"]
        );
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            [7, 8, 9]
        );
        assert_eq!(next_id, 10);
        assert!(items.iter().all(|item| !item.lean));
    }

    #[test]
    fn cancelled_approval_is_withdrawn_and_next_one_becomes_active() {
        ask_test_host();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "approval-cancel-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let mut workbench = Workbench::new(dirs, ask_test_status());
        workbench.active_id = Some("s1".into());
        let approval = |task_id: &str, id: &str| crate::session_actor::PendingApproval {
            task_id: task_id.into(),
            request: serde_json::json!({"id": id, "method": "select", "options": ["a"]}),
            received_at_ms: 0,
        };
        workbench.approvals = vec![
            approval("s1", "r1"),
            approval("s1", "r2"),
            approval("s2", "r3"),
        ];
        workbench.forget_approval("s1", "r1");
        assert_eq!(workbench.approvals.len(), 2);
        assert_eq!(workbench.active_approval().unwrap().request["id"], "r2");
        workbench.forget_approval("s1", "r2");
        assert!(workbench.active_approval().is_none());
        assert_eq!(workbench.approvals.len(), 1);
        assert_eq!(workbench.approvals[0].request["id"], "r3");
    }

    #[test]
    fn catalog_refresh_keeps_new_session_until_it_is_on_disk_or_closed() {
        ask_test_host();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "catalog-refresh-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let mut workbench = Workbench::new(dirs, ask_test_status());
        let session = SessionMeta {
            id: "real-new-session".into(),
            title: "新会话".into(),
            cwd: "F:/demo".into(),
            owned: true,
            ..Default::default()
        };
        workbench
            .pending_sessions
            .insert(session.id.clone(), session.clone());

        assert!(workbench.merge_session_catalog(Vec::new()));
        assert_eq!(workbench.sessions, [session.clone()]);
        assert!(!workbench.merge_session_catalog(Vec::new()));

        let mut disk = vec![SessionMeta {
            id: "existing".into(),
            ..Default::default()
        }];
        assert!(workbench.merge_session_catalog(std::mem::take(&mut disk)));
        assert_eq!(
            workbench
                .sessions
                .iter()
                .map(|session| session.id.as_str())
                .collect::<Vec<_>>(),
            ["existing", "real-new-session"]
        );

        workbench.pending_sessions.remove("real-new-session");
        assert!(workbench.merge_session_catalog(Vec::new()));
        assert!(workbench.sessions.is_empty());
        assert!(!workbench.merge_session_catalog(Vec::new()));
    }

    #[test]
    fn release_idle_sessions_skips_busy_and_keep_alive() {
        ask_test_host();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "release-idle-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let mut workbench = Workbench::new(dirs, ask_test_status());
        let ids = ["idle", "busy", "kept", "active", "dead"];
        workbench.sessions = ids
            .iter()
            .map(|id| SessionMeta {
                id: (*id).into(),
                title: (*id).into(),
                ..Default::default()
            })
            .collect();
        workbench.alive = ["idle", "busy", "kept", "active"]
            .into_iter()
            .map(String::from)
            .collect();
        workbench.running.insert("busy".into(), true);
        workbench.keep_alive.insert("kept".into());
        workbench.active_id = Some("active".into());

        assert_eq!(workbench.release_idle_sessions(), 2);
        assert!(!workbench.alive.contains("idle"));
        assert!(!workbench.alive.contains("active"));
        assert!(workbench.alive.contains("busy"));
        assert!(workbench.alive.contains("kept"));
    }

    #[test]
    fn branch_modes_and_goal_cancellation_are_explicit() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "branch-mode-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let mut workbench = Workbench::new(dirs, ask_test_status());
        workbench.git.branches = vec![
            crate::project_ops::GitBranch {
                name: "main".into(),
                current: true,
            },
            crate::project_ops::GitBranch {
                name: "existing".into(),
                current: false,
            },
        ];
        workbench.select_branch("main".into());
        assert_eq!(
            workbench.selected_branch_mode,
            crate::project_ops::WorktreeMode::Current
        );
        workbench.select_branch("existing".into());
        assert_eq!(
            workbench.selected_branch_mode,
            crate::project_ops::WorktreeMode::Existing
        );
        workbench.select_new_branch("new".into());
        assert_eq!(
            workbench.selected_branch_mode,
            crate::project_ops::WorktreeMode::New
        );
        // 空仓库尚无本地分支，但当前分支名来自 git：不能误判成「新建分支」。
        workbench.git.branches.clear();
        workbench.git.current_branch = Some("main".into());
        workbench.selected_branch = Some("main".into());
        workbench.sync_selected_branch_mode();
        assert_eq!(
            workbench.selected_branch_mode,
            crate::project_ops::WorktreeMode::Current
        );
        workbench.draft_goal = Some("old".into());
        workbench.goal_token_budget = Some(300_000);
        workbench.active_cwd = Some("F:/demo".into());
        workbench.begin_goal_edit();
        workbench.draft_goal = Some("changed".into());
        workbench.goal_token_budget = Some(800_000);
        workbench.cancel_goal_edit();
        assert_eq!(workbench.draft_goal.as_deref(), Some("old"));
        assert_eq!(workbench.goal_token_budget, Some(300_000));
        workbench.begin_goal_edit();
        workbench.commit_goal(Some("new".into()), Some(0));
        assert_eq!(workbench.draft_goal.as_deref(), Some("new"));
        assert_eq!(workbench.goal_token_budget, None);
        workbench.commit_goal(Some("new".into()), Some(500_000));
        assert_eq!(workbench.goal_token_budget, Some(500_000));
        workbench.commit_goal(None, Some(500_000));
        assert_eq!(workbench.draft_goal, None);
        assert_eq!(workbench.goal_token_budget, None);
    }

    #[test]
    fn worktree_owner_registration_and_branch_validation_follow_ledger() {
        // valid_branch 会起 git 子进程，必须与 project_ops 的环境变量测试串行。
        let _env_lock = crate::project_ops::tests::env_lock();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "worktree-owner-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let mut state = omp_core::sidebar_state::ProjectsState::default();
        state.projects.insert(
            r"F:\repo".into(),
            omp_core::sidebar_state::ProjectMeta {
                path: r"F:\repo".into(),
                r#type: "dev".into(),
                name: Some("仓库".into()),
                ..Default::default()
            },
        );
        state.save(&dirs).unwrap();
        let mut workbench = Workbench::new(dirs.clone(), ask_test_status());
        let worktree = r"C:\Users\x\.omp\wt\feature-one";
        workbench.remember_worktree_owner(worktree, r"F:\repo");
        assert!(workbench.worktree_owners.is_worktree_workspace(worktree));
        assert_eq!(
            omp_core::worktree_owners::WorktreeOwners::load(&dirs)
                .unwrap()
                .lookup(worktree),
            Some(r"F:\repo".to_string())
        );
        workbench.active_cwd = Some(worktree.into());
        assert_eq!(workbench.project_home(worktree), r"F:\repo");
        assert_eq!(workbench.project_display_name(worktree), "仓库");
        workbench.sessions = vec![SessionMeta {
            id: "wt-session".into(),
            cwd: worktree.into(),
            ..Default::default()
        }];
        let other_worktree = r"C:\Users\x\.omp\wt\feature-two";
        workbench.remember_worktree_owner(other_worktree, "f:/repo/");
        workbench.sessions.push(SessionMeta {
            id: "wt-session-2".into(),
            cwd: other_worktree.into(),
            ..Default::default()
        });
        let options = workbench.project_options();
        assert!(options
            .iter()
            .all(|(path, _)| !path.contains(".omp/wt")));
        assert_eq!(
            options,
            vec![(r"F:\repo".to_string(), "仓库".to_string())]
        );

        workbench.git.branches = vec![
            crate::project_ops::GitBranch {
                name: "main".into(),
                current: true,
            },
            crate::project_ops::GitBranch {
                name: "feature/taken".into(),
                current: false,
            },
        ];
        workbench.git.occupied_branches = vec!["feature/taken".into()];
        assert!(workbench
            .validate_new_branch("main")
            .unwrap_err()
            .contains("已存在"));
        assert!(workbench
            .validate_new_branch("feature/taken")
            .unwrap_err()
            .contains("worktree"));
        assert!(workbench.validate_new_branch("feature/new").is_ok());
        assert!(workbench.validate_new_branch("bad name").is_err());
    }

    #[test]
    fn 运行胶囊在回合结束后保持五秒粘性窗口() {
        let mut hold = TurnHold::default();
        assert!(!hold.active(1_000));
        hold.update(true, 1_000);
        assert!(hold.active(4_999));
        // 信号转假后仍保持 TURN_HOLD_MS 粘性窗口。
        hold.update(false, 5_000);
        assert!(hold.active(9_999));
        assert!(!hold.active(10_000));
        // 窗口内再次活跃会刷新起点。
        hold.update(true, 8_000);
        hold.update(false, 8_000);
        assert!(hold.active(12_999));
        assert!(!hold.active(13_000));
    }

    #[test]
    fn temporary_session_project_metadata_moves_to_real_id() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "migration-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let path = omp_core::sidebar_state::ProjectsState::projects_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::json!({
                "sessionNames": {"temp": "name"}, "sessionPersonas": {"temp": "persona"},
                "pinnedSessions": {"temp": true}, "sessionLabels": {"temp": "green"}, "future": 1
            })
            .to_string(),
        )
        .unwrap();
        migrate_project_session_id(&dirs, "temp", "real");
        let data: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for field in [
            "sessionNames",
            "sessionPersonas",
            "pinnedSessions",
            "sessionLabels",
        ] {
            assert!(data[field].get("temp").is_none());
            assert!(data[field].get("real").is_some());
        }
        assert_eq!(data["future"], 1);
        omp_core::app_state::release_writer(&dirs);
    }

    #[test]
    fn batch_candidates_skip_running() {
        let session = SessionMeta {
            id: "busy".into(),
            ..Default::default()
        };
        assert!(batch_candidates(&[session], &HashMap::from([("busy".into(), true)])).is_empty());
    }
    #[test]
    fn usage_only_counts_today() {
        let mut stats = omp_core::usage::UsageStats::default();
        stats.buckets.push(omp_core::usage::UsageBucket {
            date: "2026-12-19".into(),
            total: 12,
            messages: 2,
            ..Default::default()
        });
        stats.buckets.push(omp_core::usage::UsageBucket {
            date: "2026-12-18".into(),
            total: 90,
            ..Default::default()
        });
        assert_eq!(usage_today(&stats, "2026-12-19").0, 12);
    }

    #[test]
    fn match_prompt_jump_uses_user_messages_within_one_second() {
        use omp_core::session_transcript::TranscriptMessage;
        let mut transcript = Transcript::default();
        transcript.messages = vec![
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                created_at: 5_000,
                ..Default::default()
            },
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                created_at: 10_000,
                ..Default::default()
            },
        ];
        assert_eq!(match_prompt_jump(&transcript, 9_000).as_deref(), Some("u1"));
        assert_eq!(match_prompt_jump(&transcript, 11_000).as_deref(), Some("u1"));
        assert_eq!(match_prompt_jump(&transcript, 11_001), None);
        assert_eq!(match_prompt_jump(&transcript, 8_999), None);
        assert_eq!(match_prompt_jump(&transcript, 5_000), None);
    }

    #[my_gpui_kit::test]
    fn queue_panel_reorders_edits_runs_now_and_clears(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-queue".into());
            wb.transcripts.insert("s-queue".into(), Transcript::default());
            wb.enqueue_prompt("s-queue", "一".into(), "一".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-queue", "二".into(), "二".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-queue", "三".into(), "三".into(), Vec::new(), cx);
        });
        let order = |cx: &mut my_gpui_kit::TestAppContext| -> Vec<String> {
            cx.update(|cx| {
                entity
                    .read(cx)
                    .active_queue()
                    .iter()
                    .map(|item| item.raw.clone())
                    .collect()
            })
        };
        assert_eq!(order(cx), ["一", "二", "三"]);
        let ids: Vec<u64> = cx
            .update(|cx| entity.read(cx).active_queue().iter().map(|item| item.id).collect());
        let revision_before = cx.update(|cx| entity.read(cx).queue_revision);

        // 拖动排序：向上拖插到目标之前，向下拖插到目标之后；自己/不存在的目标不生效。
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[1], ids[0], cx));
        assert_eq!(order(cx), ["二", "一", "三"]);
        assert!(cx.update(|cx| entity.read(cx).queue_revision) > revision_before);
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[1], ids[0], cx));
        assert_eq!(order(cx), ["一", "二", "三"]);
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[0], ids[2], cx));
        assert_eq!(order(cx), ["二", "三", "一"]);
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[0], ids[1], cx));
        assert_eq!(order(cx), ["一", "二", "三"]);
        let revision_before_noop = cx.update(|cx| entity.read(cx).queue_revision);
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[0], ids[0], cx));
        entity.update(cx, |wb, cx| wb.move_queued_to(ids[0], 999_999, cx));
        assert_eq!(order(cx), ["一", "二", "三"]);
        assert_eq!(
            cx.update(|cx| entity.read(cx).queue_revision),
            revision_before_noop
        );

        // 编辑：进入编辑态并写回原文与最终提示词。
        entity.update(cx, |wb, cx| wb.edit_queued(ids[1], cx));
        assert_eq!(cx.update(|cx| entity.read(cx).queue_edit_id), Some(ids[1]));
        entity.update(cx, |wb, cx| wb.save_queue_edit("  改后的内容  ", cx));
        assert!(cx.update(|cx| entity.read(cx).queue_edit_id).is_none());
        assert_eq!(order(cx), ["一", "改后的内容", "三"]);

        // 立即执行：从队列移除并交给发送流程。
        entity.update(cx, |wb, cx| wb.run_queued_now(ids[0], cx));
        assert_eq!(order(cx), ["改后的内容", "三"]);
        let sent = cx.update(|cx| {
            entity
                .read(cx)
                .sent_prompts
                .get("s-queue")
                .cloned()
                .unwrap_or_default()
        });
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "一");

        // 删除：移出队列。
        entity.update(cx, |wb, cx| wb.remove_queued(ids[2], cx));
        assert_eq!(order(cx), ["改后的内容"]);

        // 只看对话：按会话记忆并来回切换。
        assert!(!cx.update(|cx| entity
            .read(cx)
            .session_ui
            .peek("s-queue")
            .is_some_and(|state| state.prose_only)));
        entity.update(cx, |wb, cx| wb.toggle_prose_only(cx));
        assert!(cx.update(|cx| entity.read(cx).session_ui.peek("s-queue").unwrap().prose_only));
        entity.update(cx, |wb, cx| wb.toggle_prose_only(cx));
        assert!(!cx.update(|cx| entity.read(cx).session_ui.peek("s-queue").unwrap().prose_only));

        // 清空：整队清空并递增修订号。
        let revision_before_clear = cx.update(|cx| entity.read(cx).queue_revision);
        entity.update(cx, |wb, cx| wb.clear_queue(cx));
        assert!(order(cx).is_empty());
        assert!(cx.update(|cx| entity.read(cx).queue_revision) > revision_before_clear);
        entity.update(cx, |wb, cx| wb.clear_queue(cx));
        assert!(order(cx).is_empty());
    }

    #[my_gpui_kit::test]
    fn queue_edit_attachments_split_images_and_files_and_dedupe(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, temp) = ask_test_workbench(cx);
        let image_path = temp.path().join("shot.png");
        let file_path = temp.path().join("note.txt");
        std::fs::write(&image_path, b"png-bytes").unwrap();
        std::fs::write(&file_path, b"hello").unwrap();
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-edit".into());
            wb.transcripts.insert("s-edit".into(), Transcript::default());
            wb.enqueue_prompt("s-edit", "原文".into(), "原文".into(), Vec::new(), cx);
        });
        let id = cx.update(|cx| entity.read(cx).active_queue()[0].id);
        entity.update(cx, |wb, cx| wb.edit_queued(id, cx));

        // 图片与普通文件分流；重复拖入不产生重复项。
        entity.update(cx, |wb, cx| {
            wb.add_queue_edit_attachment(vec![image_path.clone(), file_path.clone()], cx);
            wb.add_queue_edit_attachment(vec![image_path.clone(), file_path.clone()], cx);
        });
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert_eq!(wb.queue_edit_images.len(), 1);
            assert_eq!(wb.queue_edit_images[0].0, "shot.png");
            assert_eq!(
                wb.queue_edit_attachments,
                vec![file_path.to_string_lossy().into_owned()]
            );
        });

        // 逐个移除；关闭编辑弹窗后草稿清空且队列保持原样。
        entity.update(cx, |wb, cx| wb.remove_queue_edit_image(0, cx));
        entity.update(cx, |wb, cx| wb.remove_queue_edit_attachment(0, cx));
        entity.update(cx, |wb, cx| wb.close_queue_edit(cx));
        cx.update(|cx| {
            let wb = entity.read(cx);
            assert!(wb.queue_edit_images.is_empty());
            assert!(wb.queue_edit_attachments.is_empty());
            assert!(wb.queue_edit_id.is_none());
            assert!(wb.active_queue()[0].images.is_empty());
            assert!(wb.active_queue()[0].attachments.is_empty());
        });
    }

    #[my_gpui_kit::test]
    fn queue_edit_image_opens_zoomable_preview(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        let (entity, window, _temp) = ask_test_workbench(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        // 1x1 透明 PNG。
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-preview".into());
            wb.transcripts.insert("s-preview".into(), Transcript::default());
            wb.enqueue_prompt("s-preview", "看这张图".into(), "看这张图".into(), Vec::new(), cx);
        });
        let id = cx.update(|cx| entity.read(cx).active_queue()[0].id);
        entity.update(cx, |wb, cx| {
            wb.edit_queued(id, cx);
            wb.queue_edit_images.push(("shot.png".into(), png.into()));
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("queue-edit-dialog").is_some());
            assert!(window.try_find("queue-edit-body").is_some());
            assert!(window.try_find("queue-edit-drop-overlay").is_some());
            window.click("queue-edit-image-thumb-0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("queue-image-preview").is_some());
            assert!(window.try_find("queue-image-preview-stage").is_some());
            assert!(window.try_find_by_label("100%").is_some());
            window.click("queue-image-preview-zoom-in", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find_by_label("125%").is_some());
            window.click("queue-image-preview-fit", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find_by_label("100%").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn 待发送队列在会话空闲后自动出队(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-drain".into());
            wb.transcripts.insert("s-drain".into(), Transcript::default());
            wb.enqueue_prompt("s-drain", "一".into(), "一".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-drain", "二".into(), "二".into(), Vec::new(), cx);
        });
        // 空闲：一次 tick 就把队首发出去。
        entity.update(cx, |wb, cx| {
            wb.drain_queues(cx);
        });
        let remaining = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.raw.clone())
                .collect::<Vec<String>>()
        });
        assert_eq!(remaining, ["二"]);
        // 发出后该会话被标记为「忙」（还有一条在途等回显），这时不该再发。
        entity.update(cx, |wb, cx| {
            wb.drain_queues(cx);
        });
        let remaining = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.raw.clone())
                .collect::<Vec<String>>()
        });
        assert_eq!(remaining, ["二"]);
    }

    #[my_gpui_kit::test]
    fn 非当前会话的队列也会自动出队(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-current".into());
            wb.transcripts.insert("s-current".into(), Transcript::default());
            wb.transcripts.insert("s-other".into(), Transcript::default());
            wb.enqueue_prompt("s-other", "旁路".into(), "旁路".into(), Vec::new(), cx);
        });
        entity.update(cx, |wb, cx| {
            wb.drain_queues(cx);
        });
        let other_left = cx.update(|cx| {
            entity
                .read(cx)
                .queues
                .get("s-other")
                .map(Vec::len)
                .unwrap_or(0)
        });
        assert_eq!(other_left, 0);
    }

    #[my_gpui_kit::test]
    fn apply_queue_merge_keeps_remaining_members_when_first_item_was_sent(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-merge".into());
            wb.enqueue_prompt("s-merge", "第一条".into(), "第一条".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-merge", "第二条".into(), "第二条".into(), Vec::new(), cx);
            let ids: Vec<u64> = wb.active_queue().iter().map(|item| item.id).collect();
            wb.queues.get_mut("s-merge").unwrap().remove(0);
            wb.queue_groups = vec![omp_core::queue_edit::QueueGroup {
                id: "g1".into(),
                title: "组".into(),
                items: vec![
                    omp_core::queue_edit::QueueItem {
                        id: ids[0],
                        text: "第一条".into(),
                    },
                    omp_core::queue_edit::QueueItem {
                        id: ids[1],
                        text: "第二条".into(),
                    },
                ],
                after: Vec::new(),
            }];
            wb.queue_expected_revision = wb.queue_revision;
            wb.queue_merge_open = true;
            wb.apply_queue_merge(cx);
            let kept: Vec<(u64, String)> = wb
                .active_queue()
                .iter()
                .map(|item| (item.id, item.raw.clone()))
                .collect();
            assert_eq!(kept, vec![(ids[1], "第二条".to_string())]);
            assert!(!wb.queue_merge_open);
        });
    }

    #[my_gpui_kit::test]
    fn save_queue_edit_reports_missing_item(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-edit".into());
            wb.queue_edit_id = Some(999);
            wb.save_queue_edit("新内容", cx);
            assert_eq!(wb.queue_edit_id, Some(999));
            assert!(wb
                .queue_edit_error
                .as_deref()
                .is_some_and(|error| error.contains("已不在队列中")));
        });
    }

    #[my_gpui_kit::test]
    fn discarded_prewarm_ignores_late_session_created(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.prewarm = Some(PrewarmSession {
                id: "gpui-new-stale".into(),
                cwd: "F:/demo".into(),
                lean: false,
                approval_mode: None,
                model: String::new(),
                session: None,
            });
            wb.invalidate_prewarm();
            let changed = wb.apply_session_created_update(
                "gpui-new-stale".into(),
                SessionMeta {
                    id: "real-stale".into(),
                    cwd: "F:/demo".into(),
                    ..Default::default()
                },
                cx,
            );
            assert!(!changed);
            assert!(wb.sessions.is_empty());
            assert!(!wb.transcripts.contains_key("real-stale"));
            assert!(wb.discarded_prewarms.is_empty());
        });
    }

    #[my_gpui_kit::test]
    fn queue_panel_renders_icon_actions_without_reorder_buttons(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            wb.active_id = Some("s-queue-panel".into());
            wb.transcripts
                .insert("s-queue-panel".into(), Transcript::default());
            wb.enqueue_prompt("s-queue-panel", "一".into(), "一".into(), Vec::new(), cx);
            wb.enqueue_prompt("s-queue-panel", "二".into(), "二".into(), Vec::new(), cx);
        });
        let ids: Vec<u64> = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.id)
                .collect()
        });
        assert_eq!(ids.len(), 2);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            let has = |id: String| window.try_find(id).is_some();
            // 只渲染新队列面板一套 UI，旧队列列表 id 不再出现。
            assert!(has("queue-panel".into()));
            assert!(!has("session-queue".into()));
            // 整合（多条时）与清空按钮。
            assert!(has("queue-panel-merge".into()));
            assert!(has("queue-panel-clear".into()));
            for id in &ids {
                assert!(
                    has(format!("queue-panel-item-{id}")),
                    "缺少 queue-panel-item-{id}"
                );
                for suffix in ["edit", "run", "remove"] {
                    assert!(
                        has(format!("queue-panel-{suffix}-{id}")),
                        "缺少 queue-panel-{suffix}-{id}"
                    );
                    assert!(!has(format!("queue-{suffix}-{id}")));
                }
                assert!(!has(format!("queue-item-{id}")));
            }
            // 旧的重排箭头与「插入」按钮已移除，改用整行拖动。
            for suffix in ["up", "first", "down", "last", "steer"] {
                for id in &ids {
                    assert!(
                        !has(format!("queue-panel-{suffix}-{id}")),
                        "不应再出现 queue-panel-{suffix}-{id}"
                    );
                }
            }
        })
        .unwrap();

        // 整行拖动：把第一项拖到第二项 → 移到目标之后。
        cx.update_window(window, |_, window, cx| {
            window.drag_to(
                format!("queue-panel-item-{}", ids[0]),
                format!("queue-panel-item-{}", ids[1]),
                cx,
            );
        })
        .unwrap();
        let order: Vec<String> = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.raw.clone())
                .collect()
        });
        assert_eq!(order, ["二", "一"]);

        // 点击「删除」图标按钮：移出队列。
        cx.update_window(window, |_, window, cx| {
            window.click(format!("queue-panel-remove-{}", ids[1]), cx);
        })
        .unwrap();
        let remaining: Vec<String> = cx.update(|cx| {
            entity
                .read(cx)
                .active_queue()
                .iter()
                .map(|item| item.raw.clone())
                .collect()
        });
        assert_eq!(remaining, ["一"]);
    }

    #[my_gpui_kit::test]
    fn request_prompt_jump_resolves_after_transcript_ready(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let (entity, _window, _temp) = ask_test_workbench(cx);
        let events: Rc<std::cell::RefCell<Vec<String>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::JumpToMessage(id) = event {
                    captured.borrow_mut().push(id.clone());
                }
            })
        });
        entity.update(cx, |wb, _| {
            wb.sessions.push(SessionMeta {
                id: "target".into(),
                title: "目标".into(),
                cwd: "F:/demo".into(),
                ..Default::default()
            });
            wb.active_id = Some("other".into());
            wb.transcripts.insert("other".into(), Transcript::default());
        });
        entity.update(cx, |wb, cx| {
            wb.request_prompt_jump("target".into(), 10_000, cx)
        });
        // 目标会话尚未收到转录：请求挂起，不提前发事件。
        assert!(events.borrow().is_empty());
        assert_eq!(
            cx.update(|cx| entity.read(cx).active_id.clone()),
            Some("target".to_string())
        );

        entity.update(cx, |wb, cx| {
            wb.starting_sessions.remove("target");
            let mut transcript = Transcript::default();
            transcript.messages = vec![
                TranscriptMessage {
                    id: "u-old".into(),
                    role: "user".into(),
                    created_at: 1_000,
                    ..Default::default()
                },
                TranscriptMessage {
                    id: "u-hit".into(),
                    role: "user".into(),
                    created_at: 10_400,
                    ..Default::default()
                },
            ];
            wb.transcripts.insert("target".into(), transcript);
            // 模拟 Update::Transcript 到达后的解析入口。
            wb.try_resolve_prompt_jump(cx);
        });
        assert_eq!(events.borrow().as_slice(), ["u-hit"]);

        // 已就绪的活动会话：立即命中并派发，不再挂起。
        entity.update(cx, |wb, cx| {
            wb.request_prompt_jump("target".into(), 10_400, cx)
        });
        assert_eq!(events.borrow().as_slice(), ["u-hit", "u-hit"]);
        assert!(cx.update(|cx| entity.read(cx).pending_prompt_jump.is_none()));
    }

    #[my_gpui_kit::test]
    fn side_panel_tabs_open_close_and_overflow(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-panel".into());
            wb.sync_side_ui();
            wb.open_side_panel(SidePanel::Files);
            wb.open_side_panel(SidePanel::Git);
            assert_eq!(wb.side_panel_tabs, vec![SidePanel::Files, SidePanel::Git]);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));
            // 旧调用方直接赋值：同步后按规范顺序进入集合并保持激活。
            wb.side_panel = Some(SidePanel::Agents);
            wb.sync_side_panel_tabs();
            assert_eq!(wb.side_panel, Some(SidePanel::Agents));
            wb.open_side_panel(SidePanel::Changes);
            assert_eq!(
                wb.side_panel_tabs,
                vec![
                    SidePanel::Agents,
                    SidePanel::Files,
                    SidePanel::Changes,
                    SidePanel::Git
                ]
            );
            // 关闭当前标签：激活右邻。
            wb.close_side_panel_tab(SidePanel::Changes);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));
            assert_eq!(
                wb.side_panel_tabs,
                vec![SidePanel::Agents, SidePanel::Files, SidePanel::Git]
            );
            // 关闭未打开标签无副作用。
            wb.close_side_panel_tab(SidePanel::Preview);
            assert_eq!(wb.side_panel_tabs.len(), 3);
            // 关闭当前最右标签：激活左邻。
            wb.open_side_panel(SidePanel::Preview);
            wb.close_side_panel_tab(SidePanel::Preview);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));
            assert_eq!(
                wb.side_panel_tabs,
                vec![SidePanel::Agents, SidePanel::Files, SidePanel::Git]
            );
            // 关闭非当前标签不影响激活。
            wb.close_side_panel_tab(SidePanel::Files);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));
            wb.close_side_panel_tab(SidePanel::Git);
            assert_eq!(wb.side_panel, Some(SidePanel::Agents));
            wb.close_side_panel_tab(SidePanel::Agents);
            assert!(wb.side_panel_tabs.is_empty());
            assert_eq!(wb.side_panel, None);
            wb.open_side_panel(SidePanel::Preview);
            wb.close_side_panel_window();
            assert_eq!(wb.side_panel, None);
            assert!(wb.side_panel_tabs.is_empty());

            let tabs = [
                SidePanel::Agents,
                SidePanel::Files,
                SidePanel::Changes,
                SidePanel::Git,
                SidePanel::Preview,
            ];
            let (visible, overflow) = split_side_panel_tabs(&tabs, SidePanel::Agents, 3);
            assert_eq!(
                visible,
                vec![SidePanel::Files, SidePanel::Changes, SidePanel::Agents]
            );
            assert_eq!(overflow, vec![SidePanel::Git, SidePanel::Preview]);
            let (visible, overflow) = split_side_panel_tabs(&tabs[..2], SidePanel::Files, 3);
            assert_eq!(visible, vec![SidePanel::Agents, SidePanel::Files]);
            assert!(overflow.is_empty());
        });
    }

    #[test]
    fn side_window_layout_matches_tauri_split_model() {
        assert_eq!(clamp_side_window_split(10.0), 20.0);
        assert_eq!(clamp_side_window_split(80.0), 60.0);
        assert_eq!(clamp_side_window_split(30.4), 30.0);
        assert_eq!(clamp_side_window_split(f32::NAN), 30.0);

        assert_eq!(session_frame_width(1200.0, false), 960.0);
        assert_eq!(session_frame_width(2000.0, false), 1400.0);
        assert_eq!(session_frame_width(800.0, false), 800.0);
        assert_eq!(session_frame_width(2000.0, true), 1680.0);
        assert_eq!(session_frame_width(2560.0, true), 1792.0);
        assert_eq!(session_frame_width(800.0, true), 800.0);

        assert!((side_panel_width_px(1680.0, 30.0) - 502.5).abs() < 0.01);
        assert_eq!(side_panel_width_px(1000.0, 20.0), 320.0);
        assert_eq!(side_panel_width_px(300.0, 60.0), 295.0);
    }

    #[my_gpui_kit::test]
    fn side_panel_state_is_isolated_per_session(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-a".into());
            wb.sync_side_ui();
            wb.open_side_panel(SidePanel::Files);
            wb.open_side_panel(SidePanel::Git);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));

            wb.active_id = Some("s-b".into());
            wb.sync_side_ui();
            assert!(wb.side_panel_tabs.is_empty());
            assert_eq!(wb.side_panel, None);
            wb.open_side_panel(SidePanel::Preview);
            assert_eq!(wb.side_panel, Some(SidePanel::Preview));

            wb.active_id = Some("s-a".into());
            wb.sync_side_ui();
            assert_eq!(wb.side_panel_tabs, vec![SidePanel::Files, SidePanel::Git]);
            assert_eq!(wb.side_panel, Some(SidePanel::Git));

            wb.close_side_panel_window();
            assert_eq!(wb.side_panel, None);
            wb.active_id = Some("s-b".into());
            wb.sync_side_ui();
            assert_eq!(wb.side_panel_tabs, vec![SidePanel::Preview]);
            assert_eq!(wb.side_panel, Some(SidePanel::Preview));
        });
    }

    #[my_gpui_kit::test]
    fn welcome_side_panel_only_allows_project_panels(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.open_side_panel(SidePanel::Agents);
            assert_eq!(wb.effective_side_panel(), None);
            wb.open_side_panel(SidePanel::Files);
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Files));
            // 远程欢迎态只剩 files/git。
            wb.active_cwd = Some(format!(
                "{}host:/work",
                omp_core::sidebar_state::REMOTE_PROJECT_PREFIX
            ));
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Files));
            wb.open_side_panel(SidePanel::Preview);
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Files));
            wb.open_side_panel(SidePanel::Git);
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Git));

            // 远程会话同样隐藏本地预览。
            wb.active_id = Some("s-remote".into());
            wb.sync_side_ui();
            wb.open_side_panel(SidePanel::Preview);
            assert_eq!(wb.effective_side_panel(), None);
            wb.open_side_panel(SidePanel::Git);
            assert_eq!(wb.effective_side_panel(), Some(SidePanel::Git));
        });
    }

    #[my_gpui_kit::test]
    fn welcome_side_panel_renders_project_panel_only(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_cwd = Some("F:/demo".into());
            wb.open_side_panel(SidePanel::Agents);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("session-side-panel").is_none());
            assert!(window.try_find("side-panel-resizer").is_none());
        })
        .unwrap();
        entity.update(cx, |wb, _| wb.open_side_panel(SidePanel::Files));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-stage").is_some());
            assert!(window.try_find("session-side-panel-slot").is_some());
            assert!(window.try_find("side-panel-resizer").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn side_panel_resizer_keyboard_and_double_click(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-resize".into());
            wb.sync_side_ui();
            wb.open_side_panel(SidePanel::Files);
            wb.side_window_split = 30.0;
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("side-panel-resizer").is_some());
            window.click("side-panel-resizer", cx);
            window.press("left", cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 28.0);
        cx.update_window(window, |_, window, cx| {
            window.press("shift-right", cx);
            window.press("home", cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 20.0);
        cx.update_window(window, |_, window, cx| {
            window.press("end", cx);
            window.press("left", cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 58.0);
        cx.update_window(window, |_, window, cx| {
            window.double_click("side-panel-resizer", cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 30.0);
        // 向左拖 10% 的会话区宽度：副窗口占比应增加 10。
        let center = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.find("side-panel-resizer").bounds().center()
            })
            .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.drag(
                center,
                center - my_gpui_kit::point(px(102.0), px(0.0)),
                cx,
            );
        })
        .unwrap();
        assert_eq!(cx.update(|cx| entity.read(cx).side_window_split), 40.0);
    }

    #[my_gpui_kit::test]
    fn hud_selection_opens_panel_and_terminal(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.select_hud_agent("a1");
            assert_eq!(wb.focused_hud_agent.as_deref(), Some("a1"));
            assert_eq!(wb.side_panel, Some(SidePanel::Agents));
            assert!(wb.side_panel_tabs.contains(&SidePanel::Agents));

            wb.terminal_dock = false;
            wb.select_hud_terminal_run("run-1");
            assert_eq!(wb.focused_hud_run.as_deref(), Some("run-1"));
            assert_eq!(wb.side_panel, Some(SidePanel::Terminal));
            assert!(wb.side_panel_tabs.contains(&SidePanel::Terminal));
            assert!(!wb.terminal_dock);

            assert_eq!(
                wb.stop_running_terminal(),
                Err("没有活动会话，无法停止终端".to_string())
            );
        });
    }

    #[my_gpui_kit::test]
    fn request_prompt_jump_miss_clears_pending_without_event(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let (entity, _window, _temp) = ask_test_workbench(cx);
        let events: Rc<std::cell::RefCell<Vec<String>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::JumpToMessage(id) = event {
                    captured.borrow_mut().push(id.clone());
                }
            })
        });
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-miss".into());
            let mut transcript = Transcript::default();
            transcript.messages = vec![TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                created_at: 5_000,
                ..Default::default()
            }];
            wb.transcripts.insert("s-miss".into(), transcript);
        });
        entity.update(cx, |wb, cx| {
            wb.request_prompt_jump("s-miss".into(), 20_000, cx)
        });
        assert!(events.borrow().is_empty());
        assert!(cx.update(|cx| entity.read(cx).pending_prompt_jump.is_none()));
    }

    #[test]
    fn workbench_shortcuts_ignore_ime_composition() {
        let shortcuts = std::collections::BTreeMap::new();
        assert!(workbench_shortcut_enabled(false));
        assert!(!workbench_shortcut_enabled(true));

        // 非组合态：Ctrl+K 打开命令面板、Ctrl+N 新建会话、Escape 关闭诊断。
        assert!(matches!(
            workbench_shortcut_event(&shortcuts, true, false, false, "k", false),
            Some(UiEvent::OpenCommandPalette)
        ));
        assert!(matches!(
            workbench_shortcut_event(&shortcuts, true, false, false, "n", false),
            Some(UiEvent::NewSession)
        ));
        assert!(matches!(
            workbench_shortcut_event(&shortcuts, false, false, false, "escape", false),
            Some(UiEvent::CloseDiagnostics)
        ));
        assert!(workbench_shortcut_event(&shortcuts, false, false, false, "k", false).is_none());
        assert!(workbench_shortcut_event(&shortcuts, false, false, false, "n", false).is_none());

        // 组合态：Ctrl+K / Ctrl+N 忽略，Escape 仍关闭诊断。
        assert!(workbench_shortcut_event(&shortcuts, true, false, false, "k", true).is_none());
        assert!(workbench_shortcut_event(&shortcuts, true, false, false, "n", true).is_none());
        assert!(matches!(
            workbench_shortcut_event(&shortcuts, false, false, false, "escape", true),
            Some(UiEvent::CloseDiagnostics)
        ));

        // 自定义绑定：搜索改成 Ctrl+P 后旧键不再触发。
        let mut custom = std::collections::BTreeMap::new();
        custom.insert("search".to_string(), "Ctrl+P".to_string());
        assert!(matches!(
            workbench_shortcut_event(&custom, true, false, false, "p", false),
            Some(UiEvent::OpenCommandPalette)
        ));
        assert!(workbench_shortcut_event(&custom, true, false, false, "k", false).is_none());

        // palette 打开时：组合态不触发关闭，Escape 始终关闭。
        assert!(palette_close_shortcut(&shortcuts, true, false, false, "k", false));
        assert!(!palette_close_shortcut(&shortcuts, true, false, false, "k", true));
        assert!(palette_close_shortcut(&shortcuts, false, false, false, "escape", true));
        assert!(palette_close_shortcut(&shortcuts, false, false, false, "escape", false));
        assert!(!palette_close_shortcut(&shortcuts, false, false, false, "n", false));
        assert!(!palette_close_shortcut(&shortcuts, false, false, false, "k", false));
        assert!(palette_close_shortcut(&custom, true, false, false, "p", false));
        assert!(!palette_close_shortcut(&custom, true, false, false, "k", false));
    }

    #[my_gpui_kit::test]
    fn session_changes_pill_renders_for_active_session_and_opens_tips(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, temp) = ask_test_workbench(cx);
        let workspace = temp.path().to_string_lossy().replace('\\', "/");
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("s1".into());
            workbench.active_cwd = Some(workspace.clone());
            let mut transcript = Transcript::default();
            transcript.file_changes = vec![omp_core::session_changes::FileChangeTool {
                id: "c1".into(),
                name: "edit".into(),
                args: Some(serde_json::json!({
                    "file_path": format!("{workspace}/src/a.rs")
                })),
                status: "success".into(),
                started_at: 1,
                ended_at: Some(2),
            }];
            transcript.file_changes_revision = 1;
            workbench.transcripts.insert("s1".into(), transcript);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("session-changes-pill").is_some());
            window.click("session-changes-pill", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        // v0.13 弹层展开动画 167ms：推进时钟让 popover 完全展开后再点内部元素。
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(
                window.try_find("session-changes-tips").is_some(),
                "点击胶囊应展开最近修改 tips"
            );
            window.click("session-changes-pill-all", cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert_eq!(
            cx.update(|cx| entity.read(cx).side_panel),
            Some(SidePanel::Changes)
        );
    }

    #[my_gpui_kit::test]
    fn session_changes_pill_handles_subagent_frames_without_reentrant_read(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, temp) = ask_test_workbench(cx);
        let workspace = temp.path().to_string_lossy().replace('\\', "/");
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("s1".into());
            workbench.active_cwd = Some(workspace.clone());
            let mut transcript = Transcript::default();
            transcript.file_changes_revision = 1;
            workbench.transcripts.insert("s1".into(), transcript);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        // 在 Workbench 更新闭包内发帧：胶囊订阅回调不得回读 Workbench。
        entity.update(cx, |_, cx| {
            cx.emit(UiEvent::Frame {
                task_id: "s1".into(),
                frame: serde_json::json!({
                    "type": "subagent_lifecycle",
                    "payload": {"id": "sub-1", "agent": "task", "description": "探查", "status": "running"}
                }),
            });
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn extension_status_enters_cards_and_renders_in_active_window(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.active_id = Some("task-ext".into());
            workbench
                .transcripts
                .insert("task-ext".into(), omp_core::session_transcript::Transcript::default());
            workbench.capability_open = true;
            workbench.apply_extension_status(
                "task-ext",
                &serde_json::json!({"statusKey": "lint", "statusText": "检查通过"}),
            );
        });
        render_active_window(cx, window, true);
        render_active_window(cx, window, false);
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("ext-key-lint").is_some(),
                "扩展状态应按会话入账并渲染状态卡"
            );
            assert!(window.try_find("ext-text-lint").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn session_error_toast_is_active_only_and_ten_seconds(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.active_id = Some("s-error".into());
            workbench.notify_session_error("s-error", Some("MCP 启动失败"), cx);
            workbench.notify_session_error("s-error", Some("MCP 启动失败"), cx);
            workbench.notify_session_error("s-other", Some("后台会话失败"), cx);
        });
        cx.update(|cx| {
            let state = my_gpui_kit::services::overlay_state(cx);
            let state = state.read(cx);
            assert_eq!(state.toasts.len(), 1, "同错误不重复弹，非活动会话不弹");
            let toast = &state.toasts[0];
            assert_eq!(toast.message, "MCP 启动失败");
            assert_eq!(toast.kind, my_gpui_kit::services::FeedbackKind::Error);
            assert_eq!(toast.duration_ms, 10_000);
        });
    }

    #[my_gpui_kit::test]
    fn extension_notice_shows_info_toast(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, cx| {
            workbench.notify_extension_notice(cx, "扩展通知：构建完成".into());
        });
        cx.update(|cx| {
            assert_eq!(
                last_toast(cx),
                Some((
                    "扩展通知：构建完成".to_string(),
                    my_gpui_kit::services::FeedbackKind::Info
                )),
                "扩展 notify 应只出 info 级 toast"
            );
        });
    }

    #[my_gpui_kit::test]
    fn question_history_window_shows_fallback_guard_when_no_session_file(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |workbench, _| {
            workbench.history_open = true;
        });
        let dialog = cx.update(|cx| {
            cx.new(|cx| crate::question_history::QuestionHistoryDialog::new(entity.clone(), cx))
        });
        let history_window: AnyWindowHandle = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(900.0), my_gpui_kit::px(700.0)),
                |window, cx| my_gpui_kit::component::Root::new(dialog, window, cx),
            )
            .into();
        cx.run_until_parked();
        cx.update_window(history_window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(history_window, |_, window, _| {
            assert!(
                window.try_find("history-fell-back").is_some(),
                "无会话文件时应回落到当前消息流并显示降级提示"
            );
            assert!(window.try_find("history-loading").is_none());
        })
        .unwrap();
    }

    /// 点击顶栏会话名：信息栏展开/收起三态（手动值优先于设置默认值）。
    #[my_gpui_kit::test]
    fn session_info_bar_toggle_follows_manual_value_over_setting_default(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, _| {
            wb.active_id = Some("s-toggle".into());
        });
        // 默认展开（设置默认值为 true）。
        assert!(cx.update(|cx| entity.read(cx).info_bar_expanded("s-toggle")));
        // 收起。
        entity.update(cx, |wb, cx| {
            wb.toggle_info_bar(cx);
        });
        assert!(!cx.update(|cx| entity.read(cx).info_bar_expanded("s-toggle")));
        // 再点一次展开。
        entity.update(cx, |wb, cx| {
            wb.toggle_info_bar(cx);
        });
        assert!(cx.update(|cx| entity.read(cx).info_bar_expanded("s-toggle")));
        // 设置默认值改成 false 后，手动切过的会话仍按手动值（收起）。
        entity.update(cx, |wb, cx| {
            wb.toggle_info_bar(cx);
            wb.info_bar_default_expanded = false;
        });
        assert!(!cx.update(|cx| entity.read(cx).info_bar_expanded("s-toggle")));
        // 没手动切过的会话按设置默认值。
        assert!(!cx.update(|cx| entity.read(cx).info_bar_expanded("s-other")));
    }

    /// 会话显示名：自动命名 / 手动改名写进内存覆盖，目录扫描冲回磁盘标题也不丢。
    #[my_gpui_kit::test]
    fn session_display_title_prefers_in_memory_override(cx: &mut my_gpui_kit::TestAppContext) {        let (entity, _window, _temp) = ask_test_workbench(cx);
        let session = SessionMeta {
            id: "s-name".into(),
            title: String::new(),
            ..Default::default()
        };
        entity.update(cx, |wb, cx| {
            wb.sessions.push(session.clone());
            wb.apply_auto_name("s-name", "修复侧栏红点".into(), cx);
        });
        assert_eq!(
            cx.update(|cx| entity.read(cx).session_display_title(&session)),
            "修复侧栏红点"
        );
        // 目录扫描把磁盘标题覆盖回来（标题为空）后，覆盖名仍在。
        entity.update(cx, |wb, _| {
            if let Some(entry) = wb.sessions.iter_mut().find(|entry| entry.id == "s-name") {
                entry.title = String::new();
            }
        });
        assert_eq!(
            cx.update(|cx| entity.read(cx).session_display_title(&session)),
            "修复侧栏红点"
        );
    }

    /// 点击顶栏会话名：发出 ToggleInfoBar 事件，状态条（空闲 / 默认模型那一栏）跟着收起与展开。
    #[my_gpui_kit::test]
    fn topbar_session_name_click_toggles_status_bar(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        // 测试窗口只挂了 Workbench（没有 OmpDesktopApp 转发 UiEvent），
        // 所以自己订阅：既能验证点击真的发事件（按钮没被拖动区吞掉），
        // 又能在收到事件后手动执行 toggle（等价于真实 app 的转发）。
        let toggles = Rc::new(std::cell::RefCell::new(0usize));
        let captured = toggles.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if matches!(event, UiEvent::ToggleInfoBar) {
                    *captured.borrow_mut() += 1;
                }
            })
        });
        entity.update(cx, |workbench, _| {
            stats_test_session(workbench, false);
        });
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("transcript-status-bar").is_some(),
                "默认展开时应有状态条"
            );
            assert!(
                window.try_find("transcript-expand-all").is_none()
                    && window.try_find("transcript-prose-only").is_none()
                    && window.try_find("transcript-export-html").is_none(),
                "顶栏不再保留全部折叠/只看对话/导出 HTML 按钮"
            );
            assert!(
                window.try_find("transcript-readouts").is_some(),
                "会话状态与用量读数应集中在状态条左侧"
            );
            assert!(
                window.try_find("transcript-session-status").is_some(),
                "状态条最左侧应显示会话状态"
            );
            assert!(
                window.try_find("transcript-status-dot").is_some(),
                "会话状态前应有状态点"
            );
            assert!(
                window.try_find("transcript-status-label").is_some(),
                "会话状态点后应有状态文案"
            );
            assert!(
                window.try_find("topbar-session-name").is_some(),
                "顶栏应有会话名按钮"
            );
            assert!(
                window.try_find("topbar-context").is_none(),
                "顶栏不再保留上下文入口"
            );
            assert!(
                window.try_find("topbar-capability").is_none(),
                "顶栏不再保留能力入口"
            );
            assert!(
                window.try_find("topbar-workflow").is_none(),
                "顶栏不再保留工作流入口"
            );
        })
        .unwrap();
        // 点一次：发出事件，按 app 的转发方式收起状态条。
        cx.update_window(window, |_, window, cx| {
            window.click("topbar-session-name", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*toggles.borrow(), 1, "点击顶栏会话名应发出 ToggleInfoBar");
        entity.update(cx, |wb, cx| wb.toggle_info_bar(cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("transcript-status-bar").is_none(),
                "收起后状态条不应渲染"
            );
        })
        .unwrap();
        // 再点一次：重新展开。
        cx.update_window(window, |_, window, cx| {
            window.click("topbar-session-name", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*toggles.borrow(), 2, "再次点击仍应发出 ToggleInfoBar");
        entity.update(cx, |wb, cx| wb.toggle_info_bar(cx));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("transcript-status-bar").is_some(),
                "再次展开后状态条应回来"
            );
        })
        .unwrap();
    }

    /// 顶栏打开方式：点图标先展开两项菜单，不直接打开目录；选菜单项才发出对应事件。
    #[my_gpui_kit::test]
    fn topbar_open_with_click_expands_menu_before_opening(cx: &mut my_gpui_kit::TestAppContext) {
        let (entity, window, _temp) = ask_test_workbench(cx);
        let events = Rc::new(std::cell::RefCell::new(Vec::<UiEvent>::new()));
        let captured = events.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&entity, move |_, event: &UiEvent, _| {
                if matches!(event, UiEvent::OpenFolder | UiEvent::OpenInVsCode) {
                    captured.borrow_mut().push(event.clone());
                }
            })
        });
        entity.update(cx, |workbench, _| {
            stats_test_session(workbench, false);
        });
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("topbar-open-with-trigger", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            events.borrow().is_empty(),
            "点击图标只展开菜单，不直接打开目录"
        );
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            assert!(
                window.try_find("topbar-open-with-menu").is_some(),
                "点击后应展开打开方式菜单"
            );
            assert!(window.try_find("topbar-open-with-item-0").is_some());
            assert!(window.try_find("topbar-open-with-item-1").is_some());
            window.click("topbar-open-with-item-0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(matches!(
            events.borrow().as_slice(),
            [UiEvent::OpenFolder]
        ));
        cx.update_window(window, |_, window, cx| {
            window.click("topbar-open-with-trigger", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            window.click("topbar-open-with-item-1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(matches!(
            events.borrow().as_slice(),
            [UiEvent::OpenFolder, UiEvent::OpenInVsCode]
        ));
    }

    #[my_gpui_kit::test]
    fn user_selected_model_survives_session_switch_and_stale_snapshot(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (entity, _window, _temp) = ask_test_workbench(cx);
        entity.update(cx, |wb, cx| {
            let session = |id: &str| SessionMeta {
                id: id.into(),
                title: id.into(),
                cwd: "F:/demo".into(),
                ..Default::default()
            };
            let mut confirmed = Transcript::default();
            confirmed.model = Some("prov/new".into());
            wb.transcripts.insert("s-a".into(), confirmed);
            wb.running.insert("s-a".into(), true);
            wb.running.insert("s-b".into(), true);
            wb.open_session(&session("s-a"), cx);
            wb.set_model("prov/new".into());
            wb.open_session(&session("s-b"), cx);
            wb.open_session(&session("s-a"), cx);
            assert_eq!(wb.selected_model, "prov/new");
            // 引擎重连/恢复时到达的旧模型快照不能把界面拖回旧值。
            let mut stale = Transcript::default();
            stale.model = Some("prov/old".into());
            wb.sync_session_model_state("s-a", &stale);
            assert_eq!(wb.selected_model, "prov/new");
            assert_eq!(
                wb.session_selected_models.get("s-a").map(String::as_str),
                Some("prov/new")
            );
        });
    }
}
