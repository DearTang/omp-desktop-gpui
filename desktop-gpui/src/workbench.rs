use base64::Engine as _;
use indexmap::IndexMap;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Timelike as _;
use gpui_component::scroll::ScrollableElement as _;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, MyIcon, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use omp_core::catalog::SessionMeta;
use omp_core::session_transcript::Transcript;

use crate::app::StatusSnapshot;
use crate::session_actor::{Command, SessionActor, Update};
use crate::sidebar_model::path_label;
use crate::welcome_view::icon_tool as welcome_icon_tool;

#[derive(Clone)]
pub enum UiEvent {
    OpenSidebar,
    OpenDiagnostics,
    CloseDiagnostics,
    RefreshCatalog,
    Stop,
    Send,
    UsePrompt(String),
    SetModel(String),
    SetThinking(String),
    SetMode(String),
    SetFastMode(bool),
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
    ToggleWorktree,
    ToggleLean,
    SelectPersona(String),
    EditGoal,
    EditMaxCost,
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
    /// 项目栏「会话统计」。
    OpenSessionStats,
    /// 反馈对话框。
    OpenFeedback,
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
}

impl my_gpui_kit::EventEmitter<UiEvent> for Workbench {}

/// 右侧会话侧栏的标签，顺序即「+」菜单里的顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidePanel {
    Git,
    Files,
    Preview,
    Browser,
    Agents,
    Changes,
}

impl SidePanel {
    pub const ALL: [Self; 6] = [
        Self::Git,
        Self::Files,
        Self::Preview,
        Self::Browser,
        Self::Agents,
        Self::Changes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Git => "Git",
            Self::Files => "文件",
            Self::Preview => "文件预览",
            Self::Browser => "浏览器预览",
            Self::Agents => "智能体",
            Self::Changes => "会话变更",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Git => "Share",
            Self::Files => "FolderOpened",
            Self::Preview => "File",
            Self::Browser => "Monitor",
            Self::Agents => "Users",
            Self::Changes => "Edit",
        }
    }
}

/// 本地待发队列条目：raw 用于回填输入框，message 是已套用模式/附件的最终提示词。
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedPrompt {
    pub id: u64,
    pub raw: String,
    pub message: String,
    pub images: Vec<(String, String)>,
    lean: bool,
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
            lean: false,
        });
    }
    restored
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
    /// 按会话隔离的本地待发队列（运行中 Enter 入队；停止回合不清空）。
    pub queues: HashMap<String, Vec<QueuedPrompt>>,
    next_queue_id: u64,
    pub failures: HashMap<String, String>,
    pub approvals: Vec<crate::session_actor::PendingApproval>,
    ask_timeouts: HashMap<String, AskTimeout>,
    pending_ask_clears: std::collections::HashSet<(String, usize)>,
    ask_drafts: HashMap<
        String,
        Vec<(
            Rc<std::cell::RefCell<Vec<String>>>,
            Rc<std::cell::RefCell<String>>,
        )>,
    >,

    ask_timeout_enabled: bool,
    ask_timeout_minutes: i64,
    pub worktree_owners: IndexMap<String, String>,
    pub models: Vec<(String, String)>,
    pub catalog_models: Vec<omp_core::model_catalog::ModelInfo>,
    catalog_loaded: bool,
    catalog_loading: bool,
    catalog_error: Option<String>,
    catalog_failed_at: Option<Instant>,
    pub model_options: HashMap<String, Vec<(String, String)>>,
    pub quick_prompts: Vec<(String, String)>,
    pub selected_model: String,
    pub thinking: String,
    pub mode: String,
    default_mode: String,
    session_modes: HashMap<String, String>,
    /// 待确认计划自动切到「规划」前的模式；用户确认后恢复。
    plan_prev_modes: HashMap<String, String>,
    fast_modes: HashMap<String, bool>,
    fast_supported: HashMap<String, bool>,
    pub smart_plan_enabled: bool,
    fast_mode_feature_enabled: bool,
    pub error: Option<String>,
    pub diagnostics: bool,
    pub sidebar_open: bool,
    pub composer: Option<Entity<gpui_component::input::TextareaState>>,
    pub composer_subscription: Option<Subscription>,
    pub model_search_subscription: Option<Subscription>,
    pub approval_subscriptions: Vec<Subscription>,
    pub pending_clear: bool,
    pub pending_draft: Option<String>,
    sent_prompts: HashMap<String, Vec<(String, usize)>>,
    programmatic_input: bool,
    pub management_changed: bool,
    pub worktree: bool,
    pub lean: bool,
    pub selected_branch: Option<String>,
    pub selected_branch_mode: crate::project_ops::WorktreeMode,
    pub git: crate::project_ops::GitInspection,
    pub draft_persona: String,
    pub effective_persona: String,
    pub draft_goal: Option<String>,
    pub max_cost: Option<f64>,
    pub attachments: Vec<std::path::PathBuf>,
    pub images: Vec<(String, String)>,
    pub original_prompt: Option<String>,
    pub completion: crate::welcome_state::WelcomeCompletion,
    completion_epoch: u64,
    completion_cwd: String,
    pub optimizing: Option<Arc<std::sync::atomic::AtomicBool>>,
    goal_before_edit: Option<(Option<String>, Option<f64>)>,
    pub more_open: bool,
    pub model_query: String,
    pub model_search: Option<Entity<gpui_component::input::InputState>>,
    pub model_thinking: HashMap<String, Vec<String>>,
    pub info_expanded: bool,
    /// 右侧会话侧栏：`None` 表示关闭。
    pub side_panel: Option<SidePanel>,
    pub side_panel_width: f32,
    pub terminal_dock: bool,
    pub terminal_dock_height: f32,
    pub task_hud_collapsed: bool,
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
    pub git_dialog: Option<my_gpui_kit::WeakEntity<crate::git_dialog::GitDialog>>,
    /// 由壳层注入：侧栏宽度以外的持久化（会话侧栏宽、终端坞高）都写到这里。
    pub settings: Option<Entity<crate::settings::state::SettingsState>>,
    /// 由 render 创建并缓存，欢迎态与工具行共用同一个记忆面板。
    pub memories_panel: Option<Entity<crate::memories_panel::MemoriesPanel>>,
    /// 文件预览标签当前显示的文件与行号。
    pub preview_file: Option<(String, Option<usize>)>,
    launch_lean: bool,
    launch_cost: Option<f64>,
    pending_launch_id: Option<String>,
    last_catalog_refresh: Instant,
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

