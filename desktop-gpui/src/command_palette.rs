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
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, ParentElement as _, Render,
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
                if matches!(event, UiEvent::OpenCommandPalette) {
                    cx.defer_in(window, |this, window, cx| this.open(window, cx));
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
            _sub: sub,
            _input_sub: input_sub,
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scope = Scope::All;
        self.selected = 0;
        self.last_request = None;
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
        let composer = self.workbench.update(cx, |wb, cx| {
            wb.palette_open = false;
            cx.notify();
            wb.composer.clone()
        });
        if let Some(composer) = composer {
            let focus = composer.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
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
            .await;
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
        ]
    }

    fn rows(&self, cx: &Context<Self>) -> Vec<PaletteRow> {
        let wb = self.workbench.read(cx);
        let query = self.input.read(cx).value().to_lowercase();
        let projects = omp_core::sidebar_state::ProjectsState::load(&wb.dirs).ok();
        let project_of =
            |path: &str| crate::workbench::project_display_name(projects.as_ref(), path);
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
                    wb.open_session_by_id(&session_id, cx);
                    if let Some(id) = wb.active_id.clone() {
                        if let Some(transcript) = wb.transcripts.get(&id) {
                            let hit = transcript
                                .messages
                                .iter()
                                .find(|message| {
                                    message.role == "user"
                                        && (message.created_at - timestamp).abs() <= 1000
                                })
                                .map(|message| message.id.clone());
                            match hit {
                                Some(message_id) => cx.emit(UiEvent::JumpToMessage(message_id)),
                                None => my_gpui_kit::services::toast(
                                    cx,
                                    "未能在当前消息流里定位该提问",
                                    my_gpui_kit::ToastOptions {
                                        kind: Some(my_gpui_kit::FeedbackKind::Warning),
                                        ..Default::default()
                                    },
                                ),
                            }
                        }
                    }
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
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
                            .size(px(16.0))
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
        let overlay = div()
            .id("command-palette")
            .test_support()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(96.0))
            .px(px(12.0))
            .bg(my_gpui_kit::with_alpha(p.scrim, 0.55))
            .occlude()
            .on_mouse_down(MouseButton::Left, {
                let view = cx.entity();
                move |_, window, cx| {
                    view.update(cx, |this, cx| this.close(window, cx));
                }
            })
            .child(
                div()
                    .id("command-palette-panel")
                    .test_support()
                    .key_context(CONTEXT)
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
                            view.update(cx, |this, cx| {
                                if !this.input.read(cx).is_composing() {
                                    this.close(window, cx);
                                }
                            });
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
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                                                .size(px(16.0))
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
                    .child(
                        div()
                            .id("command-palette-list")
                            .test_support()
                            .role(Role::ListBox)
                            .aria_label("命令面板结果")
                            .max_h(px(360.0))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .py_1()
                            .children(items),
                    ),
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
            // 点击遮罩关闭。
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
}
