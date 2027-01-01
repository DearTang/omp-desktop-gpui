use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::ext::Draggable;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AppContext as _, Context, Entity, Image, ImageFormat,
    InteractiveElement as _, IntoElement, MyButton, MyIcon, MyIconButton,
    MyMenuItem, MyPopover, ObjectFit, ParentElement as _, Render, Role, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, TestSupportExt as _, Window,
};
use omp_core::sidebar_state::{LabelColor, ProjectMeta, ProjectsState, SidebarViewMode};

use crate::compact_menu::CompactMenu;
use crate::sidebar_actions::{extra_dirs_blocked, RecycleKind};
use crate::sidebar_model::{path_label, project_type_label, Filter, SidebarModel};
use crate::workbench::Workbench;

/// 侧栏左上角的应用图标：与 exe/托盘图标同源的 512px PNG，进程内只解码一次。
fn app_icon_image() -> &'static std::sync::Arc<Image> {
    static ICON: std::sync::LazyLock<std::sync::Arc<Image>> = std::sync::LazyLock::new(|| {
        std::sync::Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../icons/icon.png").to_vec(),
        ))
    });
    &ICON
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Project,
    Time,
    Tag,
}
impl From<SidebarViewMode> for View {
    fn from(value: SidebarViewMode) -> Self {
        match value {
            SidebarViewMode::Project => Self::Project,
            SidebarViewMode::Time => Self::Time,
            SidebarViewMode::Tag => Self::Tag,
        }
    }
}
impl View {
    fn mode(self) -> SidebarViewMode {
        match self {
            Self::Project => SidebarViewMode::Project,
            Self::Time => SidebarViewMode::Time,
            Self::Tag => SidebarViewMode::Tag,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Panel {
    None,
    Recycle,
    Flows,
    Schedules,
    Help,
    Project(String),
    Prompt(String),
    Sync(String),
    Worktree(String),
    Remote,
}
#[derive(Clone, Debug)]
enum ConfirmKind {
    Archive(Vec<String>),
    Delete(Vec<String>),
    RemoveProject(String),
    ArchiveProject(String),
    RemoveSchedule(String),
    RemoveIdleTask(String),
    RemoveWorktree {
        workspace: String,
        worktree: crate::project_ops::WorktreeInfo,
    },
    RepathProject {
        old: String,
        new: String,
    },
    ReleaseIdle,
}
#[derive(Clone, Debug)]
enum PickTarget {
    RepathProject(String),
    ExtraDir(String),
}
thread_local! {
    static SIDEBAR_VIEW: std::cell::RefCell<Option<my_gpui_kit::WeakEntity<SidebarView>>> =
        const { std::cell::RefCell::new(None) };
}
pub fn open_sidebar_panel(panel: Panel, cx: &mut my_gpui_kit::App) {
    let entity = SIDEBAR_VIEW.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|weak| weak.upgrade())
    });
    if let Some(entity) = entity {
        entity.update(cx, |view, cx| view.open_panel(panel, cx));
    }
}
struct Confirm {
    kind: ConfirmKind,
    title: String,
    message: String,
}
struct InputDialog {
    title: String,
    value: String,
    target: InputTarget,
}
#[derive(Clone)]
enum InputTarget {
    NewSession,
    NewProject,
    RenameSession(String),
    ProjectPrompt(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum ScheduleEditorTarget {
    New,
    Edit(String),
}
const SCHEDULE_CRON_PRESETS: [(&str, &str); 7] = [
    ("daily", "每天"),
    ("weekdays", "工作日"),
    ("weekly", "每周"),
    ("monthly", "每月"),
    ("hourly", "每小时"),
    ("every_n", "间隔分钟"),
    ("custom", "自定义"),
];
const SCHEDULE_MODES: [(&str, &str); 4] = [
    ("规划", "规划"),
    ("确认", "确认"),
    ("编辑", "编辑"),
    ("完全", "完全"),
];
const SCHEDULE_WEEKDAYS: [(&str, &str); 7] = [
    ("1", "周一"),
    ("2", "周二"),
    ("3", "周三"),
    ("4", "周四"),
    ("5", "周五"),
    ("6", "周六"),
    ("7", "周日"),
];
#[derive(Clone, Debug)]
struct ScheduleDraft {
    target: ScheduleEditorTarget,
    name: String,
    cwd: String,
    cron: String,
    cron_preset: usize,
    cron_time: String,
    cron_weekday: String,
    cron_month_day: String,
    cron_every_n: String,
    cron_minute: String,
    prompt: String,
    model: String,
    thinking: String,
    mode: String,
    attachments: Vec<String>,
    enabled: bool,
}
impl ScheduleDraft {
    /// 把 cron 预设与对应输入换算成 5 字段表达式；自定义档直接用原表达式。
    fn effective_cron(&self) -> Result<String, String> {
        let (hour, minute) = match self.cron_preset {
            0 | 1 | 2 | 3 => {
                let (hour, minute) = self
                    .cron_time
                    .trim()
                    .split_once(':')
                    .ok_or_else(|| "时间格式应为 HH:mm".to_string())?;
                let hour: u32 = hour.trim().parse().map_err(|_| "时间格式应为 HH:mm")?;
                let minute: u32 = minute.trim().parse().map_err(|_| "时间格式应为 HH:mm")?;
                if hour > 23 || minute > 59 {
                    return Err("时间超出范围（00:00–23:59）".into());
                }
                (hour, minute)
            }
            _ => (0, 0),
        };
        let expression = match self.cron_preset {
            0 => format!("{minute} {hour} * * *"),
            1 => format!("{minute} {hour} * * 1-5"),
            2 => {
                let weekday: u32 = self
                    .cron_weekday
                    .trim()
                    .parse()
                    .map_err(|_| "星期取值应为 1–7".to_string())?;
                if !(1..=7).contains(&weekday) {
                    return Err("星期取值应为 1–7".into());
                }
                format!("{minute} {hour} * * {weekday}")
            }
            3 => {
                let day: u32 = self
                    .cron_month_day
                    .trim()
                    .parse()
                    .map_err(|_| "日期取值应为 1–31".to_string())?;
                if !(1..=31).contains(&day) {
                    return Err("日期取值应为 1–31".into());
                }
                format!("{minute} {hour} {day} * *")
            }
            4 => {
                let minute: u32 = self
                    .cron_minute
                    .trim()
                    .parse()
                    .map_err(|_| "分钟取值应为 0–59".to_string())?;
                if minute > 59 {
                    return Err("分钟取值应为 0–59".into());
                }
                format!("{minute} * * * *")
            }
            5 => {
                let step: u32 = self
                    .cron_every_n
                    .trim()
                    .parse()
                    .map_err(|_| "间隔取值应为 1–59".to_string())?;
                if !(1..=59).contains(&step) {
                    return Err("间隔取值应为 1–59".into());
                }
                format!("*/{step} * * * *")
            }
            _ => self.cron.trim().to_string(),
        };
        if expression.trim().is_empty() {
            return Err("cron 表达式不能为空".into());
        }
        Ok(expression)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum TaskTab {
    #[default]
    Schedules,
    Idle,
}

#[derive(Default)]
struct ManagementPanels {
    schedules: Option<crate::management::SchedulesState>,
    task_tab: TaskTab,
    idle_page: usize,
    idle_history: bool,
    idle_history_page: usize,
    idle_result_for: Option<String>,
    flows: Option<crate::management::FlowLibraryState>,
    error: Option<String>,
    notice: Option<String>,
    loading: bool,
    editor_pending: bool,
    editor: Option<ScheduleDraft>,
    history_for: Option<String>,
    optimizing: bool,
    model_query: String,
    model_picker_active: Option<String>,
    model_search: Option<Entity<my_gpui_kit::component::input::InputState>>,
    inputs: Vec<Entity<my_gpui_kit::component::input::InputState>>,
    prompt: Option<Entity<my_gpui_kit::component::input::TextareaState>>,
    input_subscriptions: Vec<my_gpui_kit::Subscription>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SessionRunState {
    Running,
    Done,
    Failed,
    Stopped,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UsageDim {
    Kinds,
    Models,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum UsageTheme {
    Classic,
    Compact,
}
#[derive(Clone)]
struct ProjectDrag(String);
#[derive(Clone)]
struct TagProjectDrag {
    tag: String,
    project: String,
}

pub struct SidebarView {
    pub workbench: Entity<Workbench>,
    pub settings: Entity<crate::settings::state::SettingsState>,
    _settings_subscription: Option<my_gpui_kit::Subscription>,
    pub model: SidebarModel,
    pub view: View,
    pub filter: Filter,
    pub error: Option<String>,
    pub panel: Panel,
    pub confirm: Option<Confirm>,
    pub input_dialog: Option<InputDialog>,
    pub expanded: HashSet<String>,
    pub batch: bool,
    pub selected: HashSet<String>,
    pub usage_open: bool,
    pub usage_hide_details: bool,
    pub usage_dim: UsageDim,
    pub usage_theme: UsageTheme,
    pub usage: Option<omp_core::usage::UsageStats>,
    pub usage_error: Option<String>,
    usage_loading: bool,
    last_usage: Instant,
    pub notice: Option<String>,
    pub search_input: Option<Entity<my_gpui_kit::component::input::InputState>>,
    pub name_input: Option<Entity<my_gpui_kit::component::input::InputState>>,
    project_kind: String,
    project_tags: Vec<String>,
    project_extra_dirs: Vec<String>,
    pending_pick: Option<PickTarget>,
    worktrees: Vec<crate::project_ops::WorktreeInfo>,
    worktree_error: Option<String>,
    worktree_cwd: Option<String>,
    pub expert_teams: Vec<omp_core::expert_teams::ExpertTeam>,
    pub tags_input: Option<Entity<my_gpui_kit::component::input::InputState>>,
    pub dialog_input: Option<Entity<my_gpui_kit::component::input::TextareaState>>,
    pub pending_project: Option<String>,
    pub pending_usage: bool,
    pub pending_input_reset: bool,
    pub usage_receiver:
        Option<std::sync::mpsc::Receiver<Result<omp_core::usage::UsageStats, String>>>,
    sync: SyncPanelState,
    sync_receiver: Option<std::sync::mpsc::Receiver<Result<SyncResponse, String>>>,
    sync_busy: bool,
    search_subscription: Option<my_gpui_kit::Subscription>,
    recycle_kind: RecycleKind,
    recycle_project: Option<String>,
    recycle_query: String,
    recycle_search_input: Option<Entity<my_gpui_kit::component::input::InputState>>,
    recycle_search_subscription: Option<my_gpui_kit::Subscription>,
    management: ManagementPanels,
    perf: Option<omp_core::perf::PerfSnapshot>,
    perf_receiver: Option<std::sync::mpsc::Receiver<omp_core::perf::PerfSnapshot>>,
    last_perf: Instant,
    context_menu: Option<(String, f32, f32)>,
    context_menu_seq: u64,
    batch_scope: Option<String>,
    /// 侧栏列表滚动句柄：定位当前会话时用它滚到目标行。
    list_scroll: ScrollHandle,
    /// 刚定位到的会话（1.4 秒脉冲高亮，对标 Tauri 的 `.is-located`）。
    located: Option<String>,
    located_at: Option<Instant>,
    /// 下一帧要把列表滚到哪条会话。
    pending_scroll: Option<String>,
}
struct SyncPanelState {
    status: Option<omp_core::session_sync::SyncStatus>,
    hosts: Vec<omp_core::remote_host::RemoteHost>,
    sessions: Vec<omp_core::session_sync::SessionPackMeta>,
    local_id: Option<String>,
    remote_id: Option<String>,
    error: Option<String>,
}
enum SyncRequest {
    Refresh,
    Push {
        file: String,
        cwd: String,
    },
    Pull {
        meta: omp_core::session_sync::SessionPackMeta,
        cwd: String,
    },
}
enum SyncResponse {
    Sessions(Vec<omp_core::session_sync::SessionPackMeta>),
    Pushed(omp_core::session_sync::SessionPackMeta),
    Pulled(omp_core::session_sync::UnpackedSession),
}

impl SidebarView {
    pub fn new(
        workbench: Entity<Workbench>,
        settings: Entity<crate::settings::state::SettingsState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let t_new = std::time::Instant::now();
        let weak = cx.weak_entity();
        SIDEBAR_VIEW.with(|cell| *cell.borrow_mut() = Some(weak));
        let dirs = workbench.read(cx).dirs.clone();
        let values = settings.read(cx).values.clone();
        let (mut model, error) = match ProjectsState::load(&dirs) {
            Ok(state) => (
                SidebarModel::from_state(state, workbench.read(cx).sessions.clone()),
                None,
            ),
            Err(error) => (SidebarModel::default(), Some(error)),
        };
        model.refresh_filters(&dirs);
        let view = View::from(model.state.sidebar_view);
        let subscription = cx.subscribe(
            &settings,
            |this: &mut Self,
             _,
             event: &crate::settings::state::SettingsEvent,
             cx: &mut Context<Self>| {
                if let crate::settings::state::SettingsEvent::RunAutoSwitch(id) = event {
                    this.workbench.update(cx, |workbench, _| {
                        workbench
                            .actor
                            .send(crate::session_actor::Command::RunAutoSwitch(id.clone()));
                    });
                }
                this.usage_open = this.settings.read(cx).values.usage_visible;
                this.usage_hide_details = this.settings.read(cx).values.usage_hide_details;
                this.usage_theme = if this.settings.read(cx).values.usage_theme == "compact" {
                    UsageTheme::Compact
                } else {
                    UsageTheme::Classic
                };
                let (enabled, minutes) = {
                    let settings = this.settings.read(cx);
                    (
                        settings.values.ask_timeout_enabled,
                        settings.values.ask_timeout_minutes,
                    )
                };
                let (mode, smart_plan, fast_mode_feature) = {
                    let settings = this.settings.read(cx);
                    (
                        settings.values.chat_mode.clone(),
                        settings.values.smart_plan_enabled,
                        settings.values.fast_mode_feature_enabled,
                    )
                };
                let (reliability, autoswitch) = {
                    let settings = this.settings.read(cx);
                    (
                        settings.values.reliability.clone(),
                        settings.autoswitch.clone(),
                    )
                };
                let workspace = this
                    .workbench
                    .read(cx)
                    .active_cwd
                    .clone()
                    .unwrap_or_default();
                this.workbench.update(cx, |workbench, cx| {
                    workbench.sync_ask_timeout_settings(enabled, minutes);
                    workbench.sync_default_settings(mode, smart_plan, fast_mode_feature);
                    workbench
                        .actor
                        .send(crate::session_actor::Command::SyncReliability {
                            settings: reliability,
                            autoswitch,
                        });
                    cx.notify();
                });
                this.settings
                    .update(cx, |settings, cx| settings.set_workspace(workspace, cx));
                let dirs = this.workbench.read(cx).dirs.clone();
                match ProjectsState::load(&dirs) {
                    Ok(state) => {
                        this.model.state = state;
                        this.model.refresh_filters(&dirs);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            },
        );
        let _ = crate::management::reap_interrupted_runs(&dirs);
        log::info!("启动计时：SidebarView::new {}ms", t_new.elapsed().as_millis());
        Self {
            workbench,
            settings,
            _settings_subscription: Some(subscription),
            model,
            view,
            filter: Filter::All,
            error,
            panel: Panel::None,
            confirm: None,
            input_dialog: None,
            expanded: HashSet::new(),
            batch: false,
            selected: HashSet::new(),
            usage_open: values.usage_visible,
            usage_hide_details: values.usage_hide_details,
            usage_dim: UsageDim::Models,
            usage_theme: if values.usage_theme == "compact" {
                UsageTheme::Compact
            } else {
                UsageTheme::Classic
            },
            usage: None,
            usage_error: None,
            usage_loading: false,
            last_usage: Instant::now() - Duration::from_secs(30),
            notice: None,
            search_input: None,
            name_input: None,
            project_kind: "dev".into(),
            project_tags: Vec::new(),
            project_extra_dirs: Vec::new(),
            pending_pick: None,
            worktrees: Vec::new(),
            worktree_error: None,
            worktree_cwd: None,
            expert_teams: Vec::new(),
            tags_input: None,
            dialog_input: None,
            pending_project: None,
            pending_usage: false,
            pending_input_reset: false,
            usage_receiver: None,
            search_subscription: None,
            recycle_kind: RecycleKind::All,
            recycle_project: None,
            recycle_query: String::new(),
            recycle_search_input: None,
            recycle_search_subscription: None,
            management: ManagementPanels::default(),
            perf: None,
            perf_receiver: None,
            last_perf: Instant::now() - Duration::from_secs(30),
            context_menu: None,
            context_menu_seq: 0,
            batch_scope: None,
            list_scroll: ScrollHandle::new(),
            located: None,
            located_at: None,
            pending_scroll: None,
            sync: SyncPanelState {
                status: None,
                hosts: Vec::new(),
                sessions: Vec::new(),
                local_id: None,
                remote_id: None,
                error: None,
            },
            sync_receiver: None,
            sync_busy: false,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (dirs, active_cwd) = {
            let workbench = self.workbench.read(cx);
            (workbench.dirs.clone(), workbench.active_cwd.clone())
        };
        if let Err(error) = self.model.state.save(&dirs) {
            self.error = Some(error);
        } else {
            crate::app_ui_actions::sync_cross_session_config_from_dirs(&dirs, active_cwd.as_deref());
        }
        cx.notify();
    }

    fn sync_usage(&mut self, cx: &mut Context<Self>) {
        let visible = self.usage_open;
        let theme = match self.usage_theme {
            UsageTheme::Classic => "classic",
            UsageTheme::Compact => "compact",
        };
        self.settings
            .update(cx, |settings, cx| settings.sync_usage(visible, theme, cx));
    }

    fn status(&self, id: &str, cx: &Context<Self>) -> (bool, bool) {
        let wb = self.workbench.read(cx);
        (
            wb.running.get(id).copied().unwrap_or(false),
            wb.is_abnormal_session(id),
        )
    }

    fn run_state(&self, id: &str, cx: &Context<Self>) -> SessionRunState {
        let wb = self.workbench.read(cx);
        if wb.running.get(id).copied().unwrap_or(false) {
            SessionRunState::Running
        } else if wb.is_abnormal_session(id) {
            SessionRunState::Failed
        } else if wb.alive.contains(id)
            && wb.transcripts.get(id).is_some_and(|transcript| {
                transcript
                    .messages
                    .iter()
                    .any(|message| message.role == "assistant")
            })
        {
            // 绿/黄点只属于存活会话；停止后进程已退，不能再留点。
            SessionRunState::Done
        } else {
            SessionRunState::Stopped
        }
    }

    fn visible_tasks(
        &self,
        group: &crate::sidebar_model::ProjectGroup,
        cx: &Context<Self>,
    ) -> Vec<omp_core::catalog::SessionMeta> {
        let mut tasks: Vec<_> = group
            .tasks
            .iter()
            .filter(|task| {
                self.model.search.trim().is_empty()
                    || format!(
                        "{} {} {}",
                        self.model.session_title(task),
                        task.cwd,
                        task.model
                    )
                    .to_lowercase()
                    .contains(&self.model.search.trim().to_lowercase())
            })
            .filter(|task| match self.filter {
                Filter::All => true,
                Filter::Busy => self.status(&task.id, cx).0,
                Filter::Idle => {
                    let (running, failed) = self.status(&task.id, cx);
                    !running && !failed
                }
                Filter::Failed => self.status(&task.id, cx).1,
            })
            .cloned()
            .collect();
        tasks.sort_by(|a, b| {
            self.model
                .state
                .pinned_sessions
                .get(&b.id)
                .copied()
                .unwrap_or(false)
                .cmp(
                    &self
                        .model
                        .state
                        .pinned_sessions
                        .get(&a.id)
                        .copied()
                        .unwrap_or(false),
                )
                .then_with(|| b.modified.total_cmp(&a.modified))
        });
        tasks
    }

    fn open_session(&mut self, task: &omp_core::catalog::SessionMeta, cx: &mut Context<Self>) {
        self.workbench
            .update(cx, |wb, cx| wb.open_session(task, cx));
        // 侧栏不观察 workbench，需主动重绘，否则高亮要等下一次 tick 才切换。
        cx.notify();
    }

    /// 关闭定时任务弹窗时清掉编辑草稿、执行记录视图与输入订阅，下次打开回到列表态。
    fn reset_schedule_panels_if_closed(&mut self) {
        if matches!(self.panel, Panel::Schedules) {
            return;
        }
        self.management.editor = None;
        self.management.history_for = None;
        self.management.task_tab = TaskTab::Schedules;
        self.management.idle_page = 0;
        self.management.idle_history = false;
        self.management.idle_history_page = 0;
        self.management.idle_result_for = None;
        self.management.optimizing = false;
        self.management.model_query.clear();
        self.management.model_picker_active = None;
        self.management.model_search = None;
        self.management.input_subscriptions.clear();
        self.management.inputs.clear();
        self.management.prompt = None;
    }

    fn refresh_worktrees(&mut self, cwd: String, cx: &Context<Self>) {
        self.worktree_cwd = Some(cwd.clone());
        match crate::project_ops::list_worktrees(&cwd) {
            Ok(mut worktrees) => {
                let sessions = self.model.sessions.clone();
                let wb = self.workbench.read(cx);
                for worktree in &mut worktrees {
                    let path = omp_core::worktree_owners::normalize_owner_path(
                        &worktree.path.to_string_lossy(),
                    );
                    worktree.session_count = Some(
                        sessions
                            .iter()
                            .filter(|task| {
                                omp_core::worktree_owners::normalize_owner_path(&task.cwd) == path
                                    && wb.is_session_live(&task.id)
                            })
                            .count() as i64,
                    );
                }
                self.worktrees = worktrees;
                self.worktree_error = None;
            }
            Err(error) => {
                self.worktrees.clear();
                self.worktree_error = Some(error);
            }
        }
    }

    fn live_worktree_sessions(&self, path: &std::path::Path, cx: &Context<Self>) -> usize {
        let normalized = omp_core::worktree_owners::normalize_owner_path(&path.to_string_lossy());
        let wb = self.workbench.read(cx);
        self.model
            .sessions
            .iter()
            .filter(|task| {
                omp_core::worktree_owners::normalize_owner_path(&task.cwd) == normalized
                    && wb.is_session_live(&task.id)
            })
            .count()
    }

    fn task_belongs_to_project(&self, task_cwd: &str, project: &str) -> bool {
        let owner = self.model.owner_path(task_cwd);
        omp_core::worktree_owners::normalize_owner_path(&owner)
            == omp_core::worktree_owners::normalize_owner_path(project)
    }

    fn worktree_panel(
        &mut self,
        cwd: String,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let refresh = MyButton::new("worktree-refresh")
            .label("刷新")
            .small()
            .on_click({
                let weak = weak.clone();
                move |_, cx| weak_emit(&weak, SidebarEvent::WorktreeRefresh, cx)
            });
        let mut body = div()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .child("工作树"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .truncate()
                                    .child(cwd.clone()),
                            ),
                    )
                    .child(refresh),
            );
        if let Some(error) = self.worktree_error.clone() {
            body = body.child(
                div()
                    .id("worktree-error")
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error),
            );
        } else if self.worktrees.is_empty() {
            body = body.child(
                div()
                    .id("worktree-empty")
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("当前目录没有可列出的工作树"),
            );
        }
        let rows: Vec<my_gpui_kit::AnyElement> = self
            .worktrees
            .iter()
            .enumerate()
            .map(|(index, worktree)| {
                let badges = crate::sidebar_actions::worktree_badges(worktree);
                let head: String = worktree.head.chars().take(12).collect();
                let path = worktree.path.to_string_lossy().to_string();
                let badge_elements: Vec<my_gpui_kit::AnyElement> = badges
                    .iter()
                    .map(|badge| {
                        let tone = match badge.as_str() {
                            "有未提交修改" | "锁定" => my_gpui_kit::MyTone::Danger,
                            "主检出" => my_gpui_kit::MyTone::Info,
                            "可清理" => my_gpui_kit::MyTone::Success,
                            _ => my_gpui_kit::MyTone::Neutral,
                        };
                        my_gpui_kit::MyBadge::new()
                            .label(badge.clone())
                            .tone(tone)
                            .into_any_element()
                    })
                    .collect();
                let reveal = MyButton::new(format!("worktree-reveal-{index}"))
                    .label("打开目录")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::WorktreeReveal(index), cx)
                    });
                let enter = MyButton::new(format!("worktree-enter-{index}"))
                    .label("进入会话")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::WorktreeEnter(index), cx)
                    });
                let remove = MyButton::new(format!("worktree-remove-{index}"))
                    .label("移除")
                    .small()
                    .danger()
                    .disabled(worktree.is_main || !worktree.managed)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::WorktreeRemove(index), cx)
                    });
                div()
                    .id(format!("worktree-row-{index}"))
                    .test_support()
                    .p_2()
                    .border_1()
                    .border_color(p.border_subtle)
                    .rounded(px(8.0))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(path),
                            )
                            .children(badge_elements),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!("HEAD {head}")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(reveal)
                            .child(enter)
                            .child(remove),
                    )
                    .into_any_element()
            })
            .collect();
        body = body.children(rows);
        if self
            .worktrees
            .iter()
            .any(|worktree| !worktree.is_main && !worktree.managed)
        {
            body = body.child(
                div()
                    .id("worktree-unmanaged-hint")
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("只有 ~/.omp/wt 下的工作树可以在这里移除；其他路径属于你在别处创建的检出，仅作展示。"),
            );
        }
        body.into_any_element()
    }

    /// 「使用统计」入口：刷新侧栏用量并跳到设置的用量页（omp desktop 行为）。
    pub fn open_usage_page(&mut self, cx: &mut Context<Self>) {
        self.on_event(SidebarEvent::OpenUsagePage, cx);
    }

    pub fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if matches!(panel, Panel::Flows) {
            self.workbench.update(cx, |wb, cx| {
                wb.flow_open = true;
                cx.notify();
            });
            self.panel = Panel::None;
            self.reset_schedule_panels_if_closed();
            cx.notify();
            return;
        }
        self.panel = panel;
        self.reset_schedule_panels_if_closed();
        if let Panel::Worktree(cwd) = &self.panel {
            let cwd = cwd.clone();
            self.refresh_worktrees(cwd, cx);
        }
        if matches!(self.panel, Panel::Sync(_)) {
            self.refresh_sync(cx);
        }
        if let Panel::Prompt(cwd) = &self.panel {
            let cwd = cwd.clone();
            self.settings.update(cx, |settings, cx| {
                settings.jump_to_field("model.prompts.prompts".into(), cx);
                settings.set_workspace(cwd, cx);
            });
        }
        if matches!(self.panel, Panel::Schedules | Panel::Flows) {
            self.load_management(cx);
        }
        cx.notify();
    }

    fn new_session(&mut self, cx: &mut Context<Self>) {
        self.pending_input_reset = true;
        let cwd = self
            .model
            .state
            .projects
            .iter()
            .find(|(_, meta)| meta.remote.is_none() && meta.archived_at.is_none())
            .map(|(path, _)| path.clone());
        if let Some(cwd) = cwd {
            if let Some(meta) = self.model.state.projects.get_mut(&cwd) {
                meta.archived_at = None;
            }
            self.save(cx);
            self.workbench
                .update(cx, |wb, cx| wb.show_welcome(Some(cwd), cx));
        } else {
            self.input_dialog = Some(InputDialog {
                title: "新建项目与会话".into(),
                value: String::new(),
                target: InputTarget::NewProject,
            });
        }

        self.pending_input_reset = true;
        cx.notify();
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.batch_scope = None;
        let dirs = self.workbench.read(cx).dirs.clone();
        let result = self.model.set_view(&dirs, view.mode());
        self.persist_model(result, cx);
    }

    fn is_group_collapsed(&self, cwd: &str) -> bool {
        self.model
            .state
            .collapsed_groups
            .get(cwd)
            .copied()
            .unwrap_or(false)
    }

    /// 当前视图下是否已全部收起（决定「全部收起 / 全部展开」按钮的图标与语义）。
    pub fn fold_all_collapsed(&self) -> bool {
        match self.view {
            View::Project => {
                let groups = self.model.groups();
                !groups.is_empty()
                    && groups
                        .iter()
                        .all(|group| self.is_group_collapsed(&group.cwd))
            }
            View::Tag => {
                let tags = self.model.tag_groups();
                !tags.is_empty()
                    && tags.iter().all(|group| {
                        self.model
                            .state
                            .collapsed_tags
                            .get(&group.tag)
                            .copied()
                            .unwrap_or(false)
                    })
            }
            View::Time => false,
        }
    }

    /// 全部收起 / 全部展开：按视图作用于项目分组或标签分组（标签视图两层一起收放）。
    fn toggle_fold_all(&mut self, cx: &mut Context<Self>) {
        let collapse = !self.fold_all_collapsed();
        let (cwds, tags) = match self.view {
            View::Project => (
                self.model
                    .groups()
                    .into_iter()
                    .map(|group| group.cwd)
                    .collect::<Vec<_>>(),
                Vec::new(),
            ),
            View::Tag => {
                let groups = self.model.tag_groups();
                let mut cwds = Vec::new();
                let mut tags = Vec::new();
                for group in groups {
                    tags.push(group.tag);
                    cwds.extend(group.projects.into_iter().map(|item| item.cwd));
                }
                (cwds, tags)
            }
            View::Time => return,
        };
        if cwds.is_empty() && tags.is_empty() {
            return;
        }
        for cwd in &cwds {
            self.model
                .state
                .collapsed_groups
                .insert(cwd.clone(), collapse);
        }
        for tag in &tags {
            self.model
                .state
                .collapsed_tags
                .insert(tag.clone(), collapse);
        }
        if collapse {
            for cwd in &cwds {
                self.expanded.remove(cwd);
            }
        }
        self.save(cx);
    }

    /// 定位当前会话：展开所属分组（及「显示更多」/ 标签组）并滚到那一行，1.4 秒脉冲高亮。
    fn locate_active(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.workbench.read(cx).active_id.clone() else {
            self.notice = Some("当前没有活动会话".into());
            cx.notify();
            return;
        };
        let Some(target_group) = self
            .model
            .groups()
            .into_iter()
            .find(|group| group.tasks.iter().any(|task| task.id == target))
        else {
            self.notice = Some("当前会话不在侧栏列表中（可能已归档或尚未落盘）".into());
            cx.notify();
            return;
        };
        match self.view {
            View::Time => {
                let index = self
                    .model
                    .time_entries()
                    .iter()
                    .position(|(_, task)| task.id == target);
                if index.is_some_and(|index| index >= 30) {
                    self.expanded.insert("time".into());
                }
            }
            View::Tag => {
                let tags: Vec<String> = self
                    .model
                    .tag_groups()
                    .into_iter()
                    .filter(|group| {
                        group
                            .projects
                            .iter()
                            .any(|item| item.cwd == target_group.cwd)
                    })
                    .map(|group| group.tag)
                    .collect();
                for tag in tags {
                    self.model.state.collapsed_tags.insert(tag, false);
                }
                self.model
                    .state
                    .collapsed_groups
                    .insert(target_group.cwd.clone(), false);
                self.expanded.insert(target_group.cwd.clone());
            }
            View::Project => {
                self.model
                    .state
                    .collapsed_groups
                    .insert(target_group.cwd.clone(), false);
                if target_group.tasks.len() > 6 {
                    self.expanded.insert(target_group.cwd.clone());
                }
            }
        }
        self.pending_scroll = Some(target.clone());
        self.located = Some(target);
        self.located_at = Some(Instant::now());
        self.save(cx);
        cx.notify();
        let entity = cx.entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1400))
                .await;
            entity.update(cx, |this, cx| {
                this.located = None;
                this.located_at = None;
                cx.notify();
            })
        })
        .detach();
    }

    fn edit_project(&mut self, cwd: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.model.project_name(&cwd);
        let meta = self.model.state.projects.get(&cwd);
        let kind = meta
            .map(|meta| meta.business_type().to_string())
            .unwrap_or_else(|| "dev".into());
        let project_tags = meta.map(|meta| meta.normalized_tags()).unwrap_or_default();
        let extra_dirs = meta
            .map(|meta| meta.normalized_extra_dirs())
            .unwrap_or_default();
        let name_input: Entity<my_gpui_kit::component::input::InputState> =
            window.use_keyed_state("project-name-input", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            });
        let tags_input: Entity<my_gpui_kit::component::input::InputState> =
            window.use_keyed_state("project-tags-input", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            });
        name_input.update(cx, |input, cx| input.set_value(name, window, cx));
        tags_input.update(cx, |input, cx| input.set_value("", window, cx));
        self.name_input = Some(name_input);
        self.tags_input = Some(tags_input);
        self.project_kind = kind;
        self.project_tags = project_tags;
        self.project_extra_dirs = extra_dirs;
        self.pending_pick = None;
        let dirs = self.workbench.read(cx).dirs.clone();
        self.expert_teams = omp_core::expert_teams::list_expert_teams(&dirs, Some(&cwd));
        self.panel = Panel::Project(cwd);
        cx.notify();
    }

    fn save_project(&mut self, cwd: String, cx: &mut Context<Self>) {
        let read = |input: &Option<Entity<my_gpui_kit::component::input::InputState>>| {
            input
                .as_ref()
                .map(|input| my_gpui_kit::input_state::value(input, cx))
        };
        let Some(name) = read(&self.name_input) else {
            return;
        };
        let kind = match crate::sidebar_actions::validate_project_kind(&self.project_kind) {
            Ok(kind) => kind,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let query = read(&self.tags_input).unwrap_or_default();
        let mut tags = self.project_tags.clone();
        for tag in crate::sidebar_actions::split_tag_input(&query) {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        if extra_dirs_blocked(&self.project_extra_dirs) {
            self.error = Some("附加目录不可用，无法保存".into());
            cx.notify();
            return;
        }
        let conflict = crate::sidebar_actions::project_name_conflict(
            &self.model.state.projects,
            &cwd,
            &name,
        );
        let state = &mut self.model.state;
        state.workspace_aliases.remove(&cwd);
        let meta = state
            .projects
            .entry(cwd.clone())
            .or_insert_with(|| ProjectMeta {
                path: cwd.clone(),
                ..Default::default()
            });
        crate::sidebar_actions::apply_project_settings(
            meta,
            &name,
            &kind,
            &tags,
            &self.project_extra_dirs,
        );
        for paths in state.tag_project_order.values_mut() {
            paths.retain(|path| path != &cwd);
        }
        state.tag_project_order.retain(|_, paths| !paths.is_empty());
        for tag in &tags {
            let order = state.tag_project_order.entry(tag.clone()).or_default();
            order.retain(|path| path != &cwd);
            order.push(cwd.clone());
            if !state.tag_order.contains(tag) {
                state.tag_order.push(tag.clone());
            }
        }
        state
            .tag_order
            .retain(|tag| state.tag_project_order.contains_key(tag));
        self.error = None;
        self.notice = conflict;
        self.panel = Panel::None;
        self.save(cx);
    }

    fn cycle_label(&mut self, id: &str, project: bool, cx: &mut Context<Self>) {
        let colors = [
            None,
            Some(LabelColor::Red),
            Some(LabelColor::Orange),
            Some(LabelColor::Amber),
            Some(LabelColor::Green),
            Some(LabelColor::Teal),
            Some(LabelColor::Blue),
            Some(LabelColor::Violet),
            Some(LabelColor::Pink),
        ];
        let current = self.model.label_color(id, project);
        let next = colors
            .iter()
            .skip_while(|color| **color == current)
            .nth(1)
            .copied()
            .unwrap_or(None);
        let dirs = self.workbench.read(cx).dirs.clone();
        let result = self.model.set_label(&dirs, id, project, next);
        self.persist_model(result, cx);
    }

    fn persist_model(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => self.error = None,
            Err(error) => self.error = Some(format!("保存侧栏状态失败：{error}")),
        }
        cx.notify();
    }

    fn start_sync(&mut self, request: SyncRequest, cx: &mut Context<Self>) {
        if self.sync_busy {
            return;
        }
        let dirs = self.workbench.read(cx).dirs.clone();
        let status = omp_core::session_sync::status(&dirs);
        let hosts = omp_core::remote_host::load().map(|file| file.hosts);
        self.sync.error = match (&status, &hosts) {
            (Err(error), _) => Some(error.clone()),
            (_, Err(error)) => Some(format!("读取远程主机失败：{error}")),
            _ => None,
        };
        self.sync.status = status.ok();
        self.sync.hosts = hosts.unwrap_or_default();
        if let Some(status) = &self.sync.status {
            if !status.configured || !status.key_set || !status.enabled {
                self.sync.error =
                    Some("同步凭据未配置完整（需要 relay、设备凭据与同步密钥）".into());
            }
        }
        if self.sync.error.is_some() {
            cx.notify();
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.sync_receiver = Some(receiver);
        self.sync_busy = true;
        cx.background_executor()
            .spawn(async move {
                let result = match request {
                    SyncRequest::Refresh => {
                        omp_core::session_sync::list_sessions(&dirs).map(SyncResponse::Sessions)
                    }
                    SyncRequest::Push { file, cwd } => {
                        omp_core::session_sync::push_session(&dirs, &file, &cwd)
                            .map(SyncResponse::Pushed)
                    }
                    SyncRequest::Pull { meta, cwd } => {
                        omp_core::session_sync::pull_session(&dirs, meta, &cwd)
                            .map(SyncResponse::Pulled)
                    }
                };
                let _ = sender.send(result);
            })
            .detach();
        cx.notify();
    }

    fn refresh_sync(&mut self, cx: &mut Context<Self>) {
        self.start_sync(SyncRequest::Refresh, cx);
    }

    fn sync_idle(
        &mut self,
        ids: &[String],
        cx: &mut Context<Self>,
    ) -> Result<HashSet<String>, String> {
        for id in ids {
            if self.status(id, cx).0 {
                return Err("运行中会话不能同步".into());
            }
        }
        omp_core::session_files::leased_sessions(ids)
    }

    fn push_sync(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(task) = self
            .model
            .sessions
            .iter()
            .find(|task| task.id == id)
            .cloned()
        else {
            self.sync.error = Some("会话已不在目录中".into());
            cx.notify();
            return;
        };
        match self.sync_idle(std::slice::from_ref(&id), cx) {
            Ok(leases) if leases.is_empty() => {
                self.start_sync(
                    SyncRequest::Push {
                        file: task.file,
                        cwd: task.cwd,
                    },
                    cx,
                );
            }
            Ok(leases) => {
                self.sync.error = Some(format!(
                    "会话仍被运行引擎租用：{}",
                    leases.into_iter().collect::<Vec<_>>().join(", ")
                ));
                cx.notify();
            }
            Err(error) => {
                self.sync.error = Some(error);
                cx.notify();
            }
        }
    }

    fn pull_sync(&mut self, meta: omp_core::session_sync::SessionPackMeta, cx: &mut Context<Self>) {
        let Panel::Sync(cwd) = &self.panel else {
            return;
        };
        let cwd = cwd.clone();
        match self.sync_idle(&[meta.session_id.clone()], cx) {
            Ok(leases) if leases.is_empty() => {
                self.start_sync(
                    SyncRequest::Pull {
                        meta,
                        cwd: cwd.clone(),
                    },
                    cx,
                );
            }
            Ok(leases) => {
                self.sync.error = Some(format!(
                    "会话仍被运行引擎租用：{}",
                    leases.into_iter().collect::<Vec<_>>().join(", ")
                ));
                cx.notify();
            }
            Err(error) => {
                self.sync.error = Some(error);
                cx.notify();
            }
        }
    }

    fn poll_sync(&mut self, cx: &mut Context<Self>) {
        let Some(receiver) = &self.sync_receiver else {
            return;
        };
        let Ok(result) = receiver.try_recv() else {
            return;
        };
        self.sync_receiver = None;
        self.sync_busy = false;
        match result {
            Ok(SyncResponse::Sessions(sessions)) => {
                self.sync.sessions = sessions;
                if self
                    .sync
                    .remote_id
                    .as_ref()
                    .is_some_and(|id| !self.sync.sessions.iter().any(|meta| &meta.session_id == id))
                {
                    self.sync.remote_id = None;
                }
                self.sync.error = None;
                self.notice = Some(format!("已读取 {} 个远端会话", self.sync.sessions.len()));
            }
            Ok(SyncResponse::Pushed(meta)) => {
                self.notice = Some(format!(
                    "已推送会话 · 版本 {} · {} 字节",
                    meta.revision, meta.bytes
                ));
                self.sync
                    .sessions
                    .retain(|existing| existing.session_id != meta.session_id);
                self.sync.sessions.push(meta);
            }
            Ok(SyncResponse::Pulled(session)) => {
                let mode = match session.mode {
                    omp_core::session_sync::UnpackMode::Created => "新建",
                    omp_core::session_sync::UnpackMode::Replaced => "已替换",
                    omp_core::session_sync::UnpackMode::Forked => "已分叉保留冲突版本",
                };
                self.notice = Some(format!("拉取完成：{mode} · {}", session.session_file));
                self.workbench.update(cx, |wb, cx| wb.refresh(cx));
            }
            Err(error) => self.sync.error = Some(error),
        }
        cx.notify();
    }

    fn copy_checked(&mut self, text: String, kind: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        my_gpui_kit::services::copy_text(cx, text.clone());
        let confirmed = cx.read_from_clipboard().and_then(|item| item.text()) == Some(text);
        if confirmed {
            self.notice = Some(format!("已复制{kind}到剪贴板"));
        } else {
            self.error = Some(format!("复制{kind}失败：系统剪贴板未确认写入"));
        }
        cx.notify();
    }

    fn copy_session_file(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.status(id, cx).0 {
            self.error = Some("运行中会话不能复制".into());
            cx.notify();
            return;
        }
        let Some(task) = self
            .model
            .sessions
            .iter()
            .find(|task| task.id == id)
            .cloned()
        else {
            self.error = Some("会话已不在目录中".into());
            cx.notify();
            return;
        };
        let dirs = self.workbench.read(cx).dirs.clone();
        match omp_core::session_files::copy_session(&dirs, std::path::Path::new(&task.file)) {
            Ok(copy) => {
                self.workbench.update(cx, |wb, cx| wb.refresh(cx));
                self.notice = Some(format!("已复制会话：{} · {}", copy.id, copy.file));
            }
            Err(error) => self.error = Some(format!("复制会话失败：{error}")),
        }
        cx.notify();
    }

    fn delete_archived(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        let busy_ids: HashSet<String> = self
            .workbench
            .read(cx)
            .running
            .iter()
            .filter(|(_, running)| **running)
            .map(|(id, _)| id.clone())
            .collect();
        let files: Vec<String> = self
            .model
            .state
            .archived_sessions
            .iter()
            .filter(|entry| ids.contains(&entry.id))
            .map(|entry| entry.file.clone())
            .collect();
        if files.is_empty() {
            self.error = Some("没有可删除的归档会话".into());
            cx.notify();
            return;
        }
        let result = if ids.iter().any(|id| busy_ids.contains(id)) {
            Err("运行中会话不能删除".into())
        } else {
            match omp_core::session_files::leased_sessions(&ids) {
                Ok(leases) if leases.is_empty() => {
                    omp_core::session_files::delete_sessions(&dirs, &files, &busy_ids)
                }
                Ok(leases) => Err(format!(
                    "会话仍被运行引擎租用：{}",
                    leases.into_iter().collect::<Vec<_>>().join(", ")
                )),
                Err(error) => Err(error),
            }
        };
        match result {
            Ok(_) => {
                self.model
                    .state
                    .archived_sessions
                    .retain(|entry| !ids.contains(&entry.id));
                self.model.sessions.retain(|task| !ids.contains(&task.id));
                self.notice = Some(format!("已永久删除 {} 个会话", ids.len()));
                self.save(cx);
            }
            Err(error) => self.error = Some(format!("永久删除失败：{error}")),
        }
        cx.notify();
    }

    fn archive_sessions(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        let ids: HashSet<String> = ids.into_iter().collect();
        let requested: Vec<String> = ids.iter().cloned().collect();
        match omp_core::session_files::leased_sessions(&requested) {
            Ok(leases) => {
                let tasks: Vec<_> = self
                    .model
                    .sessions
                    .iter()
                    .filter(|task| {
                        ids.contains(&task.id)
                            && !self.status(&task.id, cx).0
                            && !leases.contains(&task.id)
                    })
                    .cloned()
                    .collect();
                for task in tasks {
                    if let Err(error) = self.model.archive_session(&dirs, &task) {
                        self.error = Some(format!("归档会话失败：{error}"));
                        cx.notify();
                        return;
                    }
                }
                self.batch = false;
                self.selected.clear();
                self.save(cx);
            }
            Err(error) => self.error = Some(format!("无法确认会话运行态，未归档：{error}")),
        }
    }

    fn auto_archive_idle(&mut self, cx: &mut Context<Self>) {
        if !self.model.state.auto_archive_enabled || self.model.state.auto_archive_days == 0 {
            return;
        }
        let cutoff = now_ms() - i64::from(self.model.state.auto_archive_days) * 86_400_000;
        let ids: Vec<String> = self
            .model
            .sessions
            .iter()
            .filter(|task| {
                task.modified * 1000.0 <= cutoff as f64
                    && !self.model.archived_ids.contains(&task.id)
                    && !self.status(&task.id, cx).0
            })
            .map(|task| task.id.clone())
            .collect();
        if !ids.is_empty() {
            self.archive_sessions(ids, cx);
        }
    }

    fn refresh_usage(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.usage_loading {
            return;
        }
        self.usage_loading = true;
        self.usage_error = None;
        let dirs = self.workbench.read(cx).dirs.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.usage_receiver = Some(receiver);
        cx.background_executor()
            .spawn(async move {
                let _ = sender.send(omp_core::usage::get_usage_stats(&dirs));
            })
            .detach();
        self.last_usage = Instant::now();
    }

    fn refresh_perf(&mut self, cx: &mut Context<Self>) {
        self.last_perf = Instant::now();
        let dirs = self.workbench.read(cx).dirs.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.perf_receiver = Some(receiver);
        cx.background_executor()
            .spawn(async move {
                let _ = sender.send(omp_core::perf::snapshot(&dirs));
            })
            .detach();
    }

    pub fn schedule_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        self.auto_archive_idle(cx);
        self.expire_archived(cx);
        changed |= self.run_due_schedules(cx);
        changed |= self.run_idle_tasks(cx);
        if changed {
            cx.notify();
        }
        changed
    }

    pub fn tick(&mut self, cx: &mut Context<Self>) {
        self.poll_sync(cx);
        let mut changed = self.workbench.update(cx, |wb, cx| wb.tick(cx));
        if changed {
            let workbench = self.workbench.clone();
            let workbench = workbench.read(cx);
            // 流式帧等高频更新不改会话列表：只有列表或 worktree 归属变化时才克隆并刷新过滤。
            let sessions_changed = self.model.sessions != workbench.sessions;
            let owners_changed =
                self.model.worktree_owners.entries() != workbench.worktree_owners.entries();
            if sessions_changed || owners_changed {
                self.model
                    .worktree_owners
                    .hydrate(workbench.worktree_owners.entries());
                self.model.sessions = workbench.sessions.clone();
                self.model.refresh_filters(&workbench.dirs);
            }
        }
        if self
            .workbench
            .update(cx, |wb, _| std::mem::take(&mut wb.management_changed))
        {
            self.load_management(cx);
            self.run_idle_tasks(cx);
            changed = true;
        }
        if let Some(receiver) = &self.perf_receiver {
            if let Ok(snapshot) = receiver.try_recv() {
                self.perf = Some(snapshot);
                self.perf_receiver = None;
                changed = true;
            }
        }
        if self.last_perf.elapsed() >= Duration::from_secs(30) {
            self.refresh_perf(cx);
        }
        if let Some(receiver) = &self.usage_receiver {
            if let Ok(result) = receiver.try_recv() {
                changed = true;
                self.usage_loading = false;
                self.usage_receiver = None;
                match result {
                    Ok(stats) => self.usage = Some(stats),
                    Err(error) => self.usage_error = Some(error),
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn apply_input(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.input_dialog.take() else {
            return;
        };
        let value = self
            .dialog_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or(dialog.value);
        match dialog.target {
            InputTarget::NewProject => {
                if value.trim().is_empty() {
                    self.error = Some("项目目录不能为空".into());
                } else {
                    let cwd = value.trim().to_string();
                    self.model.state.workspace_aliases.remove(&cwd);
                    self.model.state.projects.insert(
                        cwd.clone(),
                        ProjectMeta {
                            path: cwd.clone(),
                            name: Some(path_label(&cwd).into()),
                            ..Default::default()
                        },
                    );
                    if !self.model.state.project_order.contains(&cwd) {
                        self.model.state.project_order.push(cwd);
                    }
                    self.save(cx);
                    self.new_session(cx);
                }
            }
            InputTarget::NewSession => self.new_session(cx),
            InputTarget::RenameSession(id) => {
                self.workbench
                    .update(cx, |wb, cx| wb.rename(id.clone(), value.trim().into(), cx));
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.rename_session(&dirs, &id, value.trim());
                self.persist_model(result, cx);
            }
            InputTarget::ProjectPrompt(cwd) => {
                self.workbench.update(cx, |wb, cx| wb.new_session(cwd, cx));
                self.workbench.update(cx, |wb, cx| {
                    wb.drafts
                        .insert(wb.active_id.clone().unwrap_or_default(), value);
                });
            }
        }
        self.panel = Panel::None;
        cx.notify();
    }

    fn set_label_choice(
        &mut self,
        id: String,
        project: bool,
        color: Option<LabelColor>,
        cx: &mut Context<Self>,
    ) {
        let dirs = self.workbench.read(cx).dirs.clone();
        let result = self.model.set_label(&dirs, &id, project, color);
        self.persist_model(result, cx);
    }
}

fn weak_emit(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    event: SidebarEvent,
    cx: &mut my_gpui_kit::App,
) {
    let weak = weak.clone();
    cx.defer(move |cx| {
        if let Some(entity) = weak.upgrade() {
            entity.update(cx, |view, cx| view.on_event(event, cx));
        }
    });
}

#[derive(Clone)]
enum SidebarEvent {
    OpenPanel(Panel),
    SaveProject(String),
    ProjectKindChange(String),
    ProjectTagToggle(String),
    ProjectTagAdd,
    ProjectExtraDirAdd(String),
    ProjectExtraDirRemove(usize),
    RepathProject(String),
    PickFolder(PickTarget, String),
    CancelBatch,
    WorktreeRefresh,
    WorktreeReveal(usize),
    WorktreeEnter(usize),
    WorktreeRemove(usize),
    OpenProject(String),
    New,
    View(View),
    Filter(Filter),
    Search(String),
    Dialog(InputTarget, String),
    Confirm,
    ToggleExpand(String),
    ToggleGroup(String),
    ToggleTag(String),
    ToggleBatch,
    Select(String),
    SelectAll,
    SetBatchSelection(bool),
    BatchArchive,
    SessionMenu(String, String),
    ProjectMenu(String, String),
    More(String),
    UsageToggle,
    UsageDim(UsageDim),
    UsageTheme(UsageTheme),
    CloseInput,
    CloseConfirm,
    PinSession(String),
    Label(String, bool),
    SetLabel(String, bool, Option<LabelColor>),
    SessionCopy(String),
    SyncRefresh,
    SyncPush(String),
    SyncPull(omp_core::session_sync::SessionPackMeta),
    SyncSelectLocal(String),
    SyncSelectRemote(String),
    DeleteArchived(Vec<String>),
    ExpireArchived,
    RecycleKind(RecycleKind),
    RecycleProject(Option<String>),
    MoveProject(String, String),
    MoveTagProject(String, String, String),
    UsageRefresh,
    OpenContext(String, f32, f32),
    CancelInput,
    ReleaseIdle,
    CloseContext,
    ToggleSidebar,
    ManagementLoad,
    NewSchedule,
    CancelSchedule,
    ScheduleDraftChange(usize, String),
    SchedulePromptChange(String),
    ScheduleEnabledChange(bool),
    ScheduleCwdChange(String),
    ScheduleModelChange(String),
    ScheduleThinkingChange(String),
    ScheduleModeChange(String),
    ScheduleCronPresetChange(usize),
    ScheduleCronWeekdayChange(String),
    ScheduleAttachmentsAdd(Vec<String>),
    ScheduleAttachmentRemove(usize),
    OptimizeSchedulePrompt,
    ToggleSchedule(String, bool),
    OpenScheduleHistory(String),
    CloseScheduleHistory,
    OpenScheduleSession(String),
    EditSchedule(String),
    DeleteSchedule(String),
    SaveSchedule,
    RunSchedule(String),
    TaskTab(TaskTab),
    IdlePage(usize),
    IdleHistoryPage(usize),
    OpenIdleHistory,
    CloseIdleHistory,
    ToggleIdlePaused(String, bool),
    RunIdleTask(String),
    ViewIdleResult(String),
    CloseIdleResult,
    DeleteIdleTask(String),
    ArchiveIdleTask(String),
    /// 打开全局命令面板（侧栏「搜索 Ctrl+K」入口）。
    OpenPalette,
    /// 定位当前活动会话：展开分组并滚到那一行。
    Locate,
    /// 全部收起 / 全部展开（按当前视图作用于项目或标签分组）。
    FoldAll,
    /// 顶排「用量统计」：刷新用量并跳到设置中心的使用统计页。
    OpenUsagePage,
    /// 组头的项目文件树入口：打开副窗口的文件树标签。
    OpenFileTree,
    /// 页脚「远程访问」。
    OpenRemoteAccess,
    /// 页脚「反馈」。
    OpenFeedback,
    /// 页脚版本号：打开关于对话框。
    OpenAbout,
    /// 页脚性能读数：打开进程性能面板。
    OpenPerf,
    /// 项目抽屉：切换某个专家团的绑定。
    ToggleExpertTeam(String, String),
    /// 项目抽屉：清空项目绑定的专家团成员。
    ClearExpertTeams(String),
}

impl SidebarView {
    fn on_event(&mut self, event: SidebarEvent, cx: &mut Context<Self>) {
        match event {
            SidebarEvent::OpenPanel(panel) => {
                self.open_panel(panel, cx);
                if let Panel::Prompt(cwd) = &self.panel {
                    let cwd = cwd.clone();
                    self.settings.update(cx, |settings, cx| {
                        settings.domain = "model".into();
                        settings.page = "model.prompts".into();
                        settings.set_workspace(cwd, cx);
                    });
                }
                let management_panel = matches!(self.panel, Panel::Schedules | Panel::Flows);
                if management_panel {
                    self.load_management(cx);
                }
            }
            SidebarEvent::OpenPalette => {
                self.workbench.update(cx, |_, cx| {
                    cx.emit(crate::workbench::UiEvent::OpenCommandPalette)
                });
            }
            SidebarEvent::Locate => self.locate_active(cx),
            SidebarEvent::FoldAll => self.toggle_fold_all(cx),
            SidebarEvent::OpenUsagePage => {
                self.pending_usage = true;
                self.settings.update(cx, |settings, cx| {
                    settings.domain = "data".into();
                    settings.page = "data.usage".into();
                    settings.selected_field = None;
                    cx.notify();
                });
                self.workbench
                    .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenSettings));
            }
            SidebarEvent::OpenFileTree => {
                self.workbench.update(cx, |_, cx| {
                    cx.emit(crate::workbench::UiEvent::OpenFileTree)
                });
            }
            SidebarEvent::OpenRemoteAccess => {
                self.panel = Panel::Remote;
            }
            SidebarEvent::OpenFeedback => {
                self.workbench
                    .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenFeedback));
            }
            SidebarEvent::OpenAbout => {
                self.workbench
                    .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenAbout));
            }
            SidebarEvent::OpenPerf => {
                self.workbench
                    .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenPerf));
            }
            SidebarEvent::ToggleExpertTeam(cwd, team_id) => {
                let Some(team) = self
                    .expert_teams
                    .iter()
                    .find(|team| team.id == team_id)
                    .cloned()
                else {
                    return;
                };
                let meta = self
                    .model
                    .state
                    .projects
                    .entry(cwd.clone())
                    .or_insert_with(|| ProjectMeta {
                        path: cwd.clone(),
                        ..Default::default()
                    });
                let bound = meta.expert_agent_names.clone().unwrap_or_default();
                meta.expert_agent_names =
                    omp_core::expert_teams::toggle_team_binding(&bound, &team);
                self.save(cx);
                cx.notify();
            }
            SidebarEvent::ClearExpertTeams(cwd) => {
                if let Some(meta) = self.model.state.projects.get_mut(&cwd) {
                    meta.expert_agent_names = None;
                }
                self.save(cx);
                cx.notify();
            }
            SidebarEvent::SaveProject(cwd) => self.save_project(cwd, cx),
            SidebarEvent::ProjectKindChange(kind) => self.project_kind = kind,
            SidebarEvent::ProjectTagToggle(tag) => {
                crate::sidebar_actions::toggle_tag(&mut self.project_tags, &tag);
            }
            SidebarEvent::ProjectTagAdd => {
                let query = self.tags_input.as_ref().map_or_else(String::new, |input| {
                    my_gpui_kit::input_state::value(input, cx)
                });
                for tag in crate::sidebar_actions::split_tag_input(&query) {
                    if !self.project_tags.iter().any(|item| item == &tag) {
                        self.project_tags.push(tag);
                    }
                }
            }
            SidebarEvent::ProjectExtraDirAdd(cwd) => {
                self.pending_pick = Some(PickTarget::ExtraDir(cwd));
            }
            SidebarEvent::ProjectExtraDirRemove(index) => {
                if index < self.project_extra_dirs.len() {
                    self.project_extra_dirs.remove(index);
                }
            }
            SidebarEvent::RepathProject(cwd) => {
                let alive = self.workbench.read(cx).alive.clone();
                let old_norm = omp_core::worktree_owners::normalize_owner_path(&cwd);
                let live = self
                    .model
                    .sessions
                    .iter()
                    .filter(|task| {
                        omp_core::worktree_owners::normalize_owner_path(
                            &self.model.owner_path(&task.cwd),
                        ) == old_norm
                            && !self.model.archived_ids.contains(&task.id)
                            && (alive.contains(&task.id) || self.status(&task.id, cx).0)
                    })
                    .count();
                if live > 0 {
                    self.error = Some(format!("项目仍有 {live} 个活动会话，不能修改地址"));
                    cx.notify();
                    return;
                }
                self.pending_pick = Some(PickTarget::RepathProject(cwd));
            }
            SidebarEvent::PickFolder(target, path) => {
                match target {
                    PickTarget::ExtraDir(cwd) => {
                        let _ = cwd;
                        let path = path.trim().to_string();
                        if !path.is_empty()
                            && !self.project_extra_dirs.iter().any(|dir| dir == &path)
                        {
                            self.project_extra_dirs.push(path);
                        }
                    }
                    PickTarget::RepathProject(old) => {
                        let new = path.trim().trim_end_matches(['/', '\\']).to_string();
                        let new_norm =
                            omp_core::worktree_owners::normalize_owner_path(&new);
                        if new.is_empty()
                            || new_norm
                                == omp_core::worktree_owners::normalize_owner_path(&old)
                        {
                            return;
                        }
                        if self.model.state.projects.keys().any(|project| {
                            project != &old
                                && omp_core::worktree_owners::normalize_owner_path(project)
                                    == new_norm
                        }) {
                            self.error = Some(format!("目标目录已登记为项目：{new}"));
                            cx.notify();
                            return;
                        }
                        let name = self.model.project_name(&old);
                        self.confirm = Some(Confirm {
                            kind: ConfirmKind::RepathProject {
                                old,
                                new: new.clone(),
                            },
                            title: "修改项目地址".into(),
                            message: format!("将项目「{name}」改到 {new}？历史会话将跟随新地址显示。"),
                        });
                    }
                }
            }
            SidebarEvent::CancelBatch => {
                self.batch = false;
                self.selected.clear();
                self.batch_scope = None;
            }
            SidebarEvent::WorktreeRefresh => {
                if let Some(cwd) = self.worktree_cwd.clone() {
                    self.refresh_worktrees(cwd, cx);
                }
            }
            SidebarEvent::WorktreeReveal(index) => {
                if let Some(worktree) = self.worktrees.get(index).cloned() {
                    if let Err(error) = crate::app::open_path(&worktree.path) {
                        self.error = Some(error);
                    }
                }
            }
            SidebarEvent::WorktreeEnter(index) => {
                if let Some(worktree) = self.worktrees.get(index).cloned() {
                    let cwd = worktree.path.to_string_lossy().to_string();
                    let source = self.worktree_cwd.clone().unwrap_or_default();
                    self.panel = Panel::None;
                    self.reset_schedule_panels_if_closed();
                    self.workbench.update(cx, |wb, cx| {
                        if !worktree.is_main && !source.trim().is_empty() {
                            wb.remember_worktree_owner(&cwd, &source);
                        }
                        wb.new_session(cwd, cx);
                    });
                }
            }
            SidebarEvent::WorktreeRemove(index) => {
                if let Some(worktree) = self.worktrees.get(index).cloned() {
                    let path = worktree.path.to_string_lossy().to_string();
                    let live_sessions = self.live_worktree_sessions(&worktree.path, cx);
                    match crate::sidebar_actions::worktree_removal_check(&worktree, live_sessions)
                    {
                        crate::sidebar_actions::WorktreeRemovalCheck::Blocked(message) => {
                            self.error = Some(message);
                        }
                        crate::sidebar_actions::WorktreeRemovalCheck::Confirm(message) => {
                            self.confirm = Some(Confirm {
                                kind: ConfirmKind::RemoveWorktree {
                                    workspace: self.worktree_cwd.clone().unwrap_or(path),
                                    worktree,
                                },
                                title: "移除工作树".into(),
                                message,
                            });
                        }
                    }
                }
            }
            SidebarEvent::OpenProject(cwd) => self.pending_project = Some(cwd),
            SidebarEvent::New => self.new_session(cx),
            SidebarEvent::View(view) => self.set_view(view, cx),
            SidebarEvent::Filter(filter) => self.filter = filter,
            SidebarEvent::Search(text) => self.model.search = text,
            SidebarEvent::Dialog(target, value) => {
                self.input_dialog = Some(InputDialog {
                    title: match &target {
                        InputTarget::NewProject => "新建项目",
                        InputTarget::NewSession => "新建会话",
                        InputTarget::RenameSession(_) => "重命名会话",
                        InputTarget::ProjectPrompt(_) => "项目提示词",
                    }
                    .into(),
                    value,
                    target,
                });
                self.pending_input_reset = true;
            }
            SidebarEvent::Confirm => {
                if let Some(confirm) = self.confirm.take() {
                    match confirm.kind {
                        ConfirmKind::Archive(ids) => self.archive_sessions(ids, cx),
                        ConfirmKind::Delete(ids) => self.delete_archived(ids, cx),
                        ConfirmKind::RemoveSchedule(id) => self.remove_schedule(&id, cx),
                        ConfirmKind::RemoveIdleTask(id) => self.remove_idle_task(&id, cx),
                        ConfirmKind::RemoveProject(cwd) => {
                            self.model.state.projects.remove(&cwd);
                            self.model.state.project_order.retain(|path| path != &cwd);
                            self.save(cx);
                        }
                        ConfirmKind::ArchiveProject(cwd) => {
                            let ids = self
                                .model
                                .sessions
                                .iter()
                                .filter(|task| {
                                    self.task_belongs_to_project(&task.cwd, &cwd)
                                        && !self.status(&task.id, cx).0
                                })
                                .map(|task| task.id.clone())
                                .collect();
                            self.archive_sessions(ids, cx);
                            if self
                                .model
                                .sessions
                                .iter()
                                .any(|task| {
                                    self.task_belongs_to_project(&task.cwd, &cwd)
                                        && self.status(&task.id, cx).0
                                })
                            {
                                self.error = Some(
                                    "项目仍有运行中会话，已归档非忙碌会话但保留项目可见。".into(),
                                );
                            } else if let Some(meta) = self.model.state.projects.get_mut(&cwd) {
                                meta.archived_at = Some(now_ms());
                                self.save(cx);
                            }
                        }
                        ConfirmKind::RemoveWorktree {
                            workspace,
                            worktree,
                        } => {
                            let live_sessions = self.live_worktree_sessions(&worktree.path, cx);
                            let conditions = crate::sidebar_actions::worktree_conditions(
                                &worktree,
                                live_sessions > 0,
                            );
                            match crate::project_ops::remove_worktree(
                                &workspace,
                                &worktree.path,
                                conditions,
                            ) {
                                Ok(()) => {
                                    self.error = None;
                                    self.notice = Some(format!(
                                        "已移除工作树「{}」",
                                        worktree.path.display()
                                    ));
                                    self.refresh_worktrees(workspace, cx);
                                    self.workbench.update(cx, |workbench, cx| {
                                        workbench.refresh_git_force();
                                        cx.notify();
                                    });
                                }
                                Err(error) => self.error = Some(error),
                            }
                        }
                        ConfirmKind::ReleaseIdle => {
                            let released = self
                                .workbench
                                .update(cx, |wb, _| wb.release_idle_sessions());
                            if released > 0 {
                                my_gpui_kit::services::toast_success(cx, format!("已结束 {released} 个空闲会话进程"));
                            } else {
                                let message = self.release_nothing_message(cx);
                                my_gpui_kit::services::toast_info(cx, message);
                            }
                            // 侧栏不观察 workbench：主动重绘，否则行内状态要等下一次 tick。
                            cx.notify();
                        }
                        ConfirmKind::RepathProject { old, new } => {
                            let rekeyed = crate::sidebar_actions::rekey_project_state(
                                &mut self.model.state,
                                &old,
                                &new,
                            );
                            if rekeyed {
                                let dirs = self.workbench.read(cx).dirs.clone();
                                let root = dirs.data_dir().join("ompdesktop");
                                if let Err(error) =
                                    omp_core::prompt_data::rekey_project(&root, &old, &new)
                                {
                                    self.error = Some(error);
                                }
                                if self.model.worktree_owners.rekey(&old, &new) {
                                    if let Err(error) = self.model.worktree_owners.save(&dirs) {
                                        self.error = Some(error);
                                    }
                                    let entries = self.model.worktree_owners.entries().clone();
                                    self.workbench.update(cx, |wb, cx| {
                                        wb.worktree_owners.hydrate(&entries);
                                        cx.notify();
                                    });
                                }
                                self.save(cx);
                                self.workbench.update(cx, |wb, cx| wb.refresh(cx));
                                if self.error.is_none() {
                                    self.notice = Some(format!("项目地址已改到 {new}"));
                                }
                            } else {
                                self.error =
                                    Some("项目地址未修改：目标地址已登记或原地址不存在".into());
                            }
                        }
                    }
                }
                if !matches!(
                    self.panel,
                    Panel::Schedules | Panel::Flows | Panel::Worktree(_)
                ) {
                    self.panel = Panel::None;
                }
            }
            SidebarEvent::ToggleExpand(id) => {
                if !self.expanded.remove(&id) {
                    self.expanded.insert(id);
                }
            }
            SidebarEvent::ToggleGroup(cwd) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.toggle_group(&dirs, &cwd);
                self.expanded.remove(&cwd);
                self.persist_model(result, cx);
            }
            SidebarEvent::ToggleTag(tag) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.toggle_tag(&dirs, &tag);
                self.persist_model(result, cx);
            }
            SidebarEvent::ToggleBatch => {
                self.batch = !self.batch;
                self.selected.clear();
                self.batch_scope = if self.batch && !matches!(self.view, View::Time) {
                    self.model.groups().first().map(|group| group.cwd.clone())
                } else {
                    None
                };
            }
            SidebarEvent::Select(id) => {
                if self.batch && self.in_batch_scope(&id) && !self.status(&id, cx).0 {
                    if !self.selected.remove(&id) {
                        self.selected.insert(id);
                    }
                }
            }
            SidebarEvent::SelectAll => {
                if self.batch {
                    let candidates = self.batch_candidates(cx);
                    let all_selected = !candidates.is_empty()
                        && candidates.iter().all(|id| self.selected.contains(id));
                    if all_selected {
                        self.selected.clear();
                    } else {
                        self.selected = candidates.into_iter().collect();
                    }
                }
            }
            SidebarEvent::SetBatchSelection(selected) => {
                if self.batch {
                    if selected {
                        self.selected = self.batch_candidates(cx).into_iter().collect();
                    } else {
                        self.selected.clear();
                    }
                }
            }
            SidebarEvent::BatchArchive => {
                let ids = self.selected.iter().cloned().collect();
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::Archive(ids),
                    title: "批量归档".into(),
                    message: "归档仅隐藏所选会话，不删除磁盘记录。".into(),
                });
            }
            SidebarEvent::SessionMenu(id, action) => self.session_action(&id, &action, cx),
            SidebarEvent::ProjectMenu(cwd, action) => self.project_action(&cwd, &action, cx),
            SidebarEvent::More(action) => {
                if action == "refresh" {
                    self.workbench
                        .update(cx, |workbench, cx| workbench.refresh(cx));
                    cx.notify();
                    return;
                }
                if action == "settings" {
                    self.workbench
                        .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenSettings));
                    return;
                }
                self.panel = match action.as_str() {
                    "recycle" => Panel::Recycle,
                    "flows" => {
                        self.open_panel(Panel::Flows, cx);
                        return;
                    }
                    "schedules" => Panel::Schedules,
                    _ => Panel::None,
                };
                if matches!(self.panel, Panel::Schedules) {
                    self.load_management(cx);
                }
                cx.notify();
            }
            SidebarEvent::ManagementLoad => self.load_management(cx),
            SidebarEvent::ToggleSidebar => {
                // 桌面宽度：真正折叠并持久化；窄窗：抽屉开合。
                let collapsed = self.settings.read(cx).values.sidebar_collapsed;
                self.settings.update(cx, |settings, cx| {
                    settings.on_event(
                        crate::settings::state::SettingsEvent::SidebarCollapsed(!collapsed),
                        cx,
                    );
                });
                self.workbench.update(cx, |wb, cx| {
                    wb.sidebar_open = !wb.sidebar_open;
                    cx.notify();
                });
            }
            SidebarEvent::NewSchedule => self.new_schedule(cx),
            SidebarEvent::ScheduleDraftChange(index, value) => {
                if let Some(editor) = &mut self.management.editor {
                    match index {
                        0 => editor.name = value,
                        1 => editor.cron_time = value,
                        2 => editor.cron_month_day = value,
                        3 => editor.cron_every_n = value,
                        4 => editor.cron_minute = value,
                        5 => editor.cron = value,
                        _ => {}
                    }
                }
            }
            SidebarEvent::SchedulePromptChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.prompt = value;
                }
            }
            SidebarEvent::ScheduleEnabledChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.enabled = value;
                }
            }
            SidebarEvent::ScheduleCwdChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.cwd = value;
                }
            }
            SidebarEvent::ScheduleModelChange(value) => {
                let levels = self.workbench.read(cx).thinking_options_for(&value);
                if let Some(editor) = &mut self.management.editor {
                    editor.model = value;
                    if !editor.thinking.trim().is_empty()
                        && !levels.is_empty()
                        && !levels
                            .iter()
                            .any(|level| level.eq_ignore_ascii_case(editor.thinking.trim()))
                    {
                        editor.thinking = levels.last().cloned().unwrap_or_default();
                    }
                }
            }
            SidebarEvent::ScheduleThinkingChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.thinking = value;
                }
            }
            SidebarEvent::ScheduleModeChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.mode = value;
                }
            }
            SidebarEvent::ScheduleCronPresetChange(index) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.cron_preset = index.min(SCHEDULE_CRON_PRESETS.len() - 1);
                }
            }
            SidebarEvent::ScheduleCronWeekdayChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.cron_weekday = value;
                }
            }
            SidebarEvent::ScheduleAttachmentsAdd(paths) => {
                if let Some(editor) = &mut self.management.editor {
                    for path in paths {
                        if !editor.attachments.contains(&path) {
                            editor.attachments.push(path);
                        }
                    }
                }
            }
            SidebarEvent::ScheduleAttachmentRemove(index) => {
                if let Some(editor) = &mut self.management.editor {
                    if index < editor.attachments.len() {
                        editor.attachments.remove(index);
                    }
                }
            }
            SidebarEvent::OptimizeSchedulePrompt => self.optimize_schedule_prompt(cx),
            SidebarEvent::ToggleSchedule(id, enabled) => self.toggle_schedule(id, enabled, cx),
            SidebarEvent::OpenScheduleHistory(id) => {
                self.management.editor = None;
                self.management.history_for = Some(id);
            }
            SidebarEvent::CloseScheduleHistory => self.management.history_for = None,
            SidebarEvent::OpenScheduleSession(id) => {
                self.panel = Panel::None;
                self.reset_schedule_panels_if_closed();
                self.workbench
                    .update(cx, |wb, cx| wb.open_session_by_id(&id, cx));
            }
            SidebarEvent::EditSchedule(id) => self.edit_schedule(id, cx),
            SidebarEvent::DeleteSchedule(id) => {
                let name = self
                    .management
                    .schedules
                    .as_ref()
                    .and_then(|state| state.tasks.iter().find(|task| task.id == id))
                    .map(|task| task.name.clone())
                    .unwrap_or_else(|| id.clone());
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::RemoveSchedule(id.clone()),
                    title: "删除定时任务".into(),
                    message: format!("将删除任务「{name}」及其运行记录；此操作不可撤销。"),
                })
            }
            SidebarEvent::SaveSchedule => self.save_schedule(cx),
            SidebarEvent::CancelSchedule => {
                self.management.editor = None;
                self.management.input_subscriptions.clear();
                self.management.inputs.clear();
                self.management.prompt = None;
            }
            SidebarEvent::RunSchedule(id) => self.run_schedule(id, cx),
            SidebarEvent::TaskTab(tab) => {
                self.management.task_tab = tab;
                self.management.idle_history = false;
                self.management.idle_result_for = None;
                self.management.editor = None;
                self.management.history_for = None;
            }
            SidebarEvent::IdlePage(page) => self.management.idle_page = page.max(1),
            SidebarEvent::IdleHistoryPage(page) => {
                self.management.idle_history_page = page.max(1)
            }
            SidebarEvent::OpenIdleHistory => {
                self.management.idle_history = true;
                self.management.idle_history_page = 1;
                self.management.idle_result_for = None;
            }
            SidebarEvent::CloseIdleHistory => {
                self.management.idle_history = false;
                self.management.idle_result_for = None;
            }
            SidebarEvent::ToggleIdlePaused(id, paused) => self.toggle_idle_paused(id, paused, cx),
            SidebarEvent::RunIdleTask(id) => self.run_idle_task(id, cx),
            SidebarEvent::ViewIdleResult(id) => self.management.idle_result_for = Some(id),
            SidebarEvent::CloseIdleResult => self.management.idle_result_for = None,
            SidebarEvent::DeleteIdleTask(id) => {
                let name = self
                    .management
                    .schedules
                    .as_ref()
                    .and_then(|state| state.idle_tasks.iter().find(|task| task.id == id))
                    .map(|task| task.name.clone())
                    .unwrap_or_else(|| id.clone());
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::RemoveIdleTask(id.clone()),
                    title: "删除闲时任务".into(),
                    message: format!("将删除闲时任务「{name}」；可在回收站恢复。"),
                })
            }
            SidebarEvent::ArchiveIdleTask(id) => self.archive_idle_task(id, cx),
            SidebarEvent::UsageToggle => {
                self.usage_open = !self.usage_open;
                self.sync_usage(cx);
            }
            SidebarEvent::UsageDim(dim) => self.usage_dim = dim,
            SidebarEvent::UsageTheme(theme) => {
                self.usage_theme = theme;
                self.sync_usage(cx);
            }
            SidebarEvent::CloseInput => self.apply_input(cx),
            SidebarEvent::CancelInput => self.input_dialog = None,
            SidebarEvent::CloseConfirm => self.confirm = None,
            SidebarEvent::PinSession(id) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.pin_session(&dirs, &id);
                self.persist_model(result, cx);
            }
            SidebarEvent::Label(id, project) => self.cycle_label(&id, project, cx),
            SidebarEvent::SetLabel(id, project, color) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.set_label(&dirs, &id, project, color);
                self.persist_model(result, cx);
            }
            SidebarEvent::SessionCopy(id) => self.copy_session_file(&id, cx),
            SidebarEvent::SyncRefresh => self.refresh_sync(cx),
            SidebarEvent::SyncPush(id) => self.push_sync(id, cx),
            SidebarEvent::SyncPull(meta) => self.pull_sync(meta, cx),
            SidebarEvent::SyncSelectLocal(id) => self.sync.local_id = Some(id),
            SidebarEvent::SyncSelectRemote(id) => self.sync.remote_id = Some(id),
            SidebarEvent::DeleteArchived(ids) => {
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::Delete(ids),
                    title: "永久删除会话".into(),
                    message: "将从磁盘永久删除会话文件和历史记录，无法恢复。".into(),
                });
            }
            SidebarEvent::ExpireArchived => self.expire_archived(cx),
            SidebarEvent::RecycleKind(kind) => self.recycle_kind = kind,
            SidebarEvent::RecycleProject(project) => {
                self.recycle_project = project.filter(|path| !path.is_empty());
            }
            SidebarEvent::MoveProject(dragged, target) => self.move_project(dragged, target, cx),
            SidebarEvent::MoveTagProject(tag, project, target) => {
                self.move_tag_project(&tag, project, target, cx)
            }
            SidebarEvent::UsageRefresh => {
                self.pending_usage = true;
            }
            SidebarEvent::OpenContext(id, x, y) => {
                self.context_menu_seq = self.context_menu_seq.wrapping_add(1);
                self.context_menu = Some((id, x, y));
            }
            SidebarEvent::ReleaseIdle => self.release_idle(cx),
            SidebarEvent::CloseContext => self.context_menu = None,
        }
        self.reset_schedule_panels_if_closed();
        self.normalize_recycle_project();
        cx.notify();
    }

    fn normalize_recycle_project(&mut self) {
        let Some(project) = self.recycle_project.as_deref() else {
            return;
        };
        let available = crate::sidebar_actions::recycle_projects(
            &self.model.state.archived_sessions,
            &self.model.state.projects,
        );
        if !crate::sidebar_actions::recycle_project_available(&available, project) {
            self.recycle_project = None;
        }
    }

    fn in_batch_scope(&self, id: &str) -> bool {
        self.model
            .sessions
            .iter()
            .find(|task| task.id == id)
            .is_some_and(|task| {
                !self.model.archived_ids.contains(id)
                    && self.batch_scope.as_ref().is_none_or(|cwd| cwd == &task.cwd)
            })
    }

    fn batch_candidates(&self, cx: &Context<Self>) -> Vec<String> {
        self.model
            .sessions
            .iter()
            .filter(|task| self.in_batch_scope(&task.id) && !self.status(&task.id, cx).0)
            .map(|task| task.id.clone())
            .collect()
    }

    fn release_idle(&mut self, cx: &mut Context<Self>) {
        let candidates = self.workbench.read(cx).idle_session_ids().len();
        if candidates == 0 {
            let message = self.release_nothing_message(cx);
            my_gpui_kit::services::toast_info(cx, message);
            return;
        }
        self.confirm = Some(Confirm {
            kind: ConfirmKind::ReleaseIdle,
            title: "释放内存".into(),
            message: format!(
                "将结束 {candidates} 个空闲的后台会话进程，释放它们占用的内存。会话记录保留，重新点开即恢复。正在运行的会话不受影响。"
            ),
        });
        cx.notify();
    }

    /// 没有可释放候选时指出占用最大的会话，避免按钮看起来像坏了。
    fn release_nothing_message(&self, cx: &Context<Self>) -> String {
        let labels = crate::perf_panel::session_labels(
            &self.model.sessions,
            Some(&self.model.state),
            self.workbench.read(cx).session_id_aliases(),
        );
        let top = self
            .perf
            .as_ref()
            .and_then(|perf| perf.sessions.iter().max_by_key(|s| s.working_set_bytes));
        let Some(top) = top else {
            return "没有空闲的后台会话可释放".into();
        };
        let name = labels
            .get(&top.tab_id)
            .map(|label| label.title.trim())
            .filter(|title| !title.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| top.tab_id.clone());
        format!(
            "没有空闲的后台会话可释放。当前占用最大的是正在跑的会话：{name} {}——它跑完或你手动停止后才会释放。",
            crate::perf_panel::format_usage(top.working_set_bytes)
        )
    }

    fn expire_archived(&mut self, cx: &mut Context<Self>) {
        if !self.model.state.recycle_bin_enabled {
            return;
        }
        let now = now_ms();
        let retention = i64::from(self.model.state.recycle_retention_days) * 86_400_000;
        let ids: Vec<String> = self
            .model
            .state
            .archived_sessions
            .iter()
            .filter(|entry| entry.archived_at > 0 && now >= entry.archived_at + retention)
            .map(|entry| entry.id.clone())
            .collect();
        if !ids.is_empty() {
            self.delete_archived(ids, cx);
        }
    }

    fn move_project(&mut self, dragged: String, target: String, cx: &mut Context<Self>) {
        let mut visible: Vec<String> = self
            .model
            .groups()
            .into_iter()
            .map(|group| group.cwd)
            .collect();
        if let (Some(from), Some(to)) = (
            visible.iter().position(|path| path == &dragged),
            visible.iter().position(|path| path == &target),
        ) {
            if from == to {
                return;
            }
            let value = visible.remove(from);
            visible.insert(to, value);
            self.model.state.project_order = omp_core::sidebar_order::merge_project_order(
                &self.model.state.project_order,
                &visible,
            );
            // 跨置顶/非置顶段拖动：让项目跟随目标段，否则分段排序会把落点弹回原位。
            let target_pinned = self.model.is_project_pinned(&target);
            if self.model.is_project_pinned(&dragged) != target_pinned {
                if target_pinned {
                    self.model
                        .state
                        .pinned_projects
                        .insert(dragged.clone(), true);
                } else {
                    self.model.state.pinned_projects.remove(&dragged);
                }
            }
            self.save(cx);
        }
    }

    fn move_tag_project(
        &mut self,
        tag: &str,
        project: String,
        target: String,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self
            .model
            .tag_groups()
            .into_iter()
            .find(|group| group.tag == tag)
        else {
            return;
        };
        let mut visible: Vec<String> = group.projects.into_iter().map(|item| item.cwd).collect();
        if let (Some(from), Some(to)) = (
            visible.iter().position(|path| path == &project),
            visible.iter().position(|path| path == &target),
        ) {
            if from == to {
                return;
            }
            let value = visible.remove(from);
            visible.insert(to, value);
            let existing = self
                .model
                .state
                .tag_project_order
                .get(tag)
                .cloned()
                .unwrap_or_default();
            let merged = omp_core::sidebar_order::merge_project_order(&existing, &visible);
            self.model.state.tag_project_order.insert(tag.to_string(), merged);
            self.save(cx);
        }
    }

    fn session_action(&mut self, id: &str, action: &str, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(task) = self
            .model
            .sessions
            .iter()
            .find(|task| task.id == id)
            .cloned()
        else {
            self.error = Some("会话已不在目录中".into());
            return;
        };
        match action {
            "open" => self.open_session(&task, cx),
            "stop" => {
                self.workbench.update(cx, |wb, cx| {
                    wb.shutdown_session(id);
                    cx.notify();
                });
                // 侧栏不观察 workbench，需主动重绘，否则关闭按钮要等下一次 tick 才消失。
                cx.notify();
            }
            "restore" => {
                if self.status(&id, cx).0 {
                    self.error = Some("运行中会话不能从回收站恢复".into());
                    return;
                }
                self.model
                    .state
                    .archived_sessions
                    .retain(|entry| entry.id != id);
                self.model.archived_ids.remove(id);
                self.save(cx);
                self.notice = Some("会话已恢复到侧栏".into());
            }
            "rename" => {
                self.input_dialog = Some(InputDialog {
                    title: "重命名会话".into(),
                    value: self.model.session_title(&task),
                    target: InputTarget::RenameSession(id.into()),
                });
                self.pending_input_reset = true;
            }
            "copy_id" => self.copy_checked(id.into(), "ID", cx),
            "copy_path" => {
                if task.file.trim().is_empty() {
                    self.error = Some("会话路径为空，无法复制".into());
                } else {
                    self.copy_checked(task.file.clone(), "路径", cx);
                }
            }
            "copy" => self.copy_session_file(&id, cx),
            "sync" => {
                if self.status(&id, cx).0 {
                    self.error = Some("运行中会话不能同步".into());
                    return;
                }
                self.open_panel(Panel::Sync(task.cwd.clone()), cx);
                self.sync.local_id = Some(id.to_string());
            }
            "archive" => {
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::Archive(vec![id.to_string()]),
                    title: "归档会话".into(),
                    message: "归档仅隐藏会话，不删除磁盘记录。".into(),
                })
            }
            "pin" => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.pin_session(&dirs, id);
                self.persist_model(result, cx);
            }
            "keep_alive" => {
                self.workbench.update(cx, |wb, cx| {
                    if !wb.keep_alive.remove(id) {
                        wb.keep_alive.insert(id.to_string());
                    }
                    cx.notify();
                });
            }
            "clear_abnormal" => {
                self.workbench.update(cx, |wb, cx| {
                    wb.failures.remove(id);
                    wb.acknowledge_session(id);
                    cx.notify();
                });
            }
            "label" => self.cycle_label(id, false, cx),
            "label:clear" | "label-clear" => self.set_label_choice(id.to_string(), false, None, cx),
            "label:0" | "label-0" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Red), cx)
            }
            "label:1" | "label-1" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Orange), cx)
            }
            "label:2" | "label-2" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Amber), cx)
            }
            "label:3" | "label-3" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Green), cx)
            }
            "label:4" | "label-4" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Teal), cx)
            }
            "label:5" | "label-5" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Blue), cx)
            }
            "label:6" | "label-6" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Violet), cx)
            }
            "label:7" | "label-7" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Pink), cx)
            }
            _ => self.error = Some(format!("不支持的操作：{action}")),
        }
    }

    fn project_action(&mut self, cwd: &str, action: &str, cx: &mut Context<Self>) {
        self.context_menu = None;
        match action {
            "new" => self
                .workbench
                .update(cx, |wb, cx| wb.show_welcome(Some(cwd.into()), cx)),
            "files" => self.open_panel(Panel::Worktree(cwd.into()), cx),
            "toggle-tag" => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.toggle_tag(&dirs, cwd);
                self.persist_model(result, cx);
            }
            "restore" => {
                if let Some(meta) = self.model.state.projects.get_mut(cwd) {
                    meta.archived_at = None;
                }
                self.save(cx);
            }
            "edit" => self.pending_project = Some(cwd.into()),
            "prompt" => {
                self.input_dialog = Some(InputDialog {
                    title: "项目提示词".into(),
                    value: String::new(),
                    target: InputTarget::ProjectPrompt(cwd.to_string()),
                });
                self.pending_input_reset = true;
            }
            "stats" => self
                .workbench
                .update(cx, |wb, cx| wb.open_stats_for(Some(cwd.into()), cx)),
            "sync" => self.open_panel(Panel::Sync(cwd.into()), cx),
            "worktree" => self.open_panel(Panel::Worktree(cwd.into()), cx),
            "pin" => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.pin_project(&dirs, cwd);
                self.persist_model(result, cx);
            }
            "label" => self.cycle_label(cwd, true, cx),
            "project-label:clear" | "project-label-clear" => {
                self.set_label_choice(cwd.to_string(), true, None, cx)
            }
            "project-label:0" | "project-label-0" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Red), cx)
            }
            "project-label:1" | "project-label-1" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Orange), cx)
            }
            "project-label:2" | "project-label-2" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Amber), cx)
            }
            "project-label:3" | "project-label-3" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Green), cx)
            }
            "project-label:4" | "project-label-4" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Teal), cx)
            }
            "project-label:5" | "project-label-5" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Blue), cx)
            }
            "project-label:6" | "project-label-6" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Violet), cx)
            }
            "project-label:7" | "project-label-7" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Pink), cx)
            }
            "archive_all" | "batch_archive" => {
                // 批量归档会话：进入勾选模式，由组内批量条完成选择与归档。
                self.batch = true;
                self.selected.clear();
                self.batch_scope = Some(cwd.to_string());
            }
            "archive" => {
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::ArchiveProject(cwd.into()),
                    title: "归档项目".into(),
                    message: "项目将从当前列表隐藏，可在回收站恢复。".into(),
                })
            }
            "remove" => {
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::RemoveProject(cwd.into()),
                    title: "移除登记".into(),
                    message: "只移除侧栏登记，不删除磁盘项目。".into(),
                })
            }
            _ => self.error = Some(format!("不支持的操作：{action}")),
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default()
}

