//! 右上任务 HUD：任务 / 终端 / 我的终端 / 子智能体计数芯片，展开后分块展示。
//!
//! 数据来自三处：转录里已经发生的工具调用（todo 与 shell 统计）、终端坞同步的
//! 「我的终端」快照，以及子智能体 RPC。

use std::time::Duration;

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Animation, AnimationExt as _, Context, Entity,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window,
};
use omp_core::session_transcript::{Transcript, TranscriptMessage};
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
            "running" | "active" | "working" | "started" => Self::Running,
            "queued" | "pending" => Self::Queued,
            "done" | "completed" | "complete" | "success" => Self::Done,
            "failed" | "error" => Self::Failed,
            "cancelled" | "canceled" | "aborted" => Self::Cancelled,
            "interrupted" | "lost" => Self::Interrupted,
            _ => Self::Unknown,
        }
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
    /// 委派给子智能体的完整任务说明（prompt）：`task` 优先，其次 `assignment` / `description`。
    pub task: Option<String>,
    /// 子智能体转录文件；详情面板据此拉取转录。
    pub session_file: Option<String>,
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

/// 当前轮起点：最后一条 user 消息之后；没有 user 消息时从 0 开始（对齐 Tauri currentTurnTools 兜底）。
pub fn current_turn_start(messages: &[TranscriptMessage]) -> usize {
    messages
        .iter()
        .rposition(|message| message.role == "user")
        .map_or(0, |index| index + 1)
}

/// 待办是否已结束：completed 或 abandoned（与 omp isClosedTodo 同口径）。
pub fn is_closed_todo(todo: &TodoItem) -> bool {
    matches!(todo.status.as_str(), "completed" | "abandoned")
}

/// 最后一条 todo 工具消息的快照（待办 + 在传入切片里的消息下标）。
fn todo_snapshot(messages: &[TranscriptMessage]) -> Option<(Vec<TodoItem>, usize)> {
    for (index, message) in messages.iter().enumerate().rev() {
        let Some(name) = message.tool_name.as_deref() else {
            continue;
        };
        if !name.to_lowercase().contains("todo") {
            continue;
        }
        // omp 的 todo 工具参数只有 {op, items}，权威阶段快照在 toolResult.details.phases。
        if let Some(phases) = message.todo_phases.as_ref().and_then(Value::as_array) {
            return Some((parse_todo_phases(phases, "", "pending"), index));
        }
        if let Some(args) = message.tool_args.as_ref() {
            let todos = parse_todo_args(args);
            if !todos.is_empty() {
                return Some((todos, index));
            }
        }
    }
    None
}

/// HUD 概览：全部由转录、终端坞与子智能体快照推导。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HudSummary {
    pub todos: Vec<TodoItem>,
    /// 按出现顺序分组的 phase 列表。
    pub phases: Vec<TodoPhase>,
    /// 当前展示的待办快照在转录里的消息下标。
    pub todo_message_index: Option<usize>,
    pub bash_ok: usize,
    pub bash_failed: usize,
    pub recent_commands: Vec<String>,
    /// 本会话全部 shell 工具调用（按时间先后）。
    pub runs: Vec<TerminalRun>,
    pub agents: Vec<AgentEntry>,
    /// 待办快照可能已过期（引擎权威标记；转录 fallback 时恒为 false）。
    pub todo_stale: bool,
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
    /// 按会话累积的子智能体条目：并发会话各自维护，切换会话不丢状态。
    agents: std::collections::HashMap<String, Vec<AgentEntry>>,
    /// 当前 HUD 对应的会话与已发出快照请求的会话；切换会话时重置。
    session: Option<String>,
    requested_for: Option<String>,
    error: Option<String>,
    _sub: Subscription,
    ticking: bool,
    scroll: ScrollHandle,
}

/// 运行中呼吸 / 闪烁：对齐 Tauri `motion-pulse`（1.6s）与 `hud-count-blink`（1.2s）。
fn pulse(
    id: SharedString,
    busy: bool,
    period_ms: u64,
    min_opacity: f32,
    child: impl Fn() -> my_gpui_kit::AnyElement + 'static,
) -> my_gpui_kit::AnyElement {
    if !busy {
        return child();
    }
    div()
        .with_animation(
            id,
            Animation::new(Duration::from_millis(period_ms))
                .repeat()
                .with_easing(gpui::ease_in_out),
            move |this, delta| {
                let wave = 1.0 - (2.0 * delta - 1.0).abs();
                this.opacity(1.0 - (1.0 - min_opacity) * wave).child(child())
            },
        )
        .into_any_element()
}