impl Workbench {
    pub fn new(dirs: omp_core::host::AppDirs, status: StatusSnapshot) -> Self {
        let actor = SessionActor::new(dirs.clone());
        let settings = crate::settings::store::load(&dirs);
        let defaults = settings.clone().unwrap_or_default();
        let (sessions, catalog_error) = match omp_core::catalog::list_sessions(&dirs, 1000, true) {
            Ok(sessions) => (sessions, None),
            Err(error) => (Vec::new(), Some(error)),
        };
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
        let read_only = omp_core::app_state::is_read_only(&dirs);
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
            queues: HashMap::new(),
            next_queue_id: 1,
            failures: HashMap::new(),
            approvals: Vec::new(),
            ask_timeouts: HashMap::new(),
            ask_drafts: HashMap::new(),

            pending_ask_clears: Default::default(),
            ask_timeout_enabled: settings
                .as_ref()
                .map(|values| values.ask_timeout_enabled)
                .unwrap_or_default(),
            ask_timeout_minutes: settings
                .as_ref()
                .map(|values| values.ask_timeout_minutes)
                .unwrap_or(5),
            worktree_owners: Default::default(),
            models: Vec::new(),
            catalog_models: Vec::new(),
            catalog_loaded: false,
            catalog_loading: false,
            catalog_error: None,
            catalog_failed_at: None,
            model_options: HashMap::new(),
            quick_prompts: Vec::new(),
            selected_model: if defaults.default_model.is_empty() {
                "默认模型".into()
            } else {
                defaults.default_model.clone()
            },
            thinking: "中".into(),
            mode: default_mode_label(&defaults.chat_mode).into(),
            default_mode: defaults.chat_mode,
            session_modes: HashMap::new(),
            plan_prev_modes: HashMap::new(),
            fast_modes: HashMap::new(),
            fast_supported: HashMap::new(),
            smart_plan_enabled: defaults.smart_plan_enabled,
            fast_mode_feature_enabled: defaults.fast_mode_feature_enabled,
            error: catalog_error.or_else(|| read_only.then(omp_core::app_state::read_only_error)),
            diagnostics: false,
            sidebar_open: false,
            composer: None,
            composer_subscription: None,
            model_search_subscription: None,
            approval_subscriptions: Vec::new(),
            pending_clear: false,
            pending_draft: None,
            sent_prompts: HashMap::new(),
            programmatic_input: false,
            management_changed: false,
            worktree: false,
            lean: false,
            selected_branch: None,
            selected_branch_mode: crate::project_ops::WorktreeMode::Current,
            git: Default::default(),
            draft_persona: String::new(),
            effective_persona: String::new(),
            draft_goal: None,
            max_cost: None,
            attachments: Vec::new(),
            images: Vec::new(),
            original_prompt: None,
            completion: Default::default(),
            completion_epoch: 0,
            completion_cwd: String::new(),
            optimizing: None,
            goal_before_edit: None,
            more_open: false,
            model_query: String::new(),
            model_search: None,
            model_thinking: HashMap::new(),
            info_expanded: false,
            side_panel: None,
            side_panel_width: settings
                .as_ref()
                .map(|values| values.side_panel_width)
                .unwrap_or(360.0),
            terminal_dock: false,
            terminal_dock_height: settings
                .as_ref()
                .map(|values| values.terminal_dock_height)
                .unwrap_or(240.0),
            task_hud_collapsed: false,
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
            git_dialog: None,
            settings: None,
            memories_panel: None,
            preview_file: None,
            launch_lean: false,
            launch_cost: None,
            pending_launch_id: None,
            last_catalog_refresh: Instant::now(),
        };
        workbench.refresh_quick_prompts();
        workbench.restore_project_draft();
        workbench.refresh_git();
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
        self.max_cost = draft.max_cost;
        self.pending_draft = Some(draft.text);
    }

    pub fn persist_welcome_drafts(&mut self) {
        let dirs = self.dirs.clone();
        let saved = self.saved_drafts.clone();
        // 草稿自动保存失败不打断输入：只读态由启动提示与显式操作失败承担。
        let _ = omp_core::app_state::update_data(&dirs, "settings", move |data| {
            saved.write_data(data);
            Ok(())
        });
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
                            this.catalog_loaded = true;
                            this.catalog_error = None;
                            this.catalog_failed_at = None;
                            this.apply_model_catalog(models);
                        }
                        Err(error) => {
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
        self.catalog_models = catalog;
        self.models = self
            .catalog_models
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
            .collect();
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
                    crate::welcome_state::thinking_level(model),
                )
            })
            .collect();
        self.set_model(self.selected_model.clone());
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

    pub fn set_model(&mut self, value: String) {
        self.selected_model = value.clone();
        let levels = self.model_thinking.get(&value).cloned().unwrap_or_default();
        self.thinking = crate::welcome_state::normalize_thinking(&value, &self.thinking, &levels);
        if let Some(task_id) = &self.active_id {
            self.actor.send(Command::SetModel {
                task_id: task_id.clone(),
                selector: value.clone(),
                thinking: Some(self.thinking.clone()),
            });
        } else {
            self.actor.send(Command::RecordModelChoice(value.clone()));
        }
    }

    pub fn select_new_branch(&mut self, branch: String) {
        self.selected_branch = Some(branch);
        self.selected_branch_mode = crate::project_ops::WorktreeMode::New;
    }

    pub fn select_branch(&mut self, branch: String) {
        self.selected_branch_mode = if self
            .git
            .branches
            .iter()
            .any(|entry| entry.current && entry.name == branch)
        {
            crate::project_ops::WorktreeMode::Current
        } else if self.git.branches.iter().any(|entry| entry.name == branch) {
            crate::project_ops::WorktreeMode::Existing
        } else {
            crate::project_ops::WorktreeMode::New
        };
        self.selected_branch = Some(branch);
    }

    pub fn begin_goal_edit(&mut self) {
        if self.goal_before_edit.is_none() {
            self.goal_before_edit = Some((self.draft_goal.clone(), self.max_cost));
        }
    }
    pub fn commit_goal(&mut self, objective: Option<String>, max_cost: Option<f64>) {
        self.draft_goal = objective.filter(|value| !value.trim().is_empty());
        self.max_cost = max_cost.filter(|value| value.is_finite() && *value > 0.0);
        self.goal_before_edit = None;
        self.record_welcome_draft();
    }
    pub fn cancel_goal_edit(&mut self) {
        if let Some((objective, max_cost)) = self.goal_before_edit.take() {
            self.draft_goal = objective;
            self.max_cost = max_cost;
        }
    }
    pub fn cancel_optimize(&mut self) {
        if let Some(cancel) = &self.optimizing {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        }
        self.optimizing = None;
    }

    pub fn refresh_git(&mut self) {
        self.git = self
            .active_cwd
            .as_deref()
            .map(crate::project_ops::inspect_git)
            .unwrap_or_default();
        self.selected_branch = self
            .git
            .branches
            .iter()
            .find(|branch| branch.current)
            .map(|branch| branch.name.clone());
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

    pub fn thinking_options(&self) -> Vec<String> {
        if self.lean {
            return vec!["中".into()];
        }
        self.model_thinking
            .get(&self.selected_model)
            .filter(|levels| !levels.is_empty())
            .cloned()
            .unwrap_or_else(|| vec!["低".into(), "中".into(), "高".into()])
    }

    pub fn accept_completion(&mut self, index: usize, cx: &mut Context<Self>) {
        let selected = self.completion.items().get(index).cloned();
        self.completion_epoch += 1;
        let Some(replacement) = selected else {
            return;
        };
        if let Some(input) = &self.composer {
            let current = input.read(cx).value().to_string();
            let (next, _) =
                crate::welcome_state::accept_completion(&current, current.len(), &replacement);
            self.set_draft(next, cx);
        }
        self.completion = crate::welcome_state::WelcomeCompletion::None;
    }

    pub fn move_completion(&mut self, delta: isize) {
        let mut next = self.completion.index();
        crate::welcome_state::move_selection(&mut next, self.completion.items().len(), delta);
        self.completion.set_index(next);
    }

    pub fn close_completion(&mut self) {
        self.completion_epoch += 1;
        self.completion = crate::welcome_state::WelcomeCompletion::None;
    }

    pub fn update_completion(&mut self, cx: &mut Context<Self>) {
        self.update_completion_in(cx, 140);
    }

    pub fn update_completion_in(&mut self, cx: &mut Context<Self>, debounce_ms: u64) {
        let Some(input) = &self.composer else {
            return;
        };
        let text = input.read(cx).value().to_string();
        let cwd = self.active_cwd.clone().unwrap_or_default();
        if cwd != self.completion_cwd {
            self.close_completion();
            self.completion_cwd = cwd.clone();
        }
        if !text.contains('@') {
            self.completion = crate::welcome_state::completion_for(&text, text.len());
            self.completion_epoch += 1;
            return;
        }
        self.completion_epoch += 1;
        let epoch = self.completion_epoch;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(debounce_ms))
                .await;
            let query = text
                .rsplit_once('@')
                .map(|(_, query)| query.split_whitespace().next().unwrap_or_default())
                .unwrap_or_default();
            let root = if cwd.is_empty() {
                None
            } else {
                Some(std::path::PathBuf::from(&cwd))
            };
            let query = query.to_owned();
            let files = blocking_task(cx, move || {
                root.map(|root| crate::welcome_state::search_files_in(&root, &query, 50))
                    .unwrap_or_default()
            })
            .await;
            if let Some(entity) = weak.upgrade() {
                let _ = entity.update(cx, |this, cx| {
                    if this.completion_epoch == epoch
                        && this.active_cwd.clone().unwrap_or_default() == cwd
                    {
                        this.completion =
                            crate::welcome_state::completion_with_files(&text, text.len(), |_| {
                                files
                            });
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
    fn merge_session_catalog(&mut self, mut disk: Vec<SessionMeta>) -> bool {
        self.pending_sessions
            .retain(|id, _| !disk.iter().any(|session| &session.id == id));
        disk.extend(self.pending_sessions.values().cloned());
        let previous = std::mem::replace(&mut self.sessions, disk);
        previous != self.sessions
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
                    changed |= entries != self.worktree_owners;
                    self.worktree_owners = entries;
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
                        self.failures.insert(task_id, error);
                    } else if self.failures.contains_key(&task_id) {
                        self.failures.remove(&task_id);
                        changed = true;
                    }
                }
                Update::DefaultModelChanged(selector) => {
                    changed |= self.selected_model != selector;
                    self.selected_model = selector;
                }
                Update::Models {
                    task_id,
                    models,
                    thinking,
                } => {
                    changed |= self.model_options.get(&task_id) != Some(&models);
                    if self.active_id.as_ref() == Some(&task_id) {
                        changed |= self.models != models;
                        self.model_thinking = thinking;
                        if self.catalog_models.is_empty() {
                            self.models = models.clone();
                        }
                    }
                    self.model_options.insert(task_id, models);
                }
                Update::Transcript {
                    task_id,
                    transcript,
                } => {
                    changed |= self.transcripts.get(&task_id) != Some(&transcript);
                    if let Some(error) = &transcript.last_error {
                        self.failures.insert(task_id.clone(), error.clone());
                    } else {
                        self.failures.remove(&task_id);
                    }
                    self.transcripts.insert(task_id.clone(), transcript.clone());
                    let live = transcript.busy
                        || transcript.awaiting_response
                        || transcript.retrying;
                    let pending =
                        omp_core::plan_detect::pending_plan(&transcript.messages, live).is_some();
                    if pending {
                        if !self.plan_prev_modes.contains_key(&task_id) {
                            let current = self
                                .session_modes
                                .get(&task_id)
                                .cloned()
                                .unwrap_or_else(|| self.default_mode.clone());
                            if mode_code(&current) != "plan" {
                                self.plan_prev_modes.insert(task_id.clone(), current);
                                self.session_modes.insert(task_id.clone(), "规划".into());
                                if self.active_id.as_ref() == Some(&task_id) {
                                    self.mode = "规划".into();
                                    if let Some(overlay) = approval_mode("规划") {
                                        self.actor.send(Command::SetMode {
                                            task_id: task_id.clone(),
                                            mode: overlay.into(),
                                        });
                                    }
                                }
                                changed = true;
                            }
                        }
                    } else if let Some(previous) = self.plan_prev_modes.remove(&task_id) {
                        self.session_modes
                            .insert(task_id.clone(), previous.clone());
                        if self.active_id.as_ref() == Some(&task_id) {
                            self.mode = previous.clone();
                            if let Some(overlay) = approval_mode(&previous) {
                                self.actor.send(Command::SetMode {
                                    task_id: task_id.clone(),
                                    mode: overlay.into(),
                                });
                            }
                        }
                        changed = true;
                    }
                    if let Some(sent) = self.sent_prompts.get_mut(&task_id) {
                        let mut accepted = false;
                        sent.retain(|(message, _)| {
                            let present = transcript
                                .messages
                                .iter()
                                .any(|entry| entry.role == "user" && &entry.text == message);
                            accepted |= present;
                            !present
                        });
                        if accepted && sent.is_empty() && self.active_id.as_ref() == Some(&task_id)
                        {
                            self.attachments.clear();
                            self.images.clear();
                            self.drafts.insert(task_id.clone(), String::new());
                            self.pending_clear = true;
                        }
                    }
                    if self.sent_prompts.get(&task_id).is_some_and(Vec::is_empty) {
                        self.sent_prompts.remove(&task_id);
                    }
                }
                Update::Goal { task_id, state } => {
                    if self.active_id.as_ref() == Some(&task_id) {
                        self.draft_goal = state
                            .get("objective")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned);
                    }
                    changed = true;
                }
                Update::TurnFinished { task_id } => {
                    cx.emit(UiEvent::TurnFinished(task_id));
                }
                Update::RunState {
                    task_id,
                    running,
                    error,
                } => {
                    changed |= self.running.get(&task_id).copied() != Some(running);
                    if let Some(error) = error {
                        changed |= self.failures.get(&task_id) != Some(&error);
                        self.failures.insert(task_id.clone(), error);
                    }
                    self.running.insert(task_id.clone(), running);
                }
                Update::QueueRestored {
                    task_id,
                    steering,
                    follow_up,
                } => {
                    let mut restored = restored_queue_items(steering, follow_up, &mut self.next_queue_id);
                    changed |= self.sent_prompts.remove(&task_id).is_some();
                    let queue = self.queues.entry(task_id).or_default();
                    restored.append(queue);
                    *queue = restored;
                    changed = true;
                }
                Update::Closed { task_id } => {
                    changed |= self.pending_sessions.remove(&task_id).is_some();
                    changed |= self.queues.remove(&task_id).is_some();
                    changed |= self.plan_prev_modes.remove(&task_id).is_some();
                    changed |= self.running.get(&task_id).copied() == Some(true);
                    self.running.insert(task_id.clone(), false);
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

                    changed |= !closed_requests.is_empty();
                }
                Update::Approval { task_id, request } => {
                    let request_id = approval_id(&crate::session_actor::PendingApproval {
                        task_id: task_id.clone(),
                        request: request.clone(),
                    });
                    self.sync_ask_timeout(&request_id, &request);
                    if !self
                        .approvals
                        .iter()
                        .any(|approval| approval_id(approval) == request_id)
                    {
                        self.approvals
                            .push(crate::session_actor::PendingApproval { task_id, request });
                    }
                    changed = true;
                }
                Update::ManagementChanged => {
                    self.management_changed = true;
                    changed = true;
                }
                Update::RpcResult {
                    task_id,
                    command,
                    tag,
                    result,
                } => cx.emit(UiEvent::RpcResult {
                    task_id,
                    command,
                    tag,
                    result,
                }),
                Update::Frame { task_id, frame } => cx.emit(UiEvent::Frame { task_id, frame }),
                Update::ReliabilityNotice { task_id, text } => {
                    changed |= self.failures.get(&task_id) != Some(&text);
                    self.failures.insert(task_id, text);
                }
                Update::SessionCreated { task_id, session } => {
                    let real_id = session.id.clone();
                    if let Some(transcript) = self.transcripts.remove(&task_id) {
                        self.transcripts.insert(real_id.clone(), transcript);
                    }
                    if let Some(sent) = self.sent_prompts.remove(&task_id) {
                        self.sent_prompts.insert(real_id.clone(), sent);
                    }
                    if let Some(draft) = self.drafts.remove(&task_id) {
                        self.drafts.insert(real_id.clone(), draft);
                    }
                    if let Some(error) = self.failures.remove(&task_id) {
                        self.failures.insert(real_id.clone(), error);
                    }
                    if let Some(running) = self.running.remove(&task_id) {
                        self.running.insert(real_id.clone(), running);
                    }
                    if let Some(mode) = self.session_modes.remove(&task_id) {
                        self.session_modes.insert(real_id.clone(), mode);
                    }
                    if let Some(mode) = self.plan_prev_modes.remove(&task_id) {
                        self.plan_prev_modes.insert(real_id.clone(), mode);
                    }
                    if let Some(fast) = self.fast_modes.remove(&task_id) {
                        self.fast_modes.insert(real_id.clone(), fast);
                    }
                    if let Some(supported) = self.fast_supported.remove(&task_id) {
                        self.fast_supported.insert(real_id.clone(), supported);
                    }
                    if let Some(options) = self.model_options.remove(&task_id) {
                        self.models = options.clone();
                        self.model_options.insert(real_id.clone(), options);
                    }
                    if let Some(queue) = self.queues.remove(&task_id) {
                        self.queues.insert(real_id.clone(), queue);
                    }
                    migrate_project_session_id(&self.dirs, &task_id, &real_id);
                    for approval in &mut self.approvals {
                        if approval.task_id == task_id {
                            approval.task_id = real_id.clone();
                        }
                    }
                    if !self.sessions.iter().any(|entry| entry.id == real_id) {
                        self.sessions.push(session.clone());
                    }
                    self.pending_sessions.insert(session.id.clone(), session);
                    if self.active_id.as_ref() == Some(&task_id) {
                        self.active_id = Some(real_id);
                    }
                    changed = true;
                }
            }
        }
        changed |= self.drain_active_queue(cx);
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
        self.approvals
            .iter()
            .find(|approval| match &self.active_id {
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
                    project
                        .as_ref()
                        .and_then(|state| state.projects.get(&session.cwd))
                        .and_then(|meta| {
                            meta.expert_agent_names
                                .as_ref()
                                .and_then(|names| names.first())
                                .cloned()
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
                if model.input.iter().any(|kind| kind == "image") {
                    labels.push("图像".to_owned());
                }
                if model.context_window > 0 {
                    labels.push(format!("{}K", model.context_window / 1000));
                }
                labels
            })
            .unwrap_or_default()
    }

    /// 按会话 id 打开会话；不在当前目录列表里时用磁盘索引补一条。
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
        let dirs = self.dirs.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(omp_core::catalog::list_sessions(&dirs, 500, false));
        });
        let found = receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .ok()
            .and_then(Result::ok)
            .and_then(|sessions| {
                sessions
                    .into_iter()
                    .find(|session| session.id == session_id)
            });
        match found {
            Some(session) => self.open_session(&session, cx),
            None => {
                self.error = Some(format!("找不到会话 {session_id}"));
                cx.notify();
            }
        }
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
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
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
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        self.persist_workspace(&cwd);
        self.active_id = None;
        self.active_cwd = Some(cwd);
        self.restore_project_draft();
        self.error = None;
        self.refresh_quick_prompts();
        self.refresh_git();
        self.worktree = false;
        self.lean = false;
        self.draft_persona.clear();
        self.effective_persona.clear();
        cx.notify();
    }

    pub fn show_welcome(&mut self, cwd: Option<String>, cx: &mut Context<Self>) {
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        let cwd = cwd.or_else(|| self.active_cwd.clone());
        if let Some(cwd) = &cwd {
            self.persist_workspace(cwd);
        }
        self.active_id = None;
        self.active_cwd = cwd;
        self.restore_project_draft();
        self.error = None;
        self.refresh_git();
        self.worktree = false;
        self.lean = false;
        self.refresh_quick_prompts();
        cx.notify();
    }

    fn persist_workspace(&mut self, cwd: &str) {
        let dirs = self.dirs.clone();
        let cwd = cwd.to_owned();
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
                max_cost: self.max_cost,
            },
        );
    }

    pub fn project_display_name(&self, path: &str) -> String {
        let state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        project_display_name(state.as_ref(), path)
    }

    pub fn project_options(&self) -> Vec<(String, String)> {
        let mut paths = self
            .sessions
            .iter()
            .map(|session| session.cwd.clone())
            .collect::<Vec<_>>();
        let state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        if let Some(state) = &state {
            paths.extend(
                state
                    .projects
                    .iter()
                    .filter(|(_, meta)| meta.archived_at.is_none() && meta.remote.is_none())
                    .map(|(path, _)| path.clone()),
            );
        }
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
        let cwd = self.active_cwd.as_deref();
        let scope = cwd
            .map(|path| {
                omp_core::sidebar_state::ProjectsState::load(&self.dirs)
                    .ok()
                    .and_then(|state| state.projects.get(path).map(|meta| meta.r#type.clone()))
                    .unwrap_or_else(|| "dev".into())
            })
            .unwrap_or_else(|| "global".into());
        self.quick_prompts = crate::settings::prompts_view::welcome_prompts(&state, &scope, cwd);
    }

    pub fn open_session(&mut self, session: &SessionMeta, cx: &mut Context<Self>) {
        self.persist_workspace(&session.cwd);
        self.active_id = Some(session.id.clone());
        self.session_modes
            .entry(session.id.clone())
            .or_insert_with(|| self.default_mode.clone());
        self.mode = default_mode_label(self.mode_for(&session.id)).into();
        self.models = self
            .model_options
            .get(&session.id)
            .cloned()
            .unwrap_or_default();
        self.save_welcome_draft(cx);
        self.active_cwd = Some(session.cwd.clone());
        self.pending_draft = Some(self.drafts.get(&session.id).cloned().unwrap_or_default());
        self.error = None;
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        self.actor.send(Command::Open {
            task_id: session.id.clone(),
            cwd: session.cwd.clone(),
            resume: session.id.clone(),
            approval_mode: None,
            run_id: None,
            lean: session.lean,
            max_cost: None,
        });
        cx.notify();
    }

    pub fn select_persona(&mut self, id: String, cx: &mut Context<Self>) {
        self.draft_persona = id;
        self.record_welcome_draft();
        self.persist_welcome_drafts();
        cx.notify();
    }

    pub fn new_session(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        self.persist_workspace(&cwd);
        let id = self
            .pending_launch_id
            .take()
            .unwrap_or_else(|| format!("gpui-new-{}", next_id()));
        self.models.clear();
        self.active_id = Some(id.clone());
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
        self.transcripts.insert(id.clone(), Transcript::default());
        self.running.insert(id.clone(), false);
        self.actor.send(Command::Open {
            task_id: id,
            cwd,
            resume: String::new(),
            approval_mode: None,
            run_id: None,
            lean: self.launch_lean,
            max_cost: self.launch_cost,
        });
        self.launch_lean = false;
        self.launch_cost = None;
        self.worktree = false;
        self.lean = false;
        self.refresh_git();
        cx.notify();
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
        let message = input.read(cx).value().to_string();
        let message = message.trim().to_string();
        if message.is_empty() {
            return;
        }
        let Some(cwd) = self.active_cwd.clone() else {
            self.error = Some("当前没有可用项目目录，请先从项目栏选择项目".into());
            cx.notify();
            return;
        };
        let lean = self.lean;
        let max_cost = self.max_cost;
        if self.active_id.is_none() {
            let launch_cwd = if self.worktree {
                let branch = self.selected_branch.clone().unwrap_or_default();
                match crate::project_ops::create_worktree(&cwd, &branch, self.selected_branch_mode)
                {
                    Ok(created) => created.workspace,
                    Err(error) => {
                        self.error = Some(error);
                        cx.notify();
                        return;
                    }
                }
            } else {
                cwd.clone()
            };
            let temp_id = format!("gpui-new-{}", next_id());
            if let Err(error) = crate::session_prompt::prepare_persona(
                &self.dirs,
                &temp_id,
                &launch_cwd,
                &self.draft_persona,
            ) {
                self.error = Some(error);
                cx.notify();
                return;
            }
            if let Some(goal) = &self.draft_goal {
                if let Err(error) =
                    crate::session_prompt::prepare_goal(&self.dirs, &temp_id, goal, None)
                {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            }
            self.launch_lean = lean;
            self.launch_cost = max_cost;
            self.pending_launch_id = Some(temp_id);
            self.new_session(launch_cwd, cx);
            self.pending_draft = None;
        }
        let id = self.active_id.clone().expect("新会话已创建");
        if !self
            .active_id
            .as_ref()
            .is_some_and(|id| id.starts_with("gpui-new-"))
            && self.active_session().is_none()
        {
            self.error = Some("当前会话不在目录中，请重新打开会话。".into());
            cx.notify();
            return;
        }
        let mode = self.mode_label().to_string();
        if let Some(overlay) = approval_mode(&mode) {
            self.actor.send(Command::SetMode {
                task_id: id.clone(),
                mode: overlay.into(),
            });
        }
        let prompt_message = self.compose_prompt(&message);
        if self.is_session_busy(&id) {
            let images = self.images.clone();
            self.enqueue_prompt(&id, message, prompt_message, images);
            self.drafts.insert(id.clone(), String::new());
            self.clear_input_state();
            cx.notify();
            return;
        }
        self.drafts.insert(id.clone(), message.clone());
        let images = self.collect_prompt_images();
        let image_count = self.images.len();
        self.actor.send(Command::Prompt {
            task_id: id.clone(),
            message: prompt_message.clone(),
            model: Some(self.selected_model.clone()),
            thinking: Some(if self.lean {
                "中".into()
            } else {
                self.thinking.clone()
            }),
            images,
            max_cost: self.max_cost,
            steer: false,
        });
        self.sent_prompts
            .entry(id.clone())
            .or_default()
            .push((prompt_message, image_count));
        self.original_prompt = None;
        self.worktree = false;
        self.lean = false;
        cx.notify();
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

    pub fn respond_approval(
        &mut self,
        task_id: String,
        request_id: String,
        fields: serde_json::Value,
    ) {
        self.ask_timeouts.remove(&request_id);
        self.ask_drafts.remove(&request_id);

        self.pending_ask_clears.retain(|(id, _)| id != &request_id);
        self.approvals
            .retain(|approval| approval.task_id != task_id || approval_id(approval) != request_id);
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
            Some(id) => default_mode_label(self.mode_for(id)),
            None => default_mode_label(&self.default_mode),
        }
    }

    pub fn set_mode(&mut self, mode: String, cx: &mut Context<Self>) {
        self.mode = mode.clone();
        match &self.active_id {
            Some(task_id) => {
                if let Some(overlay) = approval_mode(&mode) {
                    self.plan_prev_modes.remove(task_id);
                    self.session_modes
                        .insert(task_id.clone(), mode_code(&mode).into());
                    self.actor.send(Command::SetMode {
                        task_id: task_id.clone(),
                        mode: overlay.into(),
                    });
                }
            }
            // 欢迎态没有会话可挂模式：选中的模式就是新会话的默认模式。
            None => self.default_mode = mode_code(&mode).into(),
        }
        cx.notify();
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
            if let Some(previous) = self.plan_prev_modes.remove(&task_id) {
                self.session_modes
                    .insert(task_id.clone(), previous.clone());
                self.mode = previous.clone();
                if let Some(overlay) = approval_mode(&previous) {
                    self.actor.send(Command::SetMode {
                        task_id,
                        mode: overlay.into(),
                    });
                }
            }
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
                if let (Some(path), Some(entity)) = (path, weak.upgrade()) {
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
                if let (Some(path), Some(entity)) = (path, weak.upgrade()) {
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

    pub fn compose_prompt(&self, message: &str) -> String {
        let mode = self.mode_label();
        let mut prompt = plan_prompt(&mode, self.smart_plan_enabled, message);
        if !self.attachments.is_empty() {
            prompt.push_str("\n\n附件：\n");
            for path in &self.attachments {
                prompt.push_str(&format!("{}\n", path.display()));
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
        self.worktree = false;
        self.lean = false;
        self.pending_clear = true;
    }

    fn enqueue_prompt(
        &mut self,
        id: &str,
        raw: String,
        message: String,
        images: Vec<(String, String)>,
    ) {
        let queue_id = self.next_queue_id;
        self.next_queue_id += 1;
        self.queues
            .entry(id.to_owned())
            .or_default()
            .push(QueuedPrompt {
                id: queue_id,
                raw,
                message,
                images,
                lean: self.lean,
            });
    }

    pub fn active_queue(&self) -> &[QueuedPrompt] {
        self.active_id
            .as_ref()
            .and_then(|id| self.queues.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn dispatch_prompt(&mut self, id: &str, item: QueuedPrompt, steer: bool) {
        let images = prompt_images_from(&item.images);
        let count = item.images.len();
        self.actor.send(Command::Prompt {
            task_id: id.to_owned(),
            message: item.message.clone(),
            model: Some(self.selected_model.clone()),
            thinking: Some(if item.lean {
                "中".into()
            } else {
                self.thinking.clone()
            }),
            images,
            max_cost: self.max_cost,
            steer,
        });
        self.sent_prompts
            .entry(id.to_owned())
            .or_default()
            .push((item.message, count));
    }

    fn abort_and_prompt_message(
        &mut self,
        id: &str,
        message: String,
        images: Vec<(String, String)>,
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
            .push((message, count));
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
        self.abort_and_prompt_message(&id, message, images);
        self.drafts.insert(id.clone(), text);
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
            self.abort_and_prompt_message(id, message, images);
        } else {
            self.dispatch_prompt(id, item, false);
        }
        cx.notify();
    }

    fn drain_active_queue(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active_id.clone() else {
            return false;
        };
        if self.is_session_busy(&id) || !self.approvals.is_empty() {
            return false;
        }
        let Some(item) = self.queues.get_mut(&id).and_then(|queue| {
            if queue.is_empty() {
                None
            } else {
                Some(queue.remove(0))
            }
        }) else {
            return false;
        };
        self.dispatch_prompt(&id, item, false);
        cx.notify();
        true
    }

    pub fn remove_queued(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(active) = self.active_id.clone() {
            if let Some(queue) = self.queues.get_mut(&active) {
                queue.retain(|item| item.id != id);
            }
            cx.notify();
        }
    }

    pub fn edit_queued(&mut self, id: u64, cx: &mut Context<Self>) {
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
        self.drafts.insert(active.clone(), item.raw.clone());
        self.pending_draft = Some(item.raw);
        self.pending_clear = false;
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

    pub fn steer_queued(&mut self, id: u64, cx: &mut Context<Self>) {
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
        let steer = self.is_session_busy(&active);
        self.dispatch_prompt(&active, item, steer);
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = &self.active_id {
            self.actor.send(Command::Stop {
                task_id: id.clone(),
            });
        }
        cx.notify();
    }

    pub fn rename(&mut self, id: String, name: String) {
        self.actor.send(Command::Rename { task_id: id, name });
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.actor.send(Command::LoadCatalog);
        self.last_catalog_refresh = Instant::now();
        self.refreshing = true;
        cx.notify();
    }

    pub fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = self.drain_updates(cx);
        changed |= self.tick_ask_timeouts(cx);
        if self.last_catalog_refresh.elapsed() >= Duration::from_secs(30) {
            self.actor.send(Command::LoadCatalog);
            self.last_catalog_refresh = Instant::now();
        }
        self.load_model_catalog(cx);
        changed
    }

    fn ensure_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.is_none() {
            let input: Entity<gpui_component::input::TextareaState> =
                window.use_keyed_state("workbench-composer-state", cx, |window, cx| {
                    gpui_component::input::TextareaState::new(window, cx)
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
                 input: Entity<gpui_component::input::TextareaState>,
                 _: &my_gpui_kit::component::input::InputEvent,
                 cx: &mut Context<Self>| {
                    if this.programmatic_input {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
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
            let search: Entity<gpui_component::input::InputState> =
                window.use_keyed_state("workbench-model-search-state", cx, |window, cx| {
                    gpui_component::input::InputState::new(window, cx)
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

    fn render_approval(
        &mut self,
        window: &mut Window,
        approval: &crate::session_actor::PendingApproval,
        weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
        cx: &mut Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        self.approval_subscriptions.clear();
        let request = &approval.request;
        let raw_method: &'static str = match request
            .get("method")
            .or_else(|| request.get("kind"))
            .and_then(|value| value.as_str())
            .unwrap_or("confirm")
        {
            "input" => "input",
            "editor" => "editor",
            "ask" => "ask",
            "form" => "form",
            "select" => "select",
            _ => "confirm",
        };
        let method: &'static str = match raw_method {
            "input" => "input",
            "editor" => "editor",
            "ask" => "ask",
            "form" => "form",
            "select" => "select",
            _ => "confirm",
        };
        let title = request
            .get("title")
            .and_then(|value| value.as_str())
            .unwrap_or("会话请求");
        let message = request
            .get("message")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let request_id = request
            .get("id")
            .or_else(|| request.get("requestId"))
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        self.sync_ask_timeout(&request_id, request);
        let task_id = approval.task_id.clone();
        let yes = weak.clone();
        let yes_id = task_id.clone();
        let yes_request = request_id.clone();
        let no_id = task_id;
        let no_request = request_id.clone();
        let yes_id = Rc::new(yes_id);
        let yes_request = Rc::new(yes_request);
        let no_id = Rc::new(no_id);
        let no_request = Rc::new(no_request);
        let mut dialog = my_gpui_kit::MyDialog::new(format!("approval-{request_id}"), title)
            .open(true)
            .danger(matches!(method, "confirm"))
            .confirm_text("确认")
            .cancel_text("取消")
            .on_cancel({
                let no = weak.clone();
                move |_, cx| {
                    respond_approval_with(
                        no.clone(),
                        no_id.clone(),
                        no_request.clone(),
                        approval_cancel_fields(raw_method),
                        cx,
                    );
                }
            });
        if matches!(method, "input" | "editor") {
            let key = format!("approval-input-{request_id}");
            let secret = approval_input_secret(request);
            let input: FormControl = if secret {
                let state: Entity<my_gpui_kit::component::input::InputState> = window
                    .use_keyed_state(key, cx, |window, cx| {
                        my_gpui_kit::component::input::InputState::new(window, cx)
                    });
                FormControl::Text(state)
            } else {
                let state: Entity<gpui_component::input::TextareaState> =
                    window.use_keyed_state(key, cx, |window, cx| {
                        gpui_component::input::TextareaState::new(window, cx)
                    });
                FormControl::Multiline(state)
            };
            let input_body = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().whitespace_normal().child(message))
                .child(
                    div()
                        .when(secret, |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(my_gpui_kit::rgb(0xf59e0b))
                                    .child("敏感信息已掩码"),
                            )
                        })
                        .child(match &input {
                            FormControl::Text(state) => my_gpui_kit::MyInput::new(state)
                                .id(format!("approval-input-control-{request_id}"))
                                .masked(true)
                                .accessibility_label("审批输入")
                                .into_any_element(),
                            FormControl::Multiline(state) => my_gpui_kit::MyTextArea::new(state)
                                .rows(if method == "editor" { 8 } else { 4 })
                                .accessibility_label("审批输入")
                                .into_any_element(),
                            _ => unreachable!(),
                        }),
                );
            return dialog
                .child(input_body)
                .on_confirm(move |_, cx| {
                    let value = match &input {
                        FormControl::Text(state) => state.read(cx).value().to_string(),
                        FormControl::Multiline(state) => state.read(cx).value().to_string(),
                        _ => unreachable!(),
                    };
                    respond_approval_with(
                        yes.clone(),
                        yes_id.clone(),
                        yes_request.clone(),
                        approval_fields_input(method, value),
                        cx,
                    );
                })
                .into_any_element();
        } else if method == "ask" {
            let (questions, parse_error) = parse_ask_questions(request.get("questions"));
            let empty_answer = cx.new(|_| false);
            if self
                .ask_drafts
                .get(&request_id)
                .is_some_and(|drafts| drafts.len() != questions.len())
            {
                self.ask_drafts.remove(&request_id);
            }
            let timer_request_id = request_id.clone();
            let drafts = self
                .ask_drafts
                .entry(request_id.clone())
                .or_insert_with(|| {
                    questions
                        .iter()
                        .map(|question| {
                            let selected = question
                                .recommended
                                .filter(|_| !question.multi)
                                .and_then(|recommended| question.options.get(recommended))
                                .cloned()
                                .into_iter()
                                .collect();
                            (
                                Rc::new(std::cell::RefCell::new(selected)),
                                Rc::new(std::cell::RefCell::new(String::new())),
                            )
                        })
                        .collect()
                });
            let mut controls = Vec::with_capacity(questions.len());
            let mut rendered = Vec::with_capacity(questions.len());
            for (index, question) in questions.iter().enumerate() {
                let (selected, custom) = drafts[index].clone();
                let other: Entity<my_gpui_kit::component::input::InputState> = window
                    .use_keyed_state(
                        format!("ask-custom-{request_id}-{index}"),
                        cx,
                        |window, cx| my_gpui_kit::component::input::InputState::new(window, cx),
                    );
                if self.pending_ask_clears.remove(&(request_id.clone(), index)) {
                    self.programmatic_input = true;
                    other.update(cx, |input, cx| input.set_value("", window, cx));
                    self.programmatic_input = false;
                }
                let edit_request_id = timer_request_id.clone();
                let other_for_change = other.clone();
                let custom_for_change = custom.clone();
                let selected_for_change = selected.clone();
                let weak_for_change = weak.clone();
                let subscription = cx.subscribe(
                    &other,
                    move |_,
                          input: Entity<my_gpui_kit::component::input::InputState>,
                          event: &my_gpui_kit::component::input::InputEvent,
                          cx| {
                        let programmatic = weak_for_change
                            .upgrade()
                            .is_some_and(|entity| entity.read(cx).programmatic_input);
                        if !matches!(event, my_gpui_kit::component::input::InputEvent::Change)
                            || programmatic
                        {
                            return;
                        }
                        let value = input.read(cx).value().to_string();
                        if !value.is_empty() {
                            selected_for_change.borrow_mut().clear();
                        }
                        *custom_for_change.borrow_mut() = value;
                        stop_ask_timeout_after_edit(weak_for_change.clone(), &edit_request_id, cx);
                        refresh_approval(weak_for_change.clone(), cx);
                    },
                );
                self.approval_subscriptions.push(subscription);
                let mut options = Vec::with_capacity(question.options.len());
                for (option_index, option) in question.options.iter().enumerate() {
                    let timer_request_id = timer_request_id.clone();
                    let recommended = question.recommended;
                    let checked = selected.borrow().contains(option);
                    if question.multi {
                        let selected = selected.clone();
                        let option = option.clone();
                        options.push(
                            my_gpui_kit::MyCheckbox::new(format!(
                                "ask-{request_id}-{index}-{option_index}"
                            ))
                            .label(&option)
                            .checked(checked)
                            .on_change({
                                let weak = weak.clone();
                                move |checked, _, cx| {
                                    let mut selected = selected.borrow_mut();
                                    if checked {
                                        if !selected.contains(&option) {
                                            selected.push(option.clone());
                                        }
                                    } else {
                                        selected.retain(|value| value != &option);
                                    }
                                    drop(selected);
                                    if !checked && recommended == Some(option_index) {
                                        stop_ask_timeout_by_user(
                                            weak.clone(),
                                            &timer_request_id,
                                            cx,
                                        );
                                    } else {
                                        stop_ask_timeout_after_edit(
                                            weak.clone(),
                                            &timer_request_id,
                                            cx,
                                        );
                                    }
                                    refresh_approval(weak.clone(), cx);
                                }
                            })
                            .into_any_element(),
                        );
                    } else {
                        let selected = selected.clone();
                        let custom = custom.clone();
                        let option = option.clone();
                        options.push(
                            my_gpui_kit::MyRadio::new(
                                format!("ask-{request_id}-{index}-{option_index}"),
                                option.clone(),
                            )
                            .checked(checked)
                            .on_click({
                                let weak = weak.clone();
                                let clear_key = (request_id.clone(), index);
                                move |_, cx| {
                                    *selected.borrow_mut() = vec![option.clone()];
                                    custom.borrow_mut().clear();
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |workbench, _| {
                                            workbench.pending_ask_clears.insert(clear_key.clone());
                                        });
                                    }
                                    stop_ask_timeout_after_edit(
                                        weak.clone(),
                                        &timer_request_id,
                                        cx,
                                    );
                                    refresh_approval(weak.clone(), cx);
                                }
                            })
                            .into_any_element(),
                        );
                    }
                }
                let other_state = other_for_change;
                rendered.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(my_gpui_kit::rgb(0x334155))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .child(format!("{}. {}", index + 1, question.label)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .whitespace_normal()
                                .child(question.help.clone()),
                        )
                        .children(options)
                        .child(
                            my_gpui_kit::MyInput::new(&other_state)
                                .id(format!("ask-custom-control-{index}"))
                                .accessibility_label(format!("第 {} 题自定义回答", index + 1))
                                .placeholder("Other（自定义回答）"),
                        ),
                );
                controls.push((selected, custom));
            }
            if parse_error.is_none() && questions.is_empty() {
                dialog = dialog.header_extra(
                    div()
                        .text_xs()
                        .text_color(my_gpui_kit::rgb(0xf59e0b))
                        .child("未解析到 ask 问题"),
                );
            }
            let warning = parse_error.map(|error| {
                div()
                    .text_xs()
                    .text_color(my_gpui_kit::rgb(0xf59e0b))
                    .child(error)
            });
            let controls_for_confirm = controls.clone();
            let weak_for_confirm = weak.clone();
            let (remaining, blocked, stopped, running, auto_submitted) =
                self.ask_timeout_view(&request_id);
            let timeout_status = if auto_submitted {
                Some("已按推荐项自动作答".to_string())
            } else if stopped {
                Some("已停止自动作答，等你选择".to_string())
            } else if blocked
                && self.ask_timeout_enabled
                && (method == "ask" || recommended_ask_fields(request).is_some())
            {
                Some("本题没有推荐项，已停下等你选择".to_string())
            } else if running {
                Some(format!(
                    "将在 {} 后按推荐项自动作答",
                    ask_countdown_text(remaining)
                ))
            } else {
                None
            };
            let stop_button = running.then(|| {
                let weak = weak.clone();
                let request_id = request_id.clone();
                my_gpui_kit::MyButton::new(format!("ask-timeout-stop-{request_id}"))
                    .label("我自己选")
                    .on_click(move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |workbench, cx| {
                                workbench.stop_ask_timeout_by_user(&request_id, cx)
                            });
                        }
                    })
                    .into_any_element()
            });
            dialog
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .max_h(px(520.0))
                        .overflow_y_scrollbar()
                        .children(rendered)
                        .when(*empty_answer.read(cx), |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(my_gpui_kit::rgb(0xef4444))
                                    .child("每题至少选择一个选项或填写自定义回答"),
                            )
                        })
                        .when_some(warning, |this, warning| this.child(warning))
                        .when_some(timeout_status, |this, status| {
                            this.child(
                                div()
                                    .id("ask-timeout-status")
                                    .test_support()
                                    .text_xs()
                                    .text_color(if remaining <= Duration::from_secs(30) {
                                        my_gpui_kit::rgb(0xf59e0b)
                                    } else {
                                        my_gpui_kit::rgb(0x94a3b8)
                                    })
                                    .child(status),
                            )
                        })
                        .when_some(stop_button, |this, button| this.child(button)),
                )
                .on_confirm(move |_, cx| {
                    if validate_ask_answers(&questions, &controls_for_confirm).is_err() {
                        empty_answer.update(cx, |empty, _| *empty = true);
                        refresh_approval(weak_for_confirm.clone(), cx);
                        return;
                    }
                    respond_approval_with(
                        yes.clone(),
                        yes_id.clone(),
                        yes_request.clone(),
                        approval_ask_fields(&questions, &controls_for_confirm),
                        cx,
                    )
                })
                .into_any_element()
        } else if method == "form" {
            let (fields, parse_error) = parse_form_html(
                request
                    .get("html")
                    .and_then(|value| value.as_str())
                    .unwrap_or(""),
            );
            let controls = window
                .use_keyed_state(format!("form-controls-{request_id}"), cx, |window, cx| {
                    let controls = fields
                        .iter()
                        .enumerate()
                        .map(|(index, field)| {
                            let control = match &field.kind {
                                FormKind::Text if !field.hidden && field.multiline => {
                                    let key = format!("form-textarea-{request_id}-{index}");
                                    let state: Entity<gpui_component::input::TextareaState> =
                                        window.use_keyed_state(key, cx, |window, cx| {
                                            gpui_component::input::TextareaState::new(window, cx)
                                        });
                                    state.update(cx, |state, cx| {
                                        state.set_value(field.value.clone(), window, cx)
                                    });
                                    FormControl::Multiline(state)
                                }
                                FormKind::Text if !field.hidden => {
                                    let key = format!("form-{request_id}-{index}");
                                    let state: Entity<my_gpui_kit::component::input::InputState> =
                                        window.use_keyed_state(key, cx, |window, cx| {
                                            my_gpui_kit::component::input::InputState::new(
                                                window, cx,
                                            )
                                        });
                                    state.update(cx, |state, cx| {
                                        state.set_value(field.value.clone(), window, cx)
                                    });
                                    FormControl::Text(state)
                                }
                                FormKind::Text => FormControl::Hidden(field.value.clone()),
                                FormKind::Unsupported => FormControl::Unsupported,
                                FormKind::Choice => {
                                    FormControl::Choice(Rc::new(FormChoiceState::new(field)))
                                }
                            };
                            (field.name.clone(), control)
                        })
                        .collect::<Vec<_>>();
                    controls
                })
                .read(cx)
                .clone();
            let controls_render = controls.clone();
            let warning = parse_error.map(|error| {
                div()
                    .text_xs()
                    .text_color(my_gpui_kit::rgb(0xf59e0b))
                    .child(error)
            });
            let body = div()
                .flex()
                .flex_col()
                .gap_2()
                .max_h(px(560.0))
                .overflow_y_scrollbar()
                .child(div().text_sm().whitespace_normal().child(message))
                .when_some(warning, |this, warning| this.child(warning))
                .children(
                    fields
                        .iter()
                        .enumerate()
                        .filter(|(_, field)| !field.hidden)
                        .map(|(index, field)| {
                            let control = controls_render
                                .iter()
                                .find(|(name, _)| name == &field.name)
                                .map(|(_, control)| control.clone());
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_xs().child(field.label.clone()))
                                .child(match control {
                                    Some(FormControl::Text(state)) => {
                                        my_gpui_kit::MyInput::new(&state)
                                            .id(format!("form-control-{index}"))
                                            .accessibility_label(field.label.clone())
                                            .disabled(field.disabled)
                                            .into_any_element()
                                    }
                                    Some(FormControl::Multiline(state)) => {
                                        my_gpui_kit::MyTextArea::new(&state)
                                            .rows(4)
                                            .accessibility_label(field.label.clone())
                                            .into_any_element()
                                    }
                                    Some(FormControl::Unsupported) => div()
                                        .text_xs()
                                        .text_color(my_gpui_kit::rgb(0xf59e0b))
                                        .child(format!(
                                            "控件类型 {} 暂不支持，将不提交该字段",
                                            field.input_type
                                        ))
                                        .into_any_element(),
                                    Some(FormControl::Choice(state)) => render_form_choices(
                                        window,
                                        &request_id,
                                        index,
                                        field,
                                        &state,
                                        weak.clone(),
                                        &mut self.approval_subscriptions,
                                        cx,
                                    )
                                    .into_any_element(),
                                    Some(FormControl::Hidden(_)) | None => div().into_any_element(),
                                })
                        }),
                );
            let (remaining, blocked, stopped, running, auto_submitted) =
                self.ask_timeout_view(&request_id);
            let timeout_status = if auto_submitted {
                Some("已按推荐项自动作答".to_string())
            } else if stopped {
                Some("已停止自动作答，等你选择".to_string())
            } else if blocked
                && self.ask_timeout_enabled
                && (method == "ask" || recommended_ask_fields(request).is_some())
            {
                Some("本题没有推荐项，已停下等你选择".to_string())
            } else if running {
                Some(format!(
                    "将在 {} 后按推荐项自动作答",
                    ask_countdown_text(remaining)
                ))
            } else {
                None
            };
            let stop_button = running.then(|| {
                let weak = weak.clone();
                let request_id = request_id.clone();
                my_gpui_kit::MyButton::new(format!("ask-timeout-stop-{request_id}"))
                    .label("我自己选")
                    .on_click(move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |workbench, cx| {
                                workbench.stop_ask_timeout_by_user(&request_id, cx)
                            });
                        }
                    })
                    .into_any_element()
            });
            dialog
                .child(body)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .when_some(timeout_status, |this, status| {
                            this.child(
                                div()
                                    .id("ask-timeout-status")
                                    .test_support()
                                    .text_xs()
                                    .child(status),
                            )
                        })
                        .when_some(stop_button, |this, button| this.child(button)),
                )
                .on_confirm(move |_, cx| {
                    let fields_by_name: HashMap<_, _> = fields
                        .iter()
                        .map(|field| (field.name.as_str(), field))
                        .collect();
                    let data = form_submission_data(&fields_by_name, &controls, cx);
                    respond_approval_with(
                        yes.clone(),
                        yes_id.clone(),
                        yes_request.clone(),
                        serde_json::json!({"data": data}),
                        cx,
                    );
                })
                .into_any_element()
        } else if method == "select" {
            let options = parse_select_options(request);
            let multi = request
                .get("selectionMarker")
                .and_then(|value| value.as_str())
                == Some("checkbox");
            let checked = select_checked_indices(request, options.len());
            let initial = request
                .get("initialIndex")
                .and_then(|value| value.as_u64().and_then(|index| usize::try_from(index).ok()))
                .filter(|index| *index < options.len())
                .unwrap_or(0);
            let done = options.iter().find(|option| option.done);
            let mut body = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().whitespace_normal().child(message));
            if multi {
                let mut controls = Vec::new();
                for (index, option) in options
                    .iter()
                    .enumerate()
                    .filter(|(_, option)| !option.done)
                {
                    let selected = checked.contains(&index);
                    let yes_id = yes_id.clone();
                    let yes_request = yes_request.clone();
                    controls.push(
                        my_gpui_kit::MyCheckbox::new(format!(
                            "approval-select-{request_id}-{index}"
                        ))
                        .label(option.label.clone())
                        .checked(selected)
                        .on_change({
                            let option = option.clone();
                            let weak = weak.clone();
                            move |_, _, cx| {
                                respond_approval_with(
                                    weak.clone(),
                                    yes_id.clone(),
                                    yes_request.clone(),
                                    approval_fields_select(option.value.clone()),
                                    cx,
                                );
                            }
                        })
                        .into_any_element(),
                    );
                }
                body = body.children(controls);
            } else {
                let mut select = my_gpui_kit::MyDropdown::new(
                    format!("approval-select-{request_id}"),
                    options
                        .get(initial)
                        .map(|option| option.label.clone())
                        .unwrap_or_else(|| "请选择".into()),
                )
                .width(px(280.0));
                for option in &options {
                    select = select.item(
                        my_gpui_kit::MyDropdownItem::new(option.label.clone())
                            .value(option.value.clone()),
                    );
                }
                let choice = cx.new(|_| {
                    options
                        .get(initial)
                        .map(|option| option.value.clone())
                        .unwrap_or_default()
                });
                select = select.on_select({
                    let choice = choice.clone();
                    move |value: my_gpui_kit::SharedString, _, cx| {
                        choice.update(cx, |choice, _| *choice = value.to_string());
                    }
                });
                body = body.child(select);
                return dialog
                    .child(body)
                    .on_confirm(move |_, cx| {
                        let fields = approval_fields_select(choice.read(cx).clone());
                        respond_approval_with(
                            yes.clone(),
                            yes_id.clone(),
                            yes_request.clone(),
                            fields,
                            cx,
                        );
                    })
                    .into_any_element();
            }
            let done_value = done.map(|option| option.value.clone());
            dialog
                .child(body)
                .confirm_text("确认选择")
                .on_confirm(move |_, cx| {
                    if let Some(value) = &done_value {
                        respond_approval_with(
                            yes.clone(),
                            yes_id.clone(),
                            yes_request.clone(),
                            approval_fields_select(value.clone()),
                            cx,
                        );
                    }
                })
                .into_any_element()
        } else {
            dialog
                .child(div().text_sm().whitespace_normal().child(message))
                .on_confirm(move |_, cx| {
                    respond_approval_with(
                        yes.clone(),
                        yes_id.clone(),
                        yes_request.clone(),
                        serde_json::json!({"confirmed": true}),
                        cx,
                    );
                })
                .into_any_element()
        }
    }

    fn project_bar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        live_sessions: Entity<crate::live_sessions::LiveSessions>,
    ) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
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
            .map(|session| session.title.clone())
            .unwrap_or_default();
        let branch = self.selected_branch.clone().unwrap_or_default();
        let in_worktree =
            match &session {
                Some(session) => self.worktree_owners.contains_key(
                    &omp_core::worktree_owners::normalize_owner_path(&session.cwd),
                ),
                None => self.worktree,
            };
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
                UiEvent::OpenSessionStats,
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
                .child(MyIcon::new(icon).size(px(12.0)))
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
                    .window_control_area(my_gpui_kit::WindowControlArea::Drag)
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
                            .child(MyIcon::new("FolderOpened").size(px(14.0)))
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
                    .child(div().flex_1().min_w_0())
                    .child(if active {
                        let weak = weak.clone();
                        // 单击开合信息栏，双击确保展开（会话详情）；MyButton 拿不到点击次数，所以用底层按钮。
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
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(div().flex_1().min_w_0()),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(div().h_full().flex().items_center().child(live_sessions))
                    .child(if active {
                        let mut menu =
                            crate::dropdown::Dropdown::new("topbar-open-with", "打开方式")
                                .width(px(180.0))
                                .placement(crate::dropdown::DropdownPlacement::BottomEnd)
                                .trigger(welcome_icon_tool(
                                    "topbar-open",
                                    "FolderOpened",
                                    "打开方式",
                                    UiEvent::OpenFolder,
                                    &weak,
                                ));
                        menu = menu.item(
                            crate::dropdown::DropdownItem::new("系统文件管理器").on_click({
                                let weak = weak.clone();
                                move |_, cx| emit_to(weak.clone(), UiEvent::OpenFolder, cx)
                            }),
                        );
                        menu.item(crate::dropdown::DropdownItem::new("VS Code").on_click({
                            let weak = weak.clone();
                            move |_, cx| emit_to(weak.clone(), UiEvent::OpenInVsCode, cx)
                        }))
                        .into_any_element()
                    } else {
                        welcome_icon_tool(
                            "topbar-open",
                            "FolderOpened",
                            "打开项目目录",
                            UiEvent::OpenFolder,
                            &weak,
                        )
                    })
                    .children(tools.into_iter().map(|(id, icon, label, event)| {
                        let weak = weak.clone();
                        my_gpui_kit::MyIconButton::new(id, icon)
                            .accessibility_label(label)
                            .size(px(24.0))
                            .on_click(move |_, cx| emit_to(weak.clone(), event.clone(), cx))
                    })),
            )
            .child(
                my_gpui_kit::MyWindowControls::new("main-window")
                    .height(px(44.0))
                    .icon_size(px(16.0))
                    .on_maximize(|window, _| my_gpui_shell::toggle_maximize(window))
                    .on_close(|_, cx| {
                        omp_core::host::quiesce_all();
                        cx.quit();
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
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let mut menu = my_gpui_kit::MyDropdown::new(id, label.clone())
            .width(px(220.0))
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
                    .child(MyIcon::new("FolderOpened").size(px(14.0)))
                    .child(div().min_w_0().truncate().child(label))
                    .child(
                        MyIcon::new("ChevronDown")
                            .size(px(10.0))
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
        let _ = cx;
        menu
    }

    fn welcome(&self, cx: &Context<Self>) -> impl IntoElement {
        let weak = Rc::new(cx.weak_entity());
        crate::welcome_view::render_welcome(self, &weak, cx)
    }

    fn composer(&self, cx: &Context<Self>) -> impl IntoElement {
        let weak = Rc::new(cx.weak_entity());
        crate::welcome_view::render_session_composer(self, &weak, cx)
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_composer(window, cx);
        self.load_model_catalog(cx);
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
                self.programmatic_input = true;
                input.update(cx, |input, cx| {
                    if let Some(text) = text {
                        input.set_value(text, window, cx);
                    } else if clear {
                        input.set_value("", window, cx);
                    }
                });
                self.programmatic_input = false;
            }
        }
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let active = self.active_id.is_some();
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
        let transcript_view = window.use_keyed_state("transcript-view", cx, |_, cx| {
            crate::transcript_view::TranscriptView::new(this.clone(), cx)
        });
        let task_hud = window.use_keyed_state("task-hud", cx, |_, cx| {
            crate::task_hud::TaskHud::new(this.clone(), cx)
        });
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
        // 右侧副窗打开时内容框透明化，主列自成一卡；内容宽度约 70%、最小 960、居中。
        let side_panel = self.side_panel;
        let side_panel_width = self.side_panel_width.clamp(240.0, 720.0);
        let dock_height = self.terminal_dock_height.clamp(160.0, 640.0);
        let stage_width = (self.main_width
            - if side_panel.is_some() {
                side_panel_width + 8.0
            } else {
                0.0
            })
        .max(0.0);
        let frame_width = if self.main_width < 960.0 {
            stage_width
        } else {
            (stage_width * 0.70).max(960.0).min(stage_width)
        };
        let composer = self.composer(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg_base)
            .text_color(p.text_primary)
            .id("workbench-root")
            .on_key_down({
                let this = this.clone();
                let command_palette = command_palette.clone();
                let transcript_view = transcript_view.clone();
                move |event: &my_gpui_kit::KeyDownEvent, window, cx| {
                    let ctrl = event.keystroke.modifiers.control;
                    let key = event.keystroke.key.as_str();
                    if this.read(cx).palette_open {
                        if key == "escape" || (ctrl && key == "k") {
                            command_palette.update(cx, |palette, cx| palette.close(window, cx));
                            cx.stop_propagation();
                        }
                        return;
                    }
                    if key == "escape" && transcript_view.read(cx).lightbox_open() {
                        transcript_view.update(cx, |view, cx| view.close_lightbox(cx));
                        cx.stop_propagation();
                        return;
                    }
                    let event = if ctrl && key == "n" {
                        Some(UiEvent::NewSession)
                    } else if ctrl && key == "k" {
                        Some(UiEvent::OpenCommandPalette)
                    } else if key == "escape" {
                        Some(UiEvent::CloseDiagnostics)
                    } else {
                        None
                    };
                    // Ctrl+Enter：打断当前回合并立刻发送草稿。
                    if ctrl && key == "enter" {
                        this.update(cx, |wb, cx| wb.send_now(cx));
                    }
                    if let Some(event) = event {
                        this.update(cx, |_, cx| cx.emit(event));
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
                    if !this.read(cx).completion.is_none()
                        && matches!(key, "up" | "down" | "enter" | "escape")
                    {
                        this.update(cx, |this, cx| match key {
                            "up" => this.move_completion(-1),
                            "down" => this.move_completion(1),
                            "enter" => this.accept_completion(this.completion.index(), cx),
                            _ => this.close_completion(),
                        });
                        cx.stop_propagation();
                        return;
                    }
                    if key == "enter" && !event.keystroke.modifiers.shift {
                        this.update(cx, |this, cx| {
                            if this.can_send_enter(window, cx) {
                                this.send(cx);
                            }
                        });
                    }
                }
            })
            .child(self.project_bar(window, cx, live_sessions.clone()))
            .when(active && self.info_expanded, |this| {
                this.child(session_info_bar.clone())
            })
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
                            .gap_2()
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
                                    .child(transcript_view.clone())
                                    .child(composer)
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(8.0))
                                            .right(px(8.0))
                                            .child(task_hud.clone()),
                                    ),
                            )
                            .children(side_panel.map(|_| {
                                div()
                                    .id("session-side-panel-slot")
                                    .test_support()
                                    .flex_shrink_0()
                                    .w(px(side_panel_width))
                                    .h_full()
                                    .min_h_0()
                                    .child(side_panel_view.clone())
                            }))
                            .into_any_element()
                    } else {
                        // 欢迎态没有副窗与终端坞，整张内容框就是输入卡。
                        div()
                            .flex_1()
                            .min_h_0()
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(p.glass_border)
                            .bg(p.surface_translucent_hover)
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(self.welcome(cx))
                            .into_any_element()
                    })
                    .when(active && self.terminal_dock, |this| {
                        this.child(
                            div()
                                .id("terminal-dock-slot")
                                .test_support()
                                .flex_shrink_0()
                                .h(px(dock_height))
                                .child(terminal_dock.clone()),
                        )
                    }),
            )
            .children(
                active_approval.map(|approval| self.render_approval(window, &approval, &weak, cx)),
            )
            .child(memories_panel.clone())
            .when(self.palette_open, |this| {
                this.child(command_palette.clone())
            })
            .child(session_stats.clone())
            .child(agent_console.clone())
            .child(btw_dialog.clone())
            .child(question_history.clone())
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
    serde_json::json!({"value": value})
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
        assert_eq!(plan_prompt("规划", true, command), command);
    }

    #[test]
    fn smart_plan_only_augments_non_plan_modes() {
        assert!(plan_prompt("编辑", true, "改一下").contains("先判断任务复杂度"));
        assert!(!plan_prompt("规划", true, "改一下").contains("先判断任务复杂度"));
        assert!(!plan_prompt("编辑", false, "改一下").contains("先判断任务复杂度"));
    }

    #[test]
    fn default_mode_and_explicit_mode_use_stable_codes() {
        assert_eq!(mode_code("规划"), "plan");
        assert_eq!(mode_code("确认"), "confirm");
        assert_eq!(mode_code("编辑"), "edit");
        assert_eq!(mode_code("完全"), "full");
        assert_eq!(default_mode_label(mode_code("规划")), "规划");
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

pub fn plan_prompt(mode: &str, smart_plan: bool, message: &str) -> String {
    if message.trim_start().starts_with('/') {
        return message.to_string();
    }
    let directive = match mode {
        "规划" => {
            "先输出完整实施计划，列出步骤、涉及文件、验证命令与风险，等待用户确认后再修改代码。"
        }
        "确认" => "涉及写入、删除或危险命令前必须逐项请求确认；只读操作可直接执行。",
        "编辑" => "允许直接编辑文件；危险命令仍须确认。",
        "完全" => "完全访问档：直接执行任务与必要命令，不再请求确认。",
        _ => "按默认模式执行。",
    };
    let mut parts = vec![format!("[{directive}]")];
    if smart_plan && mode != "规划" {
        parts.push("先判断任务复杂度；复杂任务先给出实施计划并等待确认，简单任务直接执行。".into());
    }
    parts.push(message.into());
    parts.join("\n")
}
pub fn approval_cancel_fields(method: &str) -> serde_json::Value {
    match method {
        "confirm" => serde_json::json!({"confirmed": false, "cancelled": true}),
        _ => serde_json::json!({"cancelled": true}),
    }
}
fn approval_fields_select(value: String) -> serde_json::Value {
    serde_json::json!({"value": value})
}
#[derive(Clone, Debug)]
struct SelectOption {
    label: String,
    value: String,
    description: Option<String>,
    done: bool,
}
fn select_checked_indices(request: &serde_json::Value, option_count: usize) -> Vec<usize> {
    request
        .get("checkedIndices")
        .or_else(|| request.get("checked_indices"))
        .and_then(|value| value.as_array())
        .map(|indices| {
            indices
                .iter()
                .filter_map(|index| index.as_u64().and_then(|index| usize::try_from(index).ok()))
                .filter(|index| *index < option_count)
                .collect()
        })
        .unwrap_or_default()
}
fn clean_select_label(label: &str) -> String {
    let mut clean = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if ch != '\r' {
            clean.push(ch);
        }
    }
    clean.trim().to_string()
}
fn is_select_done_label(label: &str) -> bool {
    let clean = clean_select_label(label);
    clean == "Next →" || clean.ends_with("Done selecting")
}
fn parse_select_options(request: &serde_json::Value) -> Vec<SelectOption> {
    let Some(raw) = request
        .get("options")
        .or_else(|| request.get("choices"))
        .and_then(|value| value.as_array())
    else {
        return Vec::new();
    };
    let details = request
        .get("optionDetails")
        .and_then(|value| value.as_array());
    raw.iter()
        .take(MAX_OPTIONS)
        .enumerate()
        .filter_map(|(index, option)| {
            let text = |key: &str| {
                option
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            };
            let detail_description = || {
                details
                    .and_then(|details| details.get(index))
                    .and_then(|detail| detail.get("description"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            };
            let (label, value, description) = if let Some(label) = option.as_str() {
                (label.to_string(), label.to_string(), detail_description())
            } else {
                let label = text("label")
                    .or_else(|| text("name"))
                    .or_else(|| text("title"))
                    .or_else(|| text("value"))?;
                let value = text("value")
                    .or_else(|| text("id"))
                    .or_else(|| text("name"))
                    .unwrap_or_else(|| label.clone());
                let description = text("description")
                    .or_else(|| text("hint"))
                    .or_else(detail_description);
                (label, value, description)
            };
            Some(SelectOption {
                done: is_select_done_label(&label),
                label: clean_select_label(&label),
                value,
                description,
            })
        })
        .collect()
}
fn respond_approval_with(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    task_id: Rc<String>,
    request_id: Rc<String>,
    fields: serde_json::Value,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |wb, _| {
            wb.respond_approval((*task_id).clone(), (*request_id).clone(), fields)
        });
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

fn stop_ask_timeout_by_user(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    request_id: &str,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |workbench, cx| {
            workbench.stop_ask_timeout_by_user(request_id, cx)
        });
    }
}