fn next_management_session_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
fn idle_status_label(status: crate::management::IdleTaskStatus) -> &'static str {
    match status {
        crate::management::IdleTaskStatus::Pending => "待执行",
        crate::management::IdleTaskStatus::Running => "执行中",
        crate::management::IdleTaskStatus::Succeeded => "已完成",
        crate::management::IdleTaskStatus::Failed => "失败",
    }
}

fn idle_status_tone(status: crate::management::IdleTaskStatus) -> my_gpui_kit::MyTone {
    match status {
        crate::management::IdleTaskStatus::Pending => my_gpui_kit::MyTone::Neutral,
        crate::management::IdleTaskStatus::Running => my_gpui_kit::MyTone::Info,
        crate::management::IdleTaskStatus::Succeeded => my_gpui_kit::MyTone::Success,
        crate::management::IdleTaskStatus::Failed => my_gpui_kit::MyTone::Danger,
    }
}

/// 闲时任务列表的固定列宽（逻辑像素）：项目、发起/执行时间、状态。
const IDLE_COL_PROJECT: f32 = 120.0;
const IDLE_COL_TIME: f32 = 100.0;
const IDLE_COL_STATUS: f32 = 72.0;

/// 表头与行共用同一列宽；固定列不收缩，空间不足时只压缩任务名列。
fn idle_fixed_col(width: f32, child: impl IntoElement) -> impl IntoElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .child(child)
}

