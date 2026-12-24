//! In-window quick actions. Every panel is backed by local data or a real PTY.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;

use chrono::Local;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AppContext as _, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use omp_core::catalog::SessionMeta;
use omp_core::host::AppDirs;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

use crate::app::StatusSnapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Terminal,
    Agents,
    Usage,
    History,
    Models,
    Settings,
    Diagnostics,
    Feedback,
}

#[path = "model_dialog.rs"]
mod model_dialog;

use model_dialog::ModelDialog;

struct TerminalTab {
    title: String,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Arc<Mutex<Box<dyn portable_pty::Child + Send + Sync>>>,
    output: Arc<Mutex<String>>,
    revision: Arc<std::sync::atomic::AtomicU64>,
}

impl Drop for TerminalTab {
    fn drop(&mut self) {
        // portable-pty does not kill on drop: close this tab's own shell only.
        let _ = self.child.lock().map(|mut child| child.kill());
    }
}

#[derive(Clone)]
struct AgentEntry {
    name: String,
    description: String,
    enabled: bool,
    path: PathBuf,
}

#[derive(Clone, Default)]
struct UsageSummary {
    today_tokens: u64,
    today_cost: f64,
    total_tokens: u64,
    total_cost: f64,
    today_messages: u64,
    models: Vec<(String, u64, f64)>,
}

pub struct Dialogs {
    dirs: AppDirs,
    _status: StatusSnapshot,
    settings: Option<Entity<crate::settings::state::SettingsState>>,
    models: Entity<ModelDialog>,
    model_editor_open: bool,
    diagnostics: Option<DiagnosticsSnapshot>,
    active: Option<DialogKind>,
    project_cwd: Option<String>,
    terminal: Vec<TerminalTab>,
    terminal_active: usize,
    terminal_error: Option<String>,
    agents: Vec<AgentEntry>,
    agents_error: Option<String>,
    history: Vec<SessionMeta>,
    history_error: Option<String>,
    history_query: String,
    history_input: Option<Entity<my_gpui_kit::component::input::InputState>>,
    history_subscription: Option<Subscription>,
    terminal_subscription: Option<Subscription>,
    usage: Option<UsageSummary>,
    usage_error: Option<String>,
    usage_loading: bool,
    pending_session: Option<SessionMeta>,
    pending_close_session: Option<SessionMeta>,
    terminal_tick: u64,
}

impl Dialogs {
    pub fn new(dirs: AppDirs, status: crate::app::StatusSnapshot, cx: &mut Context<Self>) -> Self {
        let model_dirs = dirs.clone();
        Self {
            dirs,
            _status: status,
            settings: None,
            models: cx.new(|cx| ModelDialog::new(model_dirs, None, cx)),
            model_editor_open: false,
            diagnostics: None,
            active: None,
            project_cwd: None,
            terminal: Vec::new(),
            terminal_active: 0,
            terminal_error: None,
            agents: Vec::new(),
            agents_error: None,
            history: Vec::new(),
            history_error: None,
            history_query: String::new(),
            history_input: None,
            history_subscription: None,
            terminal_subscription: None,
            usage: None,
            usage_error: None,
            usage_loading: false,
            pending_session: None,
            pending_close_session: None,
            terminal_tick: 0,
        }
    }

    pub fn open(&mut self, kind: DialogKind, cx: &mut Context<Self>) {
        self.model_editor_open = kind == DialogKind::Models;
        match kind {
            DialogKind::Terminal => {
                if self.terminal.is_empty() {
                    self.new_terminal_tab();
                }
            }
            DialogKind::Agents => self.refresh_agents(),
            DialogKind::Usage => self.refresh_usage(cx),
            DialogKind::History => self.refresh_history(),
            DialogKind::Models => {
                let cwd = self.project_cwd.clone();
                self.models.update(cx, |models, cx| {
                    models.set_project(cwd);
                    models.refresh(cx);
                });
            }
            DialogKind::Settings => {}
            DialogKind::Diagnostics => self.refresh_diagnostics(),
            DialogKind::Feedback => self.refresh_diagnostics(),
        }
        self.active = Some(kind);
    }

    /// The app owns the real settings entity; this dialog only mounts it.
    pub fn set_settings(
        &mut self,
        settings: Entity<crate::settings::state::SettingsState>,
        cx: &mut Context<Self>,
    ) {
        self.settings = Some(settings);
        cx.notify();
    }

    /// Called after a successful omp probe so diagnostics always shows the latest snapshot.
    pub fn set_status(&mut self, status: StatusSnapshot, cx: &mut Context<Self>) {
        self._status = status;
        self.diagnostics = None;
        cx.notify();
    }

    fn refresh_diagnostics(&mut self) {
        self.diagnostics = Some(model_dialog::diagnostics_snapshot(
            &self.dirs,
            &self._status,
        ));
    }

    pub fn close(&mut self) {
        self.active = None;
        self.pending_close_session = None;
        self.model_editor_open = false;
    }

    pub fn is_open(kind: DialogKind, cx: &Context<Self>) -> bool {
        cx.entity().read(cx).active == Some(kind)
    }

    pub fn take_pending_session(&mut self) -> Option<SessionMeta> {
        self.pending_session.take()
    }

    /// Called by the workbench each frame; its active project is authoritative.
    pub fn set_project(&mut self, cwd: Option<String>, cx: &mut Context<Self>) {
        if self.project_cwd == cwd {
            return;
        }
        self.project_cwd = cwd;
        let cwd = self.project_cwd.clone();
        self.models.update(cx, |models, _| models.set_project(cwd));
        self.terminal.clear();
        self.terminal_error = None;
        cx.notify();
    }

    pub fn dismiss_session_close(&mut self) {
        self.pending_close_session = None;
    }

    pub fn confirm_session_close(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.pending_close_session.take() {
            self.pending_session = None;
            self.archive_session(&session);
            self.refresh_history();
        }
        cx.notify();
    }