fn stop_ask_timeout_after_edit(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    request_id: &str,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |workbench, _| workbench.stop_ask_timeout(request_id));
    }
}

fn ask_countdown_text(remaining: Duration) -> String {
    let seconds = remaining.as_secs();
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn refresh_approval(weak: Rc<my_gpui_kit::WeakEntity<Workbench>>, cx: &mut my_gpui_kit::App) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |_, cx| cx.notify());
    }
}

#[derive(Clone, Debug, PartialEq)]
enum FormKind {
    Text,
    Choice,
    Unsupported,
}
#[derive(Clone, Debug)]
struct FormOption {
    label: String,
    value: String,
    checked: bool,
    disabled: bool,
}
#[derive(Clone, Debug)]
struct FormField {
    name: String,
    label: String,
    value: String,
    kind: FormKind,
    input_type: String,
    options: Vec<FormOption>,
    multiple: bool,
    multiline: bool,
    numeric: bool,
    hidden: bool,
    disabled: bool,
    required: bool,
    other: bool,
    placeholder: String,
}
impl FormField {
    fn unsupported(name: String, label: String, input_type: String) -> Self {
        Self {
            name,
            label,
            kind: FormKind::Unsupported,
            input_type,
            value: String::new(),
            options: Vec::new(),
            multiple: false,
            multiline: false,
            numeric: false,
            hidden: false,
            disabled: false,
            required: false,
            other: false,
            placeholder: String::new(),
        }
    }
}
#[derive(Clone)]
enum FormControl {
    Text(Entity<my_gpui_kit::component::input::InputState>),
    Multiline(Entity<gpui_component::input::TextareaState>),
    Hidden(String),
    Unsupported,
    Choice(Rc<FormChoiceState>),
}
struct FormChoiceState {
    single: std::cell::Cell<usize>,
    multi: std::cell::RefCell<Vec<usize>>,
    custom: std::cell::RefCell<String>,
}
impl FormChoiceState {
    fn new(field: &FormField) -> Self {
        let checked: Vec<_> = field
            .options
            .iter()
            .enumerate()
            .filter(|(_, option)| option.checked)
            .map(|(index, _)| index)
            .collect();
        Self {
            single: std::cell::Cell::new(checked.first().copied().map_or(0, |index| index + 1)),
            multi: std::cell::RefCell::new(checked),
            custom: std::cell::RefCell::new(String::new()),
        }
    }
}
fn render_form_choices(
    window: &mut Window,
    request_id: &str,
    index: usize,
    field: &FormField,
    state: &Rc<FormChoiceState>,
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    subscriptions: &mut Vec<Subscription>,
    cx: &mut Context<Workbench>,
) -> impl IntoElement {
    let timer_request_id = request_id.to_string();
    let mut controls = Vec::with_capacity(field.options.len());
    for (option_index, option) in field.options.iter().enumerate() {
        let checked = if field.multiple {
            state.multi.borrow().contains(&option_index)
        } else {
            state.single.get() == option_index + 1
        };
        if field.multiple {
            let state = state.clone();
            let option_index = option_index;
            let timer_request_id = timer_request_id.clone();
            controls.push(
                my_gpui_kit::MyCheckbox::new(format!("form-{request_id}-{index}-{option_index}"))
                    .label(option.label.clone())
                    .checked(checked)
                    .disabled(option.disabled)
                    .on_change({
                        let weak = weak.clone();
                        move |checked, _, cx| {
                            let mut selected = state.multi.borrow_mut();
                            if checked {
                                if !selected.contains(&option_index) {
                                    selected.push(option_index);
                                }
                            } else {
                                selected.retain(|value| *value != option_index);
                            }
                            drop(selected);
                            stop_ask_timeout_after_edit(weak.clone(), &timer_request_id, cx);
                            refresh_approval(weak.clone(), cx);
                        }
                    })
                    .into_any_element(),
            );
        } else {
            let state = state.clone();
            let timer_request_id = timer_request_id.clone();
            controls.push(
                my_gpui_kit::MyRadio::new(
                    format!("form-{request_id}-{index}-{option_index}"),
                    option.label.clone(),
                )
                .checked(checked)
                .disabled(option.disabled)
                .on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        state.single.set(option_index + 1);
                        stop_ask_timeout_after_edit(weak.clone(), &timer_request_id, cx);
                        refresh_approval(weak.clone(), cx);
                    }
                })
                .into_any_element(),
            );
        }
    }
    let element = div().flex().flex_col().gap_1().children(controls);
    if field.other {
        let custom = state.custom.clone();
        let choice_state = state.clone();
        let multiple = field.multiple;
        let timer_request_id = timer_request_id.clone();
        let weak_for_change = weak.clone();
        let key = format!("form-custom-{request_id}-{index}");
        let custom_state: Entity<my_gpui_kit::component::input::InputState> = window
            .use_keyed_state(key, cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            });
        let subscription = cx.subscribe(
            &custom_state,
            move |_,
                  input: Entity<my_gpui_kit::component::input::InputState>,
                  _: &my_gpui_kit::component::input::InputEvent,
                  cx| {
                let value = input.read(cx).value().to_string();
                if !multiple && !value.is_empty() {
                    choice_state.single.set(0);
                }
                *custom.borrow_mut() = value;
                stop_ask_timeout_after_edit(weak_for_change.clone(), &timer_request_id, cx);
                refresh_approval(weak_for_change.clone(), cx);
            },
        );
        subscriptions.push(subscription);
        element.child(my_gpui_kit::MyInput::new(&custom_state).placeholder("Other（自定义回答）"))
    } else {
        element
    }
}