fn schedule_status(status: crate::management::ScheduleRunStatus) -> &'static str {
    match status {
        crate::management::ScheduleRunStatus::Running => "运行中",
        crate::management::ScheduleRunStatus::Succeeded => "成功",
        crate::management::ScheduleRunStatus::Failed => "失败",
        crate::management::ScheduleRunStatus::Skipped => "已跳过",
    }
}
fn flow_kind(kind: crate::management::FlowKind) -> &'static str {
    match kind {
        crate::management::FlowKind::Skill => "技能",
        crate::management::FlowKind::Command => "命令",
        crate::management::FlowKind::Workflow => "工作流",
        crate::management::FlowKind::Schedule => "定时任务",
    }
}
fn flow_scope(scope: crate::management::FlowScope) -> &'static str {
    match scope {
        crate::management::FlowScope::User => "用户",
        crate::management::FlowScope::Project => "项目",
    }
}
fn schedule_icon_action(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    id: String,
    icon: &'static str,
    label: &'static str,
    disabled: bool,
    event: SidebarEvent,
) -> my_gpui_kit::MyIconButton {
    let weak = weak.clone();
    my_gpui_kit::MyIconButton::new(id, icon)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .hit_size(px(24.0))
        .accessibility_label(label)
        .tooltip(label)
        .disabled(disabled)
        .on_click(move |_, cx| weak_emit(&weak, event.clone(), cx))
}

fn schedule_select_trigger(
    p: my_gpui_kit::Palette,
    label: impl Into<my_gpui_kit::SharedString>,
) -> my_gpui_kit::AnyElement {
    div()
        .w_full()
        .min_w_0()
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(p.control_border)
        .bg(p.bg_surface)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_sm()
        .text_color(p.text_primary)
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .child(
            MyIcon::new("ChevronDown")
                .size(px(14.0))
                .color(p.text_tertiary),
        )
        .into_any_element()
}

fn schedule_input_row(
    label: &'static str,
    input: Option<&Entity<my_gpui_kit::component::input::InputState>>,
) -> my_gpui_kit::AnyElement {
    match input {
        Some(state) => my_gpui_kit::MyFieldRow::new(label)
            .child(my_gpui_kit::MyInput::new(state))
            .into_any_element(),
        None => div().into_any_element(),
    }
}

fn schedule_sub_field(
    p: my_gpui_kit::Palette,
    label: &'static str,
    control: impl IntoElement,
) -> my_gpui_kit::AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w_0()
        .flex_1()
        .child(div().text_xs().text_color(p.text_secondary).child(label))
        .child(control)
        .into_any_element()
}

fn schedule_sub_input(
    p: my_gpui_kit::Palette,
    label: &'static str,
    input: Option<&Entity<my_gpui_kit::component::input::InputState>>,
) -> my_gpui_kit::AnyElement {
    match input {
        Some(state) => schedule_sub_field(p, label, my_gpui_kit::MyInput::new(state)),
        None => div().into_any_element(),
    }
}

fn schedule_run_tone(status: crate::management::ScheduleRunStatus) -> my_gpui_kit::MyTone {
    match status {
        crate::management::ScheduleRunStatus::Running => my_gpui_kit::MyTone::Info,
        crate::management::ScheduleRunStatus::Succeeded => my_gpui_kit::MyTone::Success,
        crate::management::ScheduleRunStatus::Failed => my_gpui_kit::MyTone::Danger,
        crate::management::ScheduleRunStatus::Skipped => my_gpui_kit::MyTone::Neutral,
    }
}

