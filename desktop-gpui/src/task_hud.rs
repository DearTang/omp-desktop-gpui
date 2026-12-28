//! 右上任务 HUD：进程 / 终端 / 我的终端 / 智能体计数芯片，展开后分块展示。
//!
//! 数据来自三处：转录里已经发生的工具调用（todo 与 shell 统计）、终端坞同步的
//! 「我的终端」快照，以及子智能体 RPC。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use omp_core::session_transcript::TranscriptMessage;
use serde_json::Value;
use omp_core::session_ui_state::SessionUiState;

use crate::workbench::{now_ms, UiEvent, Workbench};

/// 子智能体的六种状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentState {
    Running,
    Queued,
    Done,
    Failed,
    Cancelled,
    Interrupted,
    #[default]
    Unknown,
}

impl AgentState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "运行中",
            Self::Queued => "排队中",
            Self::Done => "已完成",
            Self::Failed => "失败",
            Self::Cancelled => "已取消",
            Self::Interrupted => "已中断",
            Self::Unknown => "未知",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text {
            "running" | "active" | "working" => Self::Running,
            "queued" | "pending" => Self::Queued,
            "done" | "completed" | "complete" | "success" => Self::Done,
            "failed" | "error" => Self::Failed,
            "cancelled" | "canceled" | "aborted" => Self::Cancelled,
            "interrupted" | "lost" => Self::Interrupted,
            _ => Self::Unknown,
        }
    }
}

/// 首次访问某会话的 HUD 状态时套 Tauri 默认：进程组与智能体展开，终端收起。
fn init_hud_defaults(wb: &mut Workbench, task_id: &str) {
    if wb.session_ui.peek(task_id).is_none() {
        let state = wb.session_ui.get_or_insert(task_id);
        state.hud_proc_open = true;
        state.hud_agents_open = true;
    }
}

/// 一个子智能体条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEntry {
    pub id: String,
    pub name: String,
    pub state: AgentState,
    pub summary: String,
    /// 是否来自快照（快照外的条目没有取消按钮）。
    pub from_snapshot: bool,
    /// 是否作为后台子智能体运行。
    pub background: bool,
    // 起始 / 已结束耗时（毫秒）：只有帧来源的条目才有，快照条目留空（与 Tauri 快照兜底同口径）。
    pub started_at: Option<i64>,
    pub duration_ms: Option<i64>,
}

/// 一条待办。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoItem {
    pub text: String,
    pub status: String,
    /// 所属 phase 名；空串归入「未分组」。
    pub phase: String,
    /// 阻塞说明（待办被卡住的原因）。
    pub blocker: Option<String>,
}

/// 一个 phase 分组。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoPhase {
    pub name: String,
    pub tasks: Vec<TodoItem>,
}

/// 一条 shell 工具运行记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRun {
    pub id: String,
    pub command: String,
    /// `running` / `success` / `failed` / `cancelled`。
    pub status: String,
    pub started_at: i64,
    pub completed_at: Option<i64>,
    pub duration_ms: Option<i64>,
    pub background: bool,
}

impl TerminalRun {
    pub fn is_running(&self) -> bool {
        self.status == "running"
    }

    pub fn status_label(&self) -> &'static str {
        match self.status.as_str() {
            "running" => "运行中",
            "success" => "已完成",
            "failed" => "失败",
            "cancelled" => "已取消",
            _ => "未知",
        }
    }
}

/// 智能体完成数 / 总数（Tauri agentsDone = 总数 - 运行中）。
pub(crate) fn agent_progress(agents: &[AgentEntry]) -> (usize, usize) {
    let running = agents
        .iter()
        .filter(|agent| agent.state == AgentState::Running)
        .count();
    (agents.len() - running, agents.len())
}

/// `todo_auto_clear` 清理点（该会话当时的消息数）是否覆盖当前待办：
/// 最后一条待办消息早于清理点则隐藏，之后新出现的待办不受影响。
pub(crate) fn todo_cleared_after_clear(summary: &HudSummary, cleared_at: Option<usize>) -> bool {
    cleared_at.is_some_and(|at| summary.todo_message_index.is_none_or(|index| index < at))
}

/// HUD 概览：全部由转录、终端坞与子智能体快照推导。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HudSummary {
    pub todos: Vec<TodoItem>,
    /// 按出现顺序分组的 phase 列表。
    pub phases: Vec<TodoPhase>,
    /// 最后一条带待办的转录消息下标（todo_auto_clear 之后用它判断待办是否已重新出现）。
    pub todo_message_index: Option<usize>,
    pub bash_ok: usize,
    pub bash_failed: usize,
    pub recent_commands: Vec<String>,
    /// 本会话全部 shell 工具调用（按时间先后）。
    pub runs: Vec<TerminalRun>,
    pub agents: Vec<AgentEntry>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HudSection {
    Todos,
    Bash,
    Agents,
    Terminals,
}

pub struct TaskHud {
    workbench: Entity<Workbench>,
    agents: Vec<AgentEntry>,
    requested: bool,
    error: Option<String>,
    _sub: Subscription,
    ticking: bool,
    /// 收到 todo_auto_clear 帧的会话 → 渲染时记下的消息数：只隐藏这之前的待办（按会话维护），
    /// 之后新出现的待办重新显示；回调里不回读 Workbench，先排队到渲染时再取长度。
    todos_cleared: std::collections::HashMap<String, usize>,
    todo_clear_queue: Vec<String>,
}