fn ask_drafts_match_recommendation(questions: &[AskQuestion], controls: &[AskDraft]) -> bool {
    if questions.len() != controls.len() {
        return false;
    }
    questions
        .iter()
        .zip(controls)
        .all(|(question, (selected, custom))| {
            if !custom.borrow().trim().is_empty() {
                return false;
            }
            let Some(recommended) = question
                .recommended
                .and_then(|index| question.options.get(index))
            else {
                return false;
            };
            let selected = selected.borrow();
            (question.multi && selected.is_empty())
                || (selected.len() == 1 && selected[0] == *recommended)
        })
}

fn approval_id(approval: &crate::session_actor::PendingApproval) -> String {
    approval
        .request
        .get("id")
        .or_else(|| approval.request.get("requestId"))
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string()
}

struct AskTimeout {
    remaining: Duration,
    payload: Option<serde_json::Value>,
    eligible: bool,
    enabled: bool,
    stopped: bool,
    submitted: bool,
}

impl AskTimeout {
    fn new(request: &serde_json::Value, minutes: i64, enabled: bool) -> Self {
        let payload = recommended_ask_fields(request);
        let eligible = payload.is_some();
        let remaining = if enabled && eligible {
            Duration::from_secs(minutes.max(1) as u64 * 60)
        } else {
            Duration::ZERO
        };
        Self {
            remaining,
            payload,
            eligible,
            enabled,
            stopped: false,
            submitted: false,
        }
    }