fn format_time(ms: i64) -> String {
    if ms <= 0 {
        "从未".into()
    } else {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|time| {
                time.with_timezone(&chrono::Local)
                    .format("%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| ms.to_string())
    }
}
#[derive(Clone, Debug, Default)]
struct ScheduleSuggestion {
    name: String,
    time: String,
    cron: String,
    prompt: String,
}

fn normalize_hhmm(raw: &str) -> Option<String> {
    let (hour, minute) = raw.trim().split_once(':')?;
    let hour: u32 = hour.trim().parse().ok()?;
    let minute: u32 = minute.trim().parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(format!("{hour:02}:{minute:02}"))
}

fn parse_schedule_suggestion(raw: &str) -> Option<ScheduleSuggestion> {
    let text = raw.trim();
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end <= start {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(&text[start..=end]).ok()?;
    let field = |keys: &[&str]| -> String {
        keys.iter()
            .find_map(|key| value.get(*key).and_then(serde_json::Value::as_str))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let suggestion = ScheduleSuggestion {
        name: field(&["name", "title"]),
        time: field(&["time", "scheduleTime"]),
        cron: field(&["cron"]),
        prompt: field(&["prompt", "content"]),
    };
    if suggestion.name.is_empty()
        && suggestion.time.is_empty()
        && suggestion.cron.is_empty()
        && suggestion.prompt.is_empty()
    {
        None
    } else {
        Some(suggestion)
    }
}

fn schedule_optimize_instruction(editor: &ScheduleDraft) -> String {
    let name = editor.name.trim();
    let prompt = editor.prompt.trim();
    let schedule = editor
        .effective_cron()
        .map(|cron| format!("{cron}（{}）", crate::management::cron_describe(&cron)))
        .unwrap_or_else(|_| "未填写".to_string());
    format!(
        "请根据已填写信息完善一个定时任务，只返回 JSON 对象，不要 Markdown、不要解释。\n\
格式：{{\"name\":\"简洁任务名（20 字以内）\",\"time\":\"HH:mm\",\"prompt\":\"可直接执行的完整提示词\"}}\n\
要求：保留已填写内容的原意、约束和技术细节；优化已有执行内容；未填写的内容按上下文合理补全；不要执行任务。\n\
已填写信息：\n任务名：{}\n执行时间：{schedule}\n执行内容：{}",
        if name.is_empty() { "未填写" } else { name },
        if prompt.is_empty() { "未填写" } else { prompt },
    )
}

fn apply_schedule_suggestion(editor: &mut ScheduleDraft, suggestion: &ScheduleSuggestion) {
    if editor.name.trim().is_empty() && !suggestion.name.is_empty() {
        editor.name = suggestion.name.clone();
    }
    match editor.cron_preset {
        0..=3 if editor.cron_time.trim().is_empty() => {
            if let Some(time) = normalize_hhmm(&suggestion.time) {
                editor.cron_time = time;
            }
        }
        6 if editor.cron.trim().is_empty() => {
            if !suggestion.cron.trim().is_empty() {
                editor.cron = suggestion.cron.trim().to_string();
            } else if let Some(time) = normalize_hhmm(&suggestion.time) {
                if let Some((hour, minute)) = time.split_once(':') {
                    let hour: u8 = hour.parse().unwrap_or(9);
                    let minute: u8 = minute.parse().unwrap_or(0);
                    editor.cron = format!("{minute} {hour} * * *");
                }
            }
        }
        _ => {}
    }
    if !suggestion.prompt.is_empty() {
        editor.prompt = suggestion.prompt.clone();
    }
}

fn schedule_task_from_draft(
    editor: &ScheduleDraft,
    existing: Option<&crate::management::ScheduleTask>,
    cron: &str,
) -> crate::management::ScheduleTask {
    crate::management::ScheduleTask {
        id: match &editor.target {
            ScheduleEditorTarget::New => format!("schedule-{}", now_ms()),
            ScheduleEditorTarget::Edit(id) => id.clone(),
        },
        name: editor.name.trim().into(),
        cwd: editor.cwd.trim().into(),
        cron: cron.trim().into(),
        prompt: editor.prompt.clone(),
        model: editor.model.clone(),
        thinking: editor.thinking.clone(),
        mode: match existing.map(|task| task.mode.as_str()) {
            Some(stored @ ("plan" | "confirm" | "edit" | "full"))
                if crate::management::schedule_mode_label(stored) == editor.mode =>
            {
                stored.into()
            }
            _ => match editor.mode.as_str() {
                "规划" => "plan",
                "确认" => "confirm",
                "编辑" => "edit",
                "完全" => "full",
                other => other,
            }
            .into(),
        },
        enabled: editor.enabled,
        attachments: editor.attachments.clone(),
        created_at: existing.map(|task| task.created_at).unwrap_or_else(now_ms),
        last_fired_at: existing.map(|task| task.last_fired_at).unwrap_or_default(),
    }
}

impl SidebarView {
    fn load_management(&mut self, cx: &mut Context<Self>) {
        self.management.loading = true;
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::management::load_schedules(&dirs) {
            Ok(schedules) => {
                let badges = crate::management::idle_badge_counts(&schedules);
                self.management.schedules = Some(schedules);
                self.workbench.update(cx, |wb, _| wb.idle_badges = badges);
            }
            Err(error) => self.management.error = Some(error),
        }
        match crate::management::load_flows(&dirs) {
            Ok(flows) => self.management.flows = Some(flows),
            Err(error) => {
                let error = format!("流程库：{error}");
                self.management.error = Some(match self.management.error.take() {
                    Some(previous) => format!("{previous}；{error}"),
                    None => error,
                });
            }
        }
        self.management.loading = false;
    }

    fn open_management_command(
        &mut self,
        command: crate::management::ManagementCommand,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        match command {
            crate::management::ManagementCommand::Skipped { reason, .. } => {
                self.management.notice = Some(reason);
                return Ok(true);
            }
            crate::management::ManagementCommand::Failed { error, .. } => {
                self.management.error = Some(error);
                return Ok(true);
            }
            other => self
                .workbench
                .update(cx, |wb, cx| wb.open_management_command(other, cx)),
        }
    }

    fn management_result(
        &mut self,
        result: Result<crate::management::ManagementCommand, String>,
        cx: &mut Context<Self>,
    ) {
        match result.and_then(|command| self.open_management_command(command, cx)) {
            Ok(false) => self.management.notice = Some("已创建真实会话并发送首条消息".into()),
            Ok(true) => {}
            Err(error) => self.management.error = Some(error),
        }
        if !self
            .management
            .error
            .as_ref()
            .is_some_and(|error| error.contains("解析"))
        {
            self.load_management(cx);
        }
    }

    fn run_schedule(&mut self, id: String, cx: &mut Context<Self>) {
        self.management.history_for = Some(id.clone());
        match crate::control::execute_sync(
            "schedules.run",
            &serde_json::json!({ "id": id }),
            &self.workbench,
            &self.settings,
            cx,
        ) {
            Ok(_) => self.management.notice = Some("已创建真实会话并发送首条消息".into()),
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    fn toggle_schedule(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::control::execute_data(
            &dirs,
            "schedules.set_enabled",
            &serde_json::json!({ "id": id, "enabled": enabled }),
            "",
        ) {
            Ok(_) => self.management.error = None,
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    fn optimize_schedule_prompt(&mut self, cx: &mut Context<Self>) {
        if self.management.optimizing {
            return;
        }
        let Some(editor) = self.management.editor.clone() else {
            return;
        };
        if editor.name.trim().is_empty() && editor.prompt.trim().is_empty() {
            self.management.error = Some("请先填写任务标题或执行内容再优化".into());
            return;
        }
        let dirs = self.workbench.read(cx).dirs.clone();
        let (cwd, model) = {
            let wb = self.workbench.read(cx);
            (
                if editor.cwd.trim().is_empty() {
                    wb.active_cwd.clone().unwrap_or_default()
                } else {
                    editor.cwd.clone()
                },
                if editor.model.trim().is_empty() {
                    wb.selected_model.clone()
                } else {
                    editor.model.clone()
                },
            )
        };
        let instruction = schedule_optimize_instruction(&editor);
        let target = editor.target.clone();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.management.optimizing = true;
        self.management.error = None;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                crate::oneshot::ask_cancellable(&dirs, &cwd, &model, &instruction, cancel)
            })
            .await;
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |this, cx| {
                    this.management.optimizing = false;
                    match result {
                        Ok(text) => {
                            if let Some(editor) = &mut this.management.editor {
                                if editor.target == target {
                                    if let Some(suggestion) = parse_schedule_suggestion(&text) {
                                        apply_schedule_suggestion(editor, &suggestion);
                                    } else if !text.trim().is_empty() {
                                        editor.prompt = text;
                                    }
                                    // 下一次 render 走 ensure_schedule_editor 把新文本写回输入框。
                                    this.management.editor_pending = true;
                                }
                            }
                        }
                        Err(error) => this.management.error = Some(error),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn run_due_schedules(&mut self, cx: &mut Context<Self>) -> bool {
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::management::claim_due(&dirs, now_ms()) {
            Ok(claimed) => {
                let fired = !claimed.is_empty();
                for (_, command) in claimed {
                    self.management_result(Ok(command), cx);
                }
                fired
            }
            Err(error) => {
                self.management.error = Some(error);
                true
            }
        }
    }

    fn new_schedule(&mut self, cx: &mut Context<Self>) {
        let (model, thinking) = {
            let wb = self.workbench.read(cx);
            (wb.selected_model.clone(), wb.thinking.clone())
        };
        self.management.history_for = None;
        self.management.model_query.clear();
        self.management.model_picker_active = None;
        self.management.editor = Some(ScheduleDraft {
            target: ScheduleEditorTarget::New,
            name: String::new(),
            cwd: self
                .model
                .state
                .project_order
                .first()
                .cloned()
                .unwrap_or_default(),
            cron: "0 9 * * *".into(),
            cron_preset: 0,
            cron_time: "09:00".into(),
            cron_weekday: "1".into(),
            cron_month_day: "1".into(),
            cron_every_n: "15".into(),
            cron_minute: "0".into(),
            prompt: String::new(),
            model,
            thinking,
            mode: "编辑".into(),
            attachments: Vec::new(),
            enabled: true,
        });
        self.management.editor_pending = true;
    }

    fn edit_schedule(&mut self, id: String, _cx: &mut Context<Self>) {
        let task = self
            .management
            .schedules
            .as_ref()
            .and_then(|state| state.tasks.iter().find(|task| task.id == id).cloned());
        self.management.history_for = None;
        self.management.model_query.clear();
        self.management.model_picker_active = None;
        self.management.editor = task.map(|task| ScheduleDraft {
            target: ScheduleEditorTarget::Edit(task.id.clone()),
            name: task.name,
            cwd: task.cwd,
            cron: task.cron,
            cron_preset: 6,
            cron_time: "09:00".into(),
            cron_weekday: "1".into(),
            cron_month_day: "1".into(),
            cron_every_n: "15".into(),
            cron_minute: "0".into(),
            prompt: task.prompt,
            model: task.model,
            thinking: task.thinking,
            mode: crate::management::schedule_mode_label(&task.mode).into(),
            attachments: task.attachments,
            enabled: task.enabled,
        });
        self.management.editor_pending = true;
    }

    fn ensure_schedule_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.management.input_subscriptions.clear();
        self.management.inputs.clear();
        let Some(editor) = self.management.editor.clone() else {
            self.management.prompt = None;
            return;
        };
        let values = [
            editor.name.clone(),
            editor.cron_time.clone(),
            editor.cron_month_day.clone(),
            editor.cron_every_n.clone(),
            editor.cron_minute.clone(),
            editor.cron.clone(),
        ];
        for (index, value) in values.into_iter().enumerate() {
            let input: Entity<my_gpui_kit::component::input::InputState> =
                window.use_keyed_state(format!("schedule-input-{index}"), cx, |window, cx| {
                    my_gpui_kit::component::input::InputState::new(window, cx)
                });
            input.update(cx, |input, cx| input.set_value(value, window, cx));
            let subscription = cx.subscribe(
                &input,
                move |this: &mut SidebarView,
                      input: Entity<my_gpui_kit::component::input::InputState>,
                      event: &my_gpui_kit::component::input::InputEvent,
                      cx: &mut Context<SidebarView>| {
                    if matches!(event, my_gpui_kit::component::input::InputEvent::Change) {
                        this.on_event(
                            SidebarEvent::ScheduleDraftChange(
                                index,
                                my_gpui_kit::input_state::value(&input, cx),
                            ),
                            cx,
                        );
                    }
                },
            );
            self.management.input_subscriptions.push(subscription);
            self.management.inputs.push(input);
        }
        let prompt: Entity<my_gpui_kit::component::input::TextareaState> =
            window.use_keyed_state("schedule-prompt-input", cx, |window, cx| {
                my_gpui_kit::component::input::TextareaState::new(window, cx)
            });
        prompt.update(cx, |input, cx| input.set_value(editor.prompt, window, cx));
        let prompt_subscription = cx.subscribe(
            &prompt,
            |this: &mut SidebarView,
             input: Entity<my_gpui_kit::component::input::TextareaState>,
             event: &my_gpui_kit::component::input::InputEvent,
             cx: &mut Context<SidebarView>| {
                if matches!(event, my_gpui_kit::component::input::InputEvent::Change) {
                    this.on_event(
                        SidebarEvent::SchedulePromptChange(input.read(cx).value().to_string()),
                        cx,
                    );
                }
            },
        );
        self.management
            .input_subscriptions
            .push(prompt_subscription);
        self.management.prompt = Some(prompt);
        let model_query = self.management.model_query.clone();
        let search: Entity<my_gpui_kit::component::input::InputState> =
            window.use_keyed_state("schedule-model-search", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            });
        if search.read(cx).value().as_ref() != model_query {
            search.update(cx, |input, cx| input.set_value(model_query, window, cx));
        }
        let search_subscription = cx.subscribe(
            &search,
            |this: &mut SidebarView,
             input: Entity<my_gpui_kit::component::input::InputState>,
             event: &my_gpui_kit::component::input::InputEvent,
             cx: &mut Context<SidebarView>| {
                if matches!(event, my_gpui_kit::component::input::InputEvent::Change) {
                    this.management.model_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        self.management
            .input_subscriptions
            .push(search_subscription);
        self.management.model_search = Some(search);
    }

    fn save_schedule(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.management.editor.clone() else {
            return;
        };
        if editor.name.trim().is_empty()
            || editor.cwd.trim().is_empty()
            || editor.prompt.trim().is_empty()
        {
            self.management.error = Some("请填写任务标题、归属项目与执行内容".into());
            return;
        }
        let cron = match editor.effective_cron() {
            Ok(cron) => cron,
            Err(error) => {
                self.management.error = Some(error);
                return;
            }
        };
        let dirs = self.workbench.read(cx).dirs.clone();
        if let Err(error) = crate::management::cron_next(&dirs, &cron, now_ms()) {
            self.management.error = Some(format!(
                "cron 表达式不合法（标准 5 字段：分 时 日 月 周）：{error}"
            ));
            return;
        }
        let existing = self.management.schedules.as_ref().and_then(|state| {
            state.tasks.iter().find(
                |task| matches!(&editor.target, ScheduleEditorTarget::Edit(id) if id == &task.id),
            )
        });
        let task = schedule_task_from_draft(&editor, existing, &cron);
        let result = serde_json::to_value(&task)
            .map_err(|error| format!("定时任务参数无效：{error}"))
            .and_then(|task| {
                crate::control::execute_data(
                    &dirs,
                    "schedules.save",
                    &serde_json::json!({ "task": task }),
                    "",
                )
            })
            .map(|_| ());
        if result.is_ok() {
            self.management.editor = None;
            self.management.input_subscriptions.clear();
            self.management.inputs.clear();
            self.management.prompt = None;
        }
        match result {
            Ok(()) => {
                self.management.notice = Some("定时任务已保存".into());
                self.management.error = None;
            }
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    fn remove_schedule(&mut self, id: &str, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::control::execute_data(
            &dirs,
            "schedules.delete",
            &serde_json::json!({ "id": id }),
            "",
        ) {
            Ok(_) => {
                self.management.notice = Some("定时任务已删除".into());
                self.management.error = None;
                if self.management.history_for.as_deref() == Some(id) {
                    self.management.history_for = None;
                }
            }
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    /// 闲时任务保存（内容、闲置开关、归档都走同一条控制接口）。
    fn save_idle_task(&mut self, task: crate::management::IdleTask, cx: &mut Context<Self>) -> bool {
        let dirs = self.workbench.read(cx).dirs.clone();
        let payload = serde_json::json!({ "task": task });
        match crate::control::execute_data(&dirs, "idle_tasks.save", &payload, "") {
            Ok(_) => {
                self.management.error = None;
                self.load_management(cx);
                true
            }
            Err(error) => {
                self.management.error = Some(error);
                false
            }
        }
    }

    fn toggle_idle_paused(&mut self, id: String, paused: bool, cx: &mut Context<Self>) {
        let Some(task) = self
            .management
            .schedules
            .as_ref()
            .and_then(|state| state.idle_tasks.iter().find(|task| task.id == id).cloned())
        else {
            return;
        };
        let mut updated = task;
        updated.paused = paused;
        if self.save_idle_task(updated, cx) {
            self.management.notice = Some(if paused {
                "已设为闲置，不参与闲时自动发起".into()
            } else {
                "已取消闲置，恢复闲时自动发起".into()
            });
        }
    }

    fn archive_idle_task(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(task) = self
            .management
            .schedules
            .as_ref()
            .and_then(|state| state.idle_tasks.iter().find(|task| task.id == id).cloned())
        else {
            return;
        };
        let mut updated = task;
        updated.archived = true;
        if self.save_idle_task(updated, cx) {
            self.management.notice = Some("闲时任务已归档，可在「查询历史」中查看".into());
        }
    }

    fn remove_idle_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::control::execute_data(
            &dirs,
            "idle_tasks.delete",
            &serde_json::json!({ "id": id }),
            "",
        ) {
            Ok(_) => {
                self.management.notice = Some("闲时任务已删除".into());
                self.management.error = None;
                if self.management.idle_result_for.as_deref() == Some(id) {
                    self.management.idle_result_for = None;
                }
            }
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    fn run_idle_task(&mut self, id: String, cx: &mut Context<Self>) {
        match crate::control::execute_sync(
            "idle_tasks.run",
            &serde_json::json!({ "id": id }),
            &self.workbench,
            &self.settings,
            cx,
        ) {
            Ok(_) => {
                self.management.notice = Some("已启动会话并自动发送任务".into());
                self.management.error = None;
            }
            Err(error) => self.management.error = Some(error),
        }
        self.load_management(cx);
    }

    /// 闲时自动发起：运行中任务数不超过阈值时，按发起时间顺序后台启动（不切换当前会话）。
    fn run_idle_tasks(&mut self, cx: &mut Context<Self>) -> bool {
        let running = self.workbench.read(cx).running_count();
        let dirs = self.workbench.read(cx).dirs.clone();
        match crate::management::claim_idle_tasks(&dirs, running) {
            Ok(commands) if !commands.is_empty() => {
                let mut started = 0;
                for command in commands {
                    let result = self.workbench.update(cx, |wb, cx| {
                        wb.open_management_command_with_focus(command, false, cx)
                    });
                    match result {
                        Ok(_) => started += 1,
                        Err(error) => self.management.error = Some(error),
                    }
                }
                if started > 0 {
                    self.load_management(cx);
                    true
                } else {
                    false
                }
            }
            Ok(_) => false,
            Err(error) => {
                self.management.error = Some(error);
                true
            }
        }
    }
}
fn label_dot_color(color: LabelColor) -> my_gpui_kit::Hsla {
    my_gpui_kit::rgb(match color {
        LabelColor::Red => 0xef4444,
        LabelColor::Orange => 0xf97316,
        LabelColor::Amber => 0xf59e0b,
        LabelColor::Green => 0x22c55e,
        LabelColor::Teal => 0x14b8a6,
        LabelColor::Blue => 0x3b82f6,
        LabelColor::Violet => 0x8b5cf6,
        LabelColor::Pink => 0xec4899,
    })
    .into()
}
fn label_dot(color: LabelColor) -> &'static str {
    match color {
        LabelColor::Red => "#ef4444 红",
        LabelColor::Orange => "#f97316 橙",
        LabelColor::Amber => "#f59e0b 黄",
        LabelColor::Green => "#22c55e 绿",
        LabelColor::Teal => "#14b8a6 青",
        LabelColor::Blue => "#3b82f6 蓝",
        LabelColor::Violet => "#8b5cf6 紫",
        LabelColor::Pink => "#ec4899 粉",
    }
}
fn label_name(label: Option<LabelColor>) -> &'static str {
    match label {
        None => "无",
        Some(LabelColor::Red) => "红",
        Some(LabelColor::Orange) => "橙",
        Some(LabelColor::Amber) => "黄",
        Some(LabelColor::Green) => "绿",
        Some(LabelColor::Teal) => "青",
        Some(LabelColor::Blue) => "蓝",
        Some(LabelColor::Violet) => "紫",
        Some(LabelColor::Pink) => "粉",
    }
}
fn token_count(value: u64) -> String {
    omp_core::turn_stats::format_token_count(value as i64)
}

pub(crate) fn relative_time(modified: f64) -> String {
    if modified <= 0.0 {
        return "刚刚".into();
    }
    let elapsed = (now_ms() as f64 / 1000.0 - modified).max(0.0) as i64;
    match elapsed {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", elapsed / 60),
        3600..=86399 => format!("{} 小时前", elapsed / 3600),
        86400..=2591999 => format!("{} 天前", elapsed / 86400),
        _ => format!("{} 个月前", elapsed / 2592000),
    }
}

fn sidebar_icon_button(
    id: impl Into<my_gpui_kit::SharedString>,
    icon: &'static str,
    label: &'static str,
    on_click: impl Fn(&mut my_gpui_kit::Window, &mut my_gpui_kit::App) + 'static,
) -> MyIconButton {
    MyIconButton::new(id, icon)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .accessibility_label(label)
        .tooltip(label)
        .on_click(on_click)
}

/// 组头无框 24px 图标按钮（对标 Tauri `.wb-group-tool` / `.wb-group-add`）。
/// 图标与项目栏右上角工具组同档 16px，24px 命中区与 Tauri 一致。
/// 颜色取 `p.text_tertiary`：Tauri 的 `--text-disabled` 是 oklch(0.6)，对应 GPUI 的
/// `text_tertiary`（0.61）；GPUI 的 `text_disabled` 只有 0.42，会暗得看不清。
fn group_icon_button(
    id: impl Into<my_gpui_kit::SharedString>,
    icon: &str,
    label: &'static str,
    color: my_gpui_kit::Hsla,
    _cx: &my_gpui_kit::App,
    on_click: impl Fn(&mut my_gpui_kit::Window, &mut my_gpui_kit::App) + 'static,
) -> MyIconButton {
    MyIconButton::new(id, icon)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .hit_size(px(24.0))
        .color(color)
        .accessibility_label(label)
        .tooltip(label)
        .on_click(on_click)
}

fn tool_button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    on_click: impl Fn(&mut my_gpui_kit::Window, &mut my_gpui_kit::App) + 'static,
) -> MyIconButton {
    MyIconButton::new(id, icon)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .hit_size(px(24.0))
        .accessibility_label(label)
        .tooltip(label)
        .on_click(on_click)
}

fn sidebar_action(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    shortcut: &'static str,
    badges: &[(usize, my_gpui_kit::MyTone)],
    palette: my_gpui_kit::Palette,
    on_click: impl Fn(&my_gpui_kit::ClickEvent, &mut my_gpui_kit::Window, &mut my_gpui_kit::App)
        + 'static,
) -> impl IntoElement {
    let badges: Vec<(usize, my_gpui_kit::MyTone)> = badges
        .iter()
        .copied()
        .filter(|(count, _)| *count > 0)
        .collect();
    div().id(id).test_support().h(px(34.0)).child(
        my_gpui_kit::component::button::Button::new(format!("{id}-action"))
            .size_full()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(8.0))
            .text_sm()
            .text_color(palette.text_secondary)
            .accessibility_label(label)
            .on_click(on_click)
            .child(MyIcon::new(icon).size(px(crate::ui_metrics::icon::ROW)))
            .child(div().flex_1().child(label))
            .when(!badges.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(badges.into_iter().map(|(count, tone)| {
                            my_gpui_kit::MyBadge::new()
                                .label(count.to_string())
                                .tone(tone)
                        })),
                )
            })
            .when(!shortcut.is_empty(), |this| {
                this.child(
                    div()
                        .px_1()
                        .border_1()
                        .border_color(palette.border_subtle)
                        .rounded(px(6.0))
                        .text_xs()
                        .child(shortcut),
                )
            }),
    )
}

/// 组头读取区：小色点 + 数字（对标 Tauri `.wb-group-state`）。
fn state_metric(value: String, color: my_gpui_kit::Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(3.0))
        .h(px(16.0))
        .px(px(6.0))
        .rounded_full()
        .bg(color.opacity(0.12))
        .font_family(crate::MONO_FONT_FAMILY)
        .text_xs()
        .text_color(color)
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(color.opacity(0.9)))
        .child(value)
}

/// 右键菜单「颜色标注」二级色板：8 色 + 已标注时的「清除标注」。
fn label_submenu_item(prefix: &str, current: Option<LabelColor>) -> MyMenuItem {
    let mut item = MyMenuItem::new("label", "颜色标注");
    for (index, color) in crate::sidebar_actions::LABEL_COLORS.into_iter().enumerate() {
        item = item.child(MyMenuItem::new(
            format!("{prefix}:{index}"),
            label_dot(color),
        ));
    }
    if current.is_some() {
        item = item.child(MyMenuItem::new(format!("{prefix}:clear"), "清除标注"));
    }
    item
}

fn grouped_menu_items(groups: Vec<Vec<MyMenuItem>>) -> Vec<MyMenuItem> {
    let mut items = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !items.is_empty() {
            items.push(MyMenuItem::new("separator", "").separator(true));
        }
        items.extend(group);
    }
    items
}

fn menu_item(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    id: &str,
    label: &str,
    action: SidebarEvent,
) -> my_gpui_kit::MyDropdownItem {
    let weak = weak.clone();
    let id = id.to_string();
    my_gpui_kit::MyDropdownItem::new(label)
        .value(id)
        .on_click(move |_, cx| weak_emit(&weak, action.clone(), cx))
}

fn menu_choice(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    id: &str,
    label: &str,
    make: fn(String) -> SidebarEvent,
) -> my_gpui_kit::MyDropdownItem {
    let weak = weak.clone();
    let key = id.to_string();
    let label = label.to_string();
    let choice = key.clone();
    my_gpui_kit::MyDropdownItem::new(label)
        .value(key)
        .on_click(move |_, cx| weak_emit(&weak, make(choice.clone()), cx))
}

impl SidebarView {
    fn render_top(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let width = self.settings.read(cx).values.sidebar_width;
        let (idle_pending, idle_done) = self.workbench.read(cx).idle_badges;
        let idle_badges = [
            (idle_pending, my_gpui_kit::MyTone::Info),
            (idle_done, my_gpui_kit::MyTone::Success),
        ];
        div()
            .w(px(width))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .when(width >= 240.0, |this| {
                        this.child(
                            my_gpui_kit::img(app_icon_image().clone())
                                .w(px(crate::ui_metrics::icon::HERO))
                                .h(px(crate::ui_metrics::icon::HERO))
                                .object_fit(ObjectFit::Contain),
                        )
                    })
                    .child(div().flex_1())
                    .child(tool_button(
                        "sidebar-theme",
                        "Sunny",
                        "切换主题",
                        {
                            let settings = self.settings.clone();
                            move |_, cx| {
                                let next = if settings.read(cx).values.theme == "dark" {
                                    "light"
                                } else {
                                    "dark"
                                };
                                settings.update(cx, |state, cx| {
                                    state.on_event(
                                        crate::settings::state::SettingsEvent::Theme(next.into()),
                                        cx,
                                    );
                                });
                            }
                        },
                    ))
                    .child(tool_button(
                        "sidebar-workflow",
                        "Collection",
                        "工作流中心",
                        {
                            let weak = weak.clone();
                            move |_, cx| weak_emit(&weak, SidebarEvent::More("flows".into()), cx)
                        },
                    ))
                    .child(tool_button("sidebar-help", "Guide", "帮助", {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::OpenPanel(Panel::Help), cx)
                    }))
                    .child(tool_button("sidebar-usage", "DataLine", "用量统计", {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::OpenUsagePage, cx)
                    }))
                    .child(tool_button("sidebar-recycle", "Delete", "回收站", {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::More("recycle".into()), cx)
                    }))
                    .child(tool_button("sidebar-settings", "Settings", "设置", {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::More("settings".into()), cx)
                    }))
                    .child(tool_button(
                        "sidebar-collapse",
                        "PanelLeftClose",
                        "收起侧栏",
                        {
                            let weak = weak.clone();
                            move |_, cx| weak_emit(&weak, SidebarEvent::ToggleSidebar, cx)
                        },
                    )),
            )
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(sidebar_action(
                        "sidebar-new",
                        "Plus",
                        "新建会话",
                        "Ctrl+N",
                        &[],
                        p,
                        {
                            let weak = weak.clone();
                            move |_, _, cx| weak_emit(&weak, SidebarEvent::New, cx)
                        },
                    ))
                    .child(sidebar_action(
                        "sidebar-search",
                        "Search",
                        "搜索",
                        "Ctrl+K",
                        &[],
                        p,
                        {
                            let weak = weak.clone();
                            move |_, _, cx| weak_emit(&weak, SidebarEvent::OpenPalette, cx)
                        },
                    ))
                    .child(sidebar_action(
                        "sidebar-flows",
                        "Collection",
                        "流程库",
                        "",
                        &[],
                        p,
                        {
                            let weak = weak.clone();
                            move |_, _, cx| weak_emit(&weak, SidebarEvent::More("flows".into()), cx)
                        },
                    ))
                    .child(sidebar_action(
                        "sidebar-schedules",
                        "AlarmClock",
                        "任务",
                        "",
                        &idle_badges,
                        p,
                        {
                            let weak = weak.clone();
                            move |_, _, cx| {
                                weak_emit(&weak, SidebarEvent::More("schedules".into()), cx)
                            }
                        },
                    )),
            )
    }

    fn render_filters(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let selected = match self.view {
            View::Project => 0,
            View::Time => 1,
            View::Tag => 2,
        };
        // 全部收起 / 展开只在项目与标签视图、且确有分组时出现。
        let fold_visible = match self.view {
            View::Project => !self.model.groups().is_empty(),
            View::Tag => !self.model.tag_groups().is_empty(),
            View::Time => false,
        };
        let fold_collapsed = self.fold_all_collapsed();
        div()
            .id("sidebar-filters")
            .test_support()
            .px_2()
            .pt_3()
            .pb_1()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div().flex_1().min_w_0().child(
                    my_gpui_kit::MySegmented::new("sidebar-view", ["项目", "时间", "标签"])
                        .selected(selected)
                        .size(my_gpui_kit::ControlSize::Small)
                        .fill()
                        .on_change({
                            let weak = weak.clone();
                            move |index, _, cx| {
                                weak_emit(
                                    &weak,
                                    SidebarEvent::View(match index {
                                        1 => View::Time,
                                        2 => View::Tag,
                                        _ => View::Project,
                                    }),
                                    cx,
                                )
                            }
                        }),
                ),
            )
            .child(tool_button("sidebar-locate", "Aim", "定位当前会话", {
                let weak = weak.clone();
                move |_, cx| weak_emit(&weak, SidebarEvent::Locate, cx)
            }))
            .child(tool_button(
                "sidebar-refresh",
                "Refresh",
                "刷新会话目录",
                {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::More("refresh".into()), cx)
                },
            ))
            .when(fold_visible, |this| {
                this.child(tool_button(
                    "sidebar-fold-all",
                    if fold_collapsed {
                        "ChevronRight"
                    } else {
                        "ChevronDown"
                    },
                    if fold_collapsed {
                        "全部展开"
                    } else {
                        "全部收起"
                    },
                    {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::FoldAll, cx)
                    },
                ))
            })
    }

    fn render_list(
        &mut self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &mut Context<Self>,
    ) -> Vec<my_gpui_kit::AnyElement> {
        let p = my_gpui_kit::palette(cx);
        let mut children: Vec<my_gpui_kit::AnyElement> = Vec::new();
        if let Some(error) = self.error.clone() {
            children.push(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error)
                    .into_any_element(),
            );
        }
        if let Some(notice) = self.notice.clone() {
            children.push(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(p.success_text)
                    .child(notice)
                    .into_any_element(),
            );
        }
        let scroll_target = self.pending_scroll.take();
        let target_cwd = scroll_target.as_ref().and_then(|target| {
            self.model
                .groups()
                .into_iter()
                .find(|group| group.tasks.iter().any(|task| task.id == *target))
                .map(|group| group.cwd)
        });
        match self.view {
            View::Project => {
                let groups = self.model.groups();
                if groups.is_empty() {
                    children.push(empty_list_text("暂无项目，点击 + 新建项目", p));
                }
                for group in &groups {
                    if scroll_target
                        .as_ref()
                        .is_some_and(|target| group.tasks.iter().any(|task| task.id == *target))
                    {
                        self.list_scroll.scroll_to_item(children.len());
                    }
                    children.push(
                        self.render_group(window, weak, group, None, cx)
                            .into_any_element(),
                    );
                }
            }
            View::Time => {
                let all = self.model.time_entries();
                let visible: Vec<_> = all
                    .iter()
                    .filter(|(_, task)| {
                        self.visible_tasks(
                            &crate::sidebar_model::ProjectGroup {
                                cwd: task.cwd.clone(),
                                project: String::new(),
                                project_type: String::new(),
                                tags: vec![],
                                pinned: false,
                                fresh: false,
                                remote: false,
                                tasks: vec![(*task).clone()],
                            },
                            cx,
                        )
                        .len()
                            > 0
                    })
                    .take(if self.batch || self.expanded.contains("time") {
                        all.len()
                    } else {
                        30
                    })
                    .collect();
                if all.is_empty() {
                    children.push(empty_list_text("暂无会话，新建会话后会按时间显示在这里", p));
                }
                let visible_count = visible.len();
                if self.batch {
                    children.push(self.render_batch_timeline(weak, cx));
                }
                for (cwd, task) in visible {
                    if scroll_target
                        .as_ref()
                        .is_some_and(|target| task.id == *target)
                    {
                        self.list_scroll.scroll_to_item(children.len());
                    }
                    let project_name = self.model.project_name(&cwd);
                    children.push(
                        self.render_session(window, weak, &task, Some(&project_name), cx)
                            .into_any_element(),
                    );
                }
                if !self.batch && all.len() > 30 {
                    children.push(more_button(
                        weak,
                        "time",
                        all.len(),
                        30,
                        self.expanded.contains("time"),
                    ));
                }
            }
            View::Tag => {
                let tag_groups = self.model.tag_groups();
                if tag_groups.is_empty() {
                    children.push(empty_list_text(
                        "暂无标签项目，在项目中添加标签后会显示在这里",
                        p,
                    ));
                }
                for tag_group in tag_groups {
                    if target_cwd
                        .as_ref()
                        .is_some_and(|cwd| tag_group.projects.iter().any(|item| item.cwd == *cwd))
                    {
                        self.list_scroll.scroll_to_item(children.len());
                    }
                    let tag = tag_group.tag;
                    let projects = tag_group.projects;
                    let collapsed = self
                        .model
                        .state
                        .collapsed_tags
                        .get(&tag)
                        .copied()
                        .unwrap_or(false);
                    let click_weak = weak.clone();
                    let tag_for_click = tag.clone();
                    let display_tag = tag_label(&tag).to_string();
                    let mut group_column = div().flex().flex_col().gap_1().child(
                        MyButton::new(format!("tag-{tag}"))
                            .accessibility_label(display_tag.clone())
                            .small()
                            .ghost()
                            .block()
                            .child(
                                div()
                                    .id(format!("tag-label-{tag}"))
                                    .test_support()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_start()
                                    .gap_1()
                                    .child(
                                        MyIcon::new(if collapsed {
                                            "ChevronRight"
                                        } else {
                                            "ChevronDown"
                                        })
                                        .size(px(crate::ui_metrics::icon::INLINE))
                                        .color(p.text_tertiary),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .child(display_tag),
                                    ),
                            )
                            .on_click(move |_, cx| {
                                weak_emit(
                                    &click_weak,
                                    SidebarEvent::ToggleTag(tag_for_click.clone()),
                                    cx,
                                )
                            }),
                    );
                    if !collapsed {
                        group_column =
                            group_column.child(div().flex().flex_col().gap_1().children(
                                projects.iter().map(|group| {
                                    self.render_group(window, weak, group, Some(&tag), cx)
                                }),
                            ));
                    }
                    children.push(group_column.into_any_element());
                }
            }
        }
        children
    }

    fn render_group(
        &self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        group: &crate::sidebar_model::ProjectGroup,
        _tag: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let tasks = self.visible_tasks(group, cx);
        // 三档与行内状态点同源：绿=回合运行中、黄=存活且已跑过回合、红=未查看的异常（进程不在也保留）；其余只进灰色总数。
        let (mut busy, mut idle, mut failed) = (0usize, 0usize, 0usize);
        let mut active = Vec::with_capacity(tasks.len());
        for task in &tasks {
            let state = self.run_state(&task.id, cx);
            match state {
                SessionRunState::Running => busy += 1,
                SessionRunState::Failed => failed += 1,
                SessionRunState::Done => idle += 1,
                SessionRunState::Stopped => {}
            }
            active.push(matches!(state, SessionRunState::Running));
        }
        let total = tasks.len();
        let collapsed = self
            .model
            .state
            .collapsed_groups
            .get(&group.cwd)
            .copied()
            .unwrap_or(false);
        let expanded = self.expanded.contains(&group.cwd);
        let header_weak = weak.clone();
        let header_cwd = group.cwd.clone();
        let context_weak = weak.clone();
        let context_cwd = group.cwd.clone();
        let header = div()
                    .id(format!("group-{}", group.cwd))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(
                        MyIcon::new("Grip")
                            .size(px(crate::ui_metrics::icon::TINY))
                            .color(p.text_tertiary),
                    )
                    .on_mouse_down(
                        my_gpui_kit::MouseButton::Right,
                        move |event: &my_gpui_kit::MouseDownEvent, _, cx| {
                            weak_emit(
                                &context_weak,
                                SidebarEvent::OpenContext(
                                    context_cwd.clone(),
                                    event.position.x.as_f32(),
                                    event.position.y.as_f32(),
                                ),
                                cx,
                            )
                        },
                    )
                    .child(group_icon_button(
                        format!("caret-{}", group.cwd),
                        if collapsed {
                            "ChevronRight"
                        } else {
                            "ChevronDown"
                        },
                        "折叠项目",
                        p.text_tertiary,
                        cx,
                        {
                            let weak = header_weak.clone();
                            let cwd = header_cwd.clone();
                            move |_, cx| {
                                weak_emit(&weak, SidebarEvent::ToggleGroup(cwd.clone()), cx)
                            }
                        },
                    ))
                    .child(
                        my_gpui_kit::MyBadge::new()
                            .label(project_type_label(&group.project_type))
                            .tone(my_gpui_kit::MyTone::Info),
                    )
                    .when(group.remote, |this| {
                        this.child(MyIcon::new("Cloud").size(px(crate::ui_metrics::icon::INLINE)))
                    })
                    .when(group.pinned, |this| {
                        this.child(MyIcon::new("Top").size(px(crate::ui_metrics::icon::INLINE)).color(p.accent))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.text_secondary)
                            .child(group.project.clone()),
                    )
                    .when(
                        self.model
                            .state
                            .projects
                            .get(&group.cwd)
                            .and_then(|meta| meta.expert_agent_names.as_ref())
                            .is_some_and(|names| !names.is_empty()),
                        |this| this.child(MyIcon::new("Users").size(px(crate::ui_metrics::icon::INLINE))),
                    )
                    .child(div().when(busy > 0, |this| {
                        this.child(state_metric(busy.to_string(), p.success_text))
                    }))
                    .child(div().when(idle > 0, |this| {
                        this.child(state_metric(idle.to_string(), p.warning_text))
                    }))
                    .child(div().when(failed > 0, |this| {
                        this.child(state_metric(failed.to_string(), p.danger_text))
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .min_w(px(20.0))
                            .h(px(16.0))
                            .px(px(5.0))
                            .rounded_full()
                            .border_1()
                            .border_color(p.border_subtle)
                            .bg(p.bg_elevated)
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(total.to_string()),
                    )
                    .child(group_icon_button(
                        format!("project-files-{}", group.cwd),
                        "FileTree",
                        "打开项目文件树",
                        p.text_tertiary,
                        cx,
                        {
                            let weak = weak.clone();
                            move |_, cx| weak_emit(&weak, SidebarEvent::OpenFileTree, cx)
                        },
                    ))
                    .child(group_icon_button(
                        format!("project-new-{}", group.cwd),
                        "Plus",
                        "项目新建会话",
                        p.text_tertiary,
                        cx,
                        {
                            let weak = weak.clone();
                            let cwd = group.cwd.clone();
                            move |_, cx| {
                                weak_emit(
                                    &weak,
                                    SidebarEvent::ProjectMenu(cwd.clone(), "new".into()),
                                    cx,
                                )
                            }
                        },
                    ));
        // 整行都可拖：手柄只是视觉提示，拖项目名/空白处同样能起拖。
        let header = if let Some(tag) = _tag {
            Draggable::new(
                TagProjectDrag {
                    tag: tag.into(),
                    project: group.cwd.clone(),
                },
                header,
            )
            .id(format!("tag-drag-{}", group.cwd))
            .label(group.project.clone())
            .into_any_element()
        } else {
            Draggable::new(ProjectDrag(group.cwd.clone()), header)
                .id(format!("project-drag-{}", group.cwd))
                .label(group.project.clone())
                .into_any_element()
        };
        let batch_bar: my_gpui_kit::AnyElement =
            if self.batch && self.batch_scope.as_deref() == Some(group.cwd.as_str()) {
                let selectable: Vec<&omp_core::catalog::SessionMeta> = tasks
                    .iter()
                    .filter(|task| self.in_batch_scope(&task.id) && !self.status(&task.id, cx).0)
                    .collect();
                let total = selectable.len();
                let selected = selectable
                    .iter()
                    .filter(|task| self.selected.contains(&task.id))
                    .count();
                let running_excluded = tasks
                    .iter()
                    .filter(|task| self.in_batch_scope(&task.id) && self.status(&task.id, cx).0)
                    .count();
                let selection = crate::sidebar_actions::batch_selection_state(selected, total);
                let summary =
                    crate::sidebar_actions::batch_summary(selected, total, running_excluded);
                div()
                    .id(format!("group-batch-{}", group.cwd))
                    .test_support()
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .child(
                        my_gpui_kit::MyCheckbox::new(format!("group-select-all-{}", group.cwd))
                            .checked(matches!(
                                selection,
                                crate::sidebar_actions::BatchSelectionState::All
                            ))
                            .indeterminate(matches!(
                                selection,
                                crate::sidebar_actions::BatchSelectionState::Indeterminate
                            ))
                            .on_change({
                                let weak = weak.clone();
                                move |checked, _, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::SetBatchSelection(checked),
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(div().flex_1().child(summary))
                    .child(
                        MyButton::new(format!("group-batch-cancel-{}", group.cwd))
                            .label("取消")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::CancelBatch, cx)
                            }),
                    )
                    .child(
                        MyButton::new(format!("group-batch-archive-{}", group.cwd))
                            .label("归档所选")
                            .small()
                            .danger()
                            .disabled(selected == 0)
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::BatchArchive, cx)
                            }),
                    )
                    .into_any_element()
            } else {
                div().into_any_element()
            };
        let group_el: my_gpui_kit::AnyElement = div()
            .id(format!("group-body-{}", group.cwd))
            .flex()
            .flex_col()
            .gap_0p5()
            .child(header)
            .child(batch_bar)
            .child(if collapsed {
                div().into_any_element()
            } else if tasks.is_empty() {
                if group.fresh {
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("这个项目还没有会话")
                        .child(
                            MyButton::new(format!("project-empty-new-{}", group.cwd))
                                .label("新建会话")
                                .small()
                                .ghost()
                                .on_click({
                                    let weak = weak.clone();
                                    let cwd = group.cwd.clone();
                                    move |_, cx| {
                                        weak_emit(
                                            &weak,
                                            SidebarEvent::ProjectMenu(cwd.clone(), "new".into()),
                                            cx,
                                        )
                                    }
                                }),
                        )
                        .into_any_element()
                } else {
                    div()
                        .px_2()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("全部会话已归档")
                        .child(
                            MyButton::new(format!("project-empty-recycle-{}", group.cwd))
                                .label("回收站")
                                .small()
                                .ghost()
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| {
                                        weak_emit(&weak, SidebarEvent::More("recycle".into()), cx)
                                    }
                                }),
                        )
                        .into_any_element()
                }
            } else {
                let mut children: Vec<my_gpui_kit::AnyElement> = Vec::new();
                if !group.tags.is_empty() {
                    children.push(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .px_1()
                            .children(
                                group
                                    .tags
                                    .iter()
                                    .map(|tag| my_gpui_kit::MyTag::new(tag.clone())),
                            )
                            .into_any_element(),
                    );
                }
                let shown = preview_tasks(&tasks, &active, expanded, self.batch);
                let mut sessions: Vec<my_gpui_kit::AnyElement> = shown
                    .iter()
                    .map(|task| {
                        self.render_session(window, weak, task, None, cx)
                            .into_any_element()
                    })
                    .collect();
                let hidden = tasks.len() > shown.len();
                if !self.batch && tasks.len() > 6 && (expanded || hidden) {
                    sessions.push(more_button(weak, &group.cwd, tasks.len(), 6, expanded));
                }
                children.extend(sessions);
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(children)
                    .into_any_element()
            })
            .into_any_element();
        if _tag.is_some() {
            let drop_weak = weak.clone();
            let drop_target = group.cwd.clone();
            div()
                .id(format!("tag-drop-{}", group.cwd))
                .rounded(px(6.0))
                .drag_over::<TagProjectDrag>(move |style, _, _, _| style.bg(p.accent_subtle))
                .can_drop(|payload, _, _| payload.is::<TagProjectDrag>())
                .on_drop::<TagProjectDrag>(move |dragged: &TagProjectDrag, _, cx| {
                    weak_emit(
                        &drop_weak,
                        SidebarEvent::MoveTagProject(
                            dragged.tag.clone(),
                            dragged.project.clone(),
                            drop_target.clone(),
                        ),
                        cx,
                    )
                })
                .child(group_el)
                .into_any_element()
        } else {
            let drop_weak = weak.clone();
            let drop_cwd = group.cwd.clone();
            div()
                .id(format!("project-drop-{}", group.cwd))
                .rounded(px(6.0))
                .drag_over::<ProjectDrag>(move |style, _, _, _| style.bg(p.accent_subtle))
                .can_drop(|payload, _, _| payload.is::<ProjectDrag>())
                .on_drop::<ProjectDrag>(move |dragged: &ProjectDrag, _, cx| {
                    weak_emit(
                        &drop_weak,
                        SidebarEvent::MoveProject(dragged.0.clone(), drop_cwd.clone()),
                        cx,
                    )
                })
                .child(group_el)
                .into_any_element()
        }
    }
}

fn status_dot(
    session_id: &str,
    color: my_gpui_kit::Hsla,
    ring: bool,
    pulse: bool,
) -> my_gpui_kit::AnyElement {
    use my_gpui_kit::{px, Animation, AnimationExt as _};

    let dot = move |wave: f32| {
        let base = if ring { 8.0 } else { 6.0 };
        let size = base * (1.0 - 0.18 * wave);
        let el = div()
            .flex_none()
            .w(px(size))
            .h(px(size))
            .rounded(px(999.0));
        if ring {
            el.border_1().border_color(color).into_any_element()
        } else {
            el.bg(color).into_any_element()
        }
    };
    if pulse {
        let id = format!("session-pulse-{session_id}");
        div()
            .flex()
            .items_center()
            .justify_center()
            .with_animation(
                id.clone(),
                Animation::new(Duration::from_millis(1600))
                    .repeat()
                    .with_easing(gpui::ease_in_out),
                move |this, delta| {
                    let wave = 1.0 - (2.0 * delta - 1.0).abs();
                    this.opacity(1.0 - 0.65 * wave).child(dot(wave))
                },
            )
            .into_any_element()
    } else {
        dot(0.0)
    }
}

fn awaiting_marker(
    session_id: String,
    color: my_gpui_kit::Hsla,
    cx: &my_gpui_kit::App,
) -> my_gpui_kit::AnyElement {
    use my_gpui_kit::{px, Animation, AnimationExt as _, Styled as _};

    let badge_id = format!("awaiting-badge-{}", session_id);
    let icon_id = format!("awaiting-icon-{}", session_id);
    let pulse = Animation::new(Duration::from_millis(1600))
        .repeat()
        .with_easing(gpui::ease_in_out);
    let badge = div()
        .id(badge_id)
        .test_support()
        .flex_none()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(3.0))
        .px(px(5.0))
        .h(px(18.0))
        .rounded(px(999.0))
        .border_1()
        .border_color(my_gpui_kit::with_alpha(color, 0.45))
        .bg(my_gpui_kit::with_alpha(color, 0.16))
        .text_xs()
        .text_color(color)
        .whitespace_nowrap()
        .child(if my_gpui_kit::motion_enabled(cx) {
            div()
                .with_animation(icon_id, pulse, move |this, delta| {
                    let scale = 1.0 - 0.18 * delta;
                    this.opacity(1.0 - 0.65 * delta)
                        .child(MyIcon::new("Pointer").size(px(11.0 * scale)).color(color))
                })
                .into_any_element()
        } else {
            div()
                .flex_none()
                .child(MyIcon::new("Pointer").size(px(11.0)).color(color))
                .into_any_element()
        })
        .child("待确认");
    my_gpui_kit::MyTooltip::new(
        format!("awaiting-tip-{session_id}"),
        "等待你的确认：点进会话处理它，否则它会一直停在这里。",
    )
    .child(badge)
    .into_any_element()
}