impl TaskHud {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this, _, event: &UiEvent, cx| match event {
            UiEvent::RpcResult {
                command, result, ..
            } if command == "get_subagents" => match result {
                Ok(payload) => {
                    this.agents = parse_subagents(payload);
                    this.requested = true;
                    this.error = None;
                    cx.notify();
                    this.ensure_tick(cx);
                }
                Err(error) => {
                    this.error = Some(format!("读取子智能体失败：{error}"));
                    this.requested = true;
                    cx.notify();
                }
            },
            UiEvent::RpcResult {
                command, result, ..
            } if command == "abort_bash" => {
                if let Err(error) = result {
                    this.error = Some(format!("停止终端失败：{error}"));
                    cx.notify();
                }
            }
            UiEvent::Frame { frame, task_id, .. } => {
                // omp 判定计划作废并清空待办（无字段帧）：面板同步清掉，不留残影。
                if frame.get("type").and_then(Value::as_str) == Some("todo_auto_clear") {
                    this.todo_clear_queue.push(task_id.clone());
                } else if merge_agent_frame(&mut this.agents, frame) {
                    this.ensure_tick(cx);
                }
                cx.notify();
            }
            _ => {}
        });
        Self {
            workbench,
            agents: Vec::new(),
            requested: false,
            error: None,
            _sub: sub,
            ticking: false,
            todos_cleared: Default::default(),
            todo_clear_queue: Vec::new(),
        }
    }

    /// 有运行中子智能体时每秒重绘，驱动「已运行 x 分 x 秒」；没有就停表。
    fn ensure_tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking || !self.agents.iter().any(|agent| agent.state == AgentState::Running) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            let Some(view) = this.upgrade() else { break };
            let keep = view.update(cx, |this, cx| {
                let running = this.agents.iter().any(|agent| agent.state == AgentState::Running);
                this.ticking = running;
                if running {
                    cx.notify();
                }
                running
            });
            if !keep {
                break;
            }
        })
        .detach();
    }

    fn request_agents(&mut self, cx: &mut Context<Self>) {
        if self.requested {
            return;
        }
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            return;
        };
        self.requested = true;
        self.workbench
            .read(cx)
            .actor
            .send(crate::session_actor::Command::Rpc {
                task_id,
                command: "get_subagents".into(),
                params: Value::Null,
                tag: "hud-subagents".into(),
            });
    }

    /// 计数芯片点击：切换对应分组展开；展开时若 HUD 处于折叠态顺便展开 HUD。
    fn toggle_section(&mut self, section: HudSection, cx: &mut Context<Self>) {
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            return;
        };
        self.workbench.update(cx, |wb, cx| {
            init_hud_defaults(wb, &task_id);
            wb.session_ui.mutate(&task_id, |state| {
                let flag = match section {
                    HudSection::Todos => &mut state.hud_proc_open,
                    HudSection::Bash => &mut state.hud_terminal_open,
                    HudSection::Agents => &mut state.hud_agents_open,
                    HudSection::Terminals => &mut state.hud_my_terminal_open,
                };
                *flag = !*flag;
                // 展开某分组时顺便展开处于折叠态的 HUD。
                if *flag {
                    state.hud_collapsed = false;
                }
            });
            cx.notify();
        });
        cx.notify();
    }

    /// HUD 各分组开关按会话记在 `SessionUiRegistry`。
    fn hud_state(&self, cx: &mut Context<Self>, field: fn(&SessionUiState) -> bool) -> bool {
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            return false;
        };
        self.workbench.update(cx, |wb, _| init_hud_defaults(wb, &task_id));
        self.workbench
            .read(cx)
            .session_ui
            .peek(&task_id)
            .is_some_and(field)
    }

    fn proc_open(&self, cx: &mut Context<Self>) -> bool {
        self.hud_state(cx, |s| s.hud_proc_open)
    }
    fn bash_open(&self, cx: &mut Context<Self>) -> bool {
        self.hud_state(cx, |s| s.hud_terminal_open)
    }
    fn agents_open(&self, cx: &mut Context<Self>) -> bool {
        self.hud_state(cx, |s| s.hud_agents_open)
    }
    fn my_terminal_open(&self, cx: &mut Context<Self>) -> bool {
        self.hud_state(cx, |s| s.hud_my_terminal_open)
    }
}

impl Render for TaskHud {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.request_agents(cx);
        self.ensure_tick(cx);
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let collapsed = self
            .workbench
            .read(cx)
            .active_id
            .as_ref()
            .and_then(|id| self.workbench.read(cx).session_ui.peek(id))
            .is_some_and(|state| state.hud_collapsed);
        let active = self.workbench.read(cx).active_id.is_some();
        if !active {
            return div().into_any_element();
        }
        let workbench = self.workbench.read(cx);
        for task_id in self.todo_clear_queue.drain(..) {
            if let Some(transcript) = workbench.transcripts.get(&task_id) {
                self.todos_cleared
                    .insert(task_id, transcript.messages.len());
            }
        }
        let active_id = workbench.active_id.clone();
        let messages = active_id
            .as_ref()
            .and_then(|id| workbench.transcripts.get(id))
            .map(|transcript| transcript.messages.clone())
            .unwrap_or_default();
        let mut summary = summarize(&messages);
        // omp 判定计划作废（todo_auto_clear）后只隐藏该会话清理点之前的待办，之后新出现的待办重新显示。
        if let Some(id) = active_id.as_ref() {
            if let Some(cleared_at) = self.todos_cleared.get(id).copied() {
                if todo_cleared_after_clear(&summary, Some(cleared_at)) {
                    summary.todos.clear();
                    summary.phases.clear();
                } else {
                    self.todos_cleared.remove(id);
                }
            }
        }
        summary.agents = self.agents.clone();
        let my_terminals = self.workbench.read(cx).my_terminal_tabs.clone();
        let focused_run = self.workbench.read(cx).focused_hud_run.clone();
        let focused_agent = self.workbench.read(cx).focused_hud_agent.clone();