    fn tick(&mut self) {
        if !self.enabled
            || !self.eligible
            || self.stopped
            || self.submitted
            || self.remaining.is_zero()
        {
            return;
        }
        self.remaining = self.remaining.saturating_sub(Duration::from_secs(1));
    }

    fn stop_for_edit(&mut self) {
        self.stopped = true;
    }

    fn stop_by_user(&mut self) {
        self.stopped = true;
    }

    fn take_submission(&mut self) -> Option<serde_json::Value> {
        if !self.enabled
            || !self.eligible
            || self.stopped
            || self.submitted
            || !self.remaining.is_zero()
        {
            return None;
        }
        self.submitted = true;
        self.payload.take()
    }

    fn remaining(&self) -> Duration {
        self.remaining
    }

    fn blocked(&self) -> bool {
        !self.eligible
    }

    fn stopped(&self) -> bool {
        self.stopped
    }

    fn running(&self) -> bool {
        self.enabled
            && self.eligible
            && !self.stopped
            && !self.submitted
            && !self.remaining.is_zero()
    }

    fn auto_submitted(&self) -> bool {
        self.submitted
    }
}

fn recommended_ask_fields(request: &serde_json::Value) -> Option<serde_json::Value> {
    let method = request
        .get("method")
        .or_else(|| request.get("kind"))
        .and_then(|value| value.as_str());
    if method == Some("form") {
        return recommended_form_fields(request);
    }
    if method.is_some_and(|method| method != "ask") {
        return None;
    }
    if request.get("questions").is_none() && method.is_none() {
        return None;
    }
    let raw_questions = request
        .get("questions")
        .and_then(serde_json::Value::as_array);
    let (questions, error) = parse_ask_questions(request.get("questions"));
    if error.is_some()
        || questions.is_empty()
        || raw_questions.is_some_and(|raw| raw.len() != questions.len())
    {
        return None;
    }
    let answers: Vec<_> = questions
        .iter()
        .map(|question| {
            let label = question
                .recommended
                .and_then(|index| question.options.get(index))?;
            Some(serde_json::json!({
                "id": question.id,
                "selectedOptions": [label],
            }))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(serde_json::json!({"answers": answers}))
}

fn recommended_form_fields(request: &serde_json::Value) -> Option<serde_json::Value> {
    let html = request.get("html").and_then(serde_json::Value::as_str)?;
    let (fields, error) = parse_form_html(html);
    if error.is_some()
        || fields.is_empty()
        || !fields.iter().all(|field| {
            field.kind == FormKind::Choice
                && field.input_type != "select"
                && !field.disabled
                && field
                    .options
                    .iter()
                    .any(|option| option.checked && !option.disabled)
        })
    {
        return None;
    }
    automatic_form_fields(request)
}

type AskDraft = (
    Rc<std::cell::RefCell<Vec<String>>>,
    Rc<std::cell::RefCell<String>>,
);

#[derive(Default, Clone)]
struct AskQuestion {
    id: String,
    label: String,
    help: String,
    options: Vec<String>,
    multi: bool,
    recommended: Option<usize>,
}
fn parse_ask_questions(raw: Option<&serde_json::Value>) -> (Vec<AskQuestion>, Option<String>) {
    let raw = raw.and_then(|value| value.get("questions").or(Some(value)));
    let Some(raw) = raw.and_then(serde_json::Value::as_array) else {
        return (Vec::new(), None);
    };
    let mut questions = Vec::new();
    for item in raw.iter().take(MAX_FIELDS) {
        let Some(item) = item.as_object() else {
            continue;
        };
        let Some(id) = item
            .get("id")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let mut question = AskQuestion {
            id: id.into(),
            label: text_field(item, "question")
                .or_else(|| text_field(item, "header"))
                .unwrap_or_default(),
            help: text_field(item, "help")
                .or_else(|| text_field(item, "description"))
                .unwrap_or_default(),
            multi: item
                .get("multi")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            recommended: item
                .get("recommended")
                .and_then(serde_json::Value::as_u64)
                .and_then(|index| usize::try_from(index).ok()),
            options: Vec::new(),
        };
        if let Some(options) = item.get("options").and_then(serde_json::Value::as_array) {
            for option in options.iter().take(MAX_OPTIONS) {
                let label = option
                    .as_str()
                    .or_else(|| option.get("label").and_then(serde_json::Value::as_str));
                if let Some(label) = label {
                    if label != "Other (type your own)" {
                        question.options.push(label.into());
                    }
                }
            }
        }
        questions.push(question);
    }
    (questions, None)
}
fn text_field(record: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<String> {
    record
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}
fn validate_ask_answers(
    questions: &[AskQuestion],
    controls: &[(
        Rc<std::cell::RefCell<Vec<String>>>,
        Rc<std::cell::RefCell<String>>,
    )],
) -> Result<(), usize> {
    for (index, (_, (selected, custom))) in questions.iter().zip(controls).enumerate() {
        if custom.borrow().trim().is_empty() && selected.borrow().is_empty() {
            return Err(index);
        }
    }
    if questions.len() != controls.len() {
        return Err(questions.len().min(controls.len()));
    }
    Ok(())
}
pub(crate) fn automatic_ask_fields(request: &serde_json::Value) -> Option<serde_json::Value> {
    let (questions, error) = parse_ask_questions(request.get("questions"));
    if error.is_some() || questions.is_empty() {
        return None;
    }
    let answers: Vec<_> = questions
        .iter()
        .map(|question| {
            question
                .recommended
                .and_then(|index| question.options.get(index))
                .map(|label| {
                    serde_json::json!({
                        "id": question.id,
                        "selectedOptions": [label],
                    })
                })
                .unwrap_or_else(|| {
                    serde_json::json!({
                        "id": question.id,
                        "selectedOptions": [],
                        "customInput": "未指定推荐答案，请按最佳判断继续。",
                    })
                })
        })
        .collect();
    Some(serde_json::json!({"answers": answers}))
}

pub(crate) fn automatic_form_fields(request: &serde_json::Value) -> Option<serde_json::Value> {
    let html = request.get("html").and_then(serde_json::Value::as_str)?;
    let (fields, error) = parse_form_html(html);
    if error.is_some() || fields.is_empty() {
        return None;
    }
    let mut data = serde_json::Map::new();
    for field in &fields {
        if field.disabled || matches!(field.kind, FormKind::Unsupported) {
            continue;
        }
        let value = match &field.kind {
            FormKind::Text => serde_json::Value::String(field.value.clone()),
            FormKind::Choice => {
                let selected: Vec<_> = field
                    .options
                    .iter()
                    .filter(|option| option.checked)
                    .map(|option| option.value.clone())
                    .collect();
                if field.required && selected.is_empty() {
                    return None;
                }
                if selected.is_empty() {
                    continue;
                }
                if field.multiple && field.options.len() > 1 {
                    serde_json::json!(selected)
                } else {
                    serde_json::Value::String(selected[0].clone())
                }
            }
            FormKind::Unsupported => continue,
        };
        if field.required && value.as_str().is_some_and(|text| text.trim().is_empty()) {
            return None;
        }
        data.insert(field.name.clone(), value);
    }
    Some(serde_json::json!({"data": data}))
}

fn approval_ask_fields(
    questions: &[AskQuestion],
    controls: &[(
        Rc<std::cell::RefCell<Vec<String>>>,
        Rc<std::cell::RefCell<String>>,
    )],
) -> serde_json::Value {
    let answers: Vec<_> = questions
        .iter()
        .zip(controls)
        .map(|(question, (selected, custom))| {
            let custom = custom.borrow().trim().to_string();
            if custom.is_empty() {
                serde_json::json!({"id": question.id, "selectedOptions": *selected.borrow()})
            } else {
                serde_json::json!({"id": question.id, "selectedOptions": [], "customInput": custom})
            }
        })
        .collect();
    serde_json::json!({"answers": answers})
}

const FORM_HTML_MAX: usize = 512 * 1024;
const FORM_TAGS_MAX: usize = 2048;
const FORM_DEPTH_MAX: usize = 32;
const MAX_FIELDS: usize = 128;
const MAX_OPTIONS: usize = 256;

fn parse_form_html(html: &str) -> (Vec<FormField>, Option<String>) {
    if html.len() > FORM_HTML_MAX {
        return (
            Vec::new(),
            Some("表单 HTML 超过 512 KiB 上限，未解析".into()),
        );
    }
    let mut fields: Vec<FormField> = Vec::new();
    let mut grouped: HashMap<String, usize> = HashMap::new();
    let mut labels: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let mut tags = 0usize;
    let mut cursor = 0usize;
    let mut error = None;
    while cursor < html.len() {
        let Some(relative) = html[cursor..].find('<') else {
            break;
        };
        let start = cursor + relative;
        let Some((end, closing)) = tag_end(html, start) else {
            error = Some("表单 HTML 存在未闭合标签，已忽略损坏部分".into());
            break;
        };
        let tag = &html[start + 1..end];
        let closing = closing || tag.starts_with('/');
        let name_end = tag
            .as_bytes()
            .iter()
            .position(|c| c.is_ascii_whitespace() || *c == b'/' || *c == b'>')
            .unwrap_or(tag.len());
        let name = tag[..name_end].to_ascii_lowercase();
        if tag.starts_with('!') || tag.starts_with('?') {
            cursor = end + 1;
            continue;
        }
        let attrs = parse_attrs(tag);
        tags += 1;
        if tags > FORM_TAGS_MAX {
            error = Some("表单标签数量超过上限，已忽略超出部分".into());
            break;
        }
        if closing {
            if name == "label" {
                labels.pop();
            }
            if matches!(
                name.as_str(),
                "div" | "p" | "section" | "fieldset" | "form" | "label"
            ) && depth > 0
            {
                depth -= 1;
            }
            cursor = end + 1;
            continue;
        }
        if name == "label" {
            labels.push(flatten_text(&decode_entities(&label_text(tag, html, end))));
        }
        let label = labels.last().cloned().unwrap_or_default();
        let field_name = attrs
            .iter()
            .find(|(key, _)| key == "name")
            .map(|(_, value)| decode_entities(value))
            .unwrap_or_default();
        let attr = |key: &str| {
            attrs
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| decode_entities(value))
        };
        let has = |key: &str| attrs.iter().any(|(name, _)| name == key);
        if name == "textarea" && !field_name.is_empty() && fields.len() < MAX_FIELDS {
            let content_start = end + 1;
            let close = find_ascii_case_insensitive(html, content_start, "</textarea");
            let (value, next) = match close {
                Some(close) => (
                    &html[content_start..close],
                    tag_end(html, close)
                        .map(|(end, _)| end + 1)
                        .unwrap_or(html.len()),
                ),
                None => (&html[content_start..], html.len()),
            };
            fields.push(FormField {
                label: fallback_label(&field_name, label),
                kind: FormKind::Text,
                input_type: "textarea".into(),
                value: decode_entities(value),
                multiline: true,
                placeholder: attr("placeholder").unwrap_or_default(),
                required: has("required"),
                disabled: has("disabled"),
                ..FormField::unsupported(field_name.clone(), String::new(), "textarea".into())
            });
            cursor = next;
            continue;
        } else if name == "select" && !field_name.is_empty() && fields.len() < MAX_FIELDS {
            let content_end =
                find_ascii_case_insensitive(html, end + 1, "</select").unwrap_or(html.len());
            let mut options = Vec::new();
            let mut option_cursor = end + 1;
            while option_cursor < content_end && options.len() < MAX_OPTIONS {
                let Some(next) = find_option_tag(html, option_cursor, content_end) else {
                    break;
                };
                let Some((tag_close, tag_closing)) = tag_end(html, next) else {
                    break;
                };
                let raw = &html[next + 1..tag_close];
                let option_attrs = parse_attrs(raw);
                if !tag_closing
                    && raw_name(raw).eq_ignore_ascii_case("option")
                    && !option_attrs.iter().any(|(key, _)| key == "name")
                {
                    let text_start = tag_close + 1;
                    let text_end = find_ascii_case_insensitive(html, text_start, "</option")
                        .unwrap_or(content_end);
                    let text = flatten_text(&decode_entities(&html[text_start..text_end]));
                    let value = option_attrs
                        .iter()
                        .find(|(key, _)| key == "value")
                        .map(|(_, value)| decode_entities(value))
                        .unwrap_or_else(|| text.clone());
                    options.push(FormOption {
                        label: text,
                        value,
                        checked: option_attrs.iter().any(|(key, _)| key == "selected"),
                        disabled: option_attrs.iter().any(|(key, _)| key == "disabled"),
                    });
                    option_cursor = text_end + 1;
                    continue;
                }
                option_cursor = tag_close + 1;
            }
            if !has("multiple") && !options.iter().any(|option| option.checked) {
                if let Some(first) = options.iter_mut().find(|option| !option.disabled) {
                    first.checked = true;
                }
            }
            fields.push(FormField {
                name: field_name.clone(),
                label: fallback_label(&field_name, label),
                kind: FormKind::Choice,
                input_type: "select".into(),
                options,
                multiple: has("multiple"),
                required: has("required"),
                disabled: has("disabled"),
                ..FormField::unsupported(field_name.clone(), String::new(), "select".into())
            });
            cursor = content_end + "</select>".len().min(html.len() - content_end);
            continue;
        } else if name == "input" && !field_name.is_empty() {
            let input_type = attr("type")
                .unwrap_or_else(|| "text".into())
                .to_ascii_lowercase();
            let value = attr("value").unwrap_or_default();
            let label = fallback_label(&field_name, label);
            if matches!(input_type.as_str(), "radio" | "checkbox") {
                let multi = input_type == "checkbox";
                let option = FormOption {
                    label: if label.is_empty() {
                        value.clone()
                    } else {
                        label.clone()
                    },
                    value: if value.is_empty() { "on".into() } else { value },
                    checked: has("checked"),
                    disabled: has("disabled"),
                };
                if let Some(&index) = grouped.get(&field_name) {
                    if fields[index].multiple == multi && fields[index].options.len() < MAX_OPTIONS
                    {
                        fields[index].options.push(option);
                    }
                } else if fields.len() < MAX_FIELDS {
                    grouped.insert(field_name.clone(), fields.len());
                    fields.push(FormField {
                        name: field_name.clone(),
                        label,
                        kind: FormKind::Choice,
                        input_type,
                        options: vec![option],
                        multiple: multi,
                        ..FormField::unsupported(field_name.clone(), String::new(), String::new())
                    });
                }
            } else if matches!(input_type.as_str(), "button" | "submit" | "reset" | "image") {
                // 非表单值控件，与 Web 解析一致。
            } else if matches!(
                input_type.as_str(),
                "text" | "number" | "email" | "url" | "tel" | "search" | "hidden" | "range"
            ) && fields.len() < MAX_FIELDS
            {
                fields.push(FormField {
                    name: field_name.clone(),
                    label,
                    kind: FormKind::Text,
                    input_type: input_type.clone(),
                    value,
                    hidden: input_type == "hidden",
                    numeric: matches!(input_type.as_str(), "number" | "range"),
                    placeholder: attr("placeholder").unwrap_or_default(),
                    required: has("required"),
                    disabled: has("disabled"),
                    ..FormField::unsupported(field_name.clone(), String::new(), input_type)
                });
            } else if fields.len() < MAX_FIELDS {
                fields.push(FormField::unsupported(field_name, label, input_type));
            }
        }
        if matches!(
            name.as_str(),
            "div" | "p" | "section" | "fieldset" | "form" | "label"
        ) {
            depth += 1;
        }
        if depth > FORM_DEPTH_MAX {
            error = Some("表单嵌套深度超过上限，已忽略后续内容".into());
            break;
        }
        cursor = end + 1;
    }
    for field in &mut fields {
        if field.kind == FormKind::Choice
            && field.input_type != "select"
            && field.options.len() >= 2
            && !field.options.iter().any(|option| {
                option
                    .label
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("other")
            })
        {
            field.other = true;
        }
    }
    (fields, error)
}
fn label_text(_tag: &str, html: &str, open_end: usize) -> String {
    let close = find_ascii_case_insensitive(html, open_end + 1, "</label").unwrap_or(html.len());
    let mut text = String::new();
    let mut cursor = open_end + 1;
    while cursor < close {
        let Some(relative) = html[cursor..close].find('<') else {
            text.push_str(&html[cursor..close]);
            break;
        };
        let start = cursor + relative;
        text.push_str(&html[cursor..start]);
        let Some((end, _)) = tag_end(html, start) else {
            break;
        };
        let raw = &html[start + 1..end];
        if raw_name(raw).eq_ignore_ascii_case("br") {
            text.push(' ');
        }
        cursor = end + 1;
    }
    text
}
fn find_option_tag(html: &str, from: usize, end: usize) -> Option<usize> {
    let mut cursor = from;
    while cursor < end {
        let next = html[cursor..end].find('<').map(|index| cursor + index)?;
        let tag = &html[next + 1..end];
        let name = raw_name(tag);
        if name.eq_ignore_ascii_case("option") || name.eq_ignore_ascii_case("/option") {
            return Some(next);
        }
        cursor = next + 1;
    }
    None
}
fn raw_name(tag: &str) -> &str {
    let end = tag
        .as_bytes()
        .iter()
        .position(|c| c.is_ascii_whitespace() || *c == b'/' || *c == b'>')
        .unwrap_or(tag.len());
    &tag[..end]
}
fn fallback_label(name: &str, label: String) -> String {
    if label.trim().is_empty() {
        name.replace(['_', '-'], " ")
    } else {
        label
    }
}
fn flatten_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn find_ascii_case_insensitive(haystack: &str, from: usize, needle: &str) -> Option<usize> {
    haystack[from..]
        .to_ascii_lowercase()
        .find(&needle.to_ascii_lowercase())
        .map(|index| from + index)
}
fn tag_end(html: &str, start: usize) -> Option<(usize, bool)> {
    let bytes = html.as_bytes();
    let mut quote = None;
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' | b'"' if quote.is_none() => quote = Some(bytes[index]),
            value if quote == Some(value) => quote = None,
            b'>' if quote.is_none() => {
                return Some((index, html[start + 1..index].starts_with('/')))
            }
            _ => {}
        }
        index += 1;
    }
    None
}
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        let Some(end) = rest[1..].find(';').map(|index| index + 2) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end - 1];
        let mut scalar = None;
        if entity == "amp" {
            scalar = Some('&');
        } else if entity == "lt" {
            scalar = Some('<');
        } else if entity == "gt" {
            scalar = Some('>');
        } else if entity == "quot" {
            scalar = Some('"');
        } else if entity == "apos" {
            scalar = Some('\'');
        } else if entity == "nbsp" {
            scalar = Some('\u{a0}');
        } else if let Some(number) = entity.strip_prefix('#') {
            scalar = if let Some(hex) = number
                .strip_prefix('x')
                .or_else(|| number.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()
            } else {
                number.parse().ok()
            }
            .and_then(char::from_u32);
        }
        if let Some(scalar) = scalar {
            out.push(scalar);
        } else {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}