impl SidebarView {
    fn render_session(
        &self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        task: &omp_core::catalog::SessionMeta,
        project_name: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let (running, _) = self.status(&task.id, cx);
        let state = self.run_state(&task.id, cx);
        let active = self.workbench.read(cx).active_id.as_ref() == Some(&task.id);
        let alive = self.workbench.read(cx).alive.contains(&task.id);
        let selected = self.selected.contains(&task.id);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let awaiting = !active
            && !selected
            && self
                .workbench
                .read(cx)
                .is_awaiting_input(&task.id, now_ms);
        let pinned = self
            .model
            .state
            .pinned_sessions
            .get(&task.id)
            .copied()
            .unwrap_or(false);
        let label = self.model.label_color(&task.id, false);
        let id = task.id.clone();
        let select_weak = weak.clone();
        let select_id = id.clone();
        let display_title = self.model.session_title(task);
        let open_label = match project_name {
            Some(name) => format!("{display_title} · {name}"),
            None => display_title.clone(),
        };
        let time = relative_time(task.modified);
        let located = self.located.as_deref() == Some(task.id.as_str());
        let label_color = label.map(label_dot_color);
        let keep_alive = running && self.workbench.read(cx).keep_alive.contains(&task.id);
        let focus = window
            .use_keyed_state(
                my_gpui_kit::ElementId::Name(format!("session-focus-{}", task.id).into()),
                cx,
                |_, cx| cx.focus_handle(),
            )
            .read(cx)
            .clone()
            .tab_stop(true);
        let focused = focus.is_focused(window);
        let row_bg = if active {
            p.accent_subtle
        } else if awaiting {
            my_gpui_kit::with_alpha(p.warning_text, 0.12)
        } else if let Some(color) = label_color {
            my_gpui_kit::with_alpha(color, 0.18)
        } else {
            my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
        };
        let border_color = if active || located || focused {
            p.accent
        } else {
            my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
        };
        let status_mark = match state {
            SessionRunState::Running if keep_alive => Some((p.success_text, true)),
            SessionRunState::Running => Some((p.success_text, false)),
            SessionRunState::Done => Some((p.warning_text, false)),
            SessionRunState::Failed => Some((p.danger_text, false)),
            SessionRunState::Stopped => None,
        };
        let pulse_dot = matches!(state, SessionRunState::Running) && my_gpui_kit::motion_enabled(cx);
        let open_weak = weak.clone();
        let open_id = id.clone();
        let key_weak = weak.clone();
        let key_id = id.clone();
        div()
            .id(format!("session-{}", task.id))
            .test_support()
            .relative()
            .when(project_name.is_some(), |this| {
                this.min_h(px(42.0)).py(px(4.0))
            })
            .when(project_name.is_none(), |this| this.h(px(28.0)))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(border_color)
            .bg(row_bg)
            .when(awaiting, |this| {
                this.child(
                    div()
                        .id(format!("awaiting-stripe-{}", task.id))
                        .test_support()
                        .absolute()
                        .left_0()
                        .top_1()
                        .bottom_1()
                        .w(px(2.0))
                        .rounded(px(999.0))
                        .bg(p.warning_text),
                )
            })
            .hover(move |style| {
                let style = style.bg(if active {
                    p.accent_subtle
                } else if awaiting {
                    my_gpui_kit::with_alpha(p.warning_text, 0.20)
                } else {
                    p.bg_elevated
                });
                if active || located || focused {
                    style.border_color(p.accent)
                } else {
                    style.border_color(p.border_subtle)
                }
            })
            .when_some(label_color, |this, color| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_1()
                        .bottom_1()
                        .w(px(2.0))
                        .rounded(px(999.0))
                        .bg(color),
                )
            })
            .when(self.batch, |this| {
                this.child(
                    my_gpui_kit::MyCheckbox::new(format!("select-{}", task.id))
                        .checked(self.selected.contains(&task.id))
                        .disabled(running || !self.in_batch_scope(&task.id))
                        .on_change({
                            let weak = select_weak;
                            move |_, _, cx| {
                                weak_emit(&weak, SidebarEvent::Select(select_id.clone()), cx)
                            }
                        }),
                )
            })
            .child(
                div()
                    .id(format!("open-{}", task.id))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .track_focus(&focus)
                    .role(Role::Button)
                    .aria_label(if awaiting {
                        format!("{open_label} · 待确认")
                    } else {
                        open_label
                    })
                    .aria_selected(active)
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        weak_emit(
                            &open_weak,
                            SidebarEvent::SessionMenu(open_id.clone(), "open".into()),
                            cx,
                        )
                    })
                    .on_key_down(move |event: &my_gpui_kit::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            weak_emit(
                                &key_weak,
                                SidebarEvent::SessionMenu(key_id.clone(), "open".into()),
                                cx,
                            );
                        }
                    })
                    .child(
                        div()
                            .flex_none()
                            .w(px(12.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(status_mark, |this, (color, ring)| {
                                this.child(status_dot(&task.id, color, ring, pulse_dot))
                            }),
                    )
                    .when(pinned, |this| {
                        this.child(MyIcon::new("Top").size(px(crate::ui_metrics::icon::TINY)).color(p.accent))
                    })
                    .when(awaiting, |this| {
                        this.child(awaiting_marker(task.id.clone(), p.warning_text, cx))
                    })
                    .when(task.lean, |this| {
                        this.child(div().text_xs().text_color(p.accent).child("精简"))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .id(format!("session-title-{}", task.id))
                                    .test_support()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(p.text_primary)
                                    .when(pinned, |this| {
                                        this.font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    })
                                    .child(display_title),
                            )
                            .when_some(project_name, |this, name| {
                                this.child(
                                    div()
                                        .id(format!("session-project-{}", task.id))
                                        .test_support()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(name.to_string()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(format!("session-time-{}", task.id))
                            .test_support()
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .whitespace_nowrap()
                            .child(time),
                    )
                    .when(!running && !alive, |this| {
                        // 无按钮时的 24px 占位留在点击区内，点最右侧仍能打开会话。
                        this.child(
                            div()
                                .id(format!("session-tail-{}", task.id))
                                .test_support()
                                .flex_none()
                                .w(px(24.0))
                                .h(px(24.0)),
                        )
                    }),
            )
            .when(running || alive, |this| {
                this.child(
                    div()
                        .id(format!("session-tail-{}", task.id))
                        .test_support()
                        .flex_none()
                        .w(px(24.0))
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(running, |this| {
                            let weak = weak.clone();
                            let stop_id = task.id.clone();
                            this.child(
                                MyIconButton::new(format!("session-stop-{}", task.id), "Close")
                                    .size(px(crate::ui_metrics::icon::BUTTON))
                                    .hit_size(px(24.0))
                                    .accessibility_label("停止会话")
                                    .tooltip("停止会话")
                                    .on_click(move |_, cx| {
                                        weak_emit(
                                            &weak,
                                            SidebarEvent::SessionMenu(stop_id.clone(), "stop".into()),
                                            cx,
                                        )
                                    }),
                            )
                        })
                        .when(!running && alive, |this| {
                            let weak = weak.clone();
                            let close_id = task.id.clone();
                            this.child(
                                MyIconButton::new(format!("session-close-{}", task.id), "Close")
                                    .size(px(crate::ui_metrics::icon::BUTTON))
                                    .hit_size(px(24.0))
                                    .accessibility_label("关闭会话")
                                    .tooltip("关闭会话，结束后台进程")
                                    .on_click(move |_, cx| {
                                        weak_emit(
                                            &weak,
                                            SidebarEvent::SessionMenu(close_id.clone(), "stop".into()),
                                            cx,
                                        )
                                    }),
                            )
                        }),
                )
            })
            .on_mouse_down(my_gpui_kit::MouseButton::Right, {
                let weak = weak.clone();
                let id = task.id.clone();
                move |event: &my_gpui_kit::MouseDownEvent, _, cx| {
                    weak_emit(
                        &weak,
                        SidebarEvent::OpenContext(
                            id.clone(),
                            event.position.x.as_f32(),
                            event.position.y.as_f32(),
                        ),
                        cx,
                    )
                }
            })
    }

    fn render_context_menu(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let Some((id, x, y)) = self.context_menu.clone() else {
            return div().into_any_element();
        };
        let project_group = self
            .model
            .groups()
            .into_iter()
            .find(|group| group.cwd == id);
        let is_project = project_group.is_some() || self.model.state.projects.contains_key(&id);
        let weak_for_select = weak.clone();
        let id_for_select = id.clone();
        let items: Vec<MyMenuItem> = if let Some(group) = project_group {
            let pinned = self
                .model
                .state
                .pinned_projects
                .get(&id)
                .copied()
                .unwrap_or(false);
            let pin = MyMenuItem::new("pin", if pinned { "取消置顶" } else { "置顶" });
            let label = label_submenu_item("project-label", self.model.label_color(&id, true));
            if group.remote {
                grouped_menu_items(vec![
                    vec![pin, label],
                    vec![MyMenuItem::new("remove", "移除登记").danger(true)],
                ])
            } else {
                let mut properties = vec![pin, label];
                if !group.tasks.is_empty() {
                    properties.push(MyMenuItem::new("batch_archive", "批量归档会话"));
                }
                grouped_menu_items(vec![
                    vec![
                        MyMenuItem::new("edit", "修改项目"),
                        MyMenuItem::new("prompt", "项目提示词"),
                        MyMenuItem::new("stats", "会话统计"),
                        MyMenuItem::new("sync", "同步"),
                        MyMenuItem::new("worktree", "Worktree"),
                    ],
                    properties,
                    vec![MyMenuItem::new("archive", "归档项目").danger(true)],
                ])
            }
        } else {
            let task = self.model.sessions.iter().find(|task| task.id == id);
            let running = task.is_some_and(|task| self.status(&task.id, cx).0);
            let failed = task.is_some_and(|task| self.status(&task.id, cx).1);
            let pinned = self
                .model
                .state
                .pinned_sessions
                .get(&id)
                .copied()
                .unwrap_or(false);
            let keep_alive = self.workbench.read(cx).keep_alive.contains(&id);
            let remote = task.is_some_and(|task| task.cwd.starts_with("remote:"));
            let mut runtime = Vec::new();
            if running {
                runtime.push(MyMenuItem::new("stop", "停止会话"));
                runtime.push(MyMenuItem::new(
                    "keep_alive",
                    if keep_alive { "取消保活" } else { "保活" },
                ));
            }
            let mut properties = vec![
                MyMenuItem::new("pin", if pinned { "取消置顶" } else { "置顶" }),
                label_submenu_item("label", self.model.label_color(&id, false)),
            ];
            if failed && !remote {
                properties.push(MyMenuItem::new("clear_abnormal", "清除异常标识"));
            }
            properties.push(MyMenuItem::new("rename", "重命名会话"));
            let mut copy_sync = vec![MyMenuItem::new("copy_id", "复制会话 ID")];
            let mut danger = Vec::new();
            if !remote {
                copy_sync.push(MyMenuItem::new("copy_path", "复制会话路径"));
                copy_sync.push(MyMenuItem::new("copy", "复制会话"));
                copy_sync.push(MyMenuItem::new("sync", "同步会话"));
                danger.push(MyMenuItem::new("archive", "归档会话").danger(true));
            }
            grouped_menu_items(vec![runtime, properties, copy_sync, danger])
        };
        let weak = weak.clone();
        CompactMenu::new("project-context-menu", items)
            .state_key(format!("project-context-menu-{}", self.context_menu_seq))
            .position(x, y)
            .on_close({
                let weak = weak.clone();
                move |_, cx| weak_emit(&weak, SidebarEvent::CloseContext, cx)
            })
            .on_select({
                let weak = weak_for_select;
                let id = id_for_select;
                move |value: my_gpui_kit::SharedString, _, cx| {
                    let value = value.to_string();
                    let event = if is_project {
                        SidebarEvent::ProjectMenu(id.clone(), value)
                    } else {
                        SidebarEvent::SessionMenu(id.clone(), value)
                    };
                    weak_emit(&weak, event, cx);
                }
            })
            .into_any_element()
    }

    fn batch_counts(&self, cx: &Context<Self>) -> (usize, usize, usize) {
        let candidates = self.batch_candidates(cx);
        let total = candidates.len();
        let selected = candidates
            .iter()
            .filter(|id| self.selected.contains(*id))
            .count();
        let running_excluded = self
            .model
            .sessions
            .iter()
            .filter(|task| self.in_batch_scope(&task.id) && self.status(&task.id, cx).0)
            .count();
        (selected, total, running_excluded)
    }

    fn render_batch_timeline(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let (selected, total, running_excluded) = self.batch_counts(cx);
        let summary = crate::sidebar_actions::batch_summary(selected, total, running_excluded);
        div()
            .id("batch-timeline")
            .test_support()
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_1()
            .border_1()
            .border_color(p.border_subtle)
            .rounded(px(8.0))
            .text_xs()
            .child(
                div()
                    .id("batch-timeline-summary")
                    .flex_1()
                    .child(summary),
            )
            .child(
                MyButton::new("batch-timeline-cancel")
                    .label("取消")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::CancelBatch, cx)
                    }),
            )
            .child(
                MyButton::new("batch-timeline-archive")
                    .label("归档所选")
                    .small()
                    .danger()
                    .disabled(selected == 0)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::BatchArchive, cx)
                    }),
            )
            .into_any_element()
    }

    fn render_batch(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let (selected, total, running_excluded) = self.batch_counts(cx);
        let selection = crate::sidebar_actions::batch_selection_state(selected, total);
        let summary = crate::sidebar_actions::batch_summary(selected, total, running_excluded);
        div()
            .id("batch-bar")
            .test_support()
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_1()
            .border_t_1()
            .border_color(p.border_subtle)
            .text_xs()
            .child(
                my_gpui_kit::MyCheckbox::new("select-all")
                    .checked(matches!(
                        selection,
                        crate::sidebar_actions::BatchSelectionState::All
                    ))
                    .indeterminate(matches!(
                        selection,
                        crate::sidebar_actions::BatchSelectionState::Indeterminate
                    ))
                    .on_change({
                        let weak = weak.clone();
                        move |checked, _, cx| {
                            weak_emit(&weak, SidebarEvent::SetBatchSelection(checked), cx)
                        }
                    }),
            )
            .child(
                div()
                    .id("batch-summary")
                    .flex_1()
                    .child(summary),
            )
            .child(
                MyButton::new("batch-cancel")
                    .label("取消")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::CancelBatch, cx)
                    }),
            )
            .child(
                MyButton::new("batch-archive")
                    .label("归档所选")
                    .small()
                    .danger()
                    .disabled(selected == 0)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::BatchArchive, cx)
                    }),
            )
    }

    fn render_usage(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let compact = matches!(self.usage_theme, UsageTheme::Compact);
        let p = my_gpui_kit::palette(cx);
        let today = local_today();
        let buckets: Vec<&omp_core::usage::UsageBucket> = self
            .usage
            .as_ref()
            .map(|stats| {
                stats
                    .buckets
                    .iter()
                    .filter(|bucket| bucket.date == today)
                    .collect()
            })
            .unwrap_or_default();
        let total_tokens: u64 = buckets.iter().map(|bucket| bucket.total).sum();
        let messages: u64 = buckets.iter().map(|bucket| bucket.messages).sum();
        // 行：(模型/类型名、渠道、用量、占比%)。
        let rows: Vec<(String, String, u64, f32)> = match self.usage_dim {
            UsageDim::Kinds => {
                let input: u64 = buckets.iter().map(|bucket| bucket.input).sum();
                let output: u64 = buckets.iter().map(|bucket| bucket.output).sum();
                let cache_read: u64 = buckets.iter().map(|bucket| bucket.cache_read).sum();
                let cache_write: u64 = buckets.iter().map(|bucket| bucket.cache_write).sum();
                [
                    ("输入", input),
                    ("输出", output),
                    ("缓存读取", cache_read),
                    ("缓存写入", cache_write),
                ]
                .into_iter()
                .map(|(name, value)| {
                    (
                        name.to_string(),
                        String::new(),
                        value,
                        share_percent(value, total_tokens),
                    )
                })
                .collect()
            }
            UsageDim::Models => {
                let mut map: std::collections::BTreeMap<(String, String), u64> = Default::default();
                for bucket in &buckets {
                    let name = if bucket.model.trim().is_empty() {
                        "未知模型".to_string()
                    } else {
                        model_short_name(&bucket.model)
                    };
                    *map.entry((name, bucket.provider.clone())).or_default() += bucket.total;
                }
                let mut rows: Vec<_> = map
                    .into_iter()
                    .map(|((name, provider), value)| {
                        (name, provider, value, share_percent(value, total_tokens))
                    })
                    .collect();
                rows.sort_by(|a, b| b.2.cmp(&a.2));
                rows
            }
        };
        let bar_rows: Vec<(String, u64)> = rows
            .iter()
            .map(|(name, provider, value, _)| {
                (
                    if provider.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} · {provider}")
                    },
                    *value,
                )
            })
            .collect();
        div()
            .id("today-usage")
            .test_support()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(p.border_subtle)
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("今日用量"),
                    )
                    .child(usage_dim_tab(
                        "usage-kinds",
                        "类型",
                        matches!(self.usage_dim, UsageDim::Kinds),
                        UsageDim::Kinds,
                        weak,
                        cx,
                    ))
                    .child(usage_dim_tab(
                        "usage-models",
                        "模型",
                        matches!(self.usage_dim, UsageDim::Models),
                        UsageDim::Models,
                        weak,
                        cx,
                    )),
            )
            .child(if let Some(error) = &self.usage_error {
                div()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error.clone())
                    .into_any_element()
            } else if self.usage.is_none() {
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if self.usage_loading {
                        "正在读取本地会话用量…"
                    } else {
                        "暂无用量数据"
                    })
                    .into_any_element()
            } else if compact {
                // 紧凑档（默认）：总量一行 → 一条按占比分段的横向比例条 → 最多 3 行明细（超出内滚）。
                let mut children: Vec<my_gpui_kit::AnyElement> = vec![div()
                    .flex()
                    .items_baseline()
                    .gap_1()
                    .child(
                        div()
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_size(px(20.0))
                            .font_weight(my_gpui_kit::FontWeight::BOLD)
                            .child(token_count(total_tokens)),
                    )
                    .child(div().text_xs().text_color(p.text_tertiary).child("tokens"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!("{messages} 条对话")),
                    )
                    .into_any_element()];
                children.push(
                    div()
                        .flex()
                        .gap(px(2.0))
                        .h(px(6.0))
                        .rounded(px(999.0))
                        .bg(p.bg_elevated)
                        .when(total_tokens > 0, |this| {
                            this.children(rows.iter().enumerate().map(
                                |(index, (_, _, value, _))| {
                                    div()
                                        .h_full()
                                        .flex_basis(px(0.0))
                                        .flex_grow(share(*value, total_tokens))
                                        .min_w(px(2.0))
                                        .rounded(px(999.0))
                                        .bg(chart_color(index))
                                },
                            ))
                        })
                        .into_any_element(),
                );
                if !self.usage_hide_details {
                    children.push(
                        div()
                            .id("usage-details")
                            .test_support()
                            // 3 行 × 16px + 2 × 1px 间距：多出的第 4 行不露头。
                            .max_h(px(50.0))
                            .overflow_y_scrollbar()
                            // 滚动条是 16px 悬浮轨道（滑块悬停/拖动时占右侧 12px），整轨留空避免遮住用量数字。
                            .pr(px(16.0))
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .children(rows.iter().enumerate().map(
                                |(index, (name, provider, value, percent))| {
                                    usage_row(
                                        index,
                                        name,
                                        provider,
                                        *value,
                                        *percent,
                                        self.usage_dim,
                                        p,
                                    )
                                },
                            ))
                            .into_any_element(),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(children)
                    .into_any_element()
            } else {
                // 经典档：顶部总量与维度切换一行；下方 56px 环形图 + 右侧明细列表。
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child("今日用量"),
                            )
                            .child(
                                div()
                                    .font_family(crate::MONO_FONT_FAMILY)
                                    .text_size(px(18.0))
                                    .font_weight(my_gpui_kit::FontWeight::BOLD)
                                    .child(token_count(total_tokens)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child("tokens"),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(format!("{messages} 条对话")),
                            )
                            .child(
                                div()
                                    .ml_1()
                                    .flex_none()
                                    .flex()
                                    .child(usage_dim_tab(
                                        "usage-kinds",
                                        "类型",
                                        matches!(self.usage_dim, UsageDim::Kinds),
                                        UsageDim::Kinds,
                                        weak,
                                        cx,
                                    ))
                                    .child(usage_dim_tab(
                                        "usage-models",
                                        "模型",
                                        matches!(self.usage_dim, UsageDim::Models),
                                        UsageDim::Models,
                                        weak,
                                        cx,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("usage-classic-side")
                            .test_support()
                            .w_full()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(56.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .child(usage_ring(&bar_rows, p)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .when(!self.usage_hide_details, |this| {
                                        this.child(
                                            div()
                                                .id("usage-details")
                                                .test_support()
                                                .max_h(px(70.0))
                                                .overflow_y_scrollbar()
                                                .pr(px(16.0))
                                                .flex()
                                                .flex_col()
                                                .gap(px(1.0))
                                                .children(rows.iter().enumerate().map(
                                                    |(index, (name, provider, value, percent))| {
                                                        usage_row(
                                                            index,
                                                            name,
                                                            provider,
                                                            *value,
                                                            *percent,
                                                            self.usage_dim,
                                                            p,
                                                        )
                                                    },
                                                )),
                                        )
                                    }),
                            ),
                    )
                    .into_any_element()
            })
    }

    fn render_footer(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        div()
            .id("sidebar-footer")
            .test_support()
            .min_h(px(40.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            // 默认 260px 侧栏要容纳版本号、性能读数与四个图标按钮；4px 间距会挤掉最右侧反馈按钮。
            .gap(px(2.0))
            .px_2()
            .py_2()
            .border_t_1()
            .border_color(p.border_subtle)
            .text_xs()
            .child(
                // 紧凑版本号：默认 270px 侧栏里要和 4 个图标按钮 + 读数一起放下，
                // 用 MyButton.small 的内边距会挤掉最右侧的“远程访问 / 反馈”。
                div()
                    .id("footer-about")
                    .test_support()
                    .flex()
                    .items_center()
                    .h(px(24.0))
                    .px_1()
                    .rounded(px(6.0))
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .cursor_pointer()
                    .hover(|style| style.bg(p.bg_elevated).text_color(p.accent))
                    .child(format!("v{}", self.workbench.read(cx).status.app_version))
                    .on_click({
                        let weak = weak.clone();
                        move |_, _, cx| weak_emit(&weak, SidebarEvent::OpenAbout, cx)
                    }),
            )
            .child({
                let (sidebar_width, font_scale) = {
                    let values = &self.settings.read(cx).values;
                    (values.sidebar_width, values.font_size_scale)
                };
                let app_version = self.workbench.read(cx).status.app_version;
                let reading_mode = crate::perf_panel::footer_reading_mode(
                    sidebar_width,
                    app_version,
                    font_scale,
                );
                let perf_labels = crate::perf_panel::session_labels(
                    &self.model.sessions,
                    Some(&self.model.state),
                    self.workbench.read(cx).session_id_aliases(),
                );
                let perf_head = self
                    .perf
                    .as_ref()
                    .map(|perf| format!("资源占用 · {} 个进程", perf.process_count))
                    .unwrap_or_else(|| "资源占用".into());
                let perf_trigger = div()
                    .id("footer-perf")
                    .test_support()
                    .flex()
                    .items_center()
                    .h(px(24.0))
                    .px_1()
                    .rounded(px(6.0))
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_color(p.text_tertiary)
                    .cursor_pointer()
                    .aria_label(perf_head)
                    .when(
                        // 与 omp desktop 一致：侧栏窄时收起读数，够宽时带回 Cpu / Odometer 图标；
                        // 阈值按版本号长度与字号缩放算，避免挤掉右侧功能按钮。
                        reading_mode != crate::perf_panel::FooterReadingMode::Hidden,
                        |this| {
                            this.child(crate::perf_panel::footer_reading_element(
                                self.perf.as_ref(),
                                reading_mode
                                    == crate::perf_panel::FooterReadingMode::NumbersWithIcons,
                            ))
                        },
                    )
                    .on_click({
                        let weak = weak.clone();
                        move |_, _, cx| weak_emit(&weak, SidebarEvent::OpenPerf, cx)
                    });
                MyPopover::new("footer-perf-tip")
                    .placement(my_gpui_kit::PopoverPlacement::TopStart)
                    .hover()
                    .width(px(320.0))
                    .trigger(perf_trigger)
                    .content(
                        div()
                            .id("footer-perf-panel")
                            .max_h(px(420.0))
                            .overflow_y_scrollbar()
                            .child(crate::perf_panel::render_panel(
                                self.perf.as_ref(),
                                &perf_labels,
                                self.settings.read(cx).values.memory_threshold_gb,
                                &p,
                            )),
                    )
            })
            .child(sidebar_icon_button(
                "footer-release",
                "Brush",
                "释放空闲会话",
                {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::ReleaseIdle, cx)
                },
            ))
            .child(div().flex_1())
            .child(
                sidebar_icon_button("footer-usage", "Histogram", "显示 / 隐藏今日用量", {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::UsageToggle, cx)
                })
                .active(self.usage_open),
            )
            .child(sidebar_icon_button(
                "footer-remote",
                "Monitor",
                "远程访问",
                {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::OpenRemoteAccess, cx)
                },
            ))
            .child(sidebar_icon_button(
                "sidebar-feedback",
                "Postcard",
                "反馈",
                {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::OpenFeedback, cx)
                },
            ))
    }

    fn recycle_panel(
        &mut self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &mut Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx).clone();
        let input: Entity<my_gpui_kit::component::input::InputState> =
            window.use_keyed_state("recycle-search-input", cx, |window, cx| {
                let mut state = my_gpui_kit::component::input::InputState::new(window, cx);
                state.set_placeholder("搜索会话标题或 ID", window, cx);
                state
            });
        if self.recycle_search_input.as_ref().map(Entity::entity_id) != Some(input.entity_id()) {
            let query = self.recycle_query.clone();
            window.defer(cx, {
                let input = input.clone();
                move |window, cx| {
                    input.update(cx, |input, cx| input.set_value(query, window, cx));
                }
            });
            self.recycle_search_input = Some(input.clone());
            let input_for_subscription = input.clone();
            self.recycle_search_subscription = Some(cx.subscribe(
                &input,
                move |this: &mut SidebarView,
                      _: Entity<my_gpui_kit::component::input::InputState>,
                      _: &my_gpui_kit::component::input::InputEvent,
                      cx: &mut Context<SidebarView>| {
                    this.recycle_query = input_for_subscription.read(cx).value().to_string();
                    cx.notify();
                },
            ));
        }

        let now = now_ms();
        let retention = self.model.state.recycle_retention_days;
        let enabled = self.model.state.recycle_bin_enabled;
        let total_sessions = self.model.state.archived_sessions.len();
        let total_projects = self
            .model
            .state
            .projects
            .values()
            .filter(|meta| meta.archived_at.is_some())
            .count();
        let available_projects = crate::sidebar_actions::recycle_projects(
            &self.model.state.archived_sessions,
            &self.model.state.projects,
        );
        let selected_project = self.recycle_project.as_deref().filter(|path| {
            crate::sidebar_actions::recycle_project_available(&available_projects, path)
        });
        let sessions = crate::sidebar_actions::filter_recycle_sessions(
            &self.model.state.archived_sessions,
            self.recycle_kind,
            selected_project,
            &self.recycle_query,
        );
        let projects = crate::sidebar_actions::filter_recycle_projects(
            &self.model.state.projects,
            self.recycle_kind,
            selected_project,
        );
        let selected_index = selected_project
            .and_then(|path| available_projects.iter().position(|item| item == path))
            .map(|index| index + 1)
            .unwrap_or(0);

        let kind = my_gpui_kit::MySegmented::new("recycle-kind", ["全部", "会话", "项目"])
            .selected(self.recycle_kind.index())
            .size(my_gpui_kit::ControlSize::Small)
            .fill()
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    weak_emit(
                        &weak,
                        SidebarEvent::RecycleKind(RecycleKind::from_index(index)),
                        cx,
                    )
                }
            });

        let project_options = available_projects.clone();
        let mut project_select = my_gpui_kit::MySelect::new("recycle-project")
            .placeholder("全部项目")
            .option("", "全部项目")
            .selected(Some(selected_index))
            .size(my_gpui_kit::ControlSize::Small)
            .max_height(240.0)
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    let value = if index == 0 {
                        None
                    } else {
                        project_options.get(index - 1).cloned()
                    };
                    weak_emit(&weak, SidebarEvent::RecycleProject(value), cx);
                }
            });
        for path in &available_projects {
            project_select = project_select.option(path.clone(), self.model.project_name(path));
        }

        let search = my_gpui_kit::MyInput::new(&input)
            .id("recycle-search-input")
            .clearable(true)
            .size(my_gpui_kit::ControlSize::Small)
            .disabled(self.recycle_kind == RecycleKind::Projects)
            .accessibility_label("搜索归档会话");

        let shown_sessions = sessions.len();
        let shown_projects = projects.len();
        let summary = format!(
            "显示 {shown_sessions} / {total_sessions} 个归档会话 · {shown_projects} / {total_projects} 个归档项目"
        );
        let remaining_label = |archived_at: i64| {
            let remaining =
                crate::sidebar_actions::retention_days_left(archived_at, retention, now);
            if remaining > 0 {
                format!("剩余 {remaining} 天")
            } else {
                "已到期".into()
            }
        };

        let mut list = div()
            .id("recycle-list")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(320.0))
            .overflow_y_scrollbar();
        if shown_sessions == 0 && shown_projects == 0 {
            list = list.child(
                div()
                    .py_6()
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("没有匹配的归档条目"),
            );
        }
        for entry in &sessions {
            let weak = weak.clone();
            let id = entry.id.clone();
            let title = if entry.title.trim().is_empty() {
                entry.id.clone()
            } else {
                entry.title.clone()
            };
            let project = self.model.project_name(entry.cwd.as_str());
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_xs().truncate().child(title))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(project),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(remaining_label(entry.archived_at)),
                    )
                    .child(
                        MyButton::new(format!("restore-{}", entry.id))
                            .label("恢复")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::SessionMenu(id.clone(), "restore".into()),
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(
                        MyButton::new(format!("delete-{}", entry.id))
                            .label("永久删除")
                            .small()
                            .ghost_danger()
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::DeleteArchived(vec![id.clone()]),
                                        cx,
                                    )
                                }
                            }),
                    ),
            );
        }
        for (cwd, meta) in &projects {
            let weak = weak.clone();
            let cwd = (*cwd).clone();
            let label = self.model.project_name(&cwd);
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .child(div().flex_1().min_w_0().text_xs().truncate().child(label))
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(remaining_label(meta.archived_at.unwrap_or(0))),
                    )
                    .child(
                        MyButton::new(format!("restore-project-{cwd}"))
                            .label("恢复项目")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                let cwd = cwd.clone();
                                move |_, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::ProjectMenu(cwd.clone(), "restore".into()),
                                        cx,
                                    )
                                }
                            }),
                    ),
            );
        }

        div()
            .id("recycle-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(summary),
                    )
                    .child(
                        MyButton::new("expire-archived")
                            .label("清理过期会话")
                            .small()
                            .disabled(!enabled)
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::ExpireArchived, cx)
                            }),
                    ),
            )
            .when(!enabled, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.warning_text)
                        .child("回收站已关闭，自动清理已停用"),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(150.0)).child(kind))
                    .child(div().w(px(180.0)).child(project_select))
                    .child(div().flex_1().min_w_0().child(search)),
            )
            .child(list)
            .into_any_element()
    }

    fn render_panels(
        &mut self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        crate::control::set_editor_busy(
            "schedule",
            matches!(&self.panel, Panel::Schedules) && self.management.editor.is_some(),
        );
        let p = my_gpui_kit::palette(cx).clone();
        let close = {
            let weak = weak.clone();
            move |_: &mut Window, cx: &mut my_gpui_kit::App| {
                weak_emit(&weak, SidebarEvent::OpenPanel(Panel::None), cx)
            }
        };
        let body: my_gpui_kit::AnyElement = match self.panel.clone() {
            Panel::None => div().into_any_element(),
            Panel::Project(cwd) => self.project_drawer(cwd.clone(), weak, cx),
            Panel::Help => div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .child("快捷键"),
                )
                .children(
                    [
                        "Enter　　　　　发送",
                        "Shift + Enter　换行",
                        "Ctrl + Enter　 打断并发送",
                        "Ctrl + V　　　 粘贴图片",
                        "/　　　　　　　斜杠命令",
                        "@　　　　　　　文件引用",
                        "Ctrl + K　　　 搜索",
                        "Ctrl + N　　　 新建会话",
                    ]
                    .into_iter()
                    .map(|line| div().text_xs().child(line)),
                )
                .into_any_element(),
            Panel::Sync(cwd) => self.render_sync_panel(&cwd, weak, cx),
            Panel::Recycle => self.recycle_panel(window, weak, cx),
            Panel::Flows => div().into_any_element(),
            Panel::Schedules => self.schedules_panel(weak, cx),
            Panel::Worktree(cwd) => self.worktree_panel(cwd.clone(), weak, cx),
            Panel::Prompt(_) => self.settings.clone().into_any_element(),
            Panel::Remote => {
                let dirs = self.workbench.read(cx).dirs.clone();
                crate::remote_access::render_panel(&dirs, cx).into_any_element()
            }
        };
        let (title, id, size, open) = match &self.panel {
            Panel::None => ("", "sidebar-panel", my_gpui_kit::DialogSize::Md, false),
            Panel::Project(_) => (
                "修改项目",
                "sidebar-project-dialog",
                my_gpui_kit::DialogSize::Md,
                true,
            ),
            Panel::Help => (
                "帮助",
                "sidebar-help-dialog",
                my_gpui_kit::DialogSize::Md,
                true,
            ),
            Panel::Recycle => (
                "回收站",
                "sidebar-recycle-dialog",
                my_gpui_kit::DialogSize::Lg,
                true,
            ),
            Panel::Flows => (
                "流程库",
                "sidebar-flows-dialog",
                my_gpui_kit::DialogSize::Lg,
                true,
            ),
            Panel::Schedules => (
                if self.management.history_for.is_some() {
                    "执行记录"
                } else if self.management.editor.is_some() {
                    if matches!(
                        self.management.editor.as_ref().map(|editor| &editor.target),
                        Some(ScheduleEditorTarget::New)
                    ) {
                        "新建定时任务"
                    } else {
                        "编辑定时任务"
                    }
                } else {
                    "任务"
                },
                "sidebar-schedules-dialog",
                my_gpui_kit::DialogSize::Lg,
                true,
            ),
            Panel::Sync(_) => (
                "同步",
                "sidebar-sync-dialog",
                my_gpui_kit::DialogSize::Md,
                true,
            ),
            Panel::Worktree(_) => (
                "文件与 Worktree",
                "sidebar-worktree-dialog",
                my_gpui_kit::DialogSize::Lg,
                true,
            ),
            Panel::Prompt(_) => (
                "项目提示词",
                "sidebar-prompt-dialog",
                my_gpui_kit::DialogSize::Xl,
                true,
            ),
            Panel::Remote => (
                "远程访问",
                "sidebar-remote-dialog",
                my_gpui_kit::DialogSize::Md,
                true,
            ),
        };
        let confirm = self
            .confirm
            .as_ref()
            .map(|confirm| {
                let weak = weak.clone();
                let weak_cancel = weak.clone();
                my_gpui_kit::MyDialog::new("sidebar-confirm-dialog", confirm.title.clone())
                    .open(true)
                    .size(my_gpui_kit::DialogSize::Md)
                    .danger(true)
                    .confirm_text("确认")
                    .cancel_text("取消")
                    .on_confirm(move |_, cx| weak_emit(&weak, SidebarEvent::Confirm, cx))
                    .on_close(move |_, cx| weak_emit(&weak_cancel, SidebarEvent::CloseConfirm, cx))
                    .child(div().text_sm().child(confirm.message.clone()))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());
        let input = self
            .input_dialog
            .as_ref()
            .map(|dialog| {
                let weak = weak.clone();
                let weak_cancel = weak.clone();
                let title = dialog.title.clone();
                let input = self.dialog_input.clone().map(|input| {
                    my_gpui_kit::MyTextArea::new(&input)
                        .rows(5)
                        .accessibility_label("输入内容")
                });
                let footer_weak = weak.clone();
                my_gpui_kit::MyDialog::new("sidebar-input-dialog", title)
                    .open(true)
                    .size(my_gpui_kit::DialogSize::Md)
                    .confirm_text("确定")
                    .cancel_text("取消")
                    .on_confirm(move |_, cx| weak_emit(&weak, SidebarEvent::CloseInput, cx))
                    .child(if let Some(input) = input {
                        input.into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .on_close(move |_, cx| weak_emit(&footer_weak, SidebarEvent::CancelInput, cx))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());
        let body = div()
            .max_h(px(if matches!(size, my_gpui_kit::DialogSize::Xl) {
                720.0
            } else {
                560.0
            }))
            .overflow_y_scrollbar()
            .child(body);
        let mut panel_dialog = my_gpui_kit::MyDialog::new(id, title)
            .open(open)
            .size(size)
            .hide_footer(true)
            .child(body);
        if id == "sidebar-schedules-dialog" {
            let list_state = self.management.editor.is_none()
                && self.management.history_for.is_none()
                && self.management.idle_result_for.is_none();
            panel_dialog = panel_dialog.custom_width(px(860.0));
            if list_state {
                let extra: Option<my_gpui_kit::AnyElement> = match self.management.task_tab {
                    TaskTab::Schedules => Some(
                        MyButton::new("new-schedule")
                            .label("新建定时任务")
                            .icon("Plus")
                            .small()
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::NewSchedule, cx)
                            })
                            .into_any_element(),
                    ),
                    TaskTab::Idle if self.management.idle_history => Some(
                        MyButton::new("idle-history-back")
                            .label("返回列表")
                            .small()
                            .secondary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    weak_emit(&weak, SidebarEvent::CloseIdleHistory, cx)
                                }
                            })
                            .into_any_element(),
                    ),
                    TaskTab::Idle => Some(
                        MyButton::new("idle-history-open")
                            .label("查询历史")
                            .small()
                            .secondary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::OpenIdleHistory, cx)
                            })
                            .into_any_element(),
                    ),
                };
                if let Some(extra) = extra {
                    panel_dialog = panel_dialog
                        .header_extra(div().flex().items_center().gap_2().child(extra));
                }
            }
            if self.management.editor.is_some() && self.management.history_for.is_none() {
                let cancel_weak = weak.clone();
                let save_weak = weak.clone();
                panel_dialog = panel_dialog.hide_footer(false).footer(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(div().flex_1())
                        .child(
                            MyButton::new("cancel-schedule")
                                .label("取消")
                                .secondary()
                                .on_click(move |_, cx| {
                                    weak_emit(&cancel_weak, SidebarEvent::CancelSchedule, cx)
                                }),
                        )
                        .child(
                            MyButton::new("save-schedule")
                                .label("保存")
                                .primary()
                                .on_click(move |_, cx| {
                                    weak_emit(&save_weak, SidebarEvent::SaveSchedule, cx)
                                }),
                        ),
                );
            }
        }
        div()
            .child(panel_dialog.on_close(close))
            .child(confirm)
            .child(input)
    }

    fn management_messages(&self, cx: &Context<Self>) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .when_some(self.management.error.clone(), |this, error| {
                this.child(
                    div()
                        .p_2()
                        .rounded(px(6.0))
                        .text_xs()
                        .text_color(p.danger_text)
                        .child(error),
                )
            })
            .when_some(self.management.notice.clone(), |this, notice| {
                this.child(
                    div()
                        .p_2()
                        .text_xs()
                        .text_color(p.success_text)
                        .child(notice),
                )
            })
            .when(self.management.loading, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("正在读取本地数据…"),
                )
            })
            .into_any_element()
    }

    fn schedules_panel(
        &mut self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let tasks = self
            .management
            .schedules
            .as_ref()
            .map(|state| state.tasks.clone())
            .unwrap_or_default();
        let runs = self
            .management
            .schedules
            .as_ref()
            .map(|state| state.runs.clone())
            .unwrap_or_default();
        let idle_tasks = self
            .management
            .schedules
            .as_ref()
            .map(|state| state.idle_tasks.clone())
            .unwrap_or_default();
        let show_tabs = self.management.history_for.is_none()
            && self.management.editor.is_none()
            && self.management.idle_result_for.is_none();
        let content = if let Some(id) = self.management.history_for.clone() {
            self.schedule_history_view(&id, &tasks, &runs, weak, cx)
        } else if let Some(editor) = self.management.editor.clone() {
            self.schedule_editor_view(&editor, weak, cx)
        } else if let Some(id) = self.management.idle_result_for.clone() {
            self.idle_result_view(&id, &idle_tasks, weak, cx)
        } else if self.management.task_tab == TaskTab::Idle {
            self.idle_tasks_view(&idle_tasks, weak, cx)
        } else {
            self.schedule_cards_view(&tasks, &runs, weak, cx)
        };
        let has_messages = self.management.error.is_some()
            || self.management.notice.is_some()
            || self.management.loading;
        let mut panel = div().flex().flex_col().gap_3().w_full();
        if show_tabs {
            let weak_tabs = weak.clone();
            let selected = match self.management.task_tab {
                TaskTab::Schedules => 0,
                TaskTab::Idle => 1,
            };
            panel = panel.child(
                my_gpui_kit::MySegmented::new("task-tabs", ["定时任务", "闲时任务"])
                    .selected(selected)
                    .size(my_gpui_kit::ControlSize::Small)
                    .fill()
                    .on_change(move |index, _, cx| {
                        weak_emit(
                            &weak_tabs,
                            SidebarEvent::TaskTab(if index == 1 {
                                TaskTab::Idle
                            } else {
                                TaskTab::Schedules
                            }),
                            cx,
                        )
                    }),
            );
        }
        if has_messages {
            panel = panel.child(self.management_messages(cx));
        }
        panel.child(content).into_any_element()
    }

    fn idle_tasks_view(
        &self,
        tasks: &[crate::management::IdleTask],
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        if self.management.schedules.is_none() {
            return div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("暂无闲时任务数据")
                .into_any_element();
        }
        let history = self.management.idle_history;
        let mut items: Vec<&crate::management::IdleTask> = tasks
            .iter()
            .filter(|task| task.archived == history)
            .collect();
        items.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
        let total = items.len();
        let page_size = 10usize;
        let pages = total.div_ceil(page_size).max(1);
        let raw_page = if history {
            self.management.idle_history_page
        } else {
            self.management.idle_page
        };
        let page = raw_page.clamp(1, pages);
        let start = (page - 1) * page_size;
        let slice: Vec<&crate::management::IdleTask> =
            items.into_iter().skip(start).take(page_size).collect();
        let mut list = div().flex().flex_col().gap_1().w_full();
        if total == 0 {
            let empty_label = if history {
                "还没有归档的闲时任务"
            } else {
                "还没有闲时任务；可在新建会话输入框点「发起闲时」，或在会话问题旁点「保存为闲时」"
            };
            list = list.child(my_gpui_kit::MyEmpty::new(empty_label).compact(true));
        } else {
            list = list
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(div().flex_1().min_w_0().child("任务"))
                        .child(idle_fixed_col(IDLE_COL_PROJECT, "项目"))
                        .child(idle_fixed_col(IDLE_COL_TIME, "发起时间"))
                        .child(idle_fixed_col(IDLE_COL_TIME, "执行时间"))
                        .child(idle_fixed_col(IDLE_COL_STATUS, "状态"))
                        .child(div().flex_shrink_0().child("操作")),
                )
                .children(
                    slice
                        .iter()
                        .map(|task| self.idle_task_row(task, history, weak, cx)),
                );
        }
        let pagination = (total > page_size).then(|| {
            let weak_page = weak.clone();
            let history_flag = history;
            my_gpui_kit::MyPagination::new(
                if history {
                    "idle-history-pagination"
                } else {
                    "idle-pagination"
                },
                page,
                page_size,
                total,
            )
            .on_change(move |next, _, cx| {
                let event = if history_flag {
                    SidebarEvent::IdleHistoryPage(next)
                } else {
                    SidebarEvent::IdlePage(next)
                };
                weak_emit(&weak_page, event, cx);
            })
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .child(list)
            .when_some(pagination, |this, pagination| {
                this.child(
                    div()
                        .id(if history {
                            "idle-history-pagination"
                        } else {
                            "idle-pagination"
                        })
                        .test_support()
                        .child(pagination),
                )
            })
            .into_any_element()
    }

    fn idle_task_row(
        &self,
        task: &crate::management::IdleTask,
        history: bool,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let status = task.status;
        let terminal = matches!(
            status,
            crate::management::IdleTaskStatus::Succeeded
                | crate::management::IdleTaskStatus::Failed
        );
        let mut actions = div().flex().items_center().gap_1();
        if !history
            && matches!(
                status,
                crate::management::IdleTaskStatus::Pending
                    | crate::management::IdleTaskStatus::Failed
            )
        {
            actions = actions.child(
                MyButton::new(format!("idle-run-{}", task.id))
                    .label("运行")
                    .small()
                    .ghost_primary()
                    .on_click({
                        let weak = weak.clone();
                        let id = task.id.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::RunIdleTask(id.clone()), cx)
                    }),
            );
        }
        if terminal && !task.session_id.is_empty() {
            actions = actions.child(
                MyButton::new(format!("idle-continue-{}", task.id))
                    .label("继续对话")
                    .small()
                    .ghost()
                    .on_click({
                        let weak = weak.clone();
                        let session_id = task.session_id.clone();
                        move |_, cx| {
                            weak_emit(
                                &weak,
                                SidebarEvent::OpenScheduleSession(session_id.clone()),
                                cx,
                            )
                        }
                    }),
            );
        }
        if terminal {
            actions = actions.child(
                MyButton::new(format!("idle-result-{}", task.id))
                    .label("查看结果")
                    .small()
                    .ghost()
                    .on_click({
                        let weak = weak.clone();
                        let id = task.id.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::ViewIdleResult(id.clone()), cx)
                    }),
            );
        }
        actions = actions.child(
            MyButton::new(format!("idle-delete-{}", task.id))
                .label("删除")
                .small()
                .ghost()
                .on_click({
                    let weak = weak.clone();
                    let id = task.id.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::DeleteIdleTask(id.clone()), cx)
                }),
        );
        if !history && status != crate::management::IdleTaskStatus::Running {
            actions = actions.child(
                MyButton::new(format!("idle-archive-{}", task.id))
                    .label("归档")
                    .small()
                    .ghost()
                    .on_click({
                        let weak = weak.clone();
                        let id = task.id.clone();
                        move |_, cx| {
                            weak_emit(&weak, SidebarEvent::ArchiveIdleTask(id.clone()), cx)
                        }
                    }),
            );
        }
        let paused_toggle = (!history).then(|| {
            // 开=有效（参与闲时自动发起），关=闲置；数据字段 paused 与此相反。
            my_gpui_kit::MyToggle::new(format!("idle-paused-{}", task.id))
                .checked(!task.paused)
                .size(my_gpui_kit::ControlSize::Small)
                .on_change({
                    let weak = weak.clone();
                    let id = task.id.clone();
                    move |value, _, cx| {
                        weak_emit(&weak, SidebarEvent::ToggleIdlePaused(id.clone(), !value), cx)
                    }
                })
        });
        div()
            .id(format!("idle-task-{}", task.id))
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_elevated)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(paused_toggle, |this, toggle| this.child(toggle))
                    .child(div().min_w_0().truncate().text_sm().child(task.name.clone())),
            )
            .child(idle_fixed_col(
                IDLE_COL_PROJECT,
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(self.model.project_name(&task.cwd)),
            ))
            .child(idle_fixed_col(
                IDLE_COL_TIME,
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format_time(task.created_at)),
            ))
            .child(idle_fixed_col(
                IDLE_COL_TIME,
                div().text_xs().text_color(p.text_secondary).child(if task.started_at > 0 {
                    format_time(task.started_at)
                } else {
                    "—".into()
                }),
            ))
            .child(idle_fixed_col(
                IDLE_COL_STATUS,
                my_gpui_kit::MyStatusTag::new(idle_status_label(status))
                    .tone(idle_status_tone(status)),
            ))
            .child(actions.flex_shrink_0())
            .into_any_element()
    }

    fn idle_result_view(
        &self,
        id: &str,
        tasks: &[crate::management::IdleTask],
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let Some(task) = tasks.iter().find(|task| task.id == id) else {
            return my_gpui_kit::MyEmpty::new("闲时任务不存在或已删除")
                .compact(true)
                .into_any_element();
        };
        let failed = task.status == crate::management::IdleTaskStatus::Failed;
        let body = if failed {
            if task.error.trim().is_empty() {
                "任务执行失败，无错误信息".to_string()
            } else {
                task.error.clone()
            }
        } else if task.result.trim().is_empty() {
            "（无输出）".to_string()
        } else {
            task.result.clone()
        };
        let text_color = if failed { p.danger_text } else { p.text_primary };
        div()
            .id("idle-result-view")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child(task.name.clone()),
                    )
                    .child(
                        MyButton::new("idle-result-back")
                            .label("返回")
                            .small()
                            .secondary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::CloseIdleResult, cx)
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!(
                        "{} · {} · {}",
                        self.model.project_name(&task.cwd),
                        format_time(task.started_at),
                        idle_status_label(task.status)
                    )),
            )
            .child(
                div()
                    .p_3()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_surface)
                    .max_h(px(360.0))
                    .overflow_y_scrollbar()
                    .text_sm()
                    .text_color(text_color)
                    .whitespace_normal()
                    .child(body),
            )
            .into_any_element()
    }

    fn schedule_cards_view(
        &self,
        tasks: &[crate::management::ScheduleTask],
        runs: &[crate::management::ScheduleRunRecord],
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        if self.management.schedules.is_none() {
            return div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("暂无定时任务数据")
                .into_any_element();
        }
        if tasks.is_empty() {
            return my_gpui_kit::MyEmpty::new("还没有定时任务，点击「新建定时任务」创建一个")
                .compact(true)
                .into_any_element();
        }
        let dirs = self.workbench.read(cx).dirs.clone();
        let now = now_ms();
        let cards: Vec<_> = tasks
            .iter()
            .map(|task| {
                let running = runs.iter().any(|run| {
                    run.schedule_id == task.id
                        && run.status == crate::management::ScheduleRunStatus::Running
                });
                let next = if task.enabled {
                    match crate::management::cron_next(&dirs, &task.cron, now) {
                        Ok(next) => format!("下次 {}", format_time(next)),
                        Err(error) => format!("cron 错误：{error}"),
                    }
                } else {
                    "已停用".into()
                };
                let dim = !task.enabled;
                div()
                    .id(format!("schedule-card-{}", task.id))
                    .h(px(152.0))
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .border_1()
                    .border_color(p.border_subtle)
                    .rounded(px(8.0))
                    .bg(p.bg_elevated)
                    .hover(|style| style.border_color(p.border_strong))
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .when(dim, |this| this.opacity(0.6))
                                    .child(task.name.clone()),
                            )
                            .when(running, |this| {
                                this.child(
                                    my_gpui_kit::MyStatusTag::new("运行中")
                                        .tone(my_gpui_kit::MyTone::Info),
                                )
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .line_clamp(2)
                            .when(dim, |this| this.opacity(0.6))
                            .child(task.prompt.clone()),
                    )
                    .child(
                        div()
                            .id(format!("schedule-meta-{}", task.id))
                            .test_support()
                            .mt_auto()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .when(dim, |this| this.opacity(0.6))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .child(crate::management::cron_describe(&task.cron)),
                            )
                            .child(
                                div()
                                    .id(format!("schedule-next-{}", task.id))
                                    .test_support()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id(format!("schedule-next-label-{}", task.id))
                                            .test_support()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(p.text_tertiary)
                                            .child(next),
                                    )
                                    .child(
                                        div()
                                            .id(format!("schedule-project-{}", task.id))
                                            .test_support()
                                            .flex_none()
                                            .max_w(gpui::relative(0.4))
                                            .min_w_0()
                                            .truncate()
                                            .text_right()
                                            .child(self.model.project_name(&task.cwd)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                my_gpui_kit::MyToggle::new(format!(
                                    "schedule-toggle-{}",
                                    task.id
                                ))
                                .checked(task.enabled)
                                .size(my_gpui_kit::ControlSize::Small)
                                .on_change({
                                    let weak = weak.clone();
                                    let id = task.id.clone();
                                    move |value, _, cx| {
                                        weak_emit(
                                            &weak,
                                            SidebarEvent::ToggleSchedule(id.clone(), value),
                                            cx,
                                        )
                                    }
                                }),
                            )
                            .child(div().flex_1())
                            .child(schedule_icon_action(
                                weak,
                                format!("run-{}", task.id),
                                "VideoPlay",
                                "立即执行",
                                running,
                                SidebarEvent::RunSchedule(task.id.clone()),
                            ))
                            .child(schedule_icon_action(
                                weak,
                                format!("history-{}", task.id),
                                "Clock",
                                "执行记录",
                                false,
                                SidebarEvent::OpenScheduleHistory(task.id.clone()),
                            ))
                            .child(schedule_icon_action(
                                weak,
                                format!("edit-{}", task.id),
                                "EditPen",
                                "编辑",
                                false,
                                SidebarEvent::EditSchedule(task.id.clone()),
                            ))
                            .child(schedule_icon_action(
                                weak,
                                format!("delete-{}", task.id),
                                "Delete",
                                "删除",
                                false,
                                SidebarEvent::DeleteSchedule(task.id.clone()),
                            )),
                    )
            })
            .collect();
        div()
            .grid()
            .grid_cols(3)
            .gap_2()
            .w_full()
            .children(cards)
            .into_any_element()
    }

    fn schedule_editor_view(
        &self,
        editor: &ScheduleDraft,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let inputs = &self.management.inputs;
        let mut project_options: Vec<String> = Vec::new();
        for cwd in &self.model.state.project_order {
            if self
                .model
                .state
                .projects
                .get(cwd)
                .is_some_and(|meta| meta.remote.is_none() && meta.archived_at.is_none())
                && !project_options.contains(cwd)
            {
                project_options.push(cwd.clone());
            }
        }
        for (cwd, meta) in &self.model.state.projects {
            if meta.remote.is_none()
                && meta.archived_at.is_none()
                && !project_options.contains(cwd)
            {
                project_options.push(cwd.clone());
            }
        }
        if !editor.cwd.trim().is_empty() && !project_options.contains(&editor.cwd) {
            project_options.push(editor.cwd.clone());
        }
        let project_label = if editor.cwd.trim().is_empty() {
            "选择归属项目".to_string()
        } else {
            self.model.project_name(&editor.cwd)
        };
        let mut project_select = my_gpui_kit::MyDropdown::new(
            "schedule-project-select",
            "归属项目",
        )
        .width(px(360.0))
        .placement(my_gpui_kit::DropdownPlacement::BottomStart)
        .searchable("筛选项目")
        .trigger(schedule_select_trigger(p, project_label));
        for cwd in &project_options {
            let weak = weak.clone();
            let value = cwd.clone();
            project_select = project_select.item(
                my_gpui_kit::MyDropdownItem::new(self.model.project_name(cwd))
                    .value(cwd.clone())
                    .on_click(move |_, cx| {
                        weak_emit(&weak, SidebarEvent::ScheduleCwdChange(value.clone()), cx)
                    }),
            );
        }
        let pick_folder = MyButton::new("schedule-pick-folder")
            .label("选择文件夹…")
            .small()
            .on_click({
                let weak = weak.clone();
                let start = (!editor.cwd.trim().is_empty())
                    .then(|| std::path::PathBuf::from(editor.cwd.trim()));
                move |window: &mut Window, cx: &mut my_gpui_kit::App| {
                    let mut options = my_gpui_kit::ext::file_dialog::PickFolderOptions::new();
                    options.prompt = Some("选择归属项目文件夹".into());
                    options.directory = start.clone();
                    let weak = weak.clone();
                    my_gpui_kit::ext::file_dialog::pick_folder(
                        window,
                        cx,
                        options,
                        move |path, _, cx| {
                            if let my_gpui_kit::ext::FileDialogOutcome::Picked(path) = path {
                                weak_emit(
                                    &weak,
                                    SidebarEvent::ScheduleCwdChange(
                                        path.to_string_lossy().to_string(),
                                    ),
                                    cx,
                                );
                            }
                        },
                    );
                }
            });
        let preset_select = div()
            .id("schedule-cron-preset-group")
            .test_support()
            .w_full()
            .child(
                my_gpui_kit::MySegmented::new(
                    "schedule-cron-preset",
                    SCHEDULE_CRON_PRESETS.iter().map(|(_, label)| *label),
                )
                .selected(editor.cron_preset.min(SCHEDULE_CRON_PRESETS.len() - 1))
                .size(my_gpui_kit::ControlSize::Small)
                .fill()
                .on_change({
                    let weak = weak.clone();
                    move |index, _, cx| {
                        weak_emit(&weak, SidebarEvent::ScheduleCronPresetChange(index), cx)
                    }
                }),
            );
        let mut weekday_select = my_gpui_kit::MySelect::new("schedule-cron-weekday")
            .selected_value(Some(editor.cron_weekday.clone().into()))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some((value, _)) = SCHEDULE_WEEKDAYS.get(index) {
                        weak_emit(
                            &weak,
                            SidebarEvent::ScheduleCronWeekdayChange((*value).to_string()),
                            cx,
                        );
                    }
                }
            });
        for (value, label) in SCHEDULE_WEEKDAYS {
            weekday_select = weekday_select.option(value, label);
        }
        let cron_fields: my_gpui_kit::AnyElement = match editor.cron_preset {
            0 | 1 => schedule_sub_input(p, "时间（HH:mm）", inputs.get(1)),
            2 => div()
                .grid()
                .grid_cols(2)
                .gap_2()
                .child(schedule_sub_input(p, "时间（HH:mm）", inputs.get(1)))
                .child(schedule_sub_field(p, "星期", weekday_select))
                .into_any_element(),
            3 => div()
                .grid()
                .grid_cols(2)
                .gap_2()
                .child(schedule_sub_input(p, "时间（HH:mm）", inputs.get(1)))
                .child(schedule_sub_input(p, "每月几号（1–31）", inputs.get(2)))
                .into_any_element(),
            4 => schedule_sub_input(p, "每小时第几分钟（0–59）", inputs.get(4)),
            5 => schedule_sub_input(p, "间隔分钟（1–59）", inputs.get(3)),
            _ => schedule_sub_input(p, "cron 表达式", inputs.get(5)),
        };
        let preview: my_gpui_kit::AnyElement = match editor.effective_cron() {
            Ok(cron) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let times = crate::management::cron_next_n(&dirs, &cron, now_ms(), 5);
                if times.is_empty() {
                    div()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child("cron 表达式不合法（标准 5 字段：分 时 日 月 周）")
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .w_full()
                        .p_2()
                        .rounded(px(6.0))
                        .bg(p.bg_elevated)
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child(format!(
                                    "{} · 接下来 5 次",
                                    crate::management::cron_describe(&cron)
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .children(times.into_iter().map(|time| {
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(format_time(time))
                                })),
                        )
                        .into_any_element()
                }
            }
            Err(error) => div()
                .text_xs()
                .text_color(p.danger_text)
                .child(error)
                .into_any_element(),
        };
        let (selected_model, mut levels) = {
            let wb = self.workbench.read(cx);
            let model_key = if editor.model.trim().is_empty() {
                wb.selected_model.clone()
            } else {
                editor.model.clone()
            };
            (model_key.clone(), wb.thinking_options_for(&model_key))
        };
        if !editor.thinking.trim().is_empty() && !levels.contains(&editor.thinking) {
            levels.push(editor.thinking.clone());
        }
        let model_label = if selected_model.is_empty() {
            "跟随默认".to_string()
        } else {
            selected_model.clone()
        };
        let model_data = crate::model_picker::ModelMenuData::from_workbench(&self.workbench.read(cx));
        let model_search = self
            .management
            .model_search
            .clone()
            .expect("模型搜索输入");
        let model_query = self.management.model_query.trim().to_string();
        let model_active = self.management.model_picker_active.clone();
        let model_width = if !model_query.is_empty() {
            px(360.0)
        } else if model_active.is_some() {
            px(500.0)
        } else {
            px(270.0)
        };
        let select_weak = weak.clone();
        let provider_weak = weak.clone();
        let manage_weak = weak.clone();
        let model_hooks = crate::model_picker::ModelMenuHooks {
            on_select: Rc::new(move |selector, _window, cx| {
                weak_emit(&select_weak, SidebarEvent::ScheduleModelChange(selector), cx)
            }),
            on_provider: Rc::new(move |provider_id, cx| {
                if let Some(entity) = provider_weak.upgrade() {
                    entity.update(cx, |this, cx| {
                        if this.management.model_picker_active.as_deref() != Some(provider_id) {
                            this.management.model_picker_active = Some(provider_id.to_string());
                            cx.notify();
                        }
                    });
                }
            }),
            on_manage: Rc::new(move |_window, cx| {
                if let Some(entity) = manage_weak.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.workbench.update(cx, |_wb, cx| {
                            cx.emit(crate::workbench::UiEvent::ManageModels)
                        });
                        cx.notify();
                    });
                }
            }),
            // 定时任务编辑器下拉不做预设切换/管理：空钩子。
            on_preset: Rc::new(|_, _, _| {}),
            on_manage_presets: Rc::new(|_, _| {}),
        };
        let schedule_menu_weak = weak.clone();
        let model_select = my_gpui_kit::MyDropdown::new("schedule-model-select", "模型")
            .width(model_width)
            .placement(my_gpui_kit::DropdownPlacement::BottomStart)
            .trigger(schedule_select_trigger(p, model_label))
            .body(move |window, cx, close, menu_focus| {
                crate::model_picker::render_model_menu(
                    window,
                    cx,
                    &model_data,
                    &model_search,
                    &model_query,
                    &selected_model,
                    model_active.as_deref(),
                    "schedule-model-select",
                    menu_focus,
                    model_hooks.clone(),
                    close,
                )
            })
            .on_open_change(move |open, _window, cx| {
                if open {
                    return;
                }
                if let Some(entity) = schedule_menu_weak.upgrade() {
                    entity.update(cx, |this, cx| {
                        if this.management.model_picker_active.take().is_some() {
                            cx.notify();
                        }
                    });
                }
            });
        let thinking_label = if editor.thinking.trim().is_empty() {
            "跟随默认".to_string()
        } else {
            editor.thinking.clone()
        };
        let reset_weak = weak.clone();
        let mut thinking_select = my_gpui_kit::MyDropdown::new("schedule-thinking-select", "思考强度")
            .width(px(200.0))
            .placement(my_gpui_kit::DropdownPlacement::BottomStart)
            .trigger(schedule_select_trigger(p, thinking_label))
            .item(
                my_gpui_kit::MyDropdownItem::new("跟随默认")
                    .value("")
                    .on_click(move |_, cx| {
                        weak_emit(
                            &reset_weak,
                            SidebarEvent::ScheduleThinkingChange(String::new()),
                            cx,
                        )
                    }),
            );
        for level in &levels {
            let weak = weak.clone();
            let value = level.clone();
            thinking_select = thinking_select.item(
                my_gpui_kit::MyDropdownItem::new(level.clone())
                    .value(level.clone())
                    .on_click(move |_, cx| {
                        weak_emit(&weak, SidebarEvent::ScheduleThinkingChange(value.clone()), cx)
                    }),
            );
        }
        let mut mode_select = my_gpui_kit::MySelect::new("schedule-mode-select")
            .selected_value(Some(editor.mode.clone().into()))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some((_, label)) = SCHEDULE_MODES.get(index) {
                        weak_emit(
                            &weak,
                            SidebarEvent::ScheduleModeChange((*label).to_string()),
                            cx,
                        );
                    }
                }
            });
        for (value, label) in SCHEDULE_MODES {
            mode_select = mode_select.option(value, label);
        }
        let attachments = div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        MyButton::new("schedule-add-attachment")
                            .label("添加附件")
                            .icon("Paperclip")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                let start = (!editor.cwd.trim().is_empty())
                                    .then(|| std::path::PathBuf::from(editor.cwd.trim()));
                                move |window: &mut Window, cx: &mut my_gpui_kit::App| {
                                    let mut options =
                                        my_gpui_kit::ext::file_dialog::OpenFileOptions::new();
                                    options.multiple = true;
                                    options.directory = start.clone();
                                    let weak = weak.clone();
                                    my_gpui_kit::ext::file_dialog::open_file(
                                        window,
                                        cx,
                                        options,
                                        move |paths, _, cx| {
                                            let my_gpui_kit::ext::FileDialogOutcome::Picked(paths) =
                                                paths
                                            else {
                                                return;
                                            };
                                            let paths: Vec<String> = paths
                                                .into_iter()
                                                .map(|path| path.to_string_lossy().to_string())
                                                .collect();
                                            if !paths.is_empty() {
                                                weak_emit(
                                                    &weak,
                                                    SidebarEvent::ScheduleAttachmentsAdd(paths),
                                                    cx,
                                                );
                                            }
                                        },
                                    );
                                }
                            }),
                    ),
            )
            .children(editor.attachments.iter().enumerate().map(|(index, path)| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .truncate()
                            .child(path.clone()),
                    )
                    .child(schedule_icon_action(
                        weak,
                        format!("schedule-attachment-{index}"),
                        "X",
                        "移除附件",
                        false,
                        SidebarEvent::ScheduleAttachmentRemove(index),
                    ))
            }));
        let prompt = self.management.prompt.as_ref().expect("执行内容输入");
        let optimizing = self.management.optimizing;
        let optimize_weak = weak.clone();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(schedule_input_row("任务标题", inputs.first()))
            .child(
                my_gpui_kit::MyFieldRow::new("归属项目").child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(project_select))
                        .child(pick_folder),
                ),
            )
            .child(
                my_gpui_kit::MyFieldRow::new("触发规则").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w_full()
                        .child(preset_select)
                        .child(cron_fields)
                        .child(preview),
                ),
            )
            .child(
                my_gpui_kit::MyFieldRow::new("执行内容").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w_full()
                        .child(
                            my_gpui_kit::MyTextArea::new(prompt)
                                .rows(5)
                                .placeholder("留空可点击下方「优化提示词」自动生成执行内容")
                                .accessibility_label("定时任务执行内容"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .w_full()
                                .child(
                                    MyButton::new("optimize-schedule-prompt")
                                        .label(if optimizing {
                                            "优化中…"
                                        } else {
                                            "优化提示词"
                                        })
                                        .icon("MagicStick")
                                        .small()
                                        .secondary()
                                        .disabled(optimizing)
                                        .on_click(move |_, cx| {
                                            weak_emit(
                                                &optimize_weak,
                                                SidebarEvent::OptimizeSchedulePrompt,
                                                cx,
                                            )
                                        }),
                                )
                                .when(optimizing, |this| {
                                    this.child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_tertiary)
                                            .child("正在根据已填写信息生成并优化"),
                                    )
                                }),
                        ),
                ),
            )
            .child(my_gpui_kit::MyFieldRow::new("模型").child(model_select))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_2()
                    .child(my_gpui_kit::MyFieldRow::new("思考强度").child(thinking_select))
                    .child(my_gpui_kit::MyFieldRow::new("模式").child(mode_select)),
            )
            .child(my_gpui_kit::MyFieldRow::new("附件").child(attachments))
            .child(
                my_gpui_kit::MyToggle::new("schedule-enabled")
                    .label("启用任务")
                    .checked(editor.enabled)
                    .on_change({
                        let weak = weak.clone();
                        move |value, _, cx| {
                            weak_emit(&weak, SidebarEvent::ScheduleEnabledChange(value), cx)
                        }
                    }),
            )
            .into_any_element()
    }

    fn schedule_history_view(
        &self,
        id: &str,
        tasks: &[crate::management::ScheduleTask],
        runs: &[crate::management::ScheduleRunRecord],
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let task = tasks.iter().find(|task| task.id == id).cloned();
        let mut records: Vec<&crate::management::ScheduleRunRecord> =
            runs.iter().filter(|run| run.schedule_id == id).collect();
        records.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        records.truncate(crate::management::RUNS_PER_SCHEDULE);
        let meta = task
            .as_ref()
            .map(|task| {
                let next = if task.enabled {
                    let dirs = self.workbench.read(cx).dirs.clone();
                    match crate::management::cron_next(&dirs, &task.cron, now_ms()) {
                        Ok(next) => format!("下次 {}", format_time(next)),
                        Err(error) => format!("cron 错误：{error}"),
                    }
                } else {
                    "已停用".into()
                };
                format!(
                    "{} · {} · {}",
                    crate::management::cron_describe(&task.cron),
                    self.model.project_name(&task.cwd),
                    next
                )
            })
            .unwrap_or_default();
        let head = div()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(
                                task.as_ref()
                                    .map(|task| task.name.clone())
                                    .unwrap_or_else(|| id.to_string()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .truncate()
                            .child(meta),
                    ),
            )
            .child(
                MyButton::new("schedule-history-run")
                    .label("立即执行")
                    .small()
                    .secondary()
                    .on_click({
                        let weak = weak.clone();
                        let id = id.to_string();
                        move |_, cx| {
                            weak_emit(&weak, SidebarEvent::RunSchedule(id.clone()), cx)
                        }
                    }),
            )
            .child(
                MyButton::new("schedule-history-back")
                    .label("返回列表")
                    .small()
                    .secondary()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::CloseScheduleHistory, cx)
                    }),
            );
        let list: my_gpui_kit::AnyElement = if records.is_empty() {
            my_gpui_kit::MyEmpty::new("还没有执行记录")
                .compact(true)
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("共 {} 次执行", records.len())),
                )
                .children(records.into_iter().map(|run| {
                    let duration = if run.ended_at > 0 {
                        format!("{} 秒", (run.ended_at - run.started_at).max(0) / 1000)
                    } else {
                        "—".into()
                    };
                    let trigger = match run.trigger {
                        crate::management::ScheduleTrigger::Cron => "定时触发",
                        crate::management::ScheduleTrigger::Manual => "手动触发",
                    };
                    div()
                        .id(format!("schedule-run-{}", run.id))
                        .test_support()
                        .p_3()
                        .border_1()
                        .border_color(p.border_subtle)
                        .rounded(px(8.0))
                        .bg(p.bg_elevated)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    my_gpui_kit::MyStatusTag::new(schedule_status(run.status))
                                        .tone(schedule_run_tone(run.status)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(format_time(run.started_at)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(trigger),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(format!("耗时 {duration}")),
                                )
                                .child(div().flex_1())
                                .when(!run.session_id.is_empty(), |this| {
                                    this.child(
                                        MyButton::new(format!(
                                            "schedule-open-session-{}",
                                            run.id
                                        ))
                                        .label("打开会话")
                                        .small()
                                        .ghost_primary()
                                        .on_click({
                                            let weak = weak.clone();
                                            let session_id = run.session_id.clone();
                                            move |_, cx| {
                                                weak_emit(
                                                    &weak,
                                                    SidebarEvent::OpenScheduleSession(
                                                        session_id.clone(),
                                                    ),
                                                    cx,
                                                )
                                            }
                                        }),
                                    )
                                }),
                        )
                        .when(!run.error.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(p.danger_text)
                                    .truncate()
                                    .child(run.error.clone()),
                            )
                        })
                }))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(head)
            .child(list)
            .into_any_element()
    }

    fn render_sync_panel(
        &self,
        cwd: &str,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let status = self.sync.status.as_ref();
        let hosts = if self.sync.hosts.is_empty() {
            "无已保存连接".to_string()
        } else {
            self.sync
                .hosts
                .iter()
                .map(|host| format!("{} ({})", host.name, host.host))
                .collect::<Vec<_>>()
                .join("、")
        };
        div()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("会话同步"),
            )
            .child(div().text_xs().child(format!("项目：{cwd}")))
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!("远程主机：{hosts}")),
            )
            .when_some(status, |this, status| {
                this.child(div().text_xs().child(format!(
                    "Relay：{}",
                    if status.relay_host.is_empty() {
                        "未配置"
                    } else {
                        &status.relay_host
                    }
                )))
                .child(div().text_xs().child(format!(
                    "设备凭据：{}",
                    if status.configured {
                        "已配置"
                    } else {
                        "缺失"
                    }
                )))
                .child(div().text_xs().child(format!(
                    "同步密钥：{}",
                    if status.key_set {
                        "已设置"
                    } else {
                        "未设置"
                    }
                )))
            })
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("本地会话"),
            )
            .child(if self.model.sessions.is_empty() {
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("暂无本地会话")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(px(180.0))
                    .overflow_y_scrollbar()
                    .children(
                        self.model
                            .sessions
                            .iter()
                            .filter(|task| task.cwd == cwd)
                            .map(|task| {
                                let running = self.status(&task.id, cx).0;
                                let selected = self.sync.local_id.as_ref() == Some(&task.id);
                                let weak = weak.clone();
                                let id = task.id.clone();
                                div()
                                    .id(format!("sync-local-{}", task.id))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.0))
                                    .bg(if selected {
                                        p.accent_subtle
                                    } else {
                                        my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .truncate()
                                            .child(self.model.session_title(task)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_tertiary)
                                            .child(if running { "运行中" } else { "空闲" }),
                                    )
                                    .child(
                                        MyButton::new(format!("sync-select-local-{}", task.id))
                                            .label(if selected { "已选择" } else { "选择" })
                                            .small()
                                            .disabled(running || self.sync_busy)
                                            .on_click(move |_, cx| {
                                                weak_emit(
                                                    &weak,
                                                    SidebarEvent::SyncSelectLocal(id.clone()),
                                                    cx,
                                                )
                                            }),
                                    )
                            }),
                    )
                    .into_any_element()
            })
            .child(
                MyButton::new("sync-push")
                    .label("推送所选会话")
                    .small()
                    .primary()
                    .disabled(self.sync_busy || self.sync.local_id.is_none())
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(id) = weak
                                .upgrade()
                                .and_then(|entity| entity.read(cx).sync.local_id.clone())
                            {
                                weak_emit(&weak, SidebarEvent::SyncPush(id), cx);
                            }
                        }
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("Relay 会话"),
            )
            .child(if self.sync.sessions.is_empty() {
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("暂无远端会话")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(px(220.0))
                    .overflow_y_scrollbar()
                    .children(self.sync.sessions.iter().map(|meta| {
                        let selected = self.sync.remote_id.as_ref() == Some(&meta.session_id);
                        let weak = weak.clone();
                        let meta = meta.clone();
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(6.0))
                            .bg(if selected {
                                p.accent_subtle
                            } else {
                                my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_xs().truncate().child(
                                        if meta.title.is_empty() {
                                            meta.session_id.clone()
                                        } else {
                                            meta.title.clone()
                                        },
                                    ))
                                    .child(div().text_xs().text_color(p.text_tertiary).child(
                                        format!(
                                            "{} · 版本 {} · {} 字节",
                                            meta.project_name, meta.revision, meta.bytes
                                        ),
                                    )),
                            )
                            .child(
                                MyButton::new(format!("sync-select-remote-{}", meta.session_id))
                                    .label(if selected { "已选择" } else { "选择" })
                                    .small()
                                    .disabled(self.sync_busy)
                                    .on_click({
                                        let weak = weak.clone();
                                        let meta = meta.clone();
                                        move |_, cx| {
                                            weak_emit(
                                                &weak,
                                                SidebarEvent::SyncSelectRemote(
                                                    meta.session_id.clone(),
                                                ),
                                                cx,
                                            )
                                        }
                                    }),
                            )
                            .child(
                                MyButton::new(format!("sync-pull-{}", meta.session_id))
                                    .label("拉取")
                                    .small()
                                    .disabled(self.sync_busy)
                                    .on_click({
                                        let weak = weak.clone();
                                        let meta = meta.clone();
                                        move |_, cx| {
                                            weak_emit(
                                                &weak,
                                                SidebarEvent::SyncPull(meta.clone()),
                                                cx,
                                            )
                                        }
                                    }),
                            )
                    }))
                    .into_any_element()
            })
            .when_some(self.sync.error.clone(), |this, error| {
                this.child(div().text_xs().text_color(p.danger_text).child(error))
            })
            .when_some(self.notice.clone(), |this, notice| {
                this.child(div().text_xs().text_color(p.success_text).child(notice))
            })
            .child(
                MyButton::new("sync-refresh")
                    .label("刷新状态")
                    .small()
                    .disabled(self.sync_busy)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::SyncRefresh, cx)
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("拉取冲突时由 core 返回新建、替换或分叉结果；不会静默覆盖。"),
            )
            .when(self.sync_busy, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("同步处理中…"),
                )
            })
            .into_any_element()
    }

    fn project_drawer(
        &mut self,
        cwd: String,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let name = self
            .name_input
            .as_ref()
            .map(|input| my_gpui_kit::input_state::value(input, cx))
            .unwrap_or_default();
        let conflict = if name.trim().is_empty() {
            None
        } else {
            crate::sidebar_actions::project_name_conflict(&self.model.state.projects, &cwd, &name)
        };
        let choices = crate::sidebar_actions::business_type_choices(&self.project_kind);
        let current_kind = choices
            .iter()
            .position(|(value, _)| value == &self.project_kind)
            .unwrap_or(0);
        let kind_values: Vec<String> = choices.iter().map(|(value, _)| value.clone()).collect();
        let mut kind_select = my_gpui_kit::MySelect::new("project-kind-select")
            .selected(Some(current_kind))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some(kind) = kind_values.get(index) {
                        weak_emit(&weak, SidebarEvent::ProjectKindChange(kind.clone()), cx);
                    }
                }
            });
        for (value, label) in choices {
            kind_select = kind_select.option(value, label);
        }
        let tag_query = self
            .tags_input
            .as_ref()
            .map(|input| my_gpui_kit::input_state::value(input, cx))
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let mut candidates = std::collections::BTreeSet::new();
        for meta in self.model.state.projects.values() {
            for tag in meta.normalized_tags() {
                if !self.project_tags.iter().any(|selected| selected == &tag)
                    && (tag_query.is_empty() || tag.to_lowercase().contains(&tag_query))
                {
                    candidates.insert(tag);
                }
            }
        }
        let selected_tags = self.project_tags.clone();
        let extra_dirs = self.project_extra_dirs.clone();
        let save = MyButton::new("save-project-drawer")
            .label("保存项目")
            .primary()
            .on_click({
                let weak = weak.clone();
                let cwd = cwd.clone();
                move |_, cx| weak_emit(&weak, SidebarEvent::SaveProject(cwd.clone()), cx)
            });
        let mut content = div()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                my_gpui_kit::MyFieldRow::new("名称").child(my_gpui_kit::MyInput::new(
                    self.name_input.as_ref().expect("name input"),
                )),
            );
        if let Some(warning) = conflict {
            content = content.child(
                div()
                    .id("project-name-conflict")
                    .text_xs()
                    .text_color(p.warning_text)
                    .child(warning),
            );
        }
        content = content
            .child(my_gpui_kit::MyFieldRow::new("业务类型").child(kind_select))
            .child(
                my_gpui_kit::MyFieldRow::new("添加标签").child(my_gpui_kit::MyInput::new(
                    self.tags_input.as_ref().expect("tags input"),
                )),
            );
        if !selected_tags.is_empty() {
            let mut chips = div().id("project-selected-tags").flex().flex_wrap().gap_1();
            for (index, tag) in selected_tags.iter().enumerate() {
                chips = chips.child(
                    div()
                        .id(format!("project-tag-chip-{index}"))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.bg_elevated)
                        .child(div().text_xs().child(tag.clone()))
                        .child(schedule_icon_action(
                            weak,
                            format!("project-tag-remove-{index}"),
                            "X",
                            "移除标签",
                            false,
                            SidebarEvent::ProjectTagToggle(tag.clone()),
                        )),
                );
            }
            content = content.child(chips);
        }
        content = content.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    MyButton::new("project-tag-add")
                        .label("添加标签")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| weak_emit(&weak, SidebarEvent::ProjectTagAdd, cx)
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("逗号分隔，可创建新标签"),
                ),
        );
        if !candidates.is_empty() {
            let mut candidate_chips = div().id("project-tag-candidates").flex().flex_wrap().gap_1();
            for (index, tag) in candidates.into_iter().enumerate() {
                candidate_chips = candidate_chips.child(
                    MyButton::new(format!("project-tag-candidate-{index}"))
                        .label(tag.clone())
                        .small()
                        .ghost()
                        .on_click({
                            let weak = weak.clone();
                            let tag = tag.clone();
                            move |_, cx| {
                                weak_emit(
                                    &weak,
                                    SidebarEvent::ProjectTagToggle(tag.clone()),
                                    cx,
                                )
                            }
                        }),
                );
            }
            content = content.child(candidate_chips);
        }
        content = content.child(
            div()
                .id("project-main-dir")
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child("项目地址"),
                        )
                        .child(
                            div()
                                .id("project-cwd")
                                .text_xs()
                                .text_color(p.text_primary)
                                .truncate()
                                .child(cwd.clone()),
                        ),
                )
                .child(
                    MyButton::new("repath-project-button")
                        .label("修改地址")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            let cwd = cwd.clone();
                            move |_, cx| {
                                weak_emit(&weak, SidebarEvent::RepathProject(cwd.clone()), cx)
                            }
                        }),
                ),
        );
        let mut extra = div()
            .id("project-extra-dirs")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("附加目录"),
            );
        for (index, dir) in extra_dirs.iter().enumerate() {
            let unavailable = !std::path::Path::new(dir.trim()).exists();
            extra = extra.child(
                div()
                    .id(format!("project-extra-dir-{index}"))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .child(dir.clone()),
                    )
                    .when(unavailable, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(p.danger_text)
                                .child("不可用"),
                        )
                    })
                    .child(
                        MyButton::new(format!("project-extra-dir-remove-{index}"))
                            .label("移除")
                            .small()
                            .ghost()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::ProjectExtraDirRemove(index),
                                        cx,
                                    )
                                }
                            }),
                    ),
            );
        }
        extra = extra.child(
            MyButton::new("project-extra-dir-add")
                .label("添加目录")
                .small()
                .on_click({
                    let weak = weak.clone();
                    let cwd = cwd.clone();
                    move |_, cx| {
                        weak_emit(&weak, SidebarEvent::ProjectExtraDirAdd(cwd.clone()), cx)
                    }
                }),
        );
        content = content.child(extra);
        content = content.child(self.expert_team_section(&cwd, weak, cx));
        content.child(save).into_any_element()
    }

    /// 项目抽屉里的专家团绑定（对应 Tauri ExpertTeamPicker）：勾选即收窄该项目会话可用的团队型子智能体。
    fn expert_team_section(
        &self,
        cwd: &str,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let bound: Vec<String> = self
            .model
            .state
            .projects
            .get(cwd)
            .and_then(|meta| meta.expert_agent_names.clone())
            .unwrap_or_default();
        let (leads, orphan) =
            omp_core::expert_teams::bound_team_leads(&bound, &self.expert_teams);
        let mut section = div()
            .id("project-expert-teams")
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(p.text_secondary).child("专家团"))
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("勾选后，该项目会话只保留所选专家团的团队型子智能体。"),
            );
        if self.expert_teams.is_empty() {
            section = section.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("未发现已保存的专家团工作流"),
            );
        }
        for team in &self.expert_teams {
            let checked = leads.iter().any(|lead| lead == &team.lead);
            let label = format!("{}（{} 人）", team.name, team.members.len());
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyCheckbox::new(format!("project-team-{}", team.id))
                            .checked(checked)
                            .on_change({
                                let weak = weak.clone();
                                let cwd = cwd.to_string();
                                let team_id = team.id.clone();
                                move |_, _, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::ToggleExpertTeam(
                                            cwd.clone(),
                                            team_id.clone(),
                                        ),
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_xs().child(label)),
            );
        }
        if !bound.is_empty() {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(format!("已绑定 {} 个成员", bound.len())),
                    )
                    .when(orphan > 0, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(p.warning_text)
                                .child(format!("{orphan} 个孤儿成员")),
                        )
                    })
                    .child(
                        MyButton::new("project-teams-clear")
                            .label("清除")
                            .small()
                            .ghost()
                            .on_click({
                                let weak = weak.clone();
                                let cwd = cwd.to_string();
                                move |_, cx| {
                                    weak_emit(&weak, SidebarEvent::ClearExpertTeams(cwd.clone()), cx)
                                }
                            }),
                    ),
            );
        }
        section
    }

    /// 会话创建/改名后立刻同步侧栏：重读项目状态（含 workbench 写入的会话名）与会话列表。
    pub fn sync_sessions(&mut self, cx: &mut Context<Self>) {
        self.reload_projects(cx);
    }

    pub fn reload_projects(&mut self, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        match ProjectsState::load(&dirs) {
            Ok(state) => {
                self.model.state = state;
                self.model.sessions = self.workbench.read(cx).sessions.clone();
                self.model.refresh_filters(&dirs);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify()
    }
}

fn share(value: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        value as f32
    }
}