        let todo_done = summary
            .todos
            .iter()
            .filter(|todo| todo.status == "completed")
            .count();
        let todo_total = summary.todos.len();
        let runs = summary.runs.clone();
        let run_done = runs.iter().filter(|run| !run.is_running()).count();
        let run_running = runs.len() - run_done;
        let my_total = my_terminals.len();
        let my_running = my_terminals.iter().filter(|(_, alive)| *alive).count();
        // 智能体芯片与区块显示「已完成 / 总数」（Tauri agentsDone = 总数 - 运行中）。
        let (agent_done, agent_total) = agent_progress(&summary.agents);
        let now = now_ms();

        let workbench = self.workbench.clone();
        let view = cx.entity();
        let error = self.error.clone();
        let session_running = self
            .workbench
            .read(cx)
            .active_id
            .as_ref()
            .and_then(|id| self.workbench.read(cx).running.get(id))
            .copied()
            .unwrap_or(false);

        let chip = |id: &'static str,
                    icon: &'static str,
                    label: &'static str,
                    value: String,
                    active: bool,
                    section: HudSection| {
            let view = view.clone();
            div()
                .id(id)
                .test_support()
                .flex()
                .items_center()
                .gap_1()
                .px_1()
                .py_1()
                .rounded(px(6.0))
                .cursor_pointer()
                .text_xs()
                .bg(if active { p.accent_subtle } else { p.bg_elevated })
                .child(
                    my_gpui_kit::MyIcon::new(icon)
                        .size(px(crate::ui_metrics::icon::TINY))
                        .color(p.text_secondary),
                )
                .child(div().text_color(p.text_tertiary).child(label))
                .child(div().text_color(p.text_primary).child(value))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.toggle_section(section, cx));
                })
        };

        // 外框只负责宽高上限与外观；滚动放在内层：overflow_y_scrollbar 的包装层
        // 带 size_full，会把卡片撑满右侧悬浮栏的全部高度（内容少时底部一大片空白）。
        let shell = div()
            .id("task-hud")
            .w(px(320.0))
            .max_h(px(480.0))
            // 在右侧悬浮栏里允许被压缩到可用高度，内部滚动（min-height auto 会顶住不缩）。
            .min_h(px(0.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(p.border_base)
            // 实底而不是 65% 半透明：面板浮在消息流上方，透出底下的正文会糊成一片。
            .bg(p.bg_elevated)
            .flex()
            .flex_col()
            .overflow_hidden();
        let mut card = div()
            .id("task-hud-body")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll();
        card = card.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                    .children((todo_total > 0).then(|| {
                        chip(
                            "task-hud-chip-proc",
                            "List",
                            "进程",
                            format!("{todo_done}/{todo_total}"),
                            self.proc_open(cx),
                            HudSection::Todos,
                        )
                    }))
                    .children((!runs.is_empty()).then(|| {
                        chip(
                            "task-hud-chip-terminal",
                            "Terminal",
                            "终端",
                            format!("{run_done}/{}", runs.len()),
                            self.bash_open(cx),
                            HudSection::Bash,
                        )
                    }))
                    .children((my_total > 0).then(|| {
                        chip(
                            "task-hud-chip-my-terminal",
                            "Monitor",
                            "我的终端",
                            format!("{my_running}/{my_total}"),
                            self.my_terminal_open(cx),
                            HudSection::Terminals,
                        )
                    }))
                    .children((agent_total > 0).then(|| {
                        chip(
                            "task-hud-chip-agents",
                            "Robot",
                            "智能体",
                            format!("{agent_done}/{agent_total}"),
                            self.agents_open(cx),
                            HudSection::Agents,
                        )
                    }))
                    .child(div().flex_1())
                    .child(
                        my_gpui_kit::MyIconButton::new(
                            "task-hud-toggle",
                            if collapsed { "ArrowDown" } else { "ArrowUp" },
                        )
                        .size(px(crate::ui_metrics::icon::BUTTON))
                        .accessibility_label(if collapsed {
                            "展开任务面板"
                        } else {
                            "折叠任务面板"
                        })
                        .tooltip(if collapsed {
                            "展开任务面板"
                        } else {
                            "折叠任务面板"
                        })
                        .on_click({
                            let workbench = workbench.clone();
                            move |_, cx| {
                                workbench.update(cx, |wb, cx| {
                                    cx.emit(UiEvent::ToggleTaskHud);
                                    cx.notify();
                                });
                            }
                        }),
                    ),
            );
        if collapsed {
            return shell.child(card).into_any_element();
        }
        if let Some(error) = error {
            card = card.child(
                div()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error),
            );
        }

        // 我的终端：终端坞同步的标签快照，点击打开终端坞。
        if my_total > 0 {
            let terminals_open = self.my_terminal_open(cx);
            let rows: Vec<_> = my_terminals.clone();
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .pb_1()
                    .child(
                        div()
                            .id("task-hud-terminals")
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(if terminals_open { "▾ 我的终端" } else { "▸ 我的终端" })
                            .child(
                                div()
                                    .text_color(p.text_secondary)
                                    .child(format!("{my_running}/{my_total}")),
                            )
                            .when(my_running > 0, |this| {
                                this.child(
                                    div()
                                        .px_1()
                                        .rounded(px(4.0))
                                        .bg(p.success_subtle)
                                        .text_color(p.success_text)
                                        .child("运行中"),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("task-hud-open-terminal")
                                    .px_1()
                                    .rounded(px(4.0))
                                    .bg(p.accent_subtle)
                                    .text_color(p.accent)
                                    .child("打开终端")
                                    .on_click({
                                        let workbench = workbench.clone();
                                        move |_, _, cx| {
                                            workbench.update(cx, |wb, cx| {
                                                wb.terminal_dock = true;
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.toggle_section(HudSection::Terminals, cx);
                                    });
                                }
                            }),
                    )
                    .when(terminals_open, |this| {
                        this.children(rows.iter().enumerate().map(|(index, (title, alive))| {
                            let workbench = workbench.clone();
                            div()
                                .id(SharedString::from(format!("task-hud-terminal-{index}")))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .cursor_pointer()
                                .child(
                                    div().text_color(if *alive {
                                        p.success_text
                                    } else {
                                        p.text_tertiary
                                    }),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_color(p.text_primary)
                                        .child(title.clone()),
                                )
                                .child(
                                    div()
                                        .px_1()
                                        .rounded(px(4.0))
                                        .bg(if *alive { p.success_subtle } else { p.bg_elevated })
                                        .text_color(if *alive {
                                            p.success_text
                                        } else {
                                            p.text_tertiary
                                        })
                                        .child(if *alive { "运行中" } else { "已退出" }),
                                )
                                .on_click(move |_, _, cx| {
                                    workbench.update(cx, |wb, cx| {
                                        wb.terminal_dock = true;
                                        cx.notify();
                                    });
                                })
                        }))
                    }),
            );
        }

        // 进程（待办，按 phase 分组）
        let todos_open = self.proc_open(cx);
        let phases = summary.phases.clone();
        // 三个区块与芯片同一门控：没有对应条目时整块不渲染（Tauri v-if count > 0）。
        if todo_total > 0 {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .pb_1()
                    .child(
                        div()
                            .id("task-hud-todos")
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(if todos_open { "▾ 进程" } else { "▸ 进程" })
                            .child(div().text_color(p.text_secondary).child(format!(
                                "{todo_done}/{todo_total}"
                            )))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.toggle_section(HudSection::Todos, cx);
                                    });
                                }
                            })
                            .cursor_pointer(),
                    )
                    .when(todos_open, |this| {
                        let mut remaining = 8usize;
                        let mut groups = Vec::new();
                        for phase in &phases {
                            if remaining == 0 {
                                break;
                            }
                            let phase_done = phase
                                .tasks
                                .iter()
                                .filter(|todo| todo.status == "completed")
                                .count();
                            let mut group = div().flex().flex_col().gap_1().child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child(phase.name.clone())
                                    .child(format!("{phase_done}/{}", phase.tasks.len())),
                            );
                            for todo in phase.tasks.iter().take(remaining) {
                                remaining -= 1;
                                // 会话已空闲仍停在 in_progress 的待办：展示为「已中断」（Tauri isPaused）。
                                let paused =
                                    todo.status == "in_progress" && !session_running;
                                group = group.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .text_color(if todo.status == "completed" {
                                            p.text_tertiary
                                        } else {
                                            p.text_primary
                                        })
                                        .child(match todo.status.as_str() {
                                            "completed" => "✓",
                                            "in_progress" | "running" if paused => "⏸",
                                            "in_progress" | "running" => "◐",
                                            _ => "○",
                                        })
                                        .child(div().min_w_0().truncate().child(todo.text.clone()))
                                        .when(todo.blocker.is_some(), |this| {
                                            this.child(
                                                div()
                                                    .px_1()
                                                    .rounded(px(4.0))
                                                    .bg(p.danger_subtle)
                                                    .text_color(p.danger_text)
                                                    .child("阻塞"),
                                            )
                                        }),
                                );
                                if remaining == 0 {
                                    break;
                                }
                            }
                            groups.push(group);
                        }
                        this.children(groups)
                }),
            );
            }

        // 终端：shell 运行列表 + 停止按钮
        let bash_open = self.bash_open(cx);
        if !runs.is_empty() {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .pb_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("task-hud-bash")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child(if bash_open { "▾ 终端" } else { "▸ 终端" })
                                    .child(div().text_color(p.text_secondary).child(format!(
                                        "完成 {run_done}/{} · 运行中 {run_running}",
                                        runs.len()
                                    )))
                                    .on_click({
                                        let view = view.clone();
                                        move |_, _, cx| {
                                            view.update(cx, |this, cx| {
                                                this.toggle_section(HudSection::Bash, cx);
                                            });
                                        }
                                    }),
                            )
                            .child(div().flex_1())
                            .when(run_running > 0, |this| {
                                this.child(
                                    my_gpui_kit::MyIconButton::new(
                                        "task-hud-stop-terminal",
                                        "VideoPause",
                                    )
                                    .size(px(crate::ui_metrics::icon::BUTTON))
                                    .accessibility_label("停止全部运行中的命令")
                                    .tooltip("停止全部运行中的命令")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                let result =
                                                    this.workbench.read(cx).stop_running_terminal();
                                                this.error = result.err();
                                                cx.notify();
                                            });
                                        }
                                    }),
                                )
                            }),
                    )
                    .when(bash_open, |this| {
                        this.when(runs.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child("本会话还没有终端运行"),
                            )
                        })
                        .children(runs.iter().rev().take(6).map(|run| {
                            let id = run.id.clone();
                            let select_id = id.clone();
                            let selected = focused_run.as_deref() == Some(id.as_str());
                            div()
                                .id(SharedString::from(format!("task-hud-run-{id}")))
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_1()
                                .py_1()
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .text_xs()
                                .when(selected, |this| this.bg(p.accent_subtle))
                                .child(
                                    div()
                                        .px_1()
                                        .rounded(px(4.0))
                                        .bg(match run.status.as_str() {
                                            "running" => p.accent_subtle,
                                            "failed" => p.danger_subtle,
                                            "success" => p.success_subtle,
                                            _ => p.bg_elevated,
                                        })
                                        .text_color(if run.is_running() {
                                            p.accent
                                        } else {
                                            p.text_secondary
                                        })
                                        .child(run.status_label()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .font_family("Consolas")
                                        .text_color(p.text_primary)
                                        .child(run.command.clone()),
                                )
                                .child(if run.background {
                                    "后台".to_string()
                                } else {
                                    format_duration(run_elapsed_ms(run, now))
                                })
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        let select_id = select_id.clone();
                                        view.update(cx, |this, cx| {
                                            this.workbench.update(cx, |wb, cx| {
                                                wb.select_hud_terminal_run(select_id);
                                                cx.notify();
                                            });
                                            cx.notify();
                                        });
                                    }
                                })
                        }))
                    }),
            );
            }

        // 子智能体
        let agents_open = self.agents_open(cx);
        if agent_total > 0 {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .pb_2()
                    .child(
                        div()
                            .id("task-hud-agents")
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(if agents_open {
                                "▾ 智能体"
                            } else {
                                "▸ 智能体"
                            })
                            .child(
                                div()
                                    .text_color(p.text_secondary)
                                    .child(format!("{agent_done}/{agent_total}")),
                            )
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.toggle_section(HudSection::Agents, cx);
                                    });
                                }
                            })
                            .cursor_pointer(),
                    )
                    .when(agents_open, |this| {
                        this.children(summary.agents.iter().take(6).map(|agent| {
                            let cancel_id = agent.id.clone();
                            let select_id = agent.id.clone();
                            let workbench = workbench.clone();
                            let cancellable = agent.from_snapshot && agent.state == AgentState::Running;
                            // 回合已结束仍无终态 → 按 Tauri 口径显示「已中断」。
                            let state = if agent.state == AgentState::Running && !session_running {
                                AgentState::Interrupted
                            } else {
                                agent.state
                            };
                            let elapsed = agent_elapsed_ms(agent, now).map(|ms| omp_core::turn_stats::format_duration_long(ms));
                            let selected = focused_agent.as_deref() == Some(agent.id.as_str());
                            div()
                                .id(SharedString::from(format!("task-hud-agent-{}", agent.id)))
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_1()
                                .py_1()
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .text_xs()
                                .when(selected, |this| this.bg(p.accent_subtle))
                                .child(
                                    div()
                                        .px_1()
                                        .rounded(px(4.0))
                                        .bg(match state {
                                            AgentState::Running => p.accent_subtle,
                                            AgentState::Failed => p.danger_subtle,
                                            AgentState::Done => p.success_subtle,
                                            _ => p.bg_elevated,
                                        })
                                        .child(state.label()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_color(p.text_primary)
                                        .child(if agent.name.is_empty() {
                                            agent.summary.clone()
                                        } else {
                                            agent.name.clone()
                                        }),
                                )
                                .when_some(elapsed, |this, elapsed| {
                                    this.child(
                                        div()
                                            .id(SharedString::from(format!("task-hud-agent-elapsed-{}", agent.id)))
                                            .text_color(p.text_secondary)
                                            .child(if state == AgentState::Running {
                                                format!("已运行 {elapsed}")
                                            } else {
                                                format!("耗时 {elapsed}")
                                            }),
                                    )
                                })
                                .when(agent.background, |this| {
                                    this.child(
                                        div()
                                            .px_1()
                                            .rounded(px(4.0))
                                            .bg(p.bg_elevated)
                                            .text_color(p.text_secondary)
                                            .child("后台"),
                                    )
                                })
                                .when(cancellable, |this| {
                                    this.child(
                                        my_gpui_kit::MyIconButton::new(
                                            SharedString::from(format!("task-hud-cancel-{cancel_id}")),
                                            "Close",
                                        )
                                        .size(px(crate::ui_metrics::icon::BUTTON))
                                        .accessibility_label("停止这个子智能体")
                                        .tooltip("停止这个子智能体")
                                        .on_click(move |_, cx| {
                                            workbench.update(cx, |wb, cx| {
                                                if let Some(task_id) = wb.active_id.clone() {
                                                    wb.actor.send(crate::session_actor::Command::Rpc {
                                                        task_id,
                                                        command: "cancel_subagent".into(),
                                                        params: serde_json::json!({ "subagentId": cancel_id }),
                                                        tag: "hud-cancel".into(),
                                                    });
                                                }
                                                cx.notify();
                                            });
                                        }),
                                    )
                                })
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        let select_id = select_id.clone();
                                        view.update(cx, |this, cx| {
                                            this.workbench.update(cx, |wb, cx| {
                                                wb.select_hud_agent(select_id);
                                                cx.notify();
                                            });
                                            cx.notify();
                                        });
                                    }
                                })
                        }))
                }),
            );
            }
        shell.child(card).into_any_element()
    }
}