    fn archive_session(&mut self, session: &SessionMeta) {
        self.history_error = None;
        let Ok(mut state) = omp_core::sidebar_state::ProjectsState::load(&self.dirs) else {
            self.history_error = Some("关闭会话失败：无法读取项目状态".into());
            return;
        };
        if state
            .archived_sessions
            .iter()
            .any(|item| item.id == session.id)
        {
            return;
        }
        state
            .archived_sessions
            .push(omp_core::sidebar_state::ArchivedSession {
                id: session.id.clone(),
                title: session.title.clone(),
                cwd: session.cwd.clone(),
                file: session.file.clone(),
                archived_at: chrono::Utc::now().timestamp_millis(),
            });
        if let Err(error) = state.save(&self.dirs) {
            self.history_error = Some(format!("关闭会话失败：{error}"));
        }
    }

    fn refresh_agents(&mut self) {
        self.agents_error = None;
        let disabled = disabled_agents(&self.dirs);
        let Some(root) = self.dirs.omp_dir().ok().map(|root| root.join("agents")) else {
            self.agents_error = Some("无法定位智能体定义目录".into());
            self.agents.clear();
            return;
        };
        let mut entries = Vec::new();
        match std::fs::read_dir(&root) {
            Ok(files) => {
                for entry in files.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|ext| ext.to_str()) != Some("md")
                        || !path.is_file()
                    {
                        continue;
                    }
                    let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                        continue;
                    };
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    entries.push(AgentEntry {
                        name: frontmatter_value(&text, "name").unwrap_or_else(|| name.into()),
                        description: frontmatter_value(&text, "description").unwrap_or_default(),
                        enabled: !disabled.iter().any(|item| item == name),
                        path,
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => self.agents_error = Some(format!("读取智能体目录失败：{error}")),
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        self.agents = entries;
    }

    fn refresh_usage(&mut self, cx: &mut Context<Self>) {
        if self.usage_loading {
            return;
        }
        self.usage_error = None;
        self.usage_loading = true;
        let dirs = self.dirs.clone();
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            // 冷启动时首次扫描要读全部会话文件，放后台做，避免点开用量弹窗卡住界面。
            let result = crate::workbench::blocking_task(cx, move || {
                omp_core::usage::get_usage_stats(&dirs)
            })
            .await;
            if let Some(entity) = weak.upgrade() {
                let _ = entity.update(cx, |this, cx| {
                    this.usage_loading = false;
                    match result {
                        Ok(stats) => {
                            this.usage = Some(summarize_usage(
                                stats,
                                &Local::now().date_naive().to_string(),
                            ));
                        }
                        Err(error) => this.usage_error = Some(error),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn refresh_history(&mut self) {
        match omp_core::catalog::list_sessions(&self.dirs, 1000, true) {
            Ok(sessions) => {
                self.history = sessions;
                self.history_error = None;
            }
            Err(error) => self.history_error = Some(error),
        }
        let archived = omp_core::sidebar_state::ProjectsState::load(&self.dirs)
            .map(|state| {
                state
                    .archived_sessions
                    .into_iter()
                    .map(|session| session.id)
                    .collect::<std::collections::HashSet<_>>()
            })
            .unwrap_or_default();
        self.history
            .retain(|session| !archived.contains(&session.id));
    }

    fn filtered_history(&self) -> Vec<&SessionMeta> {
        let query = self.history_query.trim().to_lowercase();
        self.history
            .iter()
            .filter(|session| {
                query.is_empty()
                    || session.title.to_lowercase().contains(&query)
                    || session.cwd.to_lowercase().contains(&query)
                    || session.model.to_lowercase().contains(&query)
                    || session.id.to_lowercase().contains(&query)
            })
            .collect()
    }

    fn new_terminal_tab(&mut self) {
        let Some(cwd) = self.project_dir() else {
            self.terminal_error = Some("请先选择本地项目，再打开终端。".into());
            return;
        };
        self.terminal_error = None;
        match spawn_terminal(&cwd) {
            Ok(tab) => {
                self.terminal.push(tab);
                self.terminal_active = self.terminal.len() - 1;
            }
            Err(error) => self.terminal_error = Some(error),
        }
    }

    fn close_terminal_tab(&mut self, index: usize) {
        if self.terminal.is_empty() {
            return;
        }
        self.terminal.remove(index);
        if self.terminal.is_empty() {
            self.terminal_active = 0;
        } else {
            self.terminal_active = self.terminal_active.min(self.terminal.len() - 1);
        }
    }

    fn project_dir(&self) -> Option<PathBuf> {
        self.project_cwd
            .as_deref()
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
    }

    fn send_terminal(&mut self, text: &str) -> Result<(), String> {
        let tab = self
            .terminal
            .get(self.terminal_active)
            .ok_or("没有可用的终端标签")?;
        let writer = Arc::clone(&tab.writer);
        let text = text.to_owned();
        std::thread::spawn(move || {
            if let Ok(mut writer) = writer.lock() {
                if let Err(error) = writer
                    .write_all(text.as_bytes())
                    .and_then(|_| writer.flush())
                {
                    log::warn!("写入终端失败：{error}");
                }
            }
        });
        Ok(())
    }

    fn dialog(
        &self,
        id: &'static str,
        title: &'static str,
        kind: DialogKind,
        body: impl IntoElement,
        cx: &Context<Self>,
    ) -> my_gpui_kit::MyDialog {
        let size = if kind == DialogKind::Usage {
            my_gpui_kit::DialogSize::Md
        } else {
            my_gpui_kit::DialogSize::Lg
        };
        let weak = Rc::new(cx.weak_entity());
        my_gpui_kit::MyDialog::new(id, title)
            .open(self.active == Some(kind))
            .size(size)
            .hide_footer(true)
            .draggable(false)
            .close_on_click_modal(true)
            .close_on_press_escape(true)
            .show_close(true)
            .body_max_height(match kind {
                DialogKind::Settings | DialogKind::Models => 680.0,
                _ => 560.0,
            })
            .on_close(move |_, cx| {
                if let Some(entity) = weak.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.active = None;
                        this.model_editor_open = false;
                        this.models.update(cx, |models, _| models.cancel_editor());
                    });
                }
            })
            .child(div().w_full().min_w_0().max_w_full().child(body))
    }

    fn render_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.terminal_tick = self.terminal_tick.wrapping_add(1);
        let tick = self.terminal_tick;
        if self.terminal.is_empty() {
            let input =
                window.use_keyed_state("dialog-terminal-disabled-input", cx, |window, cx| {
                    my_gpui_kit::component::input::InputState::new(window, cx)
                });
            return div()
                .id("dialog-terminal-disabled")
                .test_support()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    my_gpui_kit::MyInput::new(&input)
                        .id("dialog-terminal-input")
                        .label("命令输入")
                        .placeholder("请先选择项目")
                        .disabled(true),
                )
                .child(
                    my_gpui_kit::MyButton::new("dialog-terminal-new")
                        .label("新建终端")
                        .disabled(true),
                )
                .child(
                    div().text_xs().child(
                        self.terminal_error
                            .clone()
                            .unwrap_or_else(|| "请先选择本地项目。".into()),
                    ),
                )
                .child(
                    div()
                        .id(format!("dialog-terminal-frame-{tick}"))
                        .test_support(),
                )
                .into_any_element();
        }
        if let Some(error) = &self.terminal_error {
            return div()
                .id("dialog-terminal-error")
                .test_support()
                .text_xs()
                .text_color(
                    cx.global::<my_gpui_kit::KitConfig>()
                        .theme
                        .palette
                        .danger_text,
                )
                .child(error.clone())
                .into_any_element();
        }
        let active = self.terminal_active;
        let tick = self.terminal_tick;
        let output = self.terminal.get(active).map(|tab| {
            tab.output
                .lock()
                .map(|output| output.clone())
                .unwrap_or_default()
        });
        let (version, revision) = self
            .terminal
            .get(active)
            .map(|tab| {
                (
                    Arc::as_ptr(&tab.output) as usize,
                    tab.revision.load(std::sync::atomic::Ordering::Acquire),
                )
            })
            .unwrap_or_default();
        let output_scroll = format!("dialog-terminal-scroll-{version}-{revision}");
        let tabs = my_gpui_kit::MyTabs::new(
            "dialog-terminal-tabs",
            self.terminal
                .iter()
                .enumerate()
                .map(|(index, tab)| my_gpui_kit::MyTab::new(tab.title.clone()).closable(true)),
        )
        .selected(active)
        .on_change({
            let weak = Rc::new(cx.weak_entity());
            move |index, _, cx| {
                if let Some(entity) = weak.upgrade() {
                    entity.update(cx, |this, _| this.terminal_active = index);
                }
            }
        })
        .on_close({
            let weak = Rc::new(cx.weak_entity());
            move |index, _, cx| {
                if let Some(entity) = weak.upgrade() {
                    entity.update(cx, |this, _| this.close_terminal_tab(index));
                }
            }
        });
        let input = window.use_keyed_state("dialog-terminal-command", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        let input_entity = input.clone();
        div()
            .id("dialog-terminal")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .child(tabs)
            .child(
                div()
                    .id(output_scroll)
                    .test_support()
                    .h(px(330.0))
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(my_gpui_kit::rgb(0x101419))
                    .text_color(my_gpui_kit::rgb(0xd6deeb))
                    .font_family("monospace")
                    .text_xs()
                    .whitespace_normal()
                    .child(output.unwrap_or_default()),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&input)
                                .id("dialog-terminal-input")
                                .label("命令输入")
                                .placeholder("输入命令后按 Enter 发送")
                                .accessibility_label("终端命令输入"),
                        ),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-terminal-send")
                            .label("发送")
                            .primary()
                            .on_click({
                                let weak = Rc::new(cx.weak_entity());
                                move |event_window, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, cx| {
                                            let text = input_entity.read(cx).value().to_string();
                                            if !text.is_empty() {
                                                if let Err(error) =
                                                    this.send_terminal(&format!("{text}\r"))
                                                {
                                                    this.terminal_error = Some(error);
                                                }
                                                input_entity.update(cx, |input, cx| {
                                                    input.set_value("", event_window, cx)
                                                });
                                            }
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-terminal-new")
                            .label("新建终端")
                            .on_click({
                                let weak = Rc::new(cx.weak_entity());
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| this.new_terminal_tab());
                                    }
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .id(format!("dialog-terminal-frame-{tick}"))
                    .test_support(),
            )
            .into_any_element()
    }

    fn render_agents(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<Self>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let root = self.dirs.omp_dir().map(|path| path.join("agents"));
        div()
            .id("dialog-agents")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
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
                            .child(
                                root.as_ref()
                                    .map(|path| path.display().to_string())
                                    .unwrap_or_default(),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-agents-open")
                            .label("打开目录")
                            .disabled(root.is_err())
                            .on_click({
                                let path = root.clone();
                                move |_, _| {
                                    if let Ok(path) = &path {
                                        let _ = open_directory(path);
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-agents-refresh")
                            .label("刷新")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| this.refresh_agents());
                                    }
                                }
                            }),
                    ),
            )
            .children(self.agents_error.clone().map(|error| {
                div()
                    .id("dialog-agents-error")
                    .test_support()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error)
            }))
            .when(
                self.agents.is_empty() && self.agents_error.is_none(),
                |this| {
                    this.child(
                        div()
                            .id("dialog-agents-empty")
                            .test_support()
                            .py_6()
                            .text_center()
                            .child("暂无智能体定义"),
                    )
                },
            )
            .children(self.agents.iter().map(|agent| {
                div()
                    .id(format!("dialog-agent-{}", agent.name))
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(agent.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if agent.enabled {
                                        p.success_text
                                    } else {
                                        p.text_tertiary
                                    })
                                    .child(if agent.enabled {
                                        "已启用"
                                    } else {
                                        "已禁用"
                                    }),
                            ),
                    )
                    .child(div().text_xs().whitespace_normal().child(
                        if agent.description.is_empty() {
                            "无描述".to_owned()
                        } else {
                            agent.description.clone()
                        },
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .truncate()
                            .child(agent.path.display().to_string()),
                    )
            }))
            .into_any_element()
    }