fn share_percent(value: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (value as f64 / total as f64 * 100.0) as f32
    }
}

fn format_percent(percent: f32) -> String {
    let text = format!("{percent:.1}");
    format!("{}%", text.trim_end_matches(".0"))
}

fn model_short_name(model: &str) -> String {
    let trimmed = model.trim();
    match trimmed.rsplit_once('/') {
        Some((_, short)) if !short.is_empty() => short.to_string(),
        _ => trimmed.to_string(),
    }
}

/// 今日用量明细行：色点 + 名称（模型时跟渠道）+ 用量（+ 类型维度时的占比）。
fn usage_row(
    index: usize,
    name: &str,
    provider: &str,
    value: u64,
    percent: f32,
    dim: UsageDim,
    p: my_gpui_kit::Palette,
) -> impl IntoElement {
    let dot = div()
        .flex_none()
        .w(px(6.0))
        .h(px(6.0))
        .rounded_full()
        .bg(chart_color(index));
    match dim {
        UsageDim::Kinds => div()
            .flex()
            .items_center()
            .gap_1()
            .min_h(px(16.0))
            .text_xs()
            .rounded(px(4.0))
            .child(dot)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.text_primary)
                    .child(name.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_color(p.text_tertiary)
                    .child(token_count(value)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(34.0))
                    .text_right()
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_color(p.text_secondary)
                    .child(format_percent(percent)),
            ),
        UsageDim::Models => div()
            .flex()
            .items_center()
            .gap_1()
            .min_h(px(16.0))
            .text_xs()
            .rounded(px(4.0))
            .child(dot)
            .child(
                div()
                    .max_w(px(110.0))
                    .truncate()
                    .font_weight(my_gpui_kit::FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(name.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.text_tertiary)
                    .child(provider.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_color(p.text_secondary)
                    .child(token_count(value)),
            ),
    }
}

fn usage_dim_tab(
    id: &'static str,
    label: &'static str,
    active: bool,
    dim: UsageDim,
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    cx: &my_gpui_kit::App,
) -> impl IntoElement {
    let p = my_gpui_kit::palette(cx);
    let weak = weak.clone();
    div().id(id).test_support().h(px(18.0)).child(
        my_gpui_kit::component::button::Button::new(format!("{id}-action"))
            .size_full()
            .px_1()
            .flex()
            .items_center()
            .border_b_2()
            .border_color(if active {
                p.accent
            } else {
                my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
            })
            .text_xs()
            .text_color(if active {
                p.text_primary
            } else {
                p.text_tertiary
            })
            .accessibility_label(label)
            .on_click(move |_, _, cx| weak_emit(&weak, SidebarEvent::UsageDim(dim), cx))
            .child(label),
    )
}

fn empty_list_text(text: &'static str, p: my_gpui_kit::Palette) -> my_gpui_kit::AnyElement {
    div()
        .p_4()
        .text_center()
        .text_sm()
        .text_color(p.text_tertiary)
        .child(text)
        .into_any_element()
}

/// 标签组展示名：未打标签的哨兵键换成可读文案，真实标签原样展示。
fn tag_label(tag: &str) -> &str {
    if tag == omp_core::sidebar_order::UNTAGGED_KEY {
        "无标签"
    } else {
        tag
    }
}

/// 收起态预览：默认最新 6 条；存活且处于运行状态的会话超过 6 条时，改为展示全部这类会话。
fn preview_tasks<'a>(
    tasks: &'a [omp_core::catalog::SessionMeta],
    active: &[bool],
    expanded: bool,
    batch: bool,
) -> Vec<&'a omp_core::catalog::SessionMeta> {
    if expanded || batch {
        return tasks.iter().collect();
    }
    let active_count = active.iter().filter(|value| **value).count();
    if active_count > 6 {
        tasks
            .iter()
            .zip(active)
            .filter(|(_, is_active)| **is_active)
            .map(|(task, _)| task)
            .collect()
    } else {
        tasks.iter().take(6).collect()
    }
}

