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

#[path = "sidebar_view_impl_a.rs"]
mod impl_a;
#[path = "sidebar_view_events.rs"]
mod events;
#[path = "sidebar_view_schedule.rs"]
mod schedule;
#[path = "sidebar_view_helpers.rs"]
mod helpers;
#[path = "sidebar_view_helpers2.rs"]
mod helpers2;
#[path = "sidebar_view_helpers3.rs"]
mod helpers3;
#[path = "sidebar_view_render.rs"]
mod render;
#[path = "sidebar_view_usage_panels.rs"]
mod usage_panels;
#[path = "sidebar_view_panels.rs"]
mod panels;
#[path = "sidebar_view_schedule_views.rs"]
mod schedule_views;
#[path = "sidebar_view_drawer.rs"]
mod drawer;
#[cfg(test)]
#[path = "sidebar_view_tests.rs"]
mod tests;
use events::*;
pub(crate) use helpers::relative_time;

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