fn parse_todo_item(value: &Value, default_phase: &str, default_status: &str) -> Option<TodoItem> {
    let text = value
        .get("content")
        .or_else(|| value.get("text"))
        .and_then(Value::as_str)?
        .to_owned();
    let phase = value
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or(default_phase)
        .to_owned();
    let blocker = value
        .get("blocker")
        .or_else(|| value.get("blocked_reason"))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or(default_status)
        .to_owned();
    Some(TodoItem {
        text,
        status,
        phase,
        blocker,
    })
}

/// 从 todo 工具参数里解析待办：兼容扁平 `todos`（条目可带 `phase`）与 `phases[{name,tasks}]`。
pub fn parse_todo_args(args: &Value) -> Vec<TodoItem> {
    let default_phase = args
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let default_status = args
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("pending");
    let mut items = Vec::new();
    if let Some(todos) = args.get("todos").and_then(Value::as_array) {
        items.extend(
            todos
                .iter()
                .filter_map(|todo| parse_todo_item(todo, &default_phase, default_status)),
        );
    } else if let Some(phases) = args.get("phases").and_then(Value::as_array) {
        for phase in phases {
            let name = phase
                .get("name")
                .or_else(|| phase.get("phase"))
                .and_then(Value::as_str)
                .unwrap_or(&default_phase)
                .to_owned();
            if let Some(tasks) = phase
                .get("tasks")
                .or_else(|| phase.get("todos"))
                .and_then(Value::as_array)
            {
                items.extend(
                    tasks
                        .iter()
                        .filter_map(|task| parse_todo_item(task, &name, default_status)),
                );
            }
        }
    }
    items
}