fn more_button(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    key: &str,
    total: usize,
    preview: usize,
    expanded: bool,
) -> my_gpui_kit::AnyElement {
    if total <= preview {
        return div().into_any_element();
    }
    let weak = weak.clone();
    let key = key.to_string();
    MyButton::new(format!("more-{key}"))
        .label(if expanded {
            "收起".into()
        } else {
            format!("显示更多（{total}）")
        })
        .small()
        .ghost()
        .on_click(move |_, cx| weak_emit(&weak, SidebarEvent::ToggleExpand(key.clone()), cx))
        .into_any_element()
}

fn filter_label(filter: Filter) -> &'static str {
    match filter {
        Filter::All => "全部",
        Filter::Busy => "忙碌",
        Filter::Idle => "空闲",
        Filter::Failed => "失败",
    }
}
fn local_today() -> String {
    chrono::Local::now().date_naive().to_string()
}
fn chrono_now_date() -> String {
    local_today()
}
fn usage_chart_segments(rows: &[(String, u64)]) -> Vec<(String, u64, f32)> {
    let chart_total: u64 = rows.iter().map(|(_, value)| *value).sum();
    let nonzero: Vec<_> = rows.iter().filter(|(_, value)| *value > 0).collect();
    let mut items: Vec<(String, u64, f32)> = nonzero
        .iter()
        .take(5)
        .map(|(label, value)| {
            (
                (*label).clone(),
                *value,
                share_percent(*value, chart_total),
            )
        })
        .collect();
    let other: u64 = nonzero.iter().skip(5).map(|(_, value)| *value).sum();
    if other > 0 {
        items.push((
            "其他".into(),
            other,
            share_percent(other, chart_total),
        ));
    }
    items
}

fn usage_ring(rows: &[(String, u64)], p: my_gpui_kit::Palette) -> impl IntoElement {
    let items = usage_chart_segments(rows);
    let chart_total: u64 = items.iter().map(|(_, value, _)| *value).sum();
    let shares: Vec<f32> = items
        .iter()
        .map(|(_, value, _)| *value as f32 / chart_total.max(1) as f32)
        .collect();
    let ring = div()
        .id("usage-ring")
        .test_support()
        .w(px(56.0))
        .h(px(56.0))
        .flex_none()
        .child(my_gpui_kit::canvas(
            move |_, _, _| (),
            move |bounds, (), window, _| {
                let center = my_gpui_kit::point(
                    px(bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0),
                    px(bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0),
                );
                let radius = 24.5;
                let at = |angle: f32| {
                    my_gpui_kit::point(
                        px(center.x.as_f32() + radius * angle.cos()),
                        px(center.y.as_f32() + radius * angle.sin()),
                    )
                };
                let mut paint_arc = |start: f32, share: f32, color| {
                    let mut path = my_gpui_kit::PathBuilder::stroke(px(7.0));
                    path.move_to(at(start));
                    path.arc_to(
                        my_gpui_kit::point(px(radius), px(radius)),
                        px(0.0),
                        share > 0.5,
                        true,
                        at(start + std::f32::consts::TAU * share),
                    );
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                };
                paint_arc(-std::f32::consts::FRAC_PI_2, 0.5, p.bg_elevated);
                paint_arc(std::f32::consts::FRAC_PI_2, 0.5, p.bg_elevated);
                let mut start = -std::f32::consts::FRAC_PI_2;
                for (index, share) in shares.iter().enumerate() {
                    if *share >= 0.999 {
                        paint_arc(-std::f32::consts::FRAC_PI_2, 0.5, chart_color(index));
                        paint_arc(std::f32::consts::FRAC_PI_2, 0.5, chart_color(index));
                    } else {
                        paint_arc(start, *share, chart_color(index));
                    }
                    start += std::f32::consts::TAU * share;
                }
            },
        ).size_full());
    let items = items.clone();
    let p = p.clone();
    my_gpui_kit::MyTooltip::new("usage-ring-tip", "")
        .content(move |_, _| {
            let empty = items.is_empty();
            div()
                .id("usage-ring-tip-panel")
                .test_support()
                .w(px(280.0))
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .when(empty, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("今日暂无用量"),
                    )
                })
                .children(items.iter().enumerate().map(|(index, (label, value, percent))| {
                    div()
                        .id(format!("usage-ring-tip-row-{index}"))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_none()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(chart_color(index)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(p.text_primary)
                                .child(label.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_family(crate::MONO_FONT_FAMILY)
                                .text_color(p.text_secondary)
                                .child(token_count(*value)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(40.0))
                                .text_right()
                                .font_family(crate::MONO_FONT_FAMILY)
                                .text_color(p.text_tertiary)
                                .child(format_percent(*percent)),
                        )
                }))
                .into_any_element()
        })
        .child(ring)
}

