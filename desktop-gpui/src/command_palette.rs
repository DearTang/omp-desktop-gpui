//! 全局命令面板（Ctrl+K）：全部、操作、任务、历史问题四个搜索域。
//!
//! 历史问题由 `omp_core::prompt_index` 在后台线程建索引，结果经 `cx.spawn` 回到界面。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use my_gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectUp};
use my_gpui_kit::component::input::{Input, InputEvent, InputState};
use my_gpui_kit::component::kbd::Kbd;
use my_gpui_kit::component::{Sizable as _, Size};
use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Global,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render,
    Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};
use omp_core::prompt_index::PromptEntry;

use crate::workbench::{UiEvent, Workbench};

const CONTEXT: &str = "CommandPalette";
const PLACEHOLDER: &str = "搜索操作、任务或历史问题";
const MAX_ROWS: usize = 50;
const PROMPT_LABEL_LIMIT: usize = 120;
const PROMPTS_REFRESH: Duration = Duration::from_secs(60);

struct PaletteKeys;
impl Global for PaletteKeys {}

fn bind_keys(cx: &mut App) {
    if cx.try_global::<PaletteKeys>().is_some() {
        return;
    }
    cx.set_global(PaletteKeys);
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("enter", Confirm { secondary: false }, Some(CONTEXT)),
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    Actions,
    Sessions,
    Prompts,
}

impl Scope {
    pub const ALL: [Self; 4] = [Self::All, Self::Actions, Self::Sessions, Self::Prompts];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Actions => "操作",
            Self::Sessions => "任务",
            Self::Prompts => "历史问题",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Actions => "actions",
            Self::Sessions => "sessions",
            Self::Prompts => "prompts",
        }
    }

    fn loads_prompts(self) -> bool {
        matches!(self, Self::All | Self::Prompts)
    }
}

#[derive(Clone)]
enum RowAction {
    Emit(UiEvent),
    OpenSession(String),
    JumpPrompt { session_id: String, timestamp: i64 },
}

struct PaletteRow {
    id: SharedString,
    group: &'static str,
    icon: &'static str,
    label: SharedString,
    description: Option<SharedString>,
    shortcut: Option<&'static str>,
    action: RowAction,
}

pub struct CommandPalette {
    workbench: Entity<Workbench>,
    input: Entity<InputState>,
    scope: Scope,
    selected: usize,
    scroll: ScrollHandle,
    prompts: Vec<PromptEntry>,
    prompts_loading: bool,
    last_request: Option<Instant>,
    /// `projects.json` 缓存：外层 `None` 表示尚未读取，`Some(None)` 表示上次读取失败。
    /// 面板打开或项目列表变更事件到来时置空失效，避免每帧读盘。
    projects_cache: Option<Option<omp_core::sidebar_state::ProjectsState>>,
    _sub: Subscription,
    _input_sub: Subscription,
}