    fn render_history(
        &mut self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<Self>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let input = window.use_keyed_state("dialog-history-search", cx, |window, cx| {
            my_gpui_kit::component::input::InputState::new(window, cx)
        });
        if self.history_input.as_ref().map(Entity::entity_id) != Some(input.entity_id()) {
            let query = self.history_query.clone();
            window.defer(cx, {
                let input = input.clone();
                move |window, cx| input.update(cx, |input, cx| input.set_value(query, window, cx))
            });
            self.history_input = Some(input.clone());
            let input_for_subscription = input.clone();
            self.history_subscription = Some(cx.subscribe(
                &input,
                move |this: &mut Dialogs,
                      _: Entity<my_gpui_kit::component::input::InputState>,
                      _: &my_gpui_kit::component::input::InputEvent,
                      cx: &mut Context<Dialogs>| {
                    this.history_query = input_for_subscription.read(cx).value().to_string();
                    cx.notify();
                },
            ));
        }
        let visible = self.filtered_history();
        let close_confirm = self.pending_close_session.clone().map(|session| {
            let weak = weak.clone();
            my_gpui_kit::MyDialog::new("dialog-history-close-confirm", "关闭会话")
                .open(true)
                .size(my_gpui_kit::DialogSize::Sm)
                .confirm_text("关闭会话")
                .cancel_text("取消")
                .on_confirm({
                    let weak = weak.clone();
                    move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |this, cx| this.confirm_session_close(cx));
                        }
                    }
                })
                .on_cancel({
                    let weak = weak.clone();
                    move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |this, _| this.dismiss_session_close());
                        }
                    }
                })
                .child(div().text_sm().whitespace_normal().child(format!(
                    "确认关闭“{}”？会话记录会移入回收站，可恢复。",
                    if session.title.is_empty() {
                        &session.id
                    } else {
                        &session.title
                    }
                )))
                .into_any_element()
        });
        div()
            .id("dialog-history")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&input)
                                .id("dialog-history-input")
                                .label("搜索会话")
                                .placeholder("标题、项目、模型或 ID")
                                .clearable(true)
                                .accessibility_label("搜索会话"),
                        ),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-history-refresh")
                            .label("刷新")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| this.refresh_history());
                                    }
                                }
                            }),
                    ),
            )
            .children(self.history_error.clone().map(|error| {
                div()
                    .id("dialog-history-error")
                    .test_support()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error)
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(format!("{} 个匹配会话", visible.len())),
            )
            .when(
                self.history.is_empty() && self.history_error.is_none(),
                |this| {
                    this.child(
                        div()
                            .id("dialog-history-empty")
                            .test_support()
                            .py_6()
                            .text_center()
                            .child("暂无历史会话"),
                    )
                },
            )
            .when(!self.history.is_empty() && visible.is_empty(), |this| {
                this.child(
                    div()
                        .id("dialog-history-no-match")
                        .test_support()
                        .py_6()
                        .text_center()
                        .child("没有匹配的会话"),
                )
            })
            .when_some(close_confirm, |this, confirm| this.child(confirm))
            .children(visible.into_iter().map(|session| {
                let selected = self
                    .pending_session
                    .as_ref()
                    .is_some_and(|item| item.id == session.id);
                div()
                    .id(format!("dialog-history-{}", session.id))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .when(selected, |this| this.border_color(p.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_sm().text_color(p.text_primary).truncate().child(
                                if session.title.is_empty() {
                                    session.id.clone()
                                } else {
                                    session.title.clone()
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(session.cwd.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child(format!("{} · {}", session.model, session.timestamp)),
                            ),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("dialog-history-open-{}", session.id))
                            .label("打开")
                            .small()
                            .on_click({
                                let session = session.clone();
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| {
                                            this.pending_session = Some(session.clone())
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new(format!("dialog-history-close-{}", session.id))
                            .label("关闭")
                            .small()
                            .ghost_danger()
                            .on_click({
                                let session = session.clone();
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, _| {
                                            this.pending_session = None;
                                            this.pending_close_session = Some(session.clone());
                                        });
                                    }
                                }
                            }),
                    )
            }))
            .into_any_element()
    }

    fn render_usage(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<Self>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let summary = self.usage.clone().unwrap_or_default();
        div()
            .id("dialog-usage")
            .test_support()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(format!("统计日期：{}", Local::now().date_naive())),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-usage-refresh")
                            .label("刷新")
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        entity.update(cx, |this, cx| this.refresh_usage(cx));
                                    }
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(usage_card(
                        "dialog-usage-today",
                        "今日",
                        summary.today_tokens,
                        summary.today_cost,
                        p,
                    )))
                    .child(div().flex_1().min_w_0().child(usage_card(
                        "dialog-usage-total",
                        "全部",
                        summary.total_tokens,
                        summary.total_cost,
                        p,
                    ))),
            )
            .child(
                div()
                    .id("dialog-usage-messages")
                    .test_support()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(format!("今日请求：{}", summary.today_messages)),
            )
            .children(self.usage_error.clone().map(|error| {
                div()
                    .id("dialog-usage-error")
                    .test_support()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error)
            }))
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child("模型分组"),
            )
            .when(summary.models.is_empty(), |this| {
                this.child(
                    div()
                        .id("dialog-usage-empty")
                        .test_support()
                        .py_6()
                        .text_center()
                        .child(if self.usage_loading {
                            "正在统计…"
                        } else {
                            "暂无用量统计"
                        }),
                )
            })
            .children(summary.models.iter().map(|(model, tokens, cost)| {
                div()
                    .id(format!("dialog-usage-model-{model}"))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .truncate()
                            .child(model.clone()),
                    )
                    .child(div().text_xs().child(tokens.to_string()))
                    .child(
                        div()
                            .w(px(90.0))
                            .text_xs()
                            .text_right()
                            .child(format!("${cost:.4}")),
                    )
            }))
            .into_any_element()
    }
}