fn chart_color(index: usize) -> my_gpui_kit::Hsla {
    [
        my_gpui_kit::rgb(0x3b82f6),
        my_gpui_kit::rgb(0x22c55e),
        my_gpui_kit::rgb(0xf59e0b),
        my_gpui_kit::rgb(0x8b5cf6),
        my_gpui_kit::rgb(0xef4444),
        my_gpui_kit::rgb(0x06b6d4),
    ][index % 6]
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::test::TestWindowExt as _;
    use std::sync::OnceLock;
    #[test]
    fn today_is_calendar_date() {
        assert_eq!(chrono_now_date().len(), 10);
    }
    #[test]
    fn token_count_matches_tauri_units() {
        assert_eq!(token_count(12_345), "12.3K");
        assert_eq!(token_count(131_072), "131K");
        assert_eq!(token_count(1_000_000), "1M");
        assert_eq!(token_count(999_600), "1M");
        assert_eq!(token_count(2_500_000_000), "2.5B");
        assert_eq!(token_count(42), "42");
    }
    #[test]
    fn usage_ring_segments_cover_all_nonzero_rows() {
        let rows = vec![
            ("模型一".to_string(), 40),
            ("模型二".to_string(), 30),
            ("模型三".to_string(), 20),
            ("模型四".to_string(), 10),
            ("零值".to_string(), 0),
        ];
        let items = usage_chart_segments(&rows);
        assert_eq!(items.iter().map(|(_, value, _)| *value).sum::<u64>(), 100);
        assert!(!items.iter().any(|(label, _, _)| label == "零值"));
        assert!((items.iter().map(|(_, _, percent)| *percent).sum::<f32>() - 100.0).abs() < 0.001);
        assert!(usage_chart_segments(&[]).is_empty());
    }

    #[test]
    fn usage_ring_merges_rows_beyond_the_six_color_limit() {
        let rows: Vec<(String, u64)> = (0..8)
            .map(|index| (format!("模型{index}"), 10))
            .collect();
        let items = usage_chart_segments(&rows);
        assert_eq!(items.len(), 6);
        assert_eq!(items.last().map(|(label, value, _)| (label.as_str(), *value)), Some(("其他", 30)));
        assert_eq!(items.iter().map(|(_, value, _)| *value).sum::<u64>(), 80);
        assert!((items.iter().map(|(_, _, percent)| *percent).sum::<f32>() - 100.0).abs() < 0.001);
    }
    #[test]
    fn usage_ring_single_segment_covers_the_full_circle() {
        let items = usage_chart_segments(&[("唯一模型".into(), 10)]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].1, 10);
        assert_eq!(items[0].2, 100.0);
    }
    #[test]
    fn management_session_ids_do_not_collide_within_one_millisecond() {
        let first = format!("gpui-new-{}-{}", now_ms(), next_management_session_id());
        let second = format!("gpui-new-{}-{}", now_ms(), next_management_session_id());
        assert_ne!(first, second);
    }
    #[test]
    fn schedule_draft_preserves_identity_and_metadata() {
        let existing = crate::management::ScheduleTask {
            id: "s1".into(),
            name: "旧".into(),
            cwd: "/old".into(),
            cron: "0 9 * * *".into(),
            prompt: "旧提示".into(),
            model: "m".into(),
            thinking: "high".into(),
            mode: "规划".into(),
            attachments: vec!["a".into()],
            enabled: true,
            created_at: 12,
            last_fired_at: 34,
        };
        let editor = ScheduleDraft {
            target: ScheduleEditorTarget::Edit(existing.id.clone()),
            name: " 新 ".into(),
            cwd: " /new ".into(),
            cron: " */5 * * * * ".into(),
            cron_preset: 6,
            cron_time: "09:00".into(),
            cron_weekday: "1".into(),
            cron_month_day: "1".into(),
            cron_every_n: "15".into(),
            cron_minute: "0".into(),
            prompt: "新提示".into(),
            model: "m2".into(),
            thinking: "low".into(),
            mode: "编辑".into(),
            attachments: vec!["b".into()],
            enabled: false,
        };
        let cron = editor.effective_cron().unwrap();
        assert_eq!(cron, "*/5 * * * *");
        let saved = schedule_task_from_draft(&editor, Some(&existing), &cron);
        assert_eq!(saved.id, existing.id);
        assert_eq!(saved.name, "新");
        assert_eq!(saved.cwd, "/new");
        assert_eq!(saved.cron, "*/5 * * * *");
        assert_eq!(saved.attachments, vec!["b".to_string()]);
        assert_eq!((saved.created_at, saved.last_fired_at), (12, 34));
        assert!(!saved.enabled);
    }
    #[test]
    fn schedule_draft_effective_cron_covers_presets() {
        let mut draft = ScheduleDraft {
            target: ScheduleEditorTarget::New,
            name: "任务".into(),
            cwd: "F:/demo".into(),
            cron: "0 9 * * *".into(),
            cron_preset: 0,
            cron_time: "08:30".into(),
            cron_weekday: "5".into(),
            cron_month_day: "15".into(),
            cron_every_n: "20".into(),
            cron_minute: "7".into(),
            prompt: "hi".into(),
            model: String::new(),
            thinking: String::new(),
            mode: "编辑".into(),
            attachments: Vec::new(),
            enabled: true,
        };
        assert_eq!(draft.effective_cron().unwrap(), "30 8 * * *");
        draft.cron_preset = 1;
        assert_eq!(draft.effective_cron().unwrap(), "30 8 * * 1-5");
        draft.cron_preset = 2;
        assert_eq!(draft.effective_cron().unwrap(), "30 8 * * 5");
        draft.cron_preset = 3;
        assert_eq!(draft.effective_cron().unwrap(), "30 8 15 * *");
        draft.cron_preset = 4;
        assert_eq!(draft.effective_cron().unwrap(), "7 * * * *");
        draft.cron_preset = 5;
        assert_eq!(draft.effective_cron().unwrap(), "*/20 * * * *");
        draft.cron_preset = 6;
        draft.cron = " 0 9 1,15 * * ".into();
        assert_eq!(draft.effective_cron().unwrap(), "0 9 1,15 * *");
        draft.cron_preset = 0;
        draft.cron_time = "25:00".into();
        assert!(draft.effective_cron().is_err());
        draft.cron_time = "9".into();
        assert!(draft.effective_cron().is_err());
    }
    #[test]
    fn schedule_modes_use_web_values_on_disk() {
        for (stored, label, changed) in [
            ("plan", "规划", "确认"),
            ("confirm", "确认", "编辑"),
            ("edit", "编辑", "完全"),
            ("full", "完全", "规划"),
        ] {
            assert_eq!(crate::management::schedule_mode_label(stored), label);
            let draft = ScheduleDraft {
                target: ScheduleEditorTarget::Edit("s1".into()),
                name: "任务".into(),
                cwd: "F:/demo".into(),
                cron: "* * * * *".into(),
                cron_preset: 6,
                cron_time: "09:00".into(),
                cron_weekday: "1".into(),
                cron_month_day: "1".into(),
                cron_every_n: "15".into(),
                cron_minute: "0".into(),
                prompt: "hi".into(),
                model: String::new(),
                thinking: String::new(),
                mode: label.into(),
                attachments: Vec::new(),
                enabled: true,
            };
            let task = crate::management::ScheduleTask {
                id: "s1".into(),
                mode: stored.into(),
                ..Default::default()
            };
            let saved = schedule_task_from_draft(&draft, Some(&task), "* * * * *");
            assert_eq!(saved.mode, stored);
            let mut changed_draft = draft;
            changed_draft.mode = changed.into();
            let saved = schedule_task_from_draft(&changed_draft, Some(&task), "* * * * *");
            assert_eq!(crate::management::schedule_mode_label(&saved.mode), changed);
        }
    }

    #[test]
    fn schedule_suggestion_fills_only_blank_fields() {
        let parsed = parse_schedule_suggestion(
            "```json\n{\"name\":\"每日清理\",\"time\":\"8:5\",\"prompt\":\"清理缓存\"}\n```",
        )
        .unwrap();
        assert_eq!(parsed.name, "每日清理");
        assert_eq!(normalize_hhmm(&parsed.time).as_deref(), Some("08:05"));
        let mut draft = ScheduleDraft {
            target: ScheduleEditorTarget::New,
            name: "保留标题".into(),
            cwd: "F:/demo".into(),
            cron: "0 9 * * *".into(),
            cron_preset: 0,
            cron_time: String::new(),
            cron_weekday: "1".into(),
            cron_month_day: "1".into(),
            cron_every_n: "15".into(),
            cron_minute: "0".into(),
            prompt: String::new(),
            model: String::new(),
            thinking: String::new(),
            mode: "编辑".into(),
            attachments: Vec::new(),
            enabled: true,
        };
        apply_schedule_suggestion(&mut draft, &parsed);
        assert_eq!(draft.name, "保留标题");
        assert_eq!(draft.cron_time, "08:05");
        assert_eq!(draft.prompt, "清理缓存");
        let mut filled = draft.clone();
        filled.cron_time = "10:30".into();
        apply_schedule_suggestion(&mut filled, &parsed);
        assert_eq!(filled.cron_time, "10:30");
        assert_eq!(filled.prompt, "清理缓存");
        assert!(parse_schedule_suggestion("优化后的提示词").is_none());
    }

    fn dialog_test_host() -> &'static tempfile::TempDir {
        static HOST: OnceLock<tempfile::TempDir> = OnceLock::new();
        let temp = HOST.get_or_init(|| tempfile::tempdir().unwrap());
        let dirs = omp_core::host::AppDirs::new(
            "sidebar-dialog-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        temp
    }

    fn open_dialog_test_window(
        cx: &mut my_gpui_kit::TestAppContext,
    ) -> (
        tempfile::TempDir,
        my_gpui_kit::Entity<crate::settings::state::SettingsState>,
        my_gpui_kit::Entity<SidebarView>,
        my_gpui_kit::AnyWindowHandle,
    ) {
        dialog_test_host();
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "sidebar-dialog-window",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        // 测试窗口不走桌面会话过滤：并发测试的 actor 线程会写入 desktop_sessions 基线，
        // 默认开启的过滤会把测试注入的会话滤掉。
        let mut projects_state = omp_core::sidebar_state::ProjectsState::default();
        projects_state.only_desktop_sessions = false;
        projects_state.save(&dirs).unwrap();
        cx.update(|app| my_gpui_kit::init(app));
        let settings_cell = Rc::new(std::cell::RefCell::new(None));
        let sidebar_cell = Rc::new(std::cell::RefCell::new(None));
        let window: my_gpui_kit::AnyWindowHandle = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(760.0), my_gpui_kit::px(800.0)),
                |window, cx| {
                    let status = crate::StatusSnapshot {
                        app_version: "test".into(),
                        omp_version: "test".into(),
                        omp_executable: None,
                        install_state: crate::InstallState::Missing,
                        omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
                        omp_recommended_version: None,
                        omp_minimum_version: None,
                        data_dir: dirs.data_dir().to_path_buf(),
                        log_dir: dirs.log_dir().to_path_buf(),
                        architecture: "x86_64",
                        runtime_arch: "x86_64",
                        runtime_error: None,
                    };
                    let workbench = cx.new(|_| Workbench::new(dirs, status.clone()));
                    let settings_dirs = workbench.read(cx).dirs.clone();
                    let settings = cx
                        .new(|_| crate::settings::state::SettingsState::new(settings_dirs, status));
                    let sidebar = cx.new(|cx| SidebarView::new(workbench, settings.clone(), cx));
                    *settings_cell.borrow_mut() = Some(settings);
                    *sidebar_cell.borrow_mut() = Some(sidebar.clone());
                    my_gpui_kit::component::Root::new(sidebar, window, cx)
                },
            )
            .into();
        let settings = settings_cell.borrow().as_ref().unwrap().clone();
        let sidebar = sidebar_cell.borrow().as_ref().unwrap().clone();
        (temp, settings, sidebar, window)
    }

    fn assert_dialog_centered(
        window: &Window,
        id: &'static str,
        dialog: my_gpui_kit::Bounds<my_gpui_kit::Pixels>,
    ) {
        let viewport = window.viewport_size();
        assert!(
            (dialog.origin.x + dialog.size.width / 2.0 - viewport.width / 2.0).abs()
                < my_gpui_kit::px(2.0),
            "{id} must be horizontally centered: {dialog:?} / {viewport:?}"
        );
        assert!(
            (dialog.origin.y + dialog.size.height / 2.0 - viewport.height / 2.0).abs()
                < my_gpui_kit::px(2.0),
            "{id} must be vertically centered: {dialog:?} / {viewport:?}"
        );
    }

    fn assert_dialog_in_viewport(window: &mut Window, id: &'static str) {
        let viewport = window.viewport_size();
        let dialog = window.find(id).bounds();
        assert!(
            dialog.origin.x >= my_gpui_kit::px(0.0)
                && dialog.origin.y >= my_gpui_kit::px(0.0)
                && dialog.origin.x + dialog.size.width <= viewport.width
                && dialog.origin.y + dialog.size.height <= viewport.height,
            "{id} must stay inside the viewport: {dialog:?} / {viewport:?}"
        );
        assert_dialog_centered(window, id, dialog);
    }

    #[my_gpui_kit::test]
    fn usage_ring_is_centered_and_hover_shows_model_breakdown(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{Modifiers, VisualTestContext};

        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let today = local_today();
        sidebar.update(cx, |sidebar, cx| {
            sidebar.usage = Some(omp_core::usage::UsageStats {
                buckets: vec![
                    omp_core::usage::UsageBucket {
                        date: today.clone(),
                        model: "vendor/deepseek-v4.1-flash".into(),
                        provider: "auto".into(),
                        total: 80,
                        input: 40,
                        output: 40,
                        ..Default::default()
                    },
                    omp_core::usage::UsageBucket {
                        date: today,
                        model: "glm-5.4".into(),
                        provider: "custom".into(),
                        total: 60,
                        input: 30,
                        output: 30,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            });
            sidebar.usage_open = true;
            sidebar.usage_theme = UsageTheme::Classic;
            sidebar.usage_error = None;
            sidebar.usage_loading = false;
            cx.notify();
        });
        cx.run_until_parked();
        let mut visual = VisualTestContext::from_window(window, cx);
        let ring_bounds = visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            let ring_bounds = window.find("usage-ring").bounds();
            assert_eq!(
                ring_bounds.size,
                my_gpui_kit::size(my_gpui_kit::px(56.0), my_gpui_kit::px(56.0))
            );
            ring_bounds
        });
        visual.simulate_mouse_move(ring_bounds.center(), None, Modifiers::default());
        cx.executor().advance_clock(std::time::Duration::from_millis(600));
        cx.run_until_parked();
        cx.executor().advance_clock(std::time::Duration::from_millis(700));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            assert!(window.try_find("usage-ring-tip-panel").is_some());
            assert!(window.try_find("usage-ring-tip-row-0").is_some());
            assert!(window.try_find("usage-ring-tip-row-1").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn sidebar_awaiting_marker_exposes_label_and_opens_session(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            let sessions = {
                let workbench = sidebar.workbench.clone();
                workbench.update(cx, |workbench, _| {
                    workbench.sessions.push(omp_core::catalog::SessionMeta {
                        id: "await-session".into(),
                        title: "等待确认".into(),
                        cwd: "F:/proj".into(),
                        ..Default::default()
                    });
                    workbench.approvals.push(crate::session_actor::PendingApproval {
                        task_id: "await-session".into(),
                        request: serde_json::json!({"id": "ask-session", "method": "ask"}),
                        received_at_ms: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_millis() as i64,
                    });
                });
                sidebar.workbench.read(cx).sessions.clone()
            };
            seed_sidebar_sessions(sidebar, sessions, cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("awaiting-badge-await-session").is_some());
            assert!(window.try_find("awaiting-stripe-await-session").is_some());
            assert!(window.try_find("open-await-session").is_some());
            window.click("open-await-session", cx);
        })
        .unwrap();
        let active = cx.update(|cx| sidebar.read(cx).workbench.read(cx).active_id.clone());
        assert_eq!(active.as_deref(), Some("await-session"));
    }

    #[my_gpui_kit::test]
    fn sidebar_awaiting_marker_is_static_when_motion_disabled(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        assert!(!cx.update(|cx| my_gpui_kit::motion_enabled(cx)));
        let color: my_gpui_kit::Hsla = gpui::rgb(0xffaa00).into();
        let element = cx.update(|cx| awaiting_marker("static-session".into(), color, cx));
        let _ = element;
        cx.update(|cx| cx.set_reduce_motion(false));
    }

    #[my_gpui_kit::test]
    fn sidebar_settings_help_stats_and_files_use_centered_dialogs(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        for (panel, id) in [
            (Panel::Help, "sidebar-help-dialog"),
            (Panel::Worktree("F:/demo".into()), "sidebar-worktree-dialog"),
        ] {
            sidebar.update(cx, |sidebar, cx| sidebar.open_panel(panel, cx));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
                window.render_frame(cx);
                assert!(window.try_find(id).is_some(), "{id} did not render");
                assert!(window.try_find("sidebar-panel").is_none());
                assert_dialog_in_viewport(window, id);
                assert_dialog_centered(window, id, window.find(id).bounds());
            })
            .unwrap();
        }
    }

    #[my_gpui_kit::test]
    fn sidebar_project_stats_action_opens_workbench_stats_for_project(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, _window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| sidebar.project_action("F:/demo", "stats", cx));
        let workbench = cx.update(|cx| sidebar.read(cx).workbench.clone());
        let (open, project) = workbench.update(cx, |workbench, _| {
            (workbench.stats_open, workbench.stats_project.clone())
        });
        assert!(open, "右键「会话统计」打开统计弹窗");
        assert_eq!(project.as_deref(), Some("F:/demo"));
    }

    #[my_gpui_kit::test]
    fn sidebar_prompt_reuses_real_local_prompt_settings(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, settings, sidebar, window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::OpenPanel(Panel::Prompt("F:/demo".into())), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-prompt-dialog").is_some());
            assert!(window.try_find("settings-search-input").is_some());
            assert!(window.try_find("prompts-panel").is_some());
            assert!(window.try_find("prompt-add").is_some());
            assert_dialog_in_viewport(window, "sidebar-prompt-dialog");
        })
        .unwrap();
        let (domain, page, workspace) = cx.update(|cx| {
            let settings = settings.read(cx);
            (
                settings.domain.clone(),
                settings.page.clone(),
                settings.current_workspace.clone(),
            )
        });
        assert_eq!(domain, "model");
        assert_eq!(page, "model.prompts");
        assert_eq!(workspace, "F:/demo");
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("prompts-panel").is_some());
            assert!(window.try_find("prompt-add").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn schedule_cards_are_equal_size_three_per_row(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let dirs = cx.update(|cx| sidebar.read(cx).workbench.read(cx).dirs.clone());
        sidebar.update(cx, |sidebar, _| {
            sidebar.model.state.projects.insert(
                "F:/long-project".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/long-project".into(),
                    name: Some("一个特别特别长的项目名称用于验证不挤压下次执行时间".into()),
                    ..Default::default()
                },
            );
        });
        for (id, name, prompt) in [
            ("a", "短名", "短提示"),
            (
                "b",
                "一个很长很长的定时任务名称用来测试截断",
                "这是一段很长很长的提示词，用来测试卡片在两行内截断时不会把卡片撑高，也不会让同排其他卡片变矮。这是一段很长很长的提示词，用来测试卡片在两行内截断时不会把卡片撑高，也不会让同排其他卡片变矮。",
            ),
            ("c", "每周重启", "调用 skill"),
            ("d", "第四张", "跨行卡片"),
        ] {
            crate::management::upsert_schedule(
                &dirs,
                crate::management::ScheduleTask {
                    id: id.into(),
                    name: name.into(),
                    cwd: if id == "d" { "F:/long-project" } else { "F:/demo" }.into(),
                    cron: "0 9 * * *".into(),
                    prompt: prompt.into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        sidebar.update(cx, |sidebar, cx| sidebar.open_panel(Panel::Schedules, cx));
        cx.run_until_parked();
        let loaded = cx.update(|cx| {
            sidebar
                .read(cx)
                .management
                .schedules
                .as_ref()
                .map(|state| state.tasks.len())
        });
        assert_eq!(loaded, Some(4));
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-schedules-dialog").is_some());
            let a = window.find("schedule-card-a").bounds();
            let b = window.find("schedule-card-b").bounds();
            let c = window.find("schedule-card-c").bounds();
            let d = window.find("schedule-card-d").bounds();
            assert_eq!(a.origin.y, b.origin.y);
            assert_eq!(b.origin.y, c.origin.y);
            let width_diff = |x: gpui::Pixels, y: gpui::Pixels| (f32::from(x) - f32::from(y)).abs();
            assert!(width_diff(a.size.width, b.size.width) <= 1.0);
            assert!(width_diff(b.size.width, c.size.width) <= 1.0);
            assert!(width_diff(d.size.width, a.size.width) <= 1.0);
            assert_eq!(a.size.height, b.size.height);
            assert_eq!(b.size.height, c.size.height);
            assert_eq!(d.size.height, a.size.height);
            assert!(d.origin.y > a.origin.y);
            let new_schedule = window.find("new-schedule").bounds();
            assert!(window.try_find("check-due").is_none());
            assert!(new_schedule.origin.y < a.origin.y);
            assert!(f32::from(a.size.height) <= 160.0);
            let meta_a = window.find("schedule-meta-a").bounds();
            let meta_b = window.find("schedule-meta-b").bounds();
            let meta_c = window.find("schedule-meta-c").bounds();
            assert_eq!(meta_a.origin.y, meta_b.origin.y);
            assert_eq!(meta_b.origin.y, meta_c.origin.y);
            assert_eq!(meta_a.size.height, meta_b.size.height);
            assert!(meta_a.origin.y + meta_a.size.height <= a.origin.y + a.size.height);
            for (task_id, card) in [("a", a), ("b", b), ("c", c), ("d", d)] {
                let next = window.find(format!("schedule-next-{task_id}")).bounds();
                let label = window.find(format!("schedule-next-label-{task_id}")).bounds();
                let project = window.find(format!("schedule-project-{task_id}")).bounds();
                assert!(next.origin.x >= card.origin.x);
                assert!(next.origin.x + next.size.width <= card.origin.x + card.size.width);
                assert!(label.origin.x >= next.origin.x);
                assert!(label.size.width > gpui::px(0.0));
                assert!(label.origin.x + label.size.width <= project.origin.x);
                assert!(project.origin.x + project.size.width <= next.origin.x + next.size.width);
                assert!(f32::from(project.size.width) <= f32::from(next.size.width) * 0.4 + 1.0);
            }
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn schedule_editor_puts_optimize_under_prompt_and_uses_session_model_menus(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let dirs = cx.update(|cx| sidebar.read(cx).workbench.read(cx).dirs.clone());
        crate::management::save_schedules(
            &dirs,
            &crate::management::SchedulesState {
                tasks: vec![crate::management::ScheduleTask {
                    id: "a".into(),
                    name: "每周清理".into(),
                    cwd: "F:/demo".into(),
                    cron: "0 4 * * 0".into(),
                    prompt: "清理缓存".into(),
                    enabled: true,
                    ..Default::default()
                }],
                runs: Vec::new(),
                idle_tasks: Vec::new(),
            },
        )
        .unwrap();
        sidebar.update(cx, |sidebar, cx| sidebar.open_panel(Panel::Schedules, cx));
        cx.run_until_parked();
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::EditSchedule("a".into()), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-schedules-dialog").is_some());
            assert!(window.try_find("check-due").is_none());
            assert!(window.try_find("new-schedule").is_none());
            assert!(window.try_find("schedule-model-provider-select").is_none());
            assert!(window.try_find("schedule-thinking-select-trigger").is_some());
            window.click("schedule-project-select-trigger", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(
                window.try_find("schedule-project-select-menu").is_some(),
                "project dropdown menu must open"
            );
            assert!(
                window
                    .try_find("schedule-project-select-menu-search")
                    .is_some(),
                "project dropdown search must render"
            );
            let project_search = window.find("schedule-project-select-menu-search").bounds();
            let project_list = window.find("schedule-project-select-list").bounds();
            assert!(project_search.bottom() <= project_list.top());
            assert!(f32::from(project_list.size.height) <= 400.0);
            window.press("escape", cx);
            window.render_frame(cx);
            let optimize = window.find("optimize-schedule-prompt").bounds();
            let cancel = window.find("cancel-schedule").bounds();
            let save = window.find("save-schedule").bounds();
            assert!(cancel.origin.x < save.origin.x);
            let preset = window.find("schedule-cron-preset-group").bounds();
            assert!(f32::from(preset.size.height) <= 40.0);
            let model = window.find("schedule-model-select-trigger").bounds();
            assert!(
                model.size.width > gpui::px(300.0),
                "model select too narrow: {model:?}"
            );
            assert!(
                optimize.origin.y < model.origin.y,
                "optimize button must stay under the prompt field, above the model row"
            );
            assert!(optimize.origin.y > preset.origin.y);
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn schedule_history_renders_run_cards_without_list_actions(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let dirs = cx.update(|cx| sidebar.read(cx).workbench.read(cx).dirs.clone());
        crate::management::save_schedules(
            &dirs,
            &crate::management::SchedulesState {
                tasks: vec![crate::management::ScheduleTask {
                    id: "a".into(),
                    name: "每周清理".into(),
                    cwd: "F:/demo".into(),
                    cron: "0 4 * * 0".into(),
                    prompt: "清理缓存".into(),
                    enabled: true,
                    ..Default::default()
                }],
                runs: vec![
                    crate::management::ScheduleRunRecord {
                        id: "run-1".into(),
                        schedule_id: "a".into(),
                        session_id: "session-1".into(),
                        trigger: crate::management::ScheduleTrigger::Manual,
                        started_at: 1_700_000_000_000,
                        ended_at: 1_700_000_022_000,
                        status: crate::management::ScheduleRunStatus::Succeeded,
                        error: String::new(),
                    },
                    crate::management::ScheduleRunRecord {
                        id: "run-2".into(),
                        schedule_id: "a".into(),
                        session_id: String::new(),
                        trigger: crate::management::ScheduleTrigger::Cron,
                        started_at: 1_700_000_100_000,
                        ended_at: 1_700_000_101_000,
                        status: crate::management::ScheduleRunStatus::Failed,
                        error: "启动失败".into(),
                    },
                ],
                idle_tasks: Vec::new(),
            },
        )
        .unwrap();
        sidebar.update(cx, |sidebar, cx| sidebar.open_panel(Panel::Schedules, cx));
        cx.run_until_parked();
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::OpenScheduleHistory("a".into()), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-schedules-dialog").is_some());
            assert!(window.try_find("check-due").is_none());
            assert!(window.try_find("new-schedule").is_none());
            assert!(window.try_find("optimize-schedule-prompt").is_none());
            assert!(window.try_find("schedule-history-run").is_some());
            assert!(window.try_find("schedule-history-back").is_some());
            let run_1 = window.find("schedule-run-run-1").bounds();
            let run_2 = window.find("schedule-run-run-2").bounds();
            assert!(run_2.origin.y < run_1.origin.y);
            assert!(window.try_find("schedule-open-session-run-1").is_some());
            assert!(window.try_find("schedule-open-session-run-2").is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn idle_tasks_tab_lists_paginates_and_shows_state_actions(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let dirs = cx.update(|cx| sidebar.read(cx).workbench.read(cx).dirs.clone());
        let mut state = crate::management::SchedulesState::default();
        for index in 0..12u64 {
            let status = match index {
                0 => crate::management::IdleTaskStatus::Succeeded,
                1 => crate::management::IdleTaskStatus::Failed,
                2 => crate::management::IdleTaskStatus::Running,
                _ => crate::management::IdleTaskStatus::Pending,
            };
            state.idle_tasks.push(crate::management::IdleTask {
                id: format!("idle-{index:02}"),
                name: format!("任务 {index}"),
                cwd: "F:/demo".into(),
                prompt: format!("执行 {index}"),
                created_at: 1_700_000_000_000 + (index as i64) * 1000,
                status,
                session_id: if index < 2 {
                    format!("sess-{index}")
                } else {
                    String::new()
                },
                ..Default::default()
            });
        }
        state.idle_tasks.push(crate::management::IdleTask {
            id: "idle-archived".into(),
            name: "已归档".into(),
            cwd: "F:/demo".into(),
            prompt: "旧任务".into(),
            created_at: 1_700_000_000_000,
            archived: true,
            status: crate::management::IdleTaskStatus::Succeeded,
            ..Default::default()
        });
        crate::management::save_schedules(&dirs, &state).unwrap();
        sidebar.update(cx, |sidebar, cx| sidebar.open_panel(Panel::Schedules, cx));
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| sidebar.read(cx).workbench.read(cx).idle_badges),
            (9, 2)
        );
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::TaskTab(TaskTab::Idle), cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-schedules-dialog").is_some());
            assert!(window.try_find("idle-task-idle-00").is_some());
            assert!(window.try_find("idle-task-idle-09").is_some());
            assert!(window.try_find("idle-task-idle-10").is_none());
            assert!(window.try_find("idle-task-idle-archived").is_none());
            assert!(window.try_find("idle-run-idle-00").is_none());
            assert!(window.try_find("idle-continue-idle-00").is_some());
            assert!(window.try_find("idle-result-idle-00").is_some());
            assert!(window.try_find("idle-run-idle-01").is_some());
            assert!(window.try_find("idle-run-idle-02").is_none());
            assert!(window.try_find("idle-archive-idle-02").is_none());
            // idle-00 操作列最宽（继续对话/查看结果/删除/归档），不得撑出所在行。
            let row = window.find("idle-task-idle-00").bounds();
            assert!(window.find("idle-archive-idle-00").bounds().right() <= row.right());
            assert!(window.try_find("idle-pagination").is_some());
            window.click("idle-pagination-next", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-task-idle-10").is_some());
            assert!(window.try_find("idle-task-idle-00").is_none());
        })
        .unwrap();
        // 开关开=有效：idle-10 未闲置（开关开），点一下变关，落盘 paused=true。
        cx.update_window(window, |_, window, cx| window.click("idle-paused-idle-10", cx))
            .unwrap();
        cx.run_until_parked();
        assert!(
            crate::management::load_schedules(&dirs)
                .unwrap()
                .idle_tasks
                .iter()
                .find(|task| task.id == "idle-10")
                .is_some_and(|task| task.paused)
        );
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::OpenIdleHistory, cx);
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("idle-task-idle-archived").is_some());
            assert!(window.try_find("idle-task-idle-00").is_none());
            assert!(window.try_find("idle-run-idle-archived").is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn recycle_panel_filters_by_kind_and_project(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms();
        sidebar.update(cx, |sidebar, cx| {
            for (path, name, archived_at) in [
                ("F:/alpha", "Alpha", None),
                ("F:/beta", "Beta", None),
                ("F:/gamma", "Gamma", Some(now)),
            ] {
                sidebar.model.state.projects.insert(
                    path.into(),
                    omp_core::sidebar_state::ProjectMeta {
                        path: path.into(),
                        name: Some(name.into()),
                        archived_at,
                        ..Default::default()
                    },
                );
            }
            sidebar.model.state.archived_sessions = vec![
                omp_core::sidebar_state::ArchivedSession {
                    id: "alpha-1".into(),
                    title: "修复登录 Bug".into(),
                    cwd: "F:/alpha".into(),
                    file: String::new(),
                    archived_at: now,
                },
                omp_core::sidebar_state::ArchivedSession {
                    id: "beta-2".into(),
                    title: "写文档".into(),
                    cwd: "F:/beta".into(),
                    file: String::new(),
                    archived_at: now,
                },
            ];
            sidebar.open_panel(Panel::Recycle, cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-recycle-dialog").is_some());
            assert!(window.try_find("restore-alpha-1").is_some());
            assert!(window.try_find("restore-beta-2").is_some());
            assert!(window.try_find("restore-project-F:/gamma").is_some());
            let panel = window.find("recycle-panel").bounds();
            assert!(panel.size.width <= my_gpui_kit::px(720.0));
            assert!(panel.size.height <= my_gpui_kit::px(500.0));
        })
        .unwrap();

        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::RecycleKind(RecycleKind::Projects), cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("restore-project-F:/gamma").is_some());
            assert!(window.try_find("restore-alpha-1").is_none());
            assert!(window.try_find("restore-beta-2").is_none());
        })
        .unwrap();

        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_event(SidebarEvent::RecycleKind(RecycleKind::Sessions), cx);
            sidebar.on_event(SidebarEvent::RecycleProject(Some("F:/alpha".into())), cx);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("restore-alpha-1").is_some());
            assert!(window.try_find("restore-beta-2").is_none());
            assert!(window.try_find("restore-project-F:/gamma").is_none());
        })
        .unwrap();
    }

    #[test]
    fn collapsed_preview_keeps_all_active_when_over_six() {
        let tasks: Vec<omp_core::catalog::SessionMeta> = (0..8)
            .map(|index| omp_core::catalog::SessionMeta {
                id: format!("s{index}"),
                ..Default::default()
            })
            .collect();
        let active = [true, true, true, true, true, true, true, false];
        let shown = preview_tasks(&tasks, &active, false, false);
        assert_eq!(shown.len(), 7);
        assert!(shown.iter().all(|task| task.id != "s7"));
        // 一个停止运行：回到最新 6 条
        let active = [true, true, true, true, true, true, false, false];
        assert_eq!(preview_tasks(&tasks, &active, false, false).len(), 6);
        // 展开后全量
        assert_eq!(preview_tasks(&tasks, &active, true, false).len(), 8);
    }

    #[test]
    fn management_status_and_time_are_readable() {
        assert_eq!(
            schedule_status(crate::management::ScheduleRunStatus::Failed),
            "失败"
        );
        assert_eq!(format_time(0), "从未");
        assert_eq!(flow_kind(crate::management::FlowKind::Workflow), "工作流");
        assert_eq!(flow_scope(crate::management::FlowScope::Project), "项目");
    }

    fn seed_sidebar_sessions(
        sidebar: &mut SidebarView,
        mut sessions: Vec<omp_core::catalog::SessionMeta>,
        cx: &mut Context<SidebarView>,
    ) {
        // 并行全量测试时，Workbench 的 actor 线程可能在 SidebarView::new 之前写入桌面会话基线，
        // 令 desktop_filter_active 变真；种子会话必须标记为桌面自有，否则会被过滤掉。
        for session in &mut sessions {
            session.owned = true;
        }
        sidebar.model.state.projects.insert(
            "F:/proj".into(),
            omp_core::sidebar_state::ProjectMeta {
                path: "F:/proj".into(),
                ..Default::default()
            },
        );
        sidebar.model.sessions = sessions;
        sidebar.view = View::Project;
        cx.notify();
    }

    #[my_gpui_kit::test]
    fn session_rows_keep_columns_aligned_and_reserve_tail_slot(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![
                    omp_core::catalog::SessionMeta {
                        id: "a".into(),
                        title: "运行中的会话".into(),
                        cwd: "F:/proj".into(),
                        modified: now,
                        ..Default::default()
                    },
                    omp_core::catalog::SessionMeta {
                        id: "b".into(),
                        title: "普通会话".into(),
                        cwd: "F:/proj".into(),
                        modified: now - 1000.0,
                        ..Default::default()
                    },
                ],
                cx,
            );
            sidebar.workbench.update(cx, |workbench, _| {
                workbench.running.insert("a".into(), true);
                workbench.keep_alive.insert("a".into());
                workbench.alive.insert("a".into());
                workbench.alive.insert("b".into());
                workbench.active_id = Some("b".into());
            });
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let row_a = window.find("session-a").bounds();
            let row_b = window.find("session-b").bounds();
            assert!(
                (f32::from(row_a.size.height) - 28.0).abs() <= 1.0,
                "row a height {}",
                f32::from(row_a.size.height)
            );
            assert!(
                (f32::from(row_b.size.height) - 28.0).abs() <= 1.0,
                "row b height {}",
                f32::from(row_b.size.height)
            );
            let title_a = window.find("session-title-a").bounds();
            let title_b = window.find("session-title-b").bounds();
            assert!(
                (f32::from(title_a.origin.x) - f32::from(title_b.origin.x)).abs() <= 1.0,
                "titles start at different x: {title_a:?} / {title_b:?}"
            );
            assert!(title_a.origin.x > row_a.origin.x);
            let time_a = window.find("session-time-a").bounds();
            let time_b = window.find("session-time-b").bounds();
            let right = |b: my_gpui_kit::Bounds<my_gpui_kit::Pixels>| {
                f32::from(b.origin.x + b.size.width)
            };
            assert!(
                (right(time_a) - right(time_b)).abs() <= 1.0,
                "time right edges differ: {time_a:?} / {time_b:?}"
            );
            let tail_a = window.find("session-tail-a").bounds();
            let tail_b = window.find("session-tail-b").bounds();
            assert!((f32::from(tail_a.size.width) - 24.0).abs() <= 1.0);
            assert!((f32::from(tail_b.size.width) - 24.0).abs() <= 1.0);
            assert!(
                (f32::from(tail_a.origin.x) - f32::from(tail_b.origin.x)).abs() <= 1.0
            );
            assert!(window.try_find("session-stop-a").is_some());
            assert!(window.try_find("session-stop-b").is_none());
            assert!(window.try_find("session-close-a").is_none());
            assert!(window.try_find("session-close-b").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn session_close_button_clears_alive(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![omp_core::catalog::SessionMeta {
                    id: "b".into(),
                    title: "普通会话".into(),
                    cwd: "F:/proj".into(),
                    modified: now,
                    ..Default::default()
                }],
                cx,
            );
            sidebar.workbench.update(cx, |workbench, _| {
                workbench.alive.insert("b".into());
            });
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("session-close-b").is_some());
            window.click("session-close-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (alive, active, live) = cx.update(|cx| {
            let wb = sidebar.read(cx).workbench.read(cx);
            (
                wb.alive.contains("b"),
                wb.active_id.clone(),
                wb.is_session_live("b"),
            )
        });
        assert!(!alive, "会话关闭后仍标记存活");
        assert_eq!(active, None, "点关闭按钮不应加载该会话");
        assert!(!live, "点关闭按钮不应把该会话重新拉起");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find("session-close-b").is_none(),
                "关闭后仍渲染关闭按钮"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn running_stop_button_stops_without_opening_session(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![omp_core::catalog::SessionMeta {
                    id: "r".into(),
                    title: "运行中会话".into(),
                    cwd: "F:/proj".into(),
                    modified: now,
                    ..Default::default()
                }],
                cx,
            );
            sidebar.workbench.update(cx, |workbench, _| {
                workbench.running.insert("r".into(), true);
                workbench.alive.insert("r".into());
            });
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("session-stop-r").is_some());
            window.click("session-stop-r", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (active, running) = cx.update(|cx| {
            let wb = sidebar.read(cx).workbench.read(cx);
            (
                wb.active_id.clone(),
                wb.running.get("r").copied().unwrap_or(false),
            )
        });
        assert_eq!(active, None, "点停止按钮不应加载该会话");
        assert!(!running, "停止按钮应结束运行态");
    }

    #[my_gpui_kit::test]
    fn right_click_opens_context_menu_without_opening_session(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![omp_core::catalog::SessionMeta {
                    id: "b".into(),
                    title: "普通会话".into(),
                    cwd: "F:/proj".into(),
                    modified: now,
                    ..Default::default()
                }],
                cx,
            );
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            window.right_click("open-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (active, menu) = cx.update(|cx| {
            let sidebar = sidebar.read(cx);
            (
                sidebar.workbench.read(cx).active_id.clone(),
                sidebar.context_menu.clone(),
            )
        });
        assert_eq!(active, None, "右键会话行不应加载该会话");
        assert!(menu.is_some(), "右键应打开会话菜单");
    }

    #[my_gpui_kit::test]
    fn status_dot_states_follow_process_liveness(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, _window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            let mut transcript = omp_core::session_transcript::Transcript::default();
            transcript.messages.push(omp_core::session_transcript::TranscriptMessage {
                role: "assistant".into(),
                ..Default::default()
            });
            sidebar.workbench.update(cx, |workbench, _| {
                workbench.alive.insert("done-alive".into());
                workbench.transcripts.insert("done-alive".into(), transcript.clone());
                workbench.transcripts.insert("done-dead".into(), transcript);
                workbench.running.insert("busy".into(), true);
                workbench.run_state.transition(
                    "crashed",
                    omp_core::session_run_state::RunPhase::Crashed,
                    "崩了",
                    1,
                    now_ms(),
                );
            });
            assert_eq!(sidebar.run_state("done-alive", cx), SessionRunState::Done);
            assert_eq!(sidebar.run_state("done-dead", cx), SessionRunState::Stopped);
            assert_eq!(sidebar.run_state("busy", cx), SessionRunState::Running);
            assert_eq!(sidebar.run_state("crashed", cx), SessionRunState::Failed);
        });
    }

    #[my_gpui_kit::test]
    fn time_view_shows_project_name_under_title(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            sidebar.model.state.projects.insert(
                "F:/proj".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/proj".into(),
                    name: Some("我的项目".into()),
                    ..Default::default()
                },
            );
            sidebar.model.sessions = vec![omp_core::catalog::SessionMeta {
                id: "a".into(),
                title: "普通会话".into(),
                cwd: "F:/proj".into(),
                modified: now,
                ..Default::default()
            }];
            sidebar.view = View::Time;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let row = window.find("session-a").bounds();
            let title = window.find("session-title-a").bounds();
            let project = window.find("session-project-a").bounds();
            assert_eq!(
                window.find("open-a").label(),
                Some("普通会话 · 我的项目")
            );
            assert!(
                f32::from(row.size.height) >= 40.0,
                "row height {}",
                f32::from(row.size.height)
            );
            assert!(
                f32::from(project.origin.y)
                    >= f32::from(title.origin.y) + f32::from(title.size.height) - 1.0,
                "project name should sit under title: {title:?} / {project:?}"
            );
            assert!(
                (f32::from(project.origin.x) - f32::from(title.origin.x)).abs() <= 1.0,
                "project name x differs from title x: {title:?} / {project:?}"
            );
        })
        .unwrap();

        sidebar.update(cx, |sidebar, cx| {
            sidebar.view = View::Project;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("session-project-a").is_none());
            assert_eq!(window.find("open-a").label(), Some("普通会话"));
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn tag_view_labels_untagged_and_aligns_left(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            sidebar.model.state.projects.insert(
                "F:/proj".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/proj".into(),
                    name: Some("我的项目".into()),
                    ..Default::default()
                },
            );
            sidebar.model.sessions = vec![omp_core::catalog::SessionMeta {
                id: "a".into(),
                title: "普通会话".into(),
                cwd: "F:/proj".into(),
                modified: now,
                ..Default::default()
            }];
            sidebar.view = View::Tag;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let header = window.find("tag-__untagged__");
            assert_eq!(header.label(), Some("无标签"));
            let header_bounds = header.bounds();
            let label_bounds = window.find("tag-label-__untagged__").bounds();
            assert!(
                f32::from(label_bounds.origin.x) - f32::from(header_bounds.origin.x) < 40.0,
                "tag header should be left aligned: {header_bounds:?} / {label_bounds:?}"
            );
            assert!(
                f32::from(header_bounds.size.width) >= 200.0,
                "tag header should span the sidebar: {header_bounds:?}"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn compact_context_menu_groups_and_dispatches_selection(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![omp_core::catalog::SessionMeta {
                    id: "b".into(),
                    title: "普通会话".into(),
                    cwd: "F:/proj".into(),
                    modified: now,
                    ..Default::default()
                }],
                cx,
            );
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            window.right_click("session-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("project-context-menu").is_some());
            let menu = window.find("project-context-menu").bounds();
            let viewport = window.viewport_size();
            assert!(
                (f32::from(menu.size.width) - 188.0).abs() <= 1.0,
                "menu width {}",
                f32::from(menu.size.width)
            );
            assert!(
                menu.origin.x >= px(0.0)
                    && menu.origin.y >= px(0.0)
                    && menu.origin.x + menu.size.width <= viewport.width
                    && menu.origin.y + menu.size.height <= viewport.height,
                "menu must stay inside the viewport: {menu:?} / {viewport:?}"
            );
            let row = window.find("project-context-menu-item-label").bounds();
            assert!(
                (f32::from(row.size.height) - 28.0).abs() <= 1.0,
                "menu row height {}",
                f32::from(row.size.height)
            );
            window.click("project-context-menu-item-label", cx);
            assert!(window.try_find("project-context-menu-submenu").is_some());
            window.click("project-context-menu-sub-label:0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("project-context-menu").is_none());
            assert!(window.try_find("project-context-menu-submenu").is_none());
        })
        .unwrap();
        assert_eq!(
            cx.update(|cx| sidebar.read(cx).model.state.session_labels.get("b").copied()),
            Some(LabelColor::Red)
        );
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.right_click("session-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("project-context-menu").is_some());
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find("project-context-menu").is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn session_row_click_opens_session(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            seed_sidebar_sessions(
                sidebar,
                vec![
                    omp_core::catalog::SessionMeta {
                        id: "a".into(),
                        title: "会话 A".into(),
                        cwd: "F:/proj".into(),
                        modified: now,
                        ..Default::default()
                    },
                    omp_core::catalog::SessionMeta {
                        id: "b".into(),
                        title: "会话 B".into(),
                        cwd: "F:/proj".into(),
                        modified: now - 1000.0,
                        ..Default::default()
                    },
                ],
                cx,
            );
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.click("open-b", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| sidebar.read(cx).workbench.read(cx).active_id.clone()),
            Some("b".to_string())
        );
    }

    /// 改名写回侧栏状态后，sync_sessions 必须把会话行与名称覆盖一起刷新。
    #[my_gpui_kit::test]
    fn sync_sessions_picks_up_renamed_session_title(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, _window) = open_dialog_test_window(cx);
        let workbench = cx.update(|cx| sidebar.read(cx).workbench.clone());
        cx.update(|cx| {
            workbench.update(cx, |wb, cx| {
                wb.sessions.push(omp_core::catalog::SessionMeta {
                    id: "s-rename".into(),
                    title: "新会话".into(),
                    cwd: "F:/proj".into(),
                    ..Default::default()
                });
                wb.rename("s-rename".into(), "排查子智能体".into(), cx);
            });
        });
        cx.update(|cx| sidebar.update(cx, |sidebar, cx| sidebar.sync_sessions(cx)));
        cx.update(|cx| {
            let sidebar = sidebar.read(cx);
            let row = sidebar
                .model
                .sessions
                .iter()
                .find(|session| session.id == "s-rename")
                .unwrap();
            assert_eq!(row.title, "排查子智能体");
            assert_eq!(
                sidebar.model.state.session_names.get("s-rename").map(String::as_str),
                Some("排查子智能体")
            );
        });
    }

    #[my_gpui_kit::test]
    fn projects_reorder_by_dragging(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        let now = now_ms() as f64;
        sidebar.update(cx, |sidebar, cx| {
            sidebar.model.state.projects.insert(
                "F:/alpha".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/alpha".into(),
                    ..Default::default()
                },
            );
            sidebar.model.state.projects.insert(
                "F:/beta".into(),
                omp_core::sidebar_state::ProjectMeta {
                    path: "F:/beta".into(),
                    ..Default::default()
                },
            );
            sidebar.model.sessions = vec![
                omp_core::catalog::SessionMeta {
                    id: "s1".into(),
                    title: "甲的会话".into(),
                    cwd: "F:/alpha".into(),
                    modified: now,
                    ..Default::default()
                },
                omp_core::catalog::SessionMeta {
                    id: "s2".into(),
                    title: "乙的会话".into(),
                    cwd: "F:/beta".into(),
                    modified: now - 1000.0,
                    ..Default::default()
                },
            ];
            sidebar.model.state.project_order = vec![
                "F:/hidden".into(),
                "F:/alpha".into(),
                "F:/beta".into(),
            ];
            sidebar.view = View::Project;
            cx.notify();
        });
        cx.run_until_parked();
        let before: Vec<String> = cx.update(|cx| {
            sidebar
                .read(cx)
                .model
                .groups()
                .into_iter()
                .map(|group| group.cwd)
                .collect()
        });
        assert_eq!(before, vec!["F:/alpha".to_string(), "F:/beta".to_string()]);
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let alpha = window.find("group-F:/alpha").bounds();
            let beta = window.find("group-F:/beta").bounds();
            // 整行可拖：从项目名区域起拖，不再要求精确命中 12px 的手柄图标。
            let from = my_gpui_kit::point(
                alpha.origin.x + alpha.size.width * 0.5,
                alpha.origin.y + alpha.size.height * 0.5,
            );
            let to = my_gpui_kit::point(
                beta.origin.x + beta.size.width * 0.5,
                beta.origin.y + beta.size.height * 0.5,
            );
            window.drag(from, to, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| sidebar.read(cx).model.state.project_order.clone()),
            vec![
                "F:/hidden".to_string(),
                "F:/beta".to_string(),
                "F:/alpha".to_string()
            ]
        );
    }

    #[my_gpui_kit::test]
    fn dragging_project_across_pinned_section_follows_target_section(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        let (_temp, _settings, sidebar, _window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            for path in ["F:/pinned", "F:/plain"] {
                sidebar.model.state.projects.insert(
                    path.into(),
                    omp_core::sidebar_state::ProjectMeta {
                        path: path.into(),
                        ..Default::default()
                    },
                );
            }
            sidebar.model.state.project_order =
                vec!["F:/pinned".into(), "F:/plain".into()];
            sidebar
                .model
                .state
                .pinned_projects
                .insert("F:/pinned".into(), true);
            sidebar.move_project("F:/plain".into(), "F:/pinned".into(), cx);
        });
        let order = cx.update(|cx| {
            let sidebar = sidebar.read(cx);
            (
                sidebar
                    .model
                    .groups()
                    .into_iter()
                    .map(|group| group.cwd)
                    .collect::<Vec<_>>(),
                sidebar.model.is_project_pinned("F:/plain"),
            )
        });
        assert_eq!(order.0, vec!["F:/plain".to_string(), "F:/pinned".to_string()]);
        assert!(order.1, "拖进置顶段后跟随目标段置顶");
    }

    #[my_gpui_kit::test]
    fn tag_projects_reorder_by_dragging_initializes_order(cx: &mut my_gpui_kit::TestAppContext) {
        let (_temp, _settings, sidebar, window) = open_dialog_test_window(cx);
        sidebar.update(cx, |sidebar, cx| {
            for path in ["F:/alpha", "F:/beta"] {
                sidebar.model.state.projects.insert(
                    path.into(),
                    omp_core::sidebar_state::ProjectMeta {
                        path: path.into(),
                        tags: Some(vec!["工作".into()]),
                        ..Default::default()
                    },
                );
            }
            sidebar.model.state.project_order = vec!["F:/alpha".into(), "F:/beta".into()];
            sidebar.view = View::Tag;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.render_frame(cx);
            let alpha = window.find("group-F:/alpha").bounds();
            let beta = window.find("group-F:/beta").bounds();
            let from = my_gpui_kit::point(
                alpha.origin.x + alpha.size.width * 0.5,
                alpha.origin.y + alpha.size.height * 0.5,
            );
            let to = my_gpui_kit::point(
                beta.origin.x + beta.size.width * 0.5,
                beta.origin.y + beta.size.height * 0.5,
            );
            window.drag(from, to, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| {
                sidebar
                    .read(cx)
                    .model
                    .state
                    .tag_project_order
                    .get("工作")
                    .cloned()
            }),
            Some(vec!["F:/beta".to_string(), "F:/alpha".to_string()])
        );
    }
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.management.editor_pending {
            self.management.editor_pending = false;
            self.ensure_schedule_editor(window, cx);
        }
        if let Some(cwd) = self.pending_project.take() {
            self.edit_project(cwd, window, cx);
        }
        if self.pending_usage
            || (self.usage_open && self.last_usage.elapsed() >= Duration::from_secs(30))
        {
            self.pending_usage = false;
            self.refresh_usage(window, cx);
        }
        let p = my_gpui_kit::palette(cx);
        let weak = Rc::new(cx.weak_entity());
        if let Some(target) = self.pending_pick.take() {
            let weak_for_pick = weak.clone();
            let target_for_pick = target.clone();
            let mut options = my_gpui_kit::ext::file_dialog::PickFolderOptions::new();
            options.prompt = Some(
                match &target {
                    PickTarget::RepathProject(_) => "选择新的项目目录",
                    PickTarget::ExtraDir(_) => "选择附加目录",
                }
                .into(),
            );
            if let PickTarget::RepathProject(cwd) = &target {
                let dir = std::path::PathBuf::from(cwd);
                if dir.is_dir() {
                    options.directory = Some(dir);
                }
            }
            my_gpui_kit::ext::file_dialog::pick_folder(
                window,
                cx,
                options,
                move |path, _, cx| {
                    if let my_gpui_kit::ext::FileDialogOutcome::Picked(path) = path {
                        weak_emit(
                            &weak_for_pick,
                            SidebarEvent::PickFolder(
                                target_for_pick.clone(),
                                path.to_string_lossy().into_owned(),
                            ),
                            cx,
                        );
                    }
                },
            );
        }
        let dialog_input: Entity<my_gpui_kit::component::input::TextareaState> = window
            .use_keyed_state("sidebar-dialog-input", cx, |window, cx| {
                my_gpui_kit::component::input::TextareaState::new(window, cx)
            });
        self.dialog_input = Some(dialog_input.clone());
        if self.pending_input_reset {
            dialog_input.update(cx, |input, cx| {
                input.set_value(
                    self.input_dialog
                        .as_ref()
                        .map(|dialog| dialog.value.clone())
                        .unwrap_or_default(),
                    window,
                    cx,
                )
            });
            self.pending_input_reset = false;
        }
        let mut root = div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(p.border_subtle)
            .id("sidebar-root")
            .bg(p.glass_bg)
            .on_key_down({
                let weak = weak.clone();
                move |event: &my_gpui_kit::KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        let weak = weak.clone();
                        if let Some(handle) = cx.active_window() {
                            let _ = cx.update_window(handle, |_, _, cx| {
                                if let Some(entity) = weak.upgrade() {
                                    entity.update(cx, |view, cx| {
                                        view.panel = Panel::None;
                                        view.confirm = None;
                                        view.input_dialog = None;
                                        view.batch = false;
                                        view.selected.clear();
                                        view.batch_scope = None;
                                        view.pending_pick = None;
                                        cx.notify();
                                    });
                                }
                            });
                        }
                    }
                }
            })
            .child(self.render_top(&weak, cx))
            .child(self.render_filters(&weak, cx))
            .child({
                let list = self.render_list(window, &weak, cx);
                // 滚动条覆盖层必须放在滚动区之外：挂在滚动容器内部时，绝对定位的
                // 滚动条会随内容一起被偏移，拖动时滑块方向相反。
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(my_gpui_kit::ext::SmoothScroll::new(
                        "sidebar-list-glide",
                        &self.list_scroll,
                        div()
                            .id("sidebar-list")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.list_scroll)
                            .pl(px(8.0))
                            .pr(px(12.0))
                            .py_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .children(list),
                    ))
                    .vertical_scrollbar(&self.list_scroll)
            });
        if self.batch && !matches!(self.view, View::Time) {
            root = root.child(self.render_batch(&weak, cx));
        }
        if self.usage_open {
            root = root.child(self.render_usage(&weak, cx));
        }
        root = root
            .child(self.render_footer(&weak, cx))
            .child(self.render_context_menu(&weak, cx))
            .child(self.render_panels(window, &weak, cx));
        root
    }
}