impl CommandPalette {
    pub fn new(workbench: Entity<Workbench>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_keys(cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            input.set_placeholder(PLACEHOLDER, window, cx)
        });
        let input_sub = cx.subscribe_in(
            &input,
            window,
            |this, _: &Entity<InputState>, event: &InputEvent, _: &mut Window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.selected = 0;
                    this.scroll.scroll_to_item(0);
                    cx.notify();
                }
            },
        );
        let sub = cx.subscribe_in(
            &workbench,
            window,
            |this, _, event: &UiEvent, window, cx| {
                match event {
                    UiEvent::OpenCommandPalette => {
                        cx.defer_in(window, |this, window, cx| this.open(window, cx));
                    }
                    UiEvent::ReloadSidebarProjects
                    | UiEvent::SelectProject(_)
                    | UiEvent::CreateProject
                    | UiEvent::OpenRemoteProject => {
                        this.projects_cache = None;
                        if this.workbench.read(cx).palette_open {
                            cx.notify();
                        }
                    }
                    _ => {}
                }
            },
        );
        Self {
            workbench,
            input,
            scope: Scope::All,
            selected: 0,
            scroll: ScrollHandle::new(),
            prompts: Vec::new(),
            prompts_loading: false,
            last_request: None,
            projects_cache: None,
            _sub: sub,
            _input_sub: input_sub,
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scope = Scope::All;
        self.selected = 0;
        self.last_request = None;
        self.projects_cache = None;
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.scroll.scroll_to_item(0);
        self.workbench.update(cx, |wb, cx| {
            wb.palette_open = true;
            cx.notify();
        });
        let focus = self.input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.ensure_prompts(cx);
        cx.notify();
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workbench
            .update(cx, |wb, cx| wb.close_command_palette(window, cx));
    }

    /// 历史问题在打开面板或切到全部/历史问题域时按需拉取，失败不记时间戳以便重试。
    fn ensure_prompts(&mut self, cx: &mut Context<Self>) {
        if !self.scope.loads_prompts() || self.prompts_loading {
            return;
        }
        let stale = self
            .last_request
            .is_none_or(|at| at.elapsed() > PROMPTS_REFRESH);
        if !stale {
            return;
        }
        let dirs = self.workbench.read(cx).dirs.clone();
        self.prompts_loading = true;
        cx.notify();
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                omp_core::prompt_index::list_prompts(&dirs)
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            if let Some(entity) = weak.upgrade() {
                let _ = entity.update(cx, |this, cx| {
                    this.prompts_loading = false;
                    match result {
                        Ok(prompts) => {
                            this.prompts = prompts;
                            this.last_request = Some(Instant::now());
                        }
                        Err(error) => {
                            my_gpui_kit::services::toast(
                                cx,
                                format!("读取历史问题失败：{error}"),
                                my_gpui_kit::ToastOptions {
                                    kind: Some(my_gpui_kit::FeedbackKind::Error),
                                    ..Default::default()
                                },
                            );
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn actions(
        &self,
    ) -> Vec<(
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        UiEvent,
    )> {
        vec![
            (
                "new-session",
                "Plus",
                "新建任务",
                "Ctrl+N",
                UiEvent::NewSession,
            ),
            (
                "pick-project",
                "FolderOpened",
                "选择工作区",
                "",
                UiEvent::PickProject,
            ),
            ("agents", "Robot", "Agent 管理", "", UiEvent::OpenAgents),
            ("models", "Cpu", "模型设置", "", UiEvent::ManageModels),
            ("usage", "DataLine", "用量统计", "", UiEvent::OpenUsage),
            (
                "terminal",
                "Terminal",
                "终端",
                "",
                UiEvent::ToggleTerminalDock,
            ),
            ("settings", "Setting", "设置", "", UiEvent::OpenSettings),
            (
                "restore-session",
                "Aim",
                "恢复上次中断",
                "",
                UiEvent::RestoreSession,
            ),
            (
                "jobs",
                "Collection",
                "后台任务 / 服务",
                "",
                UiEvent::OpenJobs,
            ),
            (
                "export-html",
                "Document",
                "导出会话 HTML",
                "",
                UiEvent::ExportSessionHtml,
            ),
        ]
    }

    fn rows(&mut self, cx: &Context<Self>) -> Vec<PaletteRow> {
        if self.projects_cache.is_none() {
            let dirs = self.workbench.read(cx).dirs.clone();
            load_projects_cache(&mut self.projects_cache, &dirs);
        }
        let projects = self
            .projects_cache
            .as_ref()
            .and_then(|loaded| loaded.as_ref());
        let wb = self.workbench.read(cx);
        let query = self.input.read(cx).value().to_lowercase();
        let project_of = |path: &str| {
            let home = wb.project_home(path);
            crate::workbench::project_display_name(projects, &home)
        };
        let mut rows = Vec::new();
        if matches!(self.scope, Scope::All | Scope::Actions) {
            for (id, icon, label, shortcut, event) in self.actions() {
                if !matches_query(label, "", &query) {
                    continue;
                }
                rows.push(PaletteRow {
                    id: SharedString::from(format!("action-{id}")),
                    group: "操作",
                    icon,
                    label: SharedString::from(label),
                    description: None,
                    shortcut: (!shortcut.is_empty()).then_some(shortcut),
                    action: RowAction::Emit(event),
                });
            }
        }
        if matches!(self.scope, Scope::All | Scope::Sessions) {
            for session in wb.sessions.iter() {
                let title = session_title(&session.title);
                let project = project_of(&session.cwd);
                let description = format!(
                    "{project} · {}",
                    crate::sidebar_view::relative_time(session.modified)
                );
                let keywords = format!("{project} {}", session.model);
                if !matches_query(&title, &format!("{description} {keywords}"), &query) {
                    continue;
                }
                rows.push(PaletteRow {
                    id: SharedString::from(format!("session-{}", session.id)),
                    group: "任务",
                    icon: "Document",
                    label: SharedString::from(title),
                    description: Some(SharedString::from(description)),
                    shortcut: None,
                    action: RowAction::OpenSession(session.id.clone()),
                });
            }
        }
        if matches!(self.scope, Scope::All | Scope::Prompts) {
            let by_id: HashMap<&str, _> = wb
                .sessions
                .iter()
                .map(|session| (session.id.as_str(), session))
                .collect();
            for entry in self.prompts.iter() {
                let label = crate::question_history::truncate(&entry.text, PROMPT_LABEL_LIMIT);
                let mut parts: Vec<String> = Vec::new();
                let mut keywords = entry.session_id.clone();
                if let Some(meta) = by_id.get(entry.session_id.as_str()) {
                    let title = session_title(&meta.title);
                    let project = project_of(&meta.cwd);
                    parts.push(title.clone());
                    parts.push(project.clone());
                    keywords = format!("{} {title} {project}", entry.session_id);
                }
                let time = crate::question_history::relative_time(entry.timestamp);
                if !time.is_empty() {
                    parts.push(time);
                }
                let description = parts.join(" · ");
                if !matches_query(&label, &format!("{description} {keywords}"), &query) {
                    continue;
                }
                rows.push(PaletteRow {
                    id: SharedString::from(format!(
                        "prompt-{}-{}",
                        entry.session_id, entry.timestamp
                    )),
                    group: "历史问题",
                    icon: "ChatDotRound",
                    label: SharedString::from(label),
                    description: (!description.is_empty()).then(|| SharedString::from(description)),
                    shortcut: None,
                    action: RowAction::JumpPrompt {
                        session_id: entry.session_id.clone(),
                        timestamp: entry.timestamp,
                    },
                });
            }
        }
        rows.truncate(MAX_ROWS);
        rows
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        if rows.is_empty() {
            return;
        }
        let len = rows.len() as isize;
        let next = (self.selected as isize + delta).rem_euclid(len) as usize;
        self.selected = next;
        let child = row_child_indices(&rows)[next];
        self.scroll.scroll_to_item(child);
        cx.notify();
    }

    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let Some(row) = rows.get(self.selected) else {
            return;
        };
        self.run_action(row.action.clone(), window, cx);
    }

    fn run_action(&mut self, action: RowAction, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        match action {
            RowAction::Emit(event) => {
                self.workbench.update(cx, |_, cx| {
                    cx.emit(event);
                    cx.notify();
                });
            }
            RowAction::OpenSession(session_id) => {
                self.workbench.update(cx, |wb, cx| {
                    wb.open_session_by_id(&session_id, cx);
                    cx.notify();
                });
            }
            RowAction::JumpPrompt {
                session_id,
                timestamp,
            } => {
                self.workbench.update(cx, |wb, cx| {
                    wb.request_prompt_jump(session_id, timestamp, cx);
                    cx.notify();
                });
            }
        }
    }

    fn select_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if self.scope != scope {
            self.scope = scope;
            self.selected = 0;
            self.scroll.scroll_to_item(0);
            self.ensure_prompts(cx);
        }
        let focus = self.input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }
}

fn session_title(title: &str) -> String {
    if title.is_empty() {
        "未命名会话".to_string()
    } else {
        title.to_string()
    }
}

/// IME 组合输入期间禁用面板快捷键（Enter/Esc/上下与 Ctrl+K/Ctrl+N）。
fn palette_shortcut_enabled(is_composing: bool) -> bool {
    !is_composing
}

/// 惰性读取项目列表并缓存；面板打开或项目变更时把缓存置 `None` 触发重读。
fn load_projects_cache(
    cache: &mut Option<Option<omp_core::sidebar_state::ProjectsState>>,
    dirs: &omp_core::host::AppDirs,
) {
    if cache.is_none() {
        *cache = Some(omp_core::sidebar_state::ProjectsState::load(dirs).ok());
    }
}

/// 列表扁平子项下标：每个分组标题占一个子项，行紧随其后。
fn row_child_indices(rows: &[PaletteRow]) -> Vec<usize> {
    let mut out = Vec::with_capacity(rows.len());
    let mut child = 0usize;
    let mut last: Option<&'static str> = None;
    for row in rows {
        if last != Some(row.group) {
            last = Some(row.group);
            child += 1;
        }
        out.push(child);
        child += 1;
    }
    out
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        if !self.workbench.read(cx).palette_open {
            return div().into_any_element();
        }
        let rows = self.rows(cx);
        let selected = if rows.is_empty() {
            0
        } else {
            self.selected.min(rows.len() - 1)
        };
        let mut items: Vec<AnyElement> = Vec::new();
        let mut last_group: Option<&'static str> = None;
        if rows.is_empty() {
            items.push(
                div()
                    .py_6()
                    .flex()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(p.text_tertiary)
                    .child("没有匹配的结果")
                    .into_any_element(),
            );
        }
        for (index, row) in rows.iter().enumerate() {
            if last_group != Some(row.group) {
                last_group = Some(row.group);
                items.push(
                    div()
                        .id(SharedString::from(format!("palette-group-{}", row.group)))
                        .role(Role::Heading)
                        .aria_label(row.group)
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .text_size(px(12.0))
                        .text_color(p.text_tertiary)
                        .child(row.group)
                        .into_any_element(),
                );
            }
            let active = index == selected;
            let view = cx.entity();
            let click_action = row.action.clone();
            items.push(
                div()
                    .id(row.id.clone())
                    .test_support()
                    .role(Role::ListBoxOption)
                    .aria_label(row.label.clone())
                    .aria_selected(active)
                    .mx_1()
                    .px_2()
                    .py_2()
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .when(active, |this| this.bg(p.accent_subtle))
                    .on_hover({
                        let view = view.clone();
                        move |hovered: &bool, _, cx| {
                            if *hovered {
                                view.update(cx, |this, cx| {
                                    if this.selected != index {
                                        this.selected = index;
                                        cx.notify();
                                    }
                                });
                            }
                        }
                    })
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.run_action(click_action.clone(), window, cx)
                        });
                    })
                    .child(
                        my_gpui_kit::MyIcon::new(row.icon)
                            .size(px(crate::ui_metrics::icon::ROW))
                            .color(p.text_secondary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .text_color(p.text_primary)
                                    .truncate()
                                    .child(row.label.clone()),
                            )
                            .when_some(row.description.clone(), |this, description| {
                                this.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.text_tertiary)
                                        .truncate()
                                        .child(description),
                                )
                            }),
                    )
                    .when_some(row.shortcut, |this, shortcut| {
                        this.child(Kbd::label(shortcut))
                    })
                    .into_any_element(),
            );
        }
        let pills = Scope::ALL.into_iter().map(|item| {
            let view = cx.entity();
            let active = item == self.scope;
            div()
                .id(SharedString::from(format!("palette-scope-{}", item.key())))
                .test_support()
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .cursor_pointer()
                .text_size(px(13.0))
                .bg(if active { p.accent } else { p.bg_elevated })
                .text_color(if active {
                    p.accent_fg
                } else {
                    p.text_secondary
                })
                .child(item.label())
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.select_scope(item, window, cx));
                })
        });
        let top_gap = (window.viewport_size().height.as_f32() * 0.12).clamp(16.0, 96.0);
        let list_h = (window.viewport_size().height.as_f32() - top_gap - 190.0).clamp(120.0, 360.0);
        let list_scroll = self.scroll.clone();
        let overlay = div()
            .id("command-palette")
            .test_support()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(top_gap))
            .px(px(12.0))
            .bg(my_gpui_kit::with_alpha(p.scrim, 0.55))
            .occlude()
            .child(
                div()
                    .id("command-palette-panel")
                    .test_support()
                    .key_context(CONTEXT)
                    .on_key_down({
                        let view = cx.entity();
                        move |event: &my_gpui_kit::KeyDownEvent, window, cx| {
                            let ctrl = event.keystroke.modifiers.control;
                            let key = event.keystroke.key.as_str();
                            if !(ctrl && matches!(key, "k" | "n")) {
                                return;
                            }
                            // 面板打开时快捷键不穿透到工作台；IME 组合输入中不触发关闭。
                            cx.stop_propagation();
                            let composing = view.read(cx).input.read(cx).is_composing();
                            if !palette_shortcut_enabled(composing) {
                                return;
                            }
                            if key == "k" {
                                view.update(cx, |this, cx| this.close(window, cx));
                            }
                        }
                    })
                    .on_action({
                        let view = cx.entity();
                        move |_: &SelectUp, _, cx| {
                            cx.stop_propagation();
                            view.update(cx, |this, cx| {
                                if !this.input.read(cx).is_composing() {
                                    this.step(-1, cx);
                                }
                            });
                        }
                    })
                    .on_action({
                        let view = cx.entity();
                        move |_: &SelectDown, _, cx| {
                            cx.stop_propagation();
                            view.update(cx, |this, cx| {
                                if !this.input.read(cx).is_composing() {
                                    this.step(1, cx);
                                }
                            });
                        }
                    })
                    .on_action({
                        let view = cx.entity();
                        move |_: &Confirm, window, cx| {
                            cx.stop_propagation();
                            view.update(cx, |this, cx| {
                                if !this.input.read(cx).is_composing() {
                                    this.run_selected(window, cx);
                                }
                            });
                        }
                    })
                    .on_action({
                        let view = cx.entity();
                        move |_: &Cancel, window, cx| {
                            cx.stop_propagation();
                            // Escape 始终关闭：输入法组合态也允许用户先退出面板。
                            view.update(cx, |this, cx| this.close(window, cx));
                        }
                    })
                    .w(px(620.0))
                    .max_w_full()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(p.border_base)
                    .bg(p.bg_elevated)
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down_out({
                        let view = cx.entity();
                        move |_, window, cx| {
                            // 外点只负责关闭，不把同一次点击穿透到侧栏按钮或会话行。
                            cx.stop_propagation();
                            view.update(cx, |this, cx| this.close(window, cx));
                        }
                    })
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.input)
                                        .id("palette-input")
                                        .with_size(Size::Large)
                                        .aria_label(PLACEHOLDER)
                                        .prefix(
                                            my_gpui_kit::MyIcon::new("Search")
                                                .size(px(crate::ui_metrics::icon::BUTTON))
                                                .color(p.text_tertiary),
                                        )
                                        .appearance(false)
                                        .p_0(),
                                ),
                            )
                            .child(Kbd::label("Ctrl+K")),
                    )
                    .child(div().h(px(1.0)).bg(p.border_subtle))
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(pills)
                            .child(div().flex_1())
                            .when(self.prompts_loading, |this| {
                                this.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.text_tertiary)
                                        .child("正在读取历史问题…"),
                                )
                            }),
                    )
                    .child(my_gpui_kit::ext::SmoothScroll::new(
                        "command-palette-list-glide",
                        &self.scroll,
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("command-palette-list")
                                    .test_support()
                                    .role(Role::ListBox)
                                    .aria_label("命令面板结果")
                                    .max_h(px(list_h))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .py_1()
                                    .children(items),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(
                                        my_gpui_kit::ext::thin_scrollbar(&list_scroll)
                                            .mode(my_gpui_kit::ScrollbarMode::Always)
                                            .viewport_from_layout(),
                                    ),
                            ),
                    )),
            );
        overlay.into_any_element()
    }
}