fn parse_attrs(tag: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = tag.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len()
            && (bytes[index].is_ascii_whitespace() || bytes[index] == b'<' || bytes[index] == b'>')
        {
            index += 1;
        }
        let start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric()
                || bytes[index] == b'-'
                || bytes[index] == b'_'
                || bytes[index] == b':')
        {
            index += 1;
        }
        if start == index {
            index += 1;
            continue;
        }
        let key = tag[start..index].to_ascii_lowercase();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let mut value = String::new();
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'\'' || bytes[index] == b'"') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                value = tag[value_start..index].to_string();
                if index < bytes.len() {
                    index += 1;
                }
            } else {
                let value_start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'>'
                {
                    index += 1;
                }
                value = tag[value_start..index].to_string();
            }
        }
        attrs.push((key, value));
    }
    attrs
}
fn form_submission_data(
    fields: &HashMap<&str, &FormField>,
    controls: &[(String, FormControl)],
    cx: &my_gpui_kit::App,
) -> serde_json::Map<String, serde_json::Value> {
    let mut data = serde_json::Map::new();
    for (name, control) in controls {
        let Some(field) = fields.get(name.as_str()) else {
            continue;
        };
        let value = match control {
            FormControl::Text(state) => form_text_value(field, &state.read(cx).value().to_string()),
            FormControl::Multiline(state) => {
                form_text_value(field, &state.read(cx).value().to_string())
            }
            FormControl::Hidden(value) => serde_json::Value::String(value.clone()),
            FormControl::Unsupported => continue,
            FormControl::Choice(state) => form_choice_value(field, state),
        };
        data.insert(name.clone(), value);
    }
    data
}
fn form_text_value(field: &FormField, text: &str) -> serde_json::Value {
    if field.numeric {
        text.parse::<serde_json::Number>()
            .ok()
            .map(serde_json::Value::Number)
            .unwrap_or_else(|| serde_json::Value::String(text.into()))
    } else {
        serde_json::Value::String(text.into())
    }
}
fn form_choice_value(field: &FormField, state: &FormChoiceState) -> serde_json::Value {
    let mut chosen: Vec<String> = if field.multiple {
        let mut indices = state.multi.borrow().iter().copied().collect::<Vec<_>>();
        indices.sort_unstable();
        indices
            .into_iter()
            .filter_map(|index| field.options.get(index))
            .map(|option| option.value.clone())
            .collect()
    } else {
        state
            .single
            .get()
            .checked_sub(1)
            .and_then(|index| field.options.get(index))
            .map(|option| vec![option.value.clone()])
            .unwrap_or_default()
    };
    let custom = state.custom.borrow().trim().to_string();
    if !custom.is_empty() {
        if field.multiple {
            if !chosen.contains(&custom) {
                chosen.push(custom.clone());
            }
        } else {
            chosen = vec![custom];
        }
    }
    if chosen.is_empty() {
        serde_json::Value::Null
    } else if field.multiple {
        serde_json::json!(chosen)
    } else {
        serde_json::Value::String(chosen.remove(0))
    }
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
    fn ask_input() -> serde_json::Value {
        serde_json::json!({"questions": [{"id": "one", "question": "方向？", "help": "选一个", "options": [{"label": "左"}, "右"]}, {"id": "two", "question": "功能？", "multi": true, "options": ["A", "B"]}]})
    }
    #[test]
    fn cancellation_payloads_match_every_contract() {
        for method in ["confirm", "select", "input", "editor", "ask", "form"] {
            assert_eq!(approval_cancel_fields(method)["cancelled"], true);
        }
        assert_eq!(approval_cancel_fields("confirm")["confirmed"], false);
        assert!(approval_cancel_fields("select").get("value").is_none());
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
        assert_eq!(questions[1].options, ["A", "B"]);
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
        assert_eq!(questions[0].options, ["A", "B"]);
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
}

fn approval_input_secret(request: &serde_json::Value) -> bool {
    request.get("secret").and_then(|value| value.as_bool()) == Some(true)
}

fn choice_menu(
    id: &'static str,
    _default: &'static str,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    selected: String,
    choices: &'static [&'static str],
    event: fn(&'static str) -> UiEvent,
    cx: &my_gpui_kit::App,
) -> impl IntoElement {
    let selected_label = selected.clone();
    let weak = weak.clone();
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let mut menu = my_gpui_kit::MyDropdown::new(id, selected)
        .width(px(110.0))
        .trigger(
            div()
                .h(px(26.0))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_base)
                .bg(p.bg_elevated)
                .text_sm()
                .child(selected_label)
                .child(my_gpui_kit::MyIcon::new("ChevronDown").size(px(12.0))),
        );
    for choice in choices {
        let callback = event;
        let weak_inner = weak.clone();
        menu = menu.item(
            my_gpui_kit::MyDropdownItem::new(*choice)
                .on_click(move |_, cx| emit_to(weak_inner.clone(), callback(choice), cx)),
        );
    }
    menu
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
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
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
            .child(MyIcon::new(icon).size(px(14.0)))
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

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::test::TestWindowExt as _;
    use my_gpui_kit::AnyWindowHandle;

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

    fn ask_test_status() -> StatusSnapshot {
        StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: None,
            install_state: crate::InstallState::Missing,
            data_dir: std::path::PathBuf::from("data"),
            log_dir: std::path::PathBuf::from("logs"),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        }
    }

    fn ask_test_workbench(
        cx: &mut my_gpui_kit::TestAppContext,
    ) -> (
        my_gpui_kit::Entity<Workbench>,
        AnyWindowHandle,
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
        let window: AnyWindowHandle = cx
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
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-composer").is_none());
            assert!(window.try_find("session-composer").is_some());
        })
        .unwrap();
        let (active, input, welcome_draft) = cx.update(|cx| {
            let workbench = entity.read(cx);
            let input = workbench.composer.as_ref().unwrap();
            (
                workbench.active_id.clone(),
                input.read(cx).value().to_string(),
                workbench.drafts.get("welcome:F:/demo").cloned(),
            )
        });
        assert!(active.is_some());
        assert_eq!(input, "你好");
        assert_eq!(welcome_draft.as_deref(), Some("你好"));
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
        workbench.draft_goal = Some("old".into());
        workbench.max_cost = Some(3.0);
        workbench.active_cwd = Some("F:/demo".into());
        workbench.begin_goal_edit();
        workbench.draft_goal = Some("changed".into());
        workbench.max_cost = Some(8.0);
        workbench.cancel_goal_edit();
        assert_eq!(workbench.draft_goal.as_deref(), Some("old"));
        assert_eq!(workbench.max_cost, Some(3.0));
        workbench.begin_goal_edit();
        workbench.commit_goal(Some("new".into()), Some(0.0));
        assert_eq!(workbench.draft_goal.as_deref(), Some("new"));
        assert_eq!(workbench.max_cost, None);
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
}
