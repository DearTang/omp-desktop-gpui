//! 右上任务 HUD：进程 / 终端 / 智能体概览，展开后分三块。
//!
//! 数据来自两处：转录里已经发生的工具调用（todo 与 bash 统计），以及子智能体 RPC。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use omp_core::session_transcript::TranscriptMessage;
use serde_json::Value;

use crate::workbench::{UiEvent, Workbench};

/// 子智能体的六种状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentState {
    Running,
    Queued,
    Done,
    Failed,
    Cancelled,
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
}

/// 一条待办。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoItem {
    pub text: String,
    pub status: String,
}

/// HUD 概览：全部由转录与子智能体快照推导。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HudSummary {
    pub todos: Vec<TodoItem>,
    pub bash_ok: usize,
    pub bash_failed: usize,
    pub recent_commands: Vec<String>,
    pub agents: Vec<AgentEntry>,
}

pub struct TaskHud {
    workbench: Entity<Workbench>,
    agents: Vec<AgentEntry>,
    requested: bool,
    todos_open: bool,
    bash_open: bool,
    agents_open: bool,
    error: Option<String>,
    _sub: Subscription,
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
                }
                Err(error) => {
                    this.error = Some(format!("读取子智能体失败：{error}"));
                    this.requested = true;
                }
            },
            UiEvent::Frame { frame, .. } => {
                if merge_agent_frame(&mut this.agents, frame) {
                    cx.notify();
                }
            }
            _ => {}
        });
        Self {
            workbench,
            agents: Vec::new(),
            requested: false,
            todos_open: true,
            bash_open: false,
            agents_open: true,
            error: None,
            _sub: sub,
        }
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
}

impl Render for TaskHud {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.request_agents(cx);
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let collapsed = self.workbench.read(cx).task_hud_collapsed;
        let active = self.workbench.read(cx).active_id.is_some();
        if !active {
            return div().into_any_element();
        }
        let messages = self
            .workbench
            .read(cx)
            .active_id
            .as_ref()
            .and_then(|id| self.workbench.read(cx).transcripts.get(id))
            .map(|transcript| transcript.messages.clone())
            .unwrap_or_default();
        let mut summary = summarize(&messages);
        summary.agents = self.agents.clone();
        let running_agents = summary
            .agents
            .iter()
            .filter(|agent| agent.state == AgentState::Running)
            .count();
        let processes = summary.bash_ok + summary.bash_failed;
        let workbench = self.workbench.clone();
        let view = cx.entity();
        let error = self.error.clone();
        let mut card = div()
            .id("task-hud")
            .w(px(280.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(p.border_base)
            .bg(p.surface_translucent_hover)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .child(div().text_xs().text_color(p.text_secondary).child(format!(
                        "进程 {processes} · 终端 {} · 智能体 {running_agents}",
                        if self.workbench.read(cx).terminal_dock {
                            1
                        } else {
                            0
                        }
                    )))
                    .child(div().flex_1())
                    .child(
                        my_gpui_kit::MyIconButton::new(
                            "task-hud-toggle",
                            if collapsed { "ArrowDown" } else { "ArrowUp" },
                        )
                        .size(px(18.0))
                        .accessibility_label(if collapsed {
                            "展开任务面板"
                        } else {
                            "折叠任务面板"
                        })
                        .on_click({
                            let workbench = workbench.clone();
                            move |_, cx| {
                                workbench.update(cx, |wb, cx| {
                                    wb.task_hud_collapsed = !wb.task_hud_collapsed;
                                    cx.notify();
                                });
                            }
                        }),
                    ),
            );
        if collapsed {
            return card.into_any_element();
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
        // 待办
        let todos_open = self.todos_open;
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
                        .child(if todos_open {
                            "▾ 待办"
                        } else {
                            "▸ 待办"
                        })
                        .child(div().text_color(p.text_secondary).child(format!(
                            "{}/{}",
                            summary
                                .todos
                                .iter()
                                .filter(|todo| todo.status == "completed")
                                .count(),
                            summary.todos.len()
                        )))
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.todos_open = !this.todos_open;
                                    cx.notify();
                                });
                            }
                        })
                        .cursor_pointer(),
                )
                .when(todos_open, |this| {
                    this.children(summary.todos.iter().take(8).map(|todo| {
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
                                "in_progress" | "running" => "◐",
                                _ => "○",
                            })
                            .child(div().min_w_0().truncate().child(todo.text.clone()))
                    }))
                })
                .when(summary.todos.is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("本会话还没有待办"),
                    )
                }),
        );
        // Bash 统计
        let bash_open = self.bash_open;
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .pb_1()
                .child(
                    div()
                        .id("task-hud-bash")
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(if bash_open {
                            "▾ 终端"
                        } else {
                            "▸ 终端"
                        })
                        .child(div().text_color(p.text_secondary).child(format!(
                            "成功 {} · 失败 {}",
                            summary.bash_ok, summary.bash_failed
                        )))
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.bash_open = !this.bash_open;
                                    cx.notify();
                                });
                            }
                        })
                        .cursor_pointer(),
                )
                .when(bash_open, |this| {
                    this.children(summary.recent_commands.iter().take(5).map(|command| {
                        div()
                            .text_xs()
                            .font_family("Consolas")
                            .text_color(p.text_secondary)
                            .truncate()
                            .child(command.clone())
                    }))
                }),
        );
        // 子智能体
        let agents_open = self.agents_open;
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
                                .child(summary.agents.len().to_string()),
                        )
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.agents_open = !this.agents_open;
                                    cx.notify();
                                });
                            }
                        })
                        .cursor_pointer(),
                )
                .when(agents_open, |this| {
                    this.children(summary.agents.iter().take(6).map(|agent| {
                        let id = agent.id.clone();
                        let workbench = workbench.clone();
                        let cancellable = agent.from_snapshot && agent.state == AgentState::Running;
                        div()
                            .id(SharedString::from(format!("task-hud-agent-{}", agent.id)))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .child(
                                div()
                                    .px_1()
                                    .rounded(px(4.0))
                                    .bg(match agent.state {
                                        AgentState::Running => p.accent_subtle,
                                        AgentState::Failed => p.danger_subtle,
                                        AgentState::Done => p.success_subtle,
                                        _ => p.bg_elevated,
                                    })
                                    .child(agent.state.label()),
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
                            .when(cancellable, |this| {
                                this.child(
                                    my_gpui_kit::MyIconButton::new(
                                        SharedString::from(format!("task-hud-cancel-{}", agent.id)),
                                        "Close",
                                    )
                                    .size(px(14.0))
                                    .accessibility_label("取消子智能体")
                                    .on_click(move |_, cx| {
                                        workbench.update(cx, |wb, cx| {
                                            if let Some(task_id) = wb.active_id.clone() {
                                                wb.actor.send(crate::session_actor::Command::Rpc {
                                                    task_id,
                                                    command: "cancel_subagent".into(),
                                                    params: serde_json::json!({ "subagentId": id }),
                                                    tag: "hud-cancel".into(),
                                                });
                                            }
                                            cx.notify();
                                        });
                                    }),
                                )
                            })
                    }))
                })
                .when(summary.agents.is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("本会话还没有子智能体"),
                    )
                }),
        );
        card.into_any_element()
    }
}