impl Render for Dialogs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = Rc::new(cx.weak_entity());
        let terminal = self.render_terminal(window, cx).into_any_element();
        let agents = self.render_agents(&weak, cx).into_any_element();
        let usage = self.render_usage(&weak, cx).into_any_element();
        let history = self.render_history(window, &weak, cx).into_any_element();
        let models = if self.active == Some(DialogKind::Models) {
            self.models.clone().into_any_element()
        } else {
            div().into_any_element()
        };
        let settings = if self.active == Some(DialogKind::Settings) {
            self.settings
                .clone()
                .map(IntoElement::into_any_element)
                .unwrap_or_else(|| div().child("设置尚未初始化").into_any_element())
        } else {
            div().into_any_element()
        };
        let diagnostics = self.render_diagnostics(&weak, cx).into_any_element();
        let feedback = self.render_feedback(&weak, cx).into_any_element();
        div()
            .absolute()
            .inset_0()
            .child(self.dialog(
                "dialog-terminal",
                "终端",
                DialogKind::Terminal,
                terminal,
                cx,
            ))
            .child(self.dialog("dialog-agents", "智能体", DialogKind::Agents, agents, cx))
            .child(self.dialog("dialog-usage", "用量统计", DialogKind::Usage, usage, cx))
            .child(self.dialog(
                "dialog-history",
                "历史会话",
                DialogKind::History,
                history,
                cx,
            ))
            .child(self.dialog("dialog-models", "模型管理", DialogKind::Models, models, cx))
            .child(self.dialog(
                "dialog-settings",
                "设置",
                DialogKind::Settings,
                settings,
                cx,
            ))
            .child(self.dialog(
                "dialog-diagnostics",
                "诊断",
                DialogKind::Diagnostics,
                diagnostics,
                cx,
            ))
            .child(self.dialog(
                "dialog-feedback",
                "反馈",
                DialogKind::Feedback,
                feedback,
                cx,
            ))
    }
}