impl TaskHud {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this, _, event: &UiEvent, cx| match event {
            UiEvent::RpcResult {
                task_id,
                tag,
                result,
                ..
            } if tag == "hud-subagents" => {
                if this.requested_for.as_deref() != Some(task_id.as_str()) {
                    return;
                }
                match result {
                    Ok(payload) => {
                        let agents = this.agents.entry(task_id.clone()).or_default();
                        merge_agent_snapshot(agents, parse_subagents(payload));
                        if this.session.as_deref() == Some(task_id.as_str()) {
                            this.error = None;
                            cx.notify();
                            this.ensure_tick(cx);
                        }
                    }
                    Err(error) => {
                        if this.session.as_deref() == Some(task_id.as_str()) {
                            this.error = Some(format!("读取子智能体失败：{error}"));
                            cx.notify();
                        }
                    }
                }
            }
            UiEvent::RpcResult {
                command, result, ..
            } if command == "abort_bash" => {
                if let Err(error) = result {
                    this.error = Some(format!("停止终端失败：{error}"));
                    cx.notify();
                }
            }
            UiEvent::Frame { frame, task_id, .. } => {
                if !matches!(
                    frame.get("type").and_then(Value::as_str),
                    Some("subagent_lifecycle" | "subagent_progress")
                ) {
                    return;
                }
                // 并发会话的帧都归并到各自会话名下；只有活动会话的更新才触发重绘。
                let changed = {
                    let agents = this.agents.entry(task_id.clone()).or_default();
                    merge_agent_frame(agents, frame)
                };
                if this.session.as_deref() == Some(task_id.as_str()) && changed {
                    this.ensure_tick(cx);
                    cx.notify();
                }
            }
            _ => {}
        });
        Self {
            workbench,
            agents: Default::default(),
            session: None,
            requested_for: None,
            error: None,
            _sub: sub,
            ticking: false,
            scroll: ScrollHandle::new(),
        }
    }

    /// 有运行中的子智能体、shell 命令或后台任务时每秒重绘，驱动耗时计时；都停了就停表。
    fn ensure_tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking || !self.needs_tick(cx) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            let Some(view) = this.upgrade() else { break };
            let keep = view.update(cx, |this, cx| {
                let running = this.needs_tick(cx);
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

    fn needs_tick(&self, cx: &Context<Self>) -> bool {
        let workbench = self.workbench.read(cx);
        let Some(id) = workbench.active_id.as_ref() else {
            return false;
        };
        if self.agents.get(id.as_str()).is_some_and(|agents| {
            agents.iter().any(|agent| agent.state == AgentState::Running)
        }) {
            return true;
        }
        // 进程已不在的会话不会再有新帧：遗留的 running 工具不能驱动 1 秒 tick 常驻。
        if !workbench.alive.contains(id) {
            return false;
        }
        let Some(transcript) = workbench.transcripts.get(id) else {
            return false;
        };
        // 与 summarize 的运行判定同口径，但不在每次 render 热路径跑全量摘要。
        transcript.messages.iter().any(|message| {
            let Some(name) = message.tool_name.as_deref() else {
                return false;
            };
            let lower = name.to_lowercase();
            if !(lower.contains("bash") || lower.contains("shell") || lower.contains("powershell")) {
                return false;
            }
            let background_running = message.background_job
                && !message.interrupted
                && !message.is_error
                && message.tool_status.as_deref() != Some("error");
            !message.interrupted
                && !message.is_error
                && message.tool_status.as_deref() != Some("error")
                && (background_running
                    || (message.tool_status.as_deref() != Some("success")
                        && message.completed_at.is_none()))
        })
    }

    /// 指定会话已累积的子智能体条目。
    pub fn agents_for(&self, task_id: &str) -> &[AgentEntry] {
        self.agents
            .get(task_id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn request_agents(&mut self, cx: &mut Context<Self>) {
        let (active, alive) = {
            let workbench = self.workbench.read(cx);
            let alive = workbench
                .active_id
                .as_ref()
                .is_some_and(|id| workbench.alive.contains(id));
            (workbench.active_id.clone(), alive)
        };
        if active != self.session {
            self.session = active;
            self.error = None;
            self.requested_for = None;
        }
        // 会话进程尚未注册时发 RPC 会报「没有运行中的会话」；等 SessionAlive 后再拉快照。
        if !alive {
            self.requested_for = None;
            self.error = None;
            return;
        }
        let Some(task_id) = self.session.clone() else {
            return;
        };
        if self.requested_for.as_deref() == Some(task_id.as_str()) {
            return;
        }
        self.requested_for = Some(task_id.clone());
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

    /// HUD 各分组开关按会话记在 `SessionUiRegistry`；条目未建时按默认值（任务与子智能体展开）。
    fn hud_state(&self, cx: &mut Context<Self>, field: fn(&SessionUiState) -> bool) -> bool {
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            return false;
        };
        self.workbench
            .update(cx, |wb, _| wb.session_ui.mutate(&task_id, |state| field(state)))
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
        let p = my_gpui_kit::palette(cx);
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
        // 长期运行的 HUD 按会话累积子智能体条目：已不在会话表/存活表里的键及时回收。
        let aliases = workbench.session_id_aliases();
        self.agents.retain(|id, _| {
            workbench.active_id.as_deref() == Some(id.as_str())
                || workbench.alive.contains(id)
                || workbench.sessions.iter().any(|session| session.id == *id)
                || workbench.transcripts.contains_key(id)
                || aliases.contains_key(id)
                || aliases.values().any(|real| real == id)
        });
        let active_id = workbench.active_id.clone();
        // 权威待办快照优先（引擎 todo 状态），未收到快照时回退转录推导；全程借用，不再克隆全量消息。
        let mut summary = {
            let transcript = active_id
                .as_ref()
                .and_then(|id| workbench.transcripts.get(id));
            match transcript {
                Some(transcript) => summarize_transcript(transcript),
                None => HudSummary::default(),
            }
        };
        summary.agents = active_id
            .as_ref()
            .and_then(|id| self.agents.get(id.as_str()))
            .cloned()
            .unwrap_or_default();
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
        let motion = my_gpui_kit::motion_enabled(cx);
        let todo_busy = session_running
            && summary
                .todos
                .iter()
                .any(|todo| matches!(todo.status.as_str(), "in_progress" | "running"));
        let terminal_busy = run_running > 0;
        let my_terminal_busy = my_running > 0;
        let agents_busy =
            session_running && summary.agents.iter().any(|agent| agent.state == AgentState::Running);

        let chip = |id: &'static str,
                    icon: &'static str,
                    label: &'static str,
                    value: String,
                    active: bool,
                    busy: bool,
                    animate: bool,
                    section: HudSection| {
            let view = view.clone();
            let color = if active || busy { p.accent } else { p.text_tertiary };
            let icon_color = color;
            let icon_el = pulse(
                SharedString::from(format!("{id}-pulse")),
                busy && animate && motion,
                1600,
                0.35,
                move || {
                    my_gpui_kit::MyIcon::new(icon)
                        .size(px(crate::ui_metrics::icon::TINY))
                        .color(icon_color)
                        .into_any_element()
                },
            );
            let value_for_anim = value.clone();
            let value_el = pulse(
                SharedString::from(format!("{id}-blink")),
                busy && animate && motion,
                1200,
                0.4,
                move || {
                    div()
                        .font_family("Consolas")
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value_for_anim.clone())
                        .into_any_element()
                },
            );
            let chip = div()
                .id(id)
                .test_support()
                .flex()
                .items_center()
                .gap(px(3.0))
                .h(px(20.0))
                .px_1()
                .rounded(px(4.0))
                .border_1()
                .border_color(if active {
                    my_gpui_kit::with_alpha(p.accent, 0.45)
                } else {
                    p.border_base
                })
                .when(active, |this| this.bg(p.accent_subtle))
                .hover(|this| this.bg(p.bg_elevated))
                .cursor_pointer()
                .text_xs()
                .text_color(color)
                .child(icon_el)
                .child(value_el)
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.toggle_section(section, cx));
                });
            my_gpui_kit::MyTooltip::new(
                SharedString::from(format!("{id}-tip")),
                format!("{label}：{value}"),
            )
            .child(chip)
        };

        // 外框只负责宽高上限与外观；滚动放在内层：overflow_y_scrollbar 的包装层
        // 带 size_full，会把卡片撑满右侧悬浮栏的全部高度（内容少时底部一大片空白）。
        // 收起时宽度随内容收缩（对齐 Tauri `.todo-panel.collapsed { width: auto }`）。
        let shell = div()
            .id("task-hud")
            .test_support()
            .when(!collapsed, |this| this.w(px(320.0)).max_h(px(480.0)))
            // 在右侧悬浮栏里允许被压缩到可用高度，内部滚动（min-height auto 会顶住不缩）。
            .min_h(px(0.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(p.border_base)
            // 实底而不是 65% 半透明：面板浮在消息流上方，透出底下的正文会糊成一片。
            .bg(p.bg_elevated)
            .flex()
            .flex_col()
            .overflow_hidden()
            // 面板浮在消息流上：挡住下层会话的滚轮与点击，操作面板时不再连带滚动会话。
            .occlude();
        let header = div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                    .child(
                        div()
                            .mr_1()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("任务面板"),
                    )
                    .children((todo_total > 0).then(|| {
                        chip(
                            "task-hud-chip-proc",
                            "List",
                            "任务",
                            format!("{todo_done}/{todo_total}"),
                            self.proc_open(cx),
                            todo_busy,
                            true,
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
                            terminal_busy,
                            true,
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
                            my_terminal_busy,
                            // 终端存活 ≠ 有命令在跑：空闲时只高亮不呼吸，
                            // 否则 repeat 动画会让 HUD 永久 60fps 重绘。
                            session_running || terminal_busy,
                            HudSection::Terminals,
                        )
                    }))
                    .children((agent_total > 0).then(|| {
                        chip(
                            "task-hud-chip-agents",
                            "Robot",
                            "子智能体",
                            format!("{agent_done}/{agent_total}"),
                            self.agents_open(cx),
                            agents_busy,
                            true,
                            HudSection::Agents,
                        )
                    }))
                    .child(div().flex_1())
                    .child(
                        my_gpui_kit::MyIconButton::new(
                            "task-hud-toggle",
                            if collapsed { "ChevronUp" } else { "ChevronDown" },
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
                    );
        if collapsed {
            return shell.child(header).into_any_element();
        }
        let mut card = div()
            .id("task-hud-body")
            .test_support()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll();
        if let Some(error) = error {
            card = card.child(
                div()
                    .id("task-hud-error")
                    .test_support()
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
                            .px_1()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_xs()
                            .hover(|this| this.bg(p.bg_elevated))
                            .child(
                                my_gpui_kit::MyIcon::new(if terminals_open {
                                    "ChevronDown"
                                } else {
                                    "ChevronRight"
                                })
                                .size(px(crate::ui_metrics::icon::CHEVRON))
                                .color(p.text_disabled),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_secondary)
                                    .child("我的终端"),
                            )
                            .child(
                                div()
                                    .font_family("Consolas")
                                    .text_size(px(10.0))
                                    .text_color(p.text_disabled)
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

        // 任务（待办，按 phase 分组）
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
                            .px_1()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_xs()
                            .hover(|this| this.bg(p.bg_elevated))
                            .child(
                                my_gpui_kit::MyIcon::new(if todos_open {
                                    "ChevronDown"
                                } else {
                                    "ChevronRight"
                                })
                                .size(px(crate::ui_metrics::icon::CHEVRON))
                                .color(p.text_disabled),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_secondary)
                                    .child("任务"),
                            )
                            .child(
                                div()
                                    .font_family("Consolas")
                                    .text_size(px(10.0))
                                    .text_color(p.text_disabled)
                                    .child(format!("{todo_done}/{todo_total}")),
                            )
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
                    .when(summary.todo_stale, |this| {
                        this.child(
                            div()
                                .id("task-hud-todo-stale")
                                .test_support()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_1()
                                .py_0p5()
                                .rounded(px(4.0))
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(p.warning_text)
                                        .child("待办可能过期"),
                                )
                                .child(
                                    div()
                                        .id("task-hud-todo-refresh")
                                        .test_support()
                                        .text_color(p.accent)
                                        .hover(|this| this.underline())
                                        .child("让 AI 更新待办")
                                        .on_click({
                                            let workbench = workbench.clone();
                                            move |_, _, cx| {
                                                workbench.update(cx, |wb, cx| {
                                                    wb.request_todo_refresh(cx);
                                                });
                                            }
                                        }),
                                ),
                        )
                    })
                    .when(todos_open, |this| {
                        let mut groups = Vec::new();
                        let mut todo_index = 0usize;
                        for phase in &phases {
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
                            for todo in &phase.tasks {
                                // 会话已空闲仍停在 in_progress 的待办：展示为「已中断」（Tauri isPaused）。
                                let paused = matches!(
                                    todo.status.as_str(),
                                    "in_progress" | "running"
                                ) && !session_running;
                                let (status_icon, status_color, status_spin) =
                                    match todo.status.as_str() {
                                        "completed" => ("CircleCheck", p.success_text, false),
                                        "in_progress" | "running" if paused => {
                                            ("VideoPause", p.warning_text, false)
                                        }
                                        "in_progress" | "running" => {
                                            ("RefreshRight", p.accent, true)
                                        }
                                        "blocked" => ("Warning", p.warning_text, false),
                                        "abandoned" => ("CircleClose", p.text_tertiary, false),
                                        _ => ("Clock", p.text_tertiary, false),
                                    };
                                group = group.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "task-hud-todo-{todo_index}"
                                        )))
                                        .test_support()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .text_color(if todo.status == "completed" {
                                            p.text_tertiary
                                        } else {
                                            p.text_primary
                                        })
                                        .child(
                                            my_gpui_kit::MyIcon::new(status_icon)
                                                .size(px(crate::ui_metrics::icon::TINY))
                                                .color(status_color)
                                                .spin(status_spin),
                                        )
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
                                todo_index += 1;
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
                                    .px_1()
                                    .py_0p5()
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .text_xs()
                                    .hover(|this| this.bg(p.bg_elevated))
                                    .child(
                                        my_gpui_kit::MyIcon::new(if bash_open {
                                            "ChevronDown"
                                        } else {
                                            "ChevronRight"
                                        })
                                        .size(px(crate::ui_metrics::icon::CHEVRON))
                                        .color(p.text_disabled),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text_secondary)
                                            .child("终端"),
                                    )
                                    .child(
                                        div()
                                            .font_family("Consolas")
                                            .text_size(px(10.0))
                                            .text_color(p.text_disabled)
                                            .child(format!("{run_done}/{}", runs.len())),
                                    )
                                    .when(run_running > 0, |this| {
                                        this.child(
                                            div()
                                                .font_family("Consolas")
                                                .text_size(px(10.0))
                                                .text_color(p.text_disabled)
                                                .child(format!("运行中 {run_running}")),
                                        )
                                    })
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
                        .children(runs.iter().rev().map(|run| {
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
                                .child({
                                    let (status_icon, status_color, status_spin, status_bg) =
                                        match run.status.as_str() {
                                            "running" => {
                                                ("RefreshRight", p.accent, true, p.accent_subtle)
                                            }
                                            "failed" => {
                                                ("CircleClose", p.danger_text, false, p.danger_subtle)
                                            }
                                            "success" => (
                                                "CircleCheck",
                                                p.success_text,
                                                false,
                                                p.success_subtle,
                                            ),
                                            "cancelled" => (
                                                "VideoPause",
                                                p.warning_text,
                                                false,
                                                p.warning_subtle,
                                            ),
                                            _ => ("Clock", p.text_tertiary, false, p.bg_elevated),
                                        };
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .px_1()
                                        .rounded(px(4.0))
                                        .bg(status_bg)
                                        .text_color(status_color)
                                        .child(
                                            my_gpui_kit::MyIcon::new(status_icon)
                                                .size(px(crate::ui_metrics::icon::TINY))
                                                .color(status_color)
                                                .spin(status_spin),
                                        )
                                        .child(run.status_label())
                                })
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
                            .px_1()
                            .py_0p5()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_xs()
                            .hover(|this| this.bg(p.bg_elevated))
                            .child(
                                my_gpui_kit::MyIcon::new(if agents_open {
                                    "ChevronDown"
                                } else {
                                    "ChevronRight"
                                })
                                .size(px(crate::ui_metrics::icon::CHEVRON))
                                .color(p.text_disabled),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_secondary)
                                    .child("子智能体"),
                            )
                            .child(
                                div()
                                    .font_family("Consolas")
                                    .text_size(px(10.0))
                                    .text_color(p.text_disabled)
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
                        this.children(summary.agents.iter().map(|agent| {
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
                                .child({
                                    let (status_icon, status_color, status_spin, status_bg) =
                                        match state {
                                            AgentState::Running => (
                                                "RefreshRight",
                                                p.accent,
                                                true,
                                                p.accent_subtle,
                                            ),
                                            AgentState::Failed => (
                                                "CircleClose",
                                                p.danger_text,
                                                false,
                                                p.danger_subtle,
                                            ),
                                            AgentState::Done => (
                                                "CircleCheck",
                                                p.success_text,
                                                false,
                                                p.success_subtle,
                                            ),
                                            AgentState::Cancelled => (
                                                "VideoPause",
                                                p.warning_text,
                                                false,
                                                p.warning_subtle,
                                            ),
                                            AgentState::Interrupted => (
                                                "Warning",
                                                p.warning_text,
                                                false,
                                                p.warning_subtle,
                                            ),
                                            AgentState::Queued | AgentState::Unknown => (
                                                "Clock",
                                                p.text_tertiary,
                                                false,
                                                p.bg_elevated,
                                            ),
                                        };
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.0))
                                        .px_1()
                                        .rounded(px(4.0))
                                        .bg(status_bg)
                                        .text_color(status_color)
                                        .child(
                                            my_gpui_kit::MyIcon::new(status_icon)
                                                .size(px(crate::ui_metrics::icon::TINY))
                                                .color(status_color)
                                                .spin(status_spin),
                                        )
                                        .child(state.label())
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_color(p.text_primary)
                                                .child(if agent.name.is_empty() {
                                                    agent.summary.clone()
                                                } else {
                                                    agent.name.clone()
                                                }),
                                        )
                                        .when(
                                            !agent.name.is_empty() && !agent.summary.is_empty(),
                                            |this| {
                                                this.child(
                                                    div()
                                                        .truncate()
                                                        .text_color(p.text_tertiary)
                                                        .child(agent.summary.clone()),
                                                )
                                            },
                                        ),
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
        shell
            .child(header)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(my_gpui_kit::ext::SmoothScroll::new(
                        "task-hud-glide",
                        &self.scroll,
                        card.flex_1().min_h_0().track_scroll(&self.scroll),
                    ))
                    .child(
                        div().absolute().inset_0().child(
                            my_gpui_kit::ext::thin_scrollbar(&self.scroll)
                                .id("task-hud-scrollbar")
                                .viewport_from_layout(),
                        ),
                    ),
            )
            .into_any_element()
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
        items.extend(parse_todo_phases(phases, &default_phase, default_status));
    }
    items
}

/// 解析 `phases[{name,tasks}]` 快照：omp 的 todo 工具把权威进度放在 toolResult.details.phases。
pub fn parse_todo_phases(
    phases: &[Value],
    default_phase: &str,
    default_status: &str,
) -> Vec<TodoItem> {
    let mut items = Vec::new();
    for phase in phases {
        let name = phase
            .get("name")
            .or_else(|| phase.get("phase"))
            .and_then(Value::as_str)
            .unwrap_or(default_phase);
        if let Some(tasks) = phase
            .get("tasks")
            .or_else(|| phase.get("todos"))
            .and_then(Value::as_array)
        {
            items.extend(
                tasks
                    .iter()
                    .filter_map(|task| parse_todo_item(task, name, default_status)),
            );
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
/// 待办与终端统计只看当前轮（最后一条 user 之后）；当前轮没有 todo 快照时，
/// 若全会话最后一条快照仍有未结束项（补充信息场景）则保留它。
pub fn summarize(messages: &[TranscriptMessage]) -> HudSummary {
    summarize_with_todo(messages, None, false)
}

/// 直接从会话转录投影 HUD 摘要（含权威待办快照与过期标记）。
pub fn summarize_transcript(transcript: &Transcript) -> HudSummary {
    summarize_with_todo(
        &transcript.messages,
        transcript.todo_state.as_deref(),
        transcript.todo_stale,
    )
}

/// 从转录与会话级权威待办快照投影 HUD 摘要：
/// 权威快照（Some）优先，None 回退转录里最后一条 todo 工具快照（旧版 omp / 未拉到 get_state 时）。
pub fn summarize_with_todo(
    messages: &[TranscriptMessage],
    todo_state: Option<&[omp_core::session_transcript::TodoPhase]>,
    todo_stale: bool,
) -> HudSummary {
    let mut summary = HudSummary::default();
    let turn_start = current_turn_start(messages);
    let current_turn = &messages[turn_start..];
    for message in current_turn {
        let Some(name) = message.tool_name.as_deref() else {
            continue;
        };
        let lower = name.to_lowercase();
        if lower.contains("todo") {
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
            // omp 自动转后台的命令先记 tool_status=success/completed_at，结果到达才清 background_job；
            // 未清前按运行中算，否则 HUD 会显示「已完成」且耗时冻结在转后台那一刻。
            let background_running = message.background_job
                && !message.interrupted
                && !message.is_error
                && message.tool_status.as_deref() != Some("error");
            let status = if message.interrupted {
                "cancelled"
            } else if message.is_error || message.tool_status.as_deref() == Some("error") {
                "failed"
            } else if background_running
                || (message.tool_status.as_deref() != Some("success")
                    && message.completed_at.is_none())
            {
                "running"
            } else {
                "success"
            };
            let (completed_at, duration_ms) = if background_running {
                (None, None)
            } else {
                (
                    message.completed_at.or_else(|| {
                        message
                            .duration_ms
                            .map(|duration| message.created_at + duration)
                    }),
                    message.duration_ms,
                )
            };
            summary.runs.push(TerminalRun {
                id: message.id.clone(),
                command: raw_command
                    .map(|command| command.lines().next().unwrap_or(command).to_owned())
                    .unwrap_or_else(|| "命令".to_string()),
                status: status.to_string(),
                started_at: message.created_at,
                completed_at,
                duration_ms,
                background,
            });
        }
    }
    match todo_state {
        Some(phases) => {
            summary.todos = phases
                .iter()
                .flat_map(|phase| {
                    phase.tasks.iter().map(|task| TodoItem {
                        text: task.content.clone(),
                        status: task.status.clone(),
                        phase: phase.name.clone(),
                        blocker: task.blocker.clone(),
                    })
                })
                .collect();
        }
        None => {
            if let Some((todos, index)) = todo_snapshot(current_turn) {
                summary.todos = todos;
                summary.todo_message_index = Some(turn_start + index);
            } else if let Some((todos, index)) = todo_snapshot(messages) {
                if todos.iter().any(|todo| !is_closed_todo(todo)) {
                    summary.todos = todos;
                    summary.todo_message_index = Some(index);
                }
            }
        }
    }
    summary.todo_stale = todo_stale && !summary.todos.is_empty();
    summary.recent_commands.truncate(5);
    summary.phases = group_phases(&summary.todos);
    summary
}

/// 子智能体 payload 字段读取：真实字段（agent/description/task/detached/status）优先，
/// 兼容旧服务端 / 旧测试的 name/title/summary/background/state。
fn agent_name_of(raw: &Value) -> Option<&str> {
    raw.get("agent")
        .and_then(Value::as_str)
        .or_else(|| raw.get("name").and_then(Value::as_str))
        .or_else(|| raw.get("title").and_then(Value::as_str))
}

fn agent_state_of(raw: &Value) -> Option<AgentState> {
    let progress = raw.get("progress");
    let status = raw
        .get("status")
        .and_then(Value::as_str)
        .or_else(|| raw.get("state").and_then(Value::as_str))
        .or_else(|| progress.and_then(|p| p.get("status")).and_then(Value::as_str))
        .or_else(|| progress.and_then(|p| p.get("state")).and_then(Value::as_str));
    status.map(AgentState::parse)
}

fn agent_summary_of(raw: &Value) -> Option<&str> {
    let progress = raw.get("progress");
    raw.get("description")
        .and_then(Value::as_str)
        .or_else(|| raw.get("task").and_then(Value::as_str))
        .or_else(|| raw.get("summary").and_then(Value::as_str))
        .or_else(|| progress.and_then(|p| p.get("description")).and_then(Value::as_str))
        .or_else(|| progress.and_then(|p| p.get("task")).and_then(Value::as_str))
}

/// 完整任务说明：`task` / `assignment` / `description`（含 progress 嵌套）。
fn agent_task_of(raw: &Value) -> Option<&str> {
    let progress = raw.get("progress");
    raw.get("task")
        .and_then(Value::as_str)
        .or_else(|| raw.get("assignment").and_then(Value::as_str))
        .or_else(|| raw.get("description").and_then(Value::as_str))
        .or_else(|| progress.and_then(|p| p.get("task")).and_then(Value::as_str))
        .or_else(|| progress.and_then(|p| p.get("assignment")).and_then(Value::as_str))
        .or_else(|| progress.and_then(|p| p.get("description")).and_then(Value::as_str))
        .filter(|text| !text.is_empty())
}

fn agent_session_file_of(raw: &Value) -> Option<&str> {
    raw.get("sessionFile")
        .and_then(Value::as_str)
        .or_else(|| {
            raw.get("progress")
                .and_then(|p| p.get("sessionFile"))
                .and_then(Value::as_str)
        })
        .filter(|text| !text.is_empty())
}

fn agent_background_of(raw: &Value) -> Option<bool> {
    raw.get("detached")
        .and_then(Value::as_bool)
        .or_else(|| raw.get("background").and_then(Value::as_bool))
}

/// 引擎实测时长（`progress.durationMs`）。
fn agent_duration_of(raw: &Value) -> Option<i64> {
    raw.get("progress")
        .and_then(|p| p.get("durationMs"))
        .and_then(Value::as_i64)
}

/// `get_subagents` 的 payload → 条目。
pub fn parse_subagents(payload: &Value) -> Vec<AgentEntry> {
    let now = now_ms();
    payload
        .get("subagents")
        .or_else(|| payload.get("agents"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.to_owned();
            let state = agent_state_of(item).unwrap_or_default();
            let duration = agent_duration_of(item);
            Some(AgentEntry {
                id,
                name: agent_name_of(item).unwrap_or_default().to_owned(),
                state,
                summary: agent_summary_of(item).unwrap_or_default().to_owned(),
                from_snapshot: true,
                background: agent_background_of(item).unwrap_or(false),
                // 运行中的快照条目用引擎已耗时倒推起始时刻，让「已运行 x」继续走表。
                started_at: (state == AgentState::Running)
                    .then(|| duration.map(|ms| now - ms.max(0)))
                    .flatten(),
                duration_ms: (state != AgentState::Running)
                    .then_some(duration)
                    .flatten(),
                task: agent_task_of(item).map(str::to_owned),
                session_file: agent_session_file_of(item).map(str::to_owned),
            })
        })
        .collect()
}

/// `get_subagents` 快照按 id 合并：快照在终态帧之后到达时不能把已完成的再翻回运行中；
/// 本地已记的计时保留，快照里没有的条目（快照只列运行中）原样留在列表里。
pub fn merge_agent_snapshot(agents: &mut Vec<AgentEntry>, snapshot: Vec<AgentEntry>) {
    for item in snapshot {
        match agents.iter_mut().find(|agent| agent.id == item.id) {
            Some(existing) => {
                let prev_state = existing.state;
                let started_at = existing.started_at.or(item.started_at);
                let duration_ms = existing.duration_ms.or(item.duration_ms);
                let task = item.task.clone().or_else(|| existing.task.clone());
                let session_file = item
                    .session_file
                    .clone()
                    .or_else(|| existing.session_file.clone());
                *existing = item;
                existing.from_snapshot = true;
                existing.started_at = started_at;
                existing.duration_ms = duration_ms;
                existing.task = task;
                existing.session_file = session_file;
                if prev_state != AgentState::Running && existing.state == AgentState::Running {
                    existing.state = prev_state;
                }
            }
            None => agents.push(item),
        }
    }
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
    let state = agent_state_of(payload);
    let background = agent_background_of(payload);
    let name = agent_name_of(payload);
    let summary = agent_summary_of(payload);
    let task = agent_task_of(payload);
    let session_file = agent_session_file_of(payload);
    let duration = agent_duration_of(payload);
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
                    if state != AgentState::Running
                        && duration.is_some()
                        && entry.duration_ms != duration
                    {
                        entry.duration_ms = duration;
                        changed = true;
                    }
                }
                if let Some(name) = name.filter(|name| !name.is_empty()) {
                    if entry.name != name {
                        entry.name = name.to_owned();
                        changed = true;
                    }
                }
                if let Some(summary) = summary {
                    if entry.summary != summary {
                        entry.summary = summary.to_owned();
                        changed = true;
                    }
                }
                if let Some(background) = background {
                    if entry.background != background {
                        entry.background = background;
                        changed = true;
                    }
                }
                if let Some(task) = task {
                    if entry.task.as_deref() != Some(task) {
                        entry.task = Some(task.to_owned());
                        changed = true;
                    }
                }
                if let Some(session_file) = session_file {
                    if entry.session_file.as_deref() != Some(session_file) {
                        entry.session_file = Some(session_file.to_owned());
                        changed = true;
                    }
                }
                return changed;
            }
            let Some(state) = state else { return false };
            agents.push(AgentEntry {
                id,
                name: name.unwrap_or_default().to_owned(),
                state,
                summary: summary.unwrap_or_default().to_owned(),
                from_snapshot: false,
                background: background.unwrap_or(false),
                started_at: (state == AgentState::Running).then_some(now_ms()),
                duration_ms: (state != AgentState::Running)
                    .then_some(duration)
                    .flatten(),
                task: task.map(str::to_owned),
                session_file: session_file.map(str::to_owned),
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
            let mut changed = false;
            if let Some(state) = state {
                changed = entry.state != state;
                entry.transition(state, now_ms());
            }
            if let Some(task) = task {
                if entry.task.as_deref() != Some(task) {
                    entry.task = Some(task.to_owned());
                    changed = true;
                }
            }
            if let Some(session_file) = session_file {
                if entry.session_file.as_deref() != Some(session_file) {
                    entry.session_file = Some(session_file.to_owned());
                    changed = true;
                }
            }
            changed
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

    fn user_message(text: &str) -> TranscriptMessage {
        TranscriptMessage {
            id: format!("u-{text}"),
            role: "user".into(),
            text: text.into(),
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
    fn summarize_counts_backgrounded_bash_as_running_until_delivered() {
        let mut backgrounded = tool("Bash", json!({"command":"cargo test"}), "success", false);
        backgrounded.id = "bg-1".into();
        backgrounded.created_at = 1_000;
        backgrounded.completed_at = Some(61_000);
        backgrounded.duration_ms = Some(60_000);
        backgrounded.background_job = true;

        let live = summarize(&[backgrounded.clone()]);
        let run = &live.runs[0];
        assert_eq!(run.status, "running");
        assert!(!run.background);
        assert_eq!(run_elapsed_ms(run, 70_000), 69_000);

        backgrounded.background_job = false;
        let done = summarize(&[backgrounded]);
        assert_eq!(done.runs[0].status, "success");
        assert_eq!(run_elapsed_ms(&done.runs[0], 70_000), 60_000);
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
    fn 任务面板按轮次清空_全完成后下一轮隐藏() {
        let done = tool(
            "TodoWrite",
            json!({"todos":[
                {"content":"写测试","status":"completed"},
                {"content":"修代码","status":"abandoned"}
            ]}),
            "success",
            false,
        );
        // 本轮全完成：保持展示完成态。
        let summary = summarize(&[done.clone()]);
        assert_eq!(summary.todos.len(), 2);
        // 下一轮 user 消息出现：清空上一轮待办。
        let summary = summarize(&[done, user_message("新任务")]);
        assert!(summary.todos.is_empty());
        assert!(summary.phases.is_empty());
        assert_eq!(summary.todo_message_index, None);
    }

    #[test]
    fn 任务面板保留未完成待办_补充信息不清空() {
        let todo = tool(
            "TodoWrite",
            json!({"todos":[
                {"content":"写测试","status":"completed"},
                {"content":"修代码","status":"in_progress"}
            ]}),
            "success",
            false,
        );
        let summary = summarize(&[todo, user_message("补充：别改接口")]);
        assert_eq!(summary.todos.len(), 2);
        assert_eq!(summary.todos[1].status, "in_progress");
        assert_eq!(summary.todo_message_index, Some(0));
    }

    #[test]
    fn 当前轮新todo覆盖上一轮未完成快照() {
        let old = tool(
            "TodoWrite",
            json!({"todos":[{"content":"旧任务","status":"in_progress"}]}),
            "success",
            false,
        );
        let mut new = tool(
            "TodoWrite",
            json!({"todos":[{"content":"新任务","status":"pending"}]}),
            "success",
            false,
        );
        new.id = "t-new".into();
        let summary = summarize(&[old, user_message("换个任务"), new]);
        assert_eq!(summary.todos.len(), 1);
        assert_eq!(summary.todos[0].text, "新任务");
        assert_eq!(summary.todo_message_index, Some(2));
    }

    #[test]
    fn 当前轮todo清空后隐藏上一轮() {
        let old = tool(
            "TodoWrite",
            json!({"todos":[{"content":"旧任务","status":"in_progress"}]}),
            "success",
            false,
        );
        let mut clear = tool("TodoWrite", json!({}), "success", false);
        clear.todo_phases = Some(json!([]));
        let summary = summarize(&[old, user_message("算了"), clear]);
        assert!(summary.todos.is_empty());
    }

    #[test]
    fn 权威待办快照优先于转录推导() {
        let stale_todo = tool(
            "TodoWrite",
            json!({"todos":[{"content":"旧任务","status":"in_progress"}]}),
            "success",
            false,
        );
        let authority = [omp_core::session_transcript::TodoPhase {
            name: "阶段2".into(),
            tasks: vec![omp_core::session_transcript::TodoTask {
                content: "权威任务".into(),
                status: "in_progress".into(),
                blocker: None,
            }],
        }];
        let summary = summarize_with_todo(&[stale_todo.clone()], Some(&authority), false);
        assert_eq!(summary.todos.len(), 1);
        assert_eq!(summary.todos[0].text, "权威任务");
        assert_eq!(summary.todos[0].phase, "阶段2");
        // 权威空 = 清空（不回退旧转录快照）。
        let summary = summarize_with_todo(&[stale_todo], Some(&[]), false);
        assert!(summary.todos.is_empty());
        assert!(summary.phases.is_empty());
    }

    #[test]
    fn 待办过期标记只在有待办时展示() {
        let todo = tool(
            "TodoWrite",
            json!({"todos":[{"content":"任务","status":"pending"}]}),
            "success",
            false,
        );
        let summary = summarize_with_todo(&[todo.clone()], None, true);
        assert!(summary.todo_stale);
        let summary = summarize_with_todo(&[todo], None, false);
        assert!(!summary.todo_stale);
    }

    #[test]
    fn 终端统计只看当前轮() {
        let old_bash = tool("Bash", json!({"command":"cargo test"}), "success", false);
        let new_bash = tool("Bash", json!({"command":"cargo build"}), "error", true);
        let summary = summarize(&[old_bash, user_message("继续"), new_bash]);
        assert_eq!(summary.runs.len(), 1);
        assert_eq!(summary.runs[0].command, "cargo build");
        assert_eq!(summary.bash_failed, 1);
        assert_eq!(summary.bash_ok, 0);
        assert_eq!(summary.recent_commands, vec!["cargo build"]);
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
            task: None,
            session_file: None,
        }];
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_progress","payload":{"index":0,"progress":{"state":"failed"}}})
        ));
        assert_eq!(agents[0].state, AgentState::Failed);
    }

    #[test]
    fn 真实todo工具结果_从details_phases解析待办与状态() {
        let mut todo = tool("todo", json!({"op":"init","items":["a","b"]}), "success", false);
        todo.todo_phases = Some(json!([{
            "name": "Tasks",
            "tasks": [
                {"content": "发起子智能体测试任务", "status": "completed"},
                {"content": "汇总执行结果", "status": "in_progress"}
            ]
        }]));
        let summary = summarize(&[todo]);
        assert_eq!(summary.todo_message_index, Some(0));
        assert_eq!(summary.todos.len(), 2);
        assert_eq!(summary.todos[0].status, "completed");
        assert_eq!(summary.todos[1].status, "in_progress");
        assert_eq!(summary.phases.len(), 1);
        assert_eq!(summary.phases[0].name, "Tasks");
    }

    #[test]
    fn 真实子智能体快照与帧_按agent和progress字段解析() {
        let agents = parse_subagents(&json!({"subagents":[{
            "id": "s1", "agent": "scout", "description": "读 package.json",
            "status": "running", "detached": true,
            "progress": {"durationMs": 4000}
        }]}));
        assert_eq!(agents[0].name, "scout");
        assert_eq!(agents[0].summary, "读 package.json");
        assert_eq!(agents[0].state, AgentState::Running);
        assert!(agents[0].background);
        let started = agents[0].started_at.expect("由已耗时倒推起始时刻");
        assert_eq!(agent_elapsed_ms(&agents[0], started + 500), Some(500));

        let mut agents = Vec::new();
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"s2","agent":"scout",
                "description":"扫描","status":"started","index":1,"detached":true}})
        ));
        assert_eq!(agents[0].state, AgentState::Running);
        assert_eq!(agents[0].name, "scout");
        assert!(agents[0].background);
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_progress","payload":{"index":1,"agent":"scout","task":"扫描",
                "progress":{"id":"s2","status":"completed","durationMs":2300}}})
        ));
        assert_eq!(agents[0].state, AgentState::Done);
        assert_eq!(agents[0].duration_ms, Some(2300));
    }

    #[test]
    fn 快照回包不覆盖已终态条目() {
        let mut agents = Vec::new();
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"s1","agent":"scout","status":"completed"}})
        ));
        merge_agent_snapshot(
            &mut agents,
            parse_subagents(&json!({"subagents":[{"id":"s1","agent":"scout","status":"running"}]})),
        );
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].state, AgentState::Done);
    }

    #[test]
    fn 子智能体快照与帧保留任务说明和转录文件() {
        let agents = parse_subagents(&json!({"subagents":[{
            "id": "s1", "agent": "scout", "task": "完整任务", "sessionFile": "a.jsonl", "status": "running"
        }]}));
        assert_eq!(agents[0].task.as_deref(), Some("完整任务"));
        assert_eq!(agents[0].session_file.as_deref(), Some("a.jsonl"));
        let mut agents = Vec::new();
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"s2","agent":"scout",
                "status":"running","task":"帧任务","sessionFile":"b.jsonl"}})
        ));
        assert_eq!(agents[0].task.as_deref(), Some("帧任务"));
        assert_eq!(agents[0].session_file.as_deref(), Some("b.jsonl"));
        // 终态帧缺这些字段时保留旧值。
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_lifecycle","payload":{"id":"s2","status":"completed"}})
        ));
        assert_eq!(agents[0].task.as_deref(), Some("帧任务"));
        assert_eq!(agents[0].session_file.as_deref(), Some("b.jsonl"));
        assert_eq!(agents[0].state, AgentState::Done);
    }

    #[my_gpui_kit::test]
    fn 任务面板展示全部待办且滚轮只滚动面板内容(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{point, size, AnyWindowHandle, AppContext as _, ScrollDelta};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-task-hud-test",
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
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| {
                    crate::workbench::Workbench::new(dirs_for_window, status)
                });
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();

        let base = 1_700_000_000_000i64;
        let mut messages = Vec::new();
        for i in 0..60 {
            messages.push(TranscriptMessage {
                id: format!("u{i}"),
                role: "user".into(),
                text: format!("长会话消息 {i}：{}", "内容".repeat(10)),
                created_at: base + i * 200,
                ..Default::default()
            });
        }
        let todos = (0..20)
            .map(|i| json!({"content": format!("待办事项 {i}"), "status": "pending"}))
            .collect::<Vec<_>>();
        messages.push(TranscriptMessage {
            id: "todo-1".into(),
            role: "assistant".into(),
            tool_name: Some("TodoWrite".into()),
            tool_status: Some("success".into()),
            tool_args: Some(json!({"todos": todos})),
            created_at: base + 10_000,
            ..Default::default()
        });
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.model = Some("test-model".into());
        transcript.messages = messages;

        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "任务面板滚动".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        }

        let delta = ScrollDelta::Pixels(point(px(0.0), px(-240.0)));
        let (hud_before, body_before, todo_before, session_before) = cx
            .update_window(window, |_, window, _| {
                let hud = window.find("task-hud").bounds();
                assert!(
                    hud.size.height <= px(480.0),
                    "任务面板高度必须受 480 上限约束: {:?}",
                    hud.size.height
                );
                for i in 0..20 {
                    assert!(
                        window.try_find(format!("task-hud-todo-{i}")).is_some(),
                        "第 {i} 条待办应渲染（不再截断为 8 条）"
                    );
                }
                (
                    hud,
                    window.find("task-hud-body").bounds(),
                    window.find("task-hud-todo-0").bounds(),
                    window.find("msg-u59").bounds(),
                )
            })
            .unwrap();

        cx.update_window(window, |_, window, cx| {
            window.scroll("task-hud-body", delta, cx);
        })
        .unwrap();
        // SmoothScroll 的滚轮 glide 需要逐帧推进（16ms 一帧），直到落地。
        for _ in 0..30 {
            cx.executor().advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }

        cx.update_window(window, |_, window, _| {
            let hud_after = window.find("task-hud").bounds();
            let body_after = window.find("task-hud-body").bounds();
            assert_eq!(hud_after, hud_before, "面板外框不应随内部滚动移动");
            assert_eq!(body_after, body_before, "滚动容器位置不应变化");
            let todo_after = window.find("task-hud-todo-0").bounds();
            assert!(
                todo_after.origin.y < todo_before.origin.y,
                "滚轮落在任务面板上应滚动面板内容: {:?} -> {:?}",
                todo_before.origin.y,
                todo_after.origin.y
            );
            let session_after = window.find("msg-u59").bounds();
            assert_eq!(
                session_after.origin.y, session_before.origin.y,
                "滚轮落在任务面板上不应连带滚动会话"
            );
        })
        .unwrap();

        // 反向验证：滚轮落在会话消息上时，滚动的仍是会话，面板内容不动。
        let up_delta = ScrollDelta::Pixels(point(px(0.0), px(240.0)));
        let todo_before_session_scroll = cx
            .update_window(window, |_, window, _| window.find("task-hud-todo-0").bounds())
            .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.scroll("msg-u59", up_delta, cx);
        })
        .unwrap();
        for _ in 0..10 {
            cx.executor().advance_clock(std::time::Duration::from_millis(32));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
        cx.update_window(window, |_, window, _| {
            let session_after = window
                .try_find("msg-u59")
                .map(|snapshot| snapshot.bounds().origin.y);
            assert!(
                session_after.is_none_or(|y| y > session_before.origin.y),
                "会话区域滚轮应滚动会话: {session_after:?} vs {:?}",
                session_before.origin.y
            );
            assert_eq!(
                window.find("task-hud-todo-0").bounds().origin.y,
                todo_before_session_scroll.origin.y,
                "会话滚动时任务面板内容不应跟着动"
            );
        })
        .unwrap();
    }
}