/// 从转录里投影出待办与 bash 统计。
pub fn summarize(messages: &[TranscriptMessage]) -> HudSummary {
    let mut summary = HudSummary::default();
    for message in messages {
        let Some(name) = message.tool_name.as_deref() else {
            continue;
        };
        let lower = name.to_lowercase();
        if lower.contains("todo") {
            if let Some(todos) = message
                .tool_args
                .as_ref()
                .and_then(|args| args.get("todos"))
                .and_then(Value::as_array)
            {
                summary.todos = todos
                    .iter()
                    .filter_map(|todo| {
                        Some(TodoItem {
                            text: todo
                                .get("content")
                                .or_else(|| todo.get("text"))
                                .and_then(Value::as_str)?
                                .to_owned(),
                            status: todo
                                .get("status")
                                .and_then(Value::as_str)
                                .unwrap_or("pending")
                                .to_owned(),
                        })
                    })
                    .collect();
            }
            continue;
        }
        if lower.contains("bash") || lower.contains("shell") || lower.contains("powershell") {
            if message.is_error {
                summary.bash_failed += 1;
            } else if message.tool_status.as_deref() == Some("success") {
                summary.bash_ok += 1;
            }
            if let Some(command) = message
                .tool_args
                .as_ref()
                .and_then(|args| args.get("command").or_else(|| args.get("cmd")))
                .and_then(Value::as_str)
            {
                summary
                    .recent_commands
                    .push(command.lines().next().unwrap_or(command).to_owned());
            }
        }
    }
    summary.recent_commands.truncate(5);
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
            })
        })
        .collect()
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
    match id {
        Some(id) => {
            if let Some(entry) = agents.iter_mut().find(|agent| agent.id == id) {
                if let Some(state) = state {
                    entry.state = state;
                }
                if let Some(name) = payload.get("name").and_then(Value::as_str) {
                    entry.name = name.to_owned();
                }
                return true;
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
                entry.state = state;
                return true;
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
    fn parses_subagent_snapshot() {
        let payload = json!({"subagents":[
            {"id":"a1","name":"研究","state":"running","task":"查资料"},
            {"id":"a2","status":"done"}
        ]});
        let agents = parse_subagents(&payload);
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].state, AgentState::Running);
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
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_progress","payload":{"id":"a9","state":"running"}})
        ));
        assert_eq!(agents.len(), 2);
        assert!(!agents[1].from_snapshot);
        assert!(!merge_agent_frame(
            &mut agents,
            &json!({"type":"message_start","payload":{"id":"a1"}})
        ));
    }

    #[test]
    fn index_fallback_updates_existing_entry() {
        let mut agents = vec![AgentEntry {
            id: "a1".into(),
            name: "x".into(),
            state: AgentState::Running,
            summary: String::new(),
            from_snapshot: false,
        }];
        assert!(merge_agent_frame(
            &mut agents,
            &json!({"type":"subagent_progress","payload":{"index":0,"progress":{"state":"failed"}}})
        ));
        assert_eq!(agents[0].state, AgentState::Failed);
    }
}