#[derive(Clone)]
pub struct DiagnosticsSnapshot {
    pub status: StatusSnapshot,
    pub writer_lock: Option<PathBuf>,
    pub writer_read_only: bool,
    pub log_tail: Option<String>,
}

impl Dialogs {
    /// 反馈：诊断文本 + 日志尾，可一键复制或带日志复制。
    fn render_feedback(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<Self>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let snapshot = self.diagnostics.clone();
        let summary = feedback_summary(snapshot.as_ref());
        let with_logs = feedback_with_logs(snapshot.as_ref());
        div()
            .id("dialog-feedback-content")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .whitespace_normal()
                    .child("反馈问题时请附上诊断信息，便于定位环境差异。"),
            )
            .child(
                div()
                    .id("dialog-feedback-summary")
                    .test_support()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(p.bg_base)
                    .text_xs()
                    .whitespace_normal()
                    .child(summary.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyButton::new("dialog-feedback-copy-summary")
                            .label("复制诊断信息")
                            .on_click({
                                let text = summary.clone();
                                move |_, cx| {
                                    my_gpui_kit::services::copy_text(cx, text.clone());
                                    my_gpui_kit::services::toast(
                                        cx,
                                        "已复制诊断信息",
                                        my_gpui_kit::ToastOptions {
                                            kind: Some(my_gpui_kit::FeedbackKind::Success),
                                            ..Default::default()
                                        },
                                    );
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-feedback-copy-logs")
                            .label("复制日志")
                            .on_click({
                                let text = with_logs.clone();
                                move |_, cx| {
                                    my_gpui_kit::services::copy_text(cx, text.clone());
                                    my_gpui_kit::services::toast(
                                        cx,
                                        "已复制诊断信息与日志",
                                        my_gpui_kit::ToastOptions {
                                            kind: Some(my_gpui_kit::FeedbackKind::Success),
                                            ..Default::default()
                                        },
                                    );
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-feedback-open-logs")
                            .label("打开日志目录")
                            .ghost()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    let dir = weak
                                        .upgrade()
                                        .map(|entity| entity.read(cx)._status.log_dir.clone());
                                    if let Some(dir) = dir {
                                        if let Err(error) = open_directory(&dir) {
                                            my_gpui_kit::services::toast(
                                                cx,
                                                format!("打开目录失败：{error}"),
                                                my_gpui_kit::ToastOptions {
                                                    kind: Some(my_gpui_kit::FeedbackKind::Error),
                                                    ..Default::default()
                                                },
                                            );
                                        }
                                    }
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("dialog-feedback-new-issue")
                            .label("新建 Issue")
                            .primary()
                            .on_click(|_, _| {
                                const ISSUE: &str =
                                    "https://gitee.com/argustang/omp-desktop/issues/new";
                                #[cfg(windows)]
                                {
                                    let _ =
                                        std::process::Command::new("explorer").arg(ISSUE).spawn();
                                }
                            }),
                    ),
            )
            .child(div().text_xs().text_color(p.text_tertiary).child(
                match snapshot.and_then(|value| value.log_tail) {
                    Some(_) => "日志：已附带最近 64 KiB",
                    None => "日志：未找到日志文件",
                },
            ))
    }

    fn render_diagnostics(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<Self>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let snapshot = self.diagnostics.clone();
        div()
            .id("dialog-diagnostics-content")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                my_gpui_kit::MyButton::new("dialog-diagnostics-refresh")
                    .label("刷新诊断")
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(entity) = weak.upgrade() {
                                entity.update(cx, |this, _| this.refresh_diagnostics());
                            }
                        }
                    }),
            )
            .when_some(snapshot, |this, snapshot| {
                let status = snapshot.status;
                let rows = [
                    ("应用版本", status.app_version.to_string()),
                    ("omp 版本", status.omp_version.clone()),
                    ("运行环境", status.health_text().to_string()),
                    (
                        "omp 可执行路径",
                        status
                            .omp_executable
                            .clone()
                            .unwrap_or_else(|| "缺失".into()),
                    ),
                    ("数据目录", status.data_dir.display().to_string()),
                    ("日志目录", status.log_dir.display().to_string()),
                    (
                        "writer.lock",
                        snapshot
                            .writer_lock
                            .as_ref()
                            .map(|path| path.display().to_string())
                            .unwrap_or_else(|| "状态目录不可用".into()),
                    ),
                    (
                        "写入状态",
                        if snapshot.writer_read_only {
                            "只读".into()
                        } else {
                            "可写".into()
                        },
                    ),
                    (
                        "最近日志",
                        snapshot.log_tail.unwrap_or_else(|| "暂无日志".into()),
                    ),
                ];
                let mut body = div();
                for (label, value) in rows {
                    body = body.child(
                        my_gpui_kit::MyFieldRow::new(label)
                            .child(div().text_xs().whitespace_normal().child(value)),
                    );
                }
                this.child(body)
                    .children(status.runtime_error.clone().map(|error| {
                        my_gpui_kit::MyAlert::new("dialog-diagnostics-error", error)
                            .title("运行错误")
                            .tone(my_gpui_kit::MyTone::Danger)
                    }))
            })
            .when(self.diagnostics.is_none(), |this| {
                this.child(div().text_xs().child("尚未读取诊断状态"))
            })
    }
}
/// 反馈用的诊断摘要：应用 / 平台 / omp 版本与目录。
pub fn feedback_summary(snapshot: Option<&DiagnosticsSnapshot>) -> String {
    let Some(snapshot) = snapshot else {
        return "诊断信息尚未就绪".into();
    };
    let status = &snapshot.status;
    let channel = if crate::APP_IDENTIFIER.ends_with(".test") {
        "test"
    } else {
        "stable"
    };
    format!(
        "应用版本：{}\n构建通道：{channel}\n平台：{} / {}\n架构：{}\nomp 版本：{}\n数据目录：{}\n日志目录：{}",
        status.app_version,
        std::env::consts::OS,
        status.architecture,
        status.runtime_arch,
        status.omp_version,
        status.data_dir.display(),
        status.log_dir.display(),
    )
}

/// 诊断摘要 + 日志尾；没有日志时只给摘要。
pub fn feedback_with_logs(snapshot: Option<&DiagnosticsSnapshot>) -> String {
    let mut out = feedback_summary(snapshot);
    if let Some(tail) = snapshot.and_then(|value| value.log_tail.clone()) {
        out.push_str("\n\n---- 日志（最近 64 KiB）----\n");
        out.push_str(&tail);
    }
    out
}

fn usage_card(
    id: &'static str,
    label: &'static str,
    tokens: u64,
    cost: f64,
    p: my_gpui_kit::theme::Palette,
) -> impl IntoElement {
    let _ = p;
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .rounded(px(10.0))
        .border_1()
        .border_color(p.border_subtle)
        .child(div().text_xs().text_color(p.text_secondary).child(label))
        .child(
            div()
                .text_xl()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(format!("{tokens} tokens")),
        )
        .child(
            div()
                .text_sm()
                .text_color(p.text_secondary)
                .child(format!("${cost:.4}")),
        )
}

fn summarize_usage(stats: omp_core::usage::UsageStats, today: &str) -> UsageSummary {
    let mut summary = UsageSummary::default();
    let mut groups: BTreeMap<String, (u64, f64)> = BTreeMap::new();
    for bucket in &stats.buckets {
        summary.total_tokens = summary.total_tokens.saturating_add(bucket.total);
        summary.total_cost += bucket.cost;
        let entry = groups.entry(bucket.model.clone()).or_default();
        entry.0 = entry.0.saturating_add(bucket.total);
        entry.1 += bucket.cost;
        if bucket.date == today {
            summary.today_tokens = summary.today_tokens.saturating_add(bucket.total);
            summary.today_cost += bucket.cost;
            summary.today_messages = summary.today_messages.saturating_add(bucket.messages);
        }
    }
    summary.models = groups
        .into_iter()
        .map(|(name, (tokens, cost))| (name, tokens, cost))
        .collect();
    summary
}

fn frontmatter_value(text: &str, key: &str) -> Option<String> {
    let body = text.strip_prefix("---\n")?.split("\n---").next()?;
    body.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then(|| value.trim().trim_matches(['"', '\'']).to_string())
    })
}