/// 按 phase 首次出现顺序分组；空 phase 名归入「未分组」。
pub fn group_phases(todos: &[TodoItem]) -> Vec<TodoPhase> {
    let mut phases: Vec<TodoPhase> = Vec::new();
    for todo in todos {
        let name = if todo.phase.is_empty() {
            "未分组".to_string()
        } else {
            todo.phase.clone()
        };
        match phases.iter_mut().find(|phase| phase.name == name) {
            Some(phase) => phase.tasks.push(todo.clone()),
            None => phases.push(TodoPhase {
                name,
                tasks: vec![todo.clone()],
            }),
        }
    }
    phases
}

/// 把毫秒时长格式化成紧凑文本：`340ms` / `12.3s` / `2m05s`。
pub fn format_duration(ms: i64) -> String {
    let ms = ms.max(0);
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{}m{:02}s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

/// 运行耗时：优先转录里的 `duration_ms`，否则用完成时间，运行中则按当前时间算。
pub fn run_elapsed_ms(run: &TerminalRun, now_ms: i64) -> i64 {
    if let Some(ms) = run.duration_ms {
        return ms.max(0);
    }
    match run.completed_at {
        Some(end) => (end - run.started_at).max(0),
        None if run.is_running() => (now_ms - run.started_at).max(0),
        None => 0,
    }
}

/// 从转录里投影出待办、phase 分组与 shell 运行记录。
pub fn summarize(messages: &[TranscriptMessage]) -> HudSummary {
    let mut summary = HudSummary::default();
    for (index, message) in messages.iter().enumerate() {
        let Some(name) = message.tool_name.as_deref() else {
            continue;
        };
        let lower = name.to_lowercase();
        if lower.contains("todo") {
            if let Some(args) = message.tool_args.as_ref() {
                let todos = parse_todo_args(args);
                if !todos.is_empty() {
                    summary.todos = todos;
                    summary.todo_message_index = Some(index);
                }
            }
            continue;
        }
        if lower.contains("bash") || lower.contains("shell") || lower.contains("powershell") {
            if message.is_error {
                summary.bash_failed += 1;
            } else if message.tool_status.as_deref() == Some("success") {
                summary.bash_ok += 1;
            }
            let args = message.tool_args.as_ref();
            let raw_command = args
                .and_then(|args| args.get("command").or_else(|| args.get("cmd")))
                .and_then(Value::as_str);
            if let Some(command) = raw_command {
                summary
                    .recent_commands
                    .push(command.lines().next().unwrap_or(command).to_owned());
            }
            let background = args
                .and_then(|args| {
                    args.get("background")
                        .or_else(|| args.get("run_in_background"))
                })
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let status = if message.interrupted {
                "cancelled"
            } else if message.is_error || message.tool_status.as_deref() == Some("error") {
                "failed"
            } else if message.tool_status.as_deref() == Some("success")
                || message.completed_at.is_some()
            {
                "success"
            } else {
                "running"
            };
            summary.runs.push(TerminalRun {
                id: message.id.clone(),
                command: raw_command
                    .map(|command| command.lines().next().unwrap_or(command).to_owned())
                    .unwrap_or_else(|| "命令".to_string()),
                status: status.to_string(),
                started_at: message.created_at,
                completed_at: message.completed_at.or_else(|| {
                    message
                        .duration_ms
                        .map(|duration| message.created_at + duration)
                }),
                duration_ms: message.duration_ms,
                background,
            });
        }
    }
    summary.recent_commands.truncate(5);
    summary.phases = group_phases(&summary.todos);
    summary
}

/// `get_subagents` 的 payload → 条目。
pub fn parse_subagents(payload: &Value) -> Vec<AgentEntry> {
    payload
        .get("subagents")
        .or_else(|| payload.get("agents"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.to_owned();
            Some(AgentEntry {
                id,
                name: item
                    .get("name")
                    .or_else(|| item.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                state: AgentState::parse(
                    item.get("state")
                        .or_else(|| item.get("status"))
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                ),
                summary: item
                    .get("task")
                    .or_else(|| item.get("summary"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                from_snapshot: true,
                background: item
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                started_at: None,
                duration_ms: None,
            })
        })
        .collect()
}

/// 子智能体已运行 / 已耗时（ms）：有耗时直接用，否则只在运行中按起始时刻现算。
pub fn agent_elapsed_ms(agent: &AgentEntry, now: i64) -> Option<i64> {
    agent.duration_ms.or_else(|| {
        (agent.state == AgentState::Running)
            .then(|| agent.started_at.map(|start| (now - start).max(0)))
            .flatten()
    })
}

impl AgentEntry {
    /// 状态迁移并补时间：进入运行态记起始，离开运行态冻结耗时。
    fn transition(&mut self, next: AgentState, now: i64) {
        if next == AgentState::Running && self.started_at.is_none() {
            self.started_at = Some(now);
        }
        if self.state == AgentState::Running && next != AgentState::Running {
            self.duration_ms = Some(now - self.started_at.unwrap_or(now));
        }
        self.state = next;
    }
}

/// 把一帧 `subagent_lifecycle` / `subagent_progress` 归并进列表；返回是否有变化。
pub fn merge_agent_frame(agents: &mut Vec<AgentEntry>, frame: &Value) -> bool {
    let kind = frame
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !matches!(kind, "subagent_lifecycle" | "subagent_progress") {
        return false;
    }
    let payload = frame.get("payload").or_else(|| frame.get("subagent"));
    let Some(payload) = payload else { return false };
    let id = payload
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| {
            payload
                .get("progress")
                .and_then(|progress| progress.get("id"))
                .and_then(Value::as_str)
        })
        .map(str::to_owned);
    let state = payload
        .get("state")
        .or_else(|| payload.get("status"))
        .or_else(|| {
            payload
                .get("progress")
                .and_then(|progress| progress.get("state"))
        })
        .and_then(Value::as_str)
        .map(AgentState::parse);
    let background = payload.get("background").and_then(Value::as_bool);
    match id {
        Some(id) => {
            let now = now_ms();
            if let Some(entry) = agents.iter_mut().find(|agent| agent.id == id) {
                let mut changed = false;
                if let Some(state) = state {
                    if entry.state != state {
                        entry.transition(state, now);
                        changed = true;
                    }
                }
                if let Some(name) = payload.get("name").and_then(Value::as_str) {
                    if entry.name != name {
                        entry.name = name.to_owned();
                        changed = true;
                    }
                }
                if let Some(background) = background {
                    if entry.background != background {
                        entry.background = background;
                        changed = true;
                    }
                }
                return changed;
            }
            let Some(state) = state else { return false };
            agents.push(AgentEntry {
                id,
                name: payload
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                state,
                summary: payload
                    .get("task")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                from_snapshot: false,
                background: background.unwrap_or(false),
                started_at: (state == AgentState::Running).then_some(now_ms()),
                duration_ms: None,
            });
            true
        }
        // 没有 id 时按 index 归并：与 Tauri 的 applySubagentFrame 同口径。
        None => {
            let index = payload
                .get("index")
                .or_else(|| {
                    payload
                        .get("progress")
                        .and_then(|progress| progress.get("index"))
                })
                .and_then(Value::as_u64);
            let Some(index) = index else { return false };
            let Some(entry) = agents.get_mut(index as usize) else {
                return false;
            };
            if let Some(state) = state {
                let changed = entry.state != state;
                entry.transition(state, now_ms());
                return changed;
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(name: &str, args: Value, status: &str, error: bool) -> TranscriptMessage {
        TranscriptMessage {
            id: format!("t-{name}-{status}"),
            role: "assistant".into(),
            tool_name: Some(name.into()),
            tool_status: Some(status.into()),
            tool_args: Some(args),
            is_error: error,
            ..Default::default()
        }
    }

    #[test]
    fn summarize_projects_todos_and_bash_counts() {
        let messages = vec![
            tool(
                "TodoWrite",
                json!({"todos":[{"content":"写测试","status":"completed"},{"content":"修代码","status":"pending"}]}),
                "success",
                false,
            ),
            tool(
                "Bash",
                json!({"command":"cargo test\nmore"}),
                "success",
                false,
            ),
            tool("Bash", json!({"command":"cargo build"}), "error", true),
        ];
        let summary = summarize(&messages);
        assert_eq!(summary.todos.len(), 2);
        assert_eq!(summary.todos[0].status, "completed");
        assert_eq!(summary.bash_ok, 1);
        assert_eq!(summary.bash_failed, 1);
        assert_eq!(summary.recent_commands, vec!["cargo test", "cargo build"]);
    }

    #[test]
    fn summarize_groups_phases_and_tracks_runs() {
        let mut running = tool(
            "Bash",
            json!({"command":"cargo watch -x test","background":true}),
            "running",
            false,
        );
        running.id = "run-1".into();
        running.tool_status = None;
        running.created_at = 1_000;
        let mut failed = tool("Bash", json!({"command":"cargo build"}), "error", true);
        failed.id = "run-2".into();
        failed.created_at = 2_000;
        failed.duration_ms = Some(1_500);
        let mut cancelled = tool("shell", json!({"cmd":"sleep 99"}), "error", true);
        cancelled.id = "run-3".into();
        cancelled.interrupted = true;
        cancelled.created_at = 3_000;
        let messages = vec![
            tool(
                "TodoWrite",
                json!({"phases":[
                    {"name":"实现","tasks":[{"content":"改 HUD","status":"in_progress"},{"content":"写测试","status":"pending","blocker":"等接口"}]},
                    {"name":"验收","tasks":[{"content":"跑检查","status":"completed"}]}
                ]}),
                "success",
                false,
            ),
            running,
            failed,
            cancelled,
        ];
        let summary = summarize(&messages);
        assert_eq!(summary.phases.len(), 2);
        assert_eq!(summary.phases[0].name, "实现");
        assert_eq!(summary.phases[0].tasks.len(), 2);
        assert_eq!(summary.phases[0].tasks[0].phase, "实现");
        assert_eq!(
            summary.phases[0].tasks[1].blocker.as_deref(),
            Some("等接口")
        );
        assert_eq!(summary.phases[1].name, "验收");
        assert_eq!(summary.todos.len(), 3);

        assert_eq!(summary.runs.len(), 3);
        assert_eq!(summary.runs[0].id, "run-1");
        assert_eq!(summary.runs[0].status, "running");
        assert!(summary.runs[0].background);
        assert!(summary.runs[0].is_running());
        assert_eq!(summary.runs[1].status, "failed");
        assert_eq!(summary.runs[1].duration_ms, Some(1_500));
        assert_eq!(summary.runs[2].status, "cancelled");
        assert_eq!(summary.runs[2].command, "sleep 99");
    }

    #[test]
    fn group_phases_keeps_first_seen_order_and_default_bucket() {
        let todos = vec![
            TodoItem {
                text: "a".into(),
                status: "pending".into(),
                phase: String::new(),
                blocker: None,
            },
            TodoItem {
                text: "b".into(),
                status: "pending".into(),
                phase: "二".into(),
                blocker: None,
            },
            TodoItem {
                text: "c".into(),
                status: "completed".into(),
                phase: String::new(),
                blocker: None,
            },
        ];
        let phases = group_phases(&todos);
        assert_eq!(phases.len(), 2);
        assert_eq!(phases[0].name, "未分组");
        assert_eq!(phases[0].tasks.len(), 2);
        assert_eq!(phases[1].name, "二");
    }

    #[test]
    fn formats_durations_and_elapsed() {
        assert_eq!(format_duration(340), "340ms");
        assert_eq!(format_duration(12_340), "12.3s");
        assert_eq!(format_duration(125_000), "2m05s");
        let running = TerminalRun {
            id: "r".into(),
            command: "cargo test".into(),
            status: "running".into(),
            started_at: 10_000,
            completed_at: None,
            duration_ms: None,
            background: false,
        };
        assert_eq!(run_elapsed_ms(&running, 15_500), 5_500);
        let done = TerminalRun {
            status: "success".into(),
            completed_at: Some(12_000),
            ..running.clone()
        };
        assert_eq!(run_elapsed_ms(&done, 99_000), 2_000);
        let with_duration = TerminalRun {
            duration_ms: Some(700),
            ..done
        };
        assert_eq!(run_elapsed_ms(&with_duration, 99_000), 700);
    }

    #[test]
    fn parses_subagent_snapshot() {
        let payload = json!({"subagents":[
            {"id":"a1","name":"研究","state":"running","task":"查资料","background":true},
            {"id":"a2","status":"done"}
        ]});
        let agents = parse_subagents(&payload);
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].state, AgentState::Running);
        assert!(agents[0].background);
        assert!(!agents[1].background);
        assert_eq!(agents[1].state, AgentState::Done);
        assert!(agents.iter().all(|agent| agent.from_snapshot));
    }

    #[test]
    fn merges_lifecycle_and_progress_frames() {
        let mut agents = parse_subagents(&json!({"subagents":[{"id":"a1","state":"running"}]}));
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"a1","state":"done"}})
        ));
        assert_eq!(agents[0].state, AgentState::Done);
        assert!(!merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"a1","state":"done"}})
        ));
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_progress","payload":{"id":"a9","state":"running","background":true}})
        ));
        assert_eq!(agents.len(), 2);
        assert!(!agents[1].from_snapshot);
        assert!(agents[1].background);
        assert!(!merge_agent_frame(
            &mut agents,
            &json!({"type":"message_start","payload":{"id":"a1"}})
        ));
    }

    #[test]
    fn 智能体运行计时_终态冻结耗时且空闲时显示已中断() {
        let mut agents = Vec::new();
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"a1","state":"running"}})
        ));
        let started = agents[0].started_at.expect("运行态记起始");
        assert_eq!(agent_elapsed_ms(&agents[0], started + 5_000), Some(5_000));
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"a1","state":"interrupted"}})
        ));
        assert_eq!(agents[0].state, AgentState::Interrupted);
        assert_eq!(AgentState::Interrupted.label(), "已中断");
        assert!(agents[0].duration_ms.is_some(), "离开运行态冻结耗时");
        // 快照条目没有计时。
        let snapshot = parse_subagents(&json!({"subagents":[{"id":"s1","state":"running"}]}));
        assert_eq!(agent_elapsed_ms(&snapshot[0], 1), None);
    }

    #[test]
    fn agent_progress_counts_non_running_as_done() {
        let mut agents = parse_subagents(&json!({"subagents":[
            {"id":"a1","state":"running"},
            {"id":"a2","state":"done"},
            {"id":"a3","state":"failed"},
            {"id":"a4","state":"interrupted"}
        ]}));
        assert_eq!(agent_progress(&agents), (3, 4));
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"a1","state":"done"}})
        ));
        assert_eq!(agent_progress(&agents), (4, 4));
    }

    #[test]
    fn todo_clear_only_hides_messages_before_clear_point() {
        let summary = HudSummary {
            todo_message_index: Some(2),
            ..Default::default()
        };
        assert!(todo_cleared_after_clear(&summary, Some(3)));
        assert!(!todo_cleared_after_clear(&summary, Some(2)));
        assert!(!todo_cleared_after_clear(&summary, None));
        let empty = HudSummary::default();
        assert!(todo_cleared_after_clear(&empty, Some(3)));
    }

    #[test]
    fn index_fallback_updates_existing_entry() {
        let mut agents = vec![AgentEntry {
            id: "a1".into(),
            name: "x".into(),
            state: AgentState::Running,
            summary: String::new(),
            from_snapshot: false,
            background: false,
            started_at: None,
            duration_ms: None,
        }];
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_progress","payload":{"index":0,"progress":{"state":"failed"}}})
        ));
        assert_eq!(agents[0].state, AgentState::Failed);
    }
}