/// 大小写不敏感的子串匹配：每个空白分隔词都要命中标签或关键词。
pub fn matches_query(label: &str, keywords: &str, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let label = label.to_lowercase();
    let keywords = keywords.to_lowercase();
    query
        .split_whitespace()
        .all(|term| label.contains(term) || keywords.contains(term))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_matches_label_and_keywords() {
        assert!(matches_query("新建任务", "", ""));
        assert!(matches_query("新建任务", "", "新建"));
        assert!(matches_query("Terminal", "终端 命令行", "terminal"));
        assert!(matches_query("Terminal", "终端 命令行", "命令行"));
        assert!(!matches_query("Terminal", "终端", "分支"));
        assert!(matches_query("打开 设置", "", "打开 设置"));
    }

    #[test]
    fn palette_shortcut_guard_respects_ime_composition() {
        assert!(palette_shortcut_enabled(false));
        assert!(!palette_shortcut_enabled(true));
    }

    #[test]
    fn projects_cache_is_lazy_and_invalidated() {
        use omp_core::host::AppDirs;
        use omp_core::sidebar_state::{ProjectMeta, ProjectsState};
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "palette-cache-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let proj = temp.path().join("proj");
        let mut state = ProjectsState::default();
        state.projects.insert(
            proj.to_string_lossy().into_owned(),
            ProjectMeta {
                path: proj.to_string_lossy().into_owned(),
                name: Some("旧项目名".into()),
                ..Default::default()
            },
        );
        let path = omp_core::app_state::domain_path(&dirs, "projects").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
        let mut cache = None;
        load_projects_cache(&mut cache, &dirs);
        let cached = cache.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(cached.projects.len(), 1);
        // 磁盘改写后未失效前仍读缓存。
        state.projects.get_mut(&proj.to_string_lossy().into_owned()).unwrap().name =
            Some("新项目名".into());
        std::fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
        load_projects_cache(&mut cache, &dirs);
        let stale = cache.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(
            stale.projects.values().next().and_then(|meta| meta.name.as_deref()),
            Some("旧项目名")
        );
        // 打开面板 / 项目变更时清空缓存，重新读盘。
        cache = None;
        load_projects_cache(&mut cache, &dirs);
        let fresh = cache.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(
            fresh.projects.values().next().and_then(|meta| meta.name.as_deref()),
            Some("新项目名")
        );
    }

    #[test]
    fn child_indices_count_group_headings() {
        let row = |group: &'static str| PaletteRow {
            id: SharedString::from("row"),
            group,
            icon: "Plus",
            label: SharedString::from("行"),
            description: None,
            shortcut: None,
            action: RowAction::Emit(UiEvent::NewSession),
        };
        let rows = vec![row("操作"), row("操作"), row("任务")];
        assert_eq!(row_child_indices(&rows), vec![1, 2, 4]);
    }

    #[my_gpui_kit::test]
    fn palette_opens_searches_scopes_and_runs_rows(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;

        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-palette-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let bucket = dirs.omp_dir().unwrap().join("sessions/bucket");
        std::fs::create_dir_all(&bucket).unwrap();
        let prompt_ts = 1_700_000_000_000i64;
        std::fs::write(
            bucket.join("prompt-session.jsonl"),
            format!(
                "{{\"type\":\"session\",\"id\":\"prompt-session\"}}\n{{\"type\":\"message\",\"timestamp\":{prompt_ts},\"message\":{{\"role\":\"user\",\"content\":\"帮我优化搜索能力\"}}}}\n"
            ),
        )
        .unwrap();
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let wb = cx.new(|_| crate::workbench::Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "prompt-session".into(),
                title: "搜索优化讨论".into(),
                cwd: temp.path().to_string_lossy().into_owned(),
                modified: crate::workbench::now_ms() as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            cx.emit(UiEvent::OpenCommandPalette);
        });
        cx.run_until_parked();

        let prompt_row = SharedString::from(format!("prompt-prompt-session-{prompt_ts}"));
        let mut loaded = false;
        for _ in 0..200 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
                loaded = window.try_find(prompt_row.clone()).is_some();
            })
            .unwrap();
            if loaded {
                break;
            }
        }
        assert!(loaded, "后台加载的历史问题应出现在全部域");

        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("command-palette-panel").is_some());
            for key in ["all", "actions", "sessions", "prompts"] {
                assert!(
                    window
                        .try_find(SharedString::from(format!("palette-scope-{key}")))
                        .is_some(),
                    "缺少筛选 {key}"
                );
            }
            assert!(window.try_find("action-new-session").is_some());
            assert!(window.try_find("session-prompt-session").is_some());
            assert!(window.try_find(prompt_row.clone()).is_some());
            assert_eq!(
                window.try_find("palette-input").unwrap().focused(),
                Some(true)
            );
            assert_eq!(window.find("action-new-session").selected(), Some(true));

            window.press("up", cx);
            assert_eq!(window.find(prompt_row.clone()).selected(), Some(true));
            window.press("down", cx);
            assert_eq!(window.find("action-new-session").selected(), Some(true));

            window.click("palette-input", cx);
            window.input("优化", cx);
            window.render_frame(cx);
            assert!(window.try_find("action-new-session").is_none());
            assert!(window.try_find("session-prompt-session").is_some());
            assert!(window.try_find(prompt_row.clone()).is_some());

            window.click("palette-scope-prompts", cx);
            window.render_frame(cx);
            assert!(window.try_find("session-prompt-session").is_none());
            assert!(window.try_find(prompt_row.clone()).is_some());
            assert_eq!(
                window.try_find("palette-input").unwrap().focused(),
                Some(true)
            );

            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("command-palette-panel").is_none());
        })
        .unwrap();
        cx.update(|cx| assert!(!workbench.read(cx).palette_open));

        // 重新打开：输入已清空、回到全部域，Enter 执行首行（新建任务）并关闭面板。
        workbench.update(cx, |_, cx| cx.emit(UiEvent::OpenCommandPalette));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("action-new-session").is_some());
            assert_eq!(window.find("action-new-session").selected(), Some(true));
            window.press("enter", cx);
            window.render_frame(cx);
            assert!(window.try_find("command-palette-panel").is_none());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| assert!(!workbench.read(cx).palette_open));
    }

    #[my_gpui_kit::test]
    fn palette_caps_rows_searches_all_sessions_and_isolates_shortcuts(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;

        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-palette-cap-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let wb = cx.new(|_| crate::workbench::Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();

        let new_session_events = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let _events_sub = cx.update(|app| {
            let count = new_session_events.clone();
            app.subscribe(&workbench, move |_, event: &UiEvent, _| {
                if matches!(event, UiEvent::NewSession) {
                    count.set(count.get() + 1);
                }
            })
        });

        workbench.update(cx, |wb, cx| {
            for i in 0..260 {
                wb.sessions.push(SessionMeta {
                    id: format!("bulk-{i}"),
                    title: format!("批量任务 {i}"),
                    cwd: temp.path().to_string_lossy().into_owned(),
                    modified: 1_700_000_000.0,
                    model: "test-model".into(),
                    ..Default::default()
                });
            }
            wb.sessions.push(SessionMeta {
                id: "deep-session".into(),
                title: "zzz-deep-target".into(),
                cwd: temp.path().to_string_lossy().into_owned(),
                modified: 1_700_000_000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            cx.emit(UiEvent::OpenCommandPalette);
        });
        cx.run_until_parked();

        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // 空查询：7 个操作 + 43 个任务 = 50 行上限。
            let count = window
                .within("command-palette-list")
                .find_all_by_role(Role::ListBoxOption)
                .len();
            assert_eq!(count, MAX_ROWS);
            // 超过 200 条的任务仍能被搜索命中。
            window.click("palette-input", cx);
            window.input("zzz-deep", cx);
            window.render_frame(cx);
            assert!(window.try_find("session-deep-session").is_some());
            // 面板打开时 Ctrl+N / Ctrl+Enter 不穿透到工作台。
            window.press("ctrl-n", cx);
            window.press("ctrl-enter", cx);
            window.render_frame(cx);
            assert!(window.try_find("command-palette-panel").is_some());
            // Ctrl+K 关闭面板。
            window.press("ctrl-k", cx);
            window.render_frame(cx);
            assert!(window.try_find("command-palette-panel").is_none());
        })
        .unwrap();
        // 重新打开后点击遮罩关闭。
        cx.update(|cx| {
            workbench.update(cx, |_, cx| cx.emit(UiEvent::OpenCommandPalette));
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("command-palette-panel").is_some());
            window.click_at("command-palette", my_gpui_kit::point(px(20.0), px(20.0)), cx);
            window.render_frame(cx);
            assert!(window.try_find("command-palette-panel").is_none());
        })
        .unwrap();
        cx.update(|cx| {
            let wb = workbench.read(cx);
            assert!(!wb.palette_open);
            assert_eq!(
                new_session_events.get(),
                0,
                "面板打开时 Ctrl+N 不应触发新建任务"
            );
            assert!(wb.error.is_none(), "面板打开时 Ctrl+Enter 不应发送消息");
        });
    }

    #[my_gpui_kit::test]
    fn jump_prompt_rows_delegate_to_workbench_request_prompt_jump(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-palette-jump-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let bucket = dirs.omp_dir().unwrap().join("sessions/bucket");
        std::fs::create_dir_all(&bucket).unwrap();
        let pending_ts = 1_700_000_100_000i64;
        let ready_ts = 1_700_000_200_000i64;
        for (id, ts, text) in [
            ("prompt-pending", pending_ts, "跨会话挂起提问"),
            ("ready-session", ready_ts, "已就绪提问"),
        ] {
            std::fs::write(
                bucket.join(format!("{id}.jsonl")),
                format!(
                    "{{\"type\":\"session\",\"id\":\"{id}\"}}\n{{\"type\":\"message\",\"timestamp\":{ts},\"message\":{{\"role\":\"user\",\"content\":\"{text}\"}}}}\n"
                ),
            )
            .unwrap();
        }
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: None,
            install_state: crate::app::InstallState::Missing,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let wb = cx.new(|_| crate::workbench::Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
        })
        .unwrap();

        let jumps: std::rc::Rc<std::cell::RefCell<Vec<String>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let captured = jumps.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&workbench, move |_, event: &UiEvent, _| {
                if let UiEvent::JumpToMessage(id) = event {
                    captured.borrow_mut().push(id.clone());
                }
            })
        });

        // 目标会话尚未加载转录，cwd 故意不存在以免真的拉起 omp 子进程。
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "prompt-pending".into(),
                title: "待恢复任务".into(),
                cwd: temp
                    .path()
                    .join("missing-cwd")
                    .to_string_lossy()
                    .into_owned(),
                modified: crate::workbench::now_ms() as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("other".into());
            wb.transcripts.insert("other".into(), Transcript::default());
            cx.emit(UiEvent::OpenCommandPalette);
        });
        cx.run_until_parked();
        let pending_row = SharedString::from(format!("prompt-prompt-pending-{pending_ts}"));
        let mut loaded = false;
        for _ in 0..200 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
                loaded = window.try_find(pending_row.clone()).is_some();
            })
            .unwrap();
            if loaded {
                break;
            }
        }
        assert!(loaded, "面板应加载历史问题行");
        cx.update_window(window, |_, window, cx| {
            window.click("palette-scope-prompts", cx);
            window.render_frame(cx);
            window.click(pending_row.clone(), cx);
            window.render_frame(cx);
            assert!(
                window.try_find("command-palette-panel").is_none(),
                "执行历史问题行后应关闭面板"
            );
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let wb = workbench.read(cx);
            assert!(!wb.palette_open);
            assert_eq!(
                wb.active_id.as_deref(),
                Some("prompt-pending"),
                "JumpPrompt 应委托 request_prompt_jump 切到目标会话"
            );
        });
        assert!(
            jumps.borrow().is_empty(),
            "目标转录未就绪时应挂起，不立即派发 JumpToMessage"
        );

        // 当前会话转录已就绪且时间命中：立即派发 JumpToMessage。
        workbench.update(cx, |wb, cx| {
            wb.active_id = Some("ready-session".into());
            let mut transcript = Transcript::default();
            transcript.messages = vec![TranscriptMessage {
                id: "u-hit".into(),
                role: "user".into(),
                text: "已就绪提问".into(),
                created_at: ready_ts,
                ..Default::default()
            }];
            wb.transcripts.insert("ready-session".into(), transcript);
            cx.emit(UiEvent::OpenCommandPalette);
        });
        cx.run_until_parked();
        let ready_row = SharedString::from(format!("prompt-ready-session-{ready_ts}"));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("palette-scope-prompts", cx);
            window.render_frame(cx);
            window.click(ready_row.clone(), cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(jumps.borrow().as_slice(), ["u-hit"]);
    }
}