fn disabled_agents(dirs: &AppDirs) -> Vec<String> {
    let Ok(root) = dirs.omp_dir() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(root.join("config.yml")) else {
        return Vec::new();
    };
    let mut in_task = false;
    let mut in_list = false;
    let mut disabled = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !line.starts_with(' ') && !trimmed.starts_with('-') {
            in_task = trimmed == "task:";
            in_list = false;
        } else if in_task && trimmed == "disabledAgents:" {
            in_list = true;
        } else if in_list && trimmed.starts_with('-') {
            if let Some(value) = trimmed.strip_prefix("- ") {
                disabled.push(value.trim().trim_matches(['"', '\'']).to_string());
            }
        }
    }
    disabled
}

#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::AppContext as _;
    use omp_core::model_catalog::{ModelEntry, ModelInfo, ProviderEntry};

    fn test_dirs(home: &std::path::Path) -> AppDirs {
        AppDirs::new(
            "dialogs-test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    fn test_status() -> StatusSnapshot {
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

    #[test]
    fn model_groups_preserve_provider_order_and_filter_by_capability() {
        let providers = vec![
            ProviderEntry {
                id: "second".into(),
                models: vec![ModelEntry {
                    id: "vision".into(),
                    name: "Vision".into(),
                    context_window: 128_000,
                    max_tokens: 8192,
                    reasoning: true,
                    input: vec!["text".into(), "image".into()],
                    supports_tools: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            ProviderEntry {
                id: "first".into(),
                models: vec![ModelEntry {
                    id: "chat".into(),
                    name: "Chat".into(),
                    input: vec!["text".into()],
                    ..Default::default()
                }],
                ..Default::default()
            },
        ];
        let groups = model_dialog::filter_models(&providers, &[], "");
        assert_eq!(
            groups.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            ["second", "first"]
        );
        assert_eq!(groups[0].1[0].id, "vision");
        let image = model_dialog::filter_models(&providers, &[], "图像");
        assert_eq!(image[0].1.len(), 1);
        assert!(image[1].1.is_empty());
        let tools = model_dialog::filter_models(&providers, &[], "工具");
        assert_eq!(tools[0].1.len(), 1, "{tools:?}");
        assert!(tools[1].1.is_empty());
        assert!(model_dialog::capability_tags(&providers[0].models[0]).contains(&"推理"));
    }

    #[test]
    fn api_key_redaction_never_exposes_short_or_long_secrets() {
        assert_eq!(model_dialog::redact_key(""), "");
        assert_eq!(model_dialog::redact_key("abc"), "•••");
        assert_eq!(model_dialog::redact_key("abcd"), "••••");
        assert_eq!(model_dialog::redact_key("sk-secret-value"), "s••••e");
        let provider = ProviderEntry {
            api_key: "sk-secret-value".into(),
            ..Default::default()
        };
        let debug = format!("{provider:?}");
        assert!(!debug.contains("sk-secret-value"));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn diagnostics_missing_executable_lock_and_logs_are_explicit() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let status = StatusSnapshot {
            omp_executable: None,
            install_state: crate::InstallState::Missing,
            runtime_error: Some("omp missing".into()),
            ..test_status()
        };
        let snapshot = model_dialog::diagnostics_snapshot(&dirs, &status);
        assert_eq!(snapshot.status.omp_executable, None);
        assert_eq!(
            snapshot.writer_lock,
            Some(
                dirs.omp_dir()
                    .unwrap()
                    .join(".ompdesktop/state/writer.lock")
            )
        );
        assert!(snapshot.writer_read_only);
        assert_eq!(snapshot.log_tail, None);
        assert_eq!(
            snapshot.status.runtime_error.as_deref(),
            Some("omp missing")
        );
    }

    #[test]
    fn model_groups_merge_cli_models_without_losing_config_order() {
        let providers = vec![ProviderEntry {
            id: "p".into(),
            models: vec![ModelEntry {
                id: "local".into(),
                name: "Local".into(),
                ..Default::default()
            }],
            ..Default::default()
        }];
        let available = vec![ModelInfo {
            id: "cli".into(),
            provider: "p".into(),
            name: "CLI".into(),
            ..Default::default()
        }];
        let groups = model_dialog::filter_models(&providers, &available, "");
        assert_eq!(
            groups[0]
                .1
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            ["cli", "local"]
        );
        let filtered = model_dialog::filter_models(&providers, &available, "local");
        assert_eq!(filtered[0].1.len(), 1);
    }

    #[my_gpui_kit::test]
    fn dialog_kinds_are_mutually_exclusive(cx: &mut my_gpui_kit::TestAppContext) {
        cx.update(|app| my_gpui_kit::init(app));
        let temp = tempfile::tempdir().unwrap();
        let entity = cx.new(|cx| Dialogs::new(test_dirs(temp.path()), test_status(), cx));
        let kinds = [
            DialogKind::Terminal,
            DialogKind::Agents,
            DialogKind::Usage,
            DialogKind::History,
            DialogKind::Models,
            DialogKind::Settings,
            DialogKind::Diagnostics,
        ];
        for kind in kinds {
            entity.update(cx, |dialogs, cx| dialogs.open(kind, cx));
            let active = entity.update(cx, |dialogs, _| dialogs.active);
            assert_eq!(active, Some(kind));
        }
        entity.update(cx, |dialogs, _| dialogs.close());
        entity.update(cx, |dialogs, _| {
            assert_eq!(dialogs.active, None);
            assert!(dialogs.terminal.is_empty());
        });
    }

    #[my_gpui_kit::test]
    fn history_reads_and_searches_real_session_files(cx: &mut my_gpui_kit::TestAppContext) {
        cx.update(|app| my_gpui_kit::init(app));
        let temp = tempfile::tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let bucket = dirs.omp_dir().unwrap().join("sessions/local");
        std::fs::create_dir_all(&bucket).unwrap();
        std::fs::write(
            bucket.join("session.jsonl"),
            concat!(
                "{\"type\":\"title\",\"title\":\"真实历史\"}\n",
                "{\"type\":\"session\",\"id\":\"session-1\",\"timestamp\":\"2026-12-21T00:00:00Z\",\"cwd\":\"F:/demo\"}\n",
                "{\"type\":\"model_change\",\"model\":\"test-model\"}\n",
            ),
        )
        .unwrap();
        let entity = cx.new(|cx| Dialogs::new(dirs, test_status(), cx));
        entity.update(cx, |dialogs, _| dialogs.refresh_history());
        entity.update(cx, |dialogs, _| {
            assert_eq!(dialogs.history.len(), 1);
            assert_eq!(dialogs.history[0].id, "session-1");
            assert_eq!(dialogs.filtered_history().len(), 1);
            dialogs.history_query = "真实".into();
            assert_eq!(dialogs.filtered_history().len(), 1);
            dialogs.history_query = "missing".into();
            assert!(dialogs.filtered_history().is_empty());
            dialogs.history_query = "TEST-MODEL".into();
            assert_eq!(dialogs.filtered_history().len(), 1);
        });
    }

    #[my_gpui_kit::test]
    fn usage_counts_today_from_real_buckets(cx: &mut my_gpui_kit::TestAppContext) {
        cx.update(|app| my_gpui_kit::init(app));
        let temp = tempfile::tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let today = chrono::Local::now().date_naive().to_string();
        let stats = omp_core::usage::UsageStats {
            buckets: vec![
                omp_core::usage::UsageBucket {
                    date: today.clone(),
                    model: "today-model".into(),
                    total: 11,
                    cost: 0.25,
                    messages: 2,
                    ..Default::default()
                },
                omp_core::usage::UsageBucket {
                    date: "2000-01-01".into(),
                    model: "old-model".into(),
                    total: 7,
                    cost: 0.5,
                    messages: 1,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let summary = summarize_usage(stats, &today);
        assert_eq!(summary.today_tokens, 11);
        assert!((summary.today_cost - 0.25).abs() < f64::EPSILON);
        assert_eq!(summary.today_messages, 2);
        assert_eq!(summary.total_tokens, 18);
        assert!((summary.total_cost - 0.75).abs() < f64::EPSILON);
        let entity = cx.new(|cx| Dialogs::new(dirs, test_status(), cx));
        entity.update(cx, |dialogs, cx| dialogs.refresh_usage(cx));
        for _ in 0..200 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(20));
            cx.run_until_parked();
            if !cx.update(|cx| entity.read(cx).usage_loading) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        entity.update(cx, |dialogs, _| {
            assert!(dialogs.usage_error.is_none());
            assert_eq!(dialogs.usage.as_ref().unwrap().total_tokens, 0);
        });
    }

    #[my_gpui_kit::test]
    fn terminal_is_disabled_without_a_local_project(cx: &mut my_gpui_kit::TestAppContext) {
        cx.update(|app| my_gpui_kit::init(app));
        let temp = tempfile::tempdir().unwrap();
        let dirs = test_dirs(temp.path());
        let entity = cx.new(|cx| Dialogs::new(dirs, test_status(), cx));
        entity.update(cx, |dialogs, cx| {
            dialogs.set_project(Some("F:/does-not-exist".into()), cx);
            assert!(dialogs.terminal.is_empty());
            assert!(dialogs.terminal_error.is_none());
        });
        entity.update(cx, |dialogs, cx| dialogs.open(DialogKind::Terminal, cx));
        entity.update(cx, |dialogs, _| {
            assert!(dialogs.terminal.is_empty());
            assert_eq!(
                dialogs.terminal_error.as_deref(),
                Some("请先选择本地项目，再打开终端。")
            );
            assert_eq!(dialogs.active, Some(DialogKind::Terminal));
        });
    }
}

fn spawn_terminal(cwd: &std::path::Path) -> Result<TerminalTab, String> {
    let system = native_pty_system();
    let pair = system
        .openpty(PtySize {
            rows: 32,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("创建 PTY 失败：{error}"))?;
    let shell = if cfg!(windows) {
        "powershell.exe"
    } else {
        "/bin/bash"
    };
    let mut command = CommandBuilder::new(shell);
    if cfg!(windows) {
        command.arg("-NoLogo");
    }
    command.cwd(cwd);
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("启动 shell 失败：{error}"))?;
    drop(pair.slave);
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("读取终端失败：{error}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| format!("写入终端失败：{error}"))?;
    let output = Arc::new(Mutex::new(String::new()));
    let reader_output = output.clone();
    let reader_wakeup = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let wakeup = reader_wakeup.clone();
    thread::spawn(move || {
        let mut bytes = [0u8; 8192];
        let mut pending = Vec::new();
        loop {
            match reader.read(&mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    wakeup.fetch_add(1, std::sync::atomic::Ordering::Release);
                    pending.extend_from_slice(&bytes[..count]);
                    match String::from_utf8(std::mem::take(&mut pending)) {
                        Ok(text) => append_output(&reader_output, &text),
                        Err(error) => {
                            let valid = error.utf8_error().valid_up_to();
                            let bytes = error.into_bytes();
                            let text = String::from_utf8_lossy(&bytes[..valid]).into_owned();
                            append_output(&reader_output, &text);
                            pending = bytes[valid..].to_vec();
                        }
                    }
                }
            }
        }
    });
    Ok(TerminalTab {
        title: format!(
            "终端 {}",
            cwd.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("shell")
        ),
        writer: Arc::new(Mutex::new(writer)),
        child: Arc::new(Mutex::new(child)),
        output,
        revision: reader_wakeup,
    })
}

fn append_output(output: &Mutex<String>, text: &str) {
    if let Ok(mut output) = output.lock() {
        output.push_str(text);
        const MAX_BYTES: usize = 200_000;
        if output.len() > MAX_BYTES {
            let mut trim = output.len() - MAX_BYTES;
            while !output.is_char_boundary(trim) {
                trim += 1;
            }
            output.drain(..trim);
        }
    }
}

#[test]
fn append_output_caps_scrollback_on_utf8_boundary() {
    let output = Mutex::new(String::new());
    let prefix = "界".repeat(100_000);
    append_output(&output, &prefix);
    append_output(&output, "a");
    let text = output.lock().unwrap();
    assert!(text.len() <= 200_000);
    assert!(text.len() > 200_000 - "界a".len());
    assert_eq!(&text[text.len() - 1..], "a");
    for byte in text.bytes() {
        assert!(byte < 128 || matches!(byte, 0xE7 | 0x95 | 0x8C));
    }
}

fn open_directory(path: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("打开目录失败：{error}"))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("当前平台不支持打开目录".into())
    }
}
