//! 会话内命令运行面板：从 transcript 的最后一次 bash 调用提炼命令名、状态、起止与输出。

use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::{
    div, px, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollableElement as _, Styled as _, Window, WeakEntity,
};
use omp_core::session_transcript::TranscriptMessage;

use crate::workbench::Workbench;

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalRunSummary {
    pub id: String,
    pub command: String,
    pub state: &'static str,
    pub background: bool,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub output: String,
}

fn is_shell_tool(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("bash") || lower.contains("shell") || lower.contains("powershell")
}

fn summary_from_message(message: &TranscriptMessage) -> Option<TerminalRunSummary> {
    if !message.tool_name.as_deref().is_some_and(is_shell_tool) {
        return None;
    }
    let command = message
        .tool_args
        .as_ref()
        .and_then(|args| args.get("command").or_else(|| args.get("cmd")))
        .and_then(|value| value.as_str())
        .unwrap_or("命令")
        .to_string();
    let background = message
        .tool_args
        .as_ref()
        .and_then(|args| {
            args.get("background")
                .or_else(|| args.get("run_in_background"))
                .and_then(|value| value.as_bool())
        })
        .unwrap_or(false);
    let state = if message.interrupted {
        "cancelled"
    } else if message.is_error || message.tool_status.as_deref() == Some("error") {
        "failed"
    } else if message.tool_status.as_deref() == Some("success") {
        "success"
    } else if message.completed_at.is_some() {
        "success"
    } else {
        "running"
    };
    let started_at = message.created_at;
    let ended_at = message
        .completed_at
        .or_else(|| message.duration_ms.map(|ms| started_at + ms));
    Some(TerminalRunSummary {
        id: message.id.clone(),
        command,
        state,
        background,
        started_at,
        ended_at,
        output: message.tool_result.clone(),
    })
}

/// 最近一次 shell 工具调用；输出与状态都来自同一条消息。
pub fn latest_bash_run(messages: &[TranscriptMessage]) -> Option<TerminalRunSummary> {
    messages.iter().rev().find_map(summary_from_message)
}

/// 任务 HUD 选中的 shell 运行（按消息 id 匹配）；未选中或已不在转录里时退回最近一次运行。
pub fn selected_bash_run(
    messages: &[TranscriptMessage],
    selected_id: Option<&str>,
) -> Option<TerminalRunSummary> {
    selected_id
        .and_then(|id| messages.iter().find(|message| message.id == id))
        .and_then(summary_from_message)
        .or_else(|| latest_bash_run(messages))
}

fn state_label(state: &str) -> &'static str {
    match state {
        "running" => "运行中",
        "success" => "成功",
        "failed" => "失败",
        "cancelled" => "已取消",
        "interrupted" => "已中断",
        _ => "未知",
    }
}

fn format_time(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|time| {
            use chrono::Timelike as _;
            let local = time.with_timezone(&chrono::Local);
            format!(
                "{:02}:{:02}:{:02}",
                local.hour(),
                local.minute(),
                local.second()
            )
        })
        .unwrap_or_else(|| "--:--:--".to_string())
}

pub fn render_summary(summary: Option<&TerminalRunSummary>, app: &App) -> my_gpui_kit::AnyElement {
    let p = app.global::<my_gpui_kit::KitConfig>().theme.palette;
    let Some(summary) = summary else {
        return div()
            .id("terminal-run-empty")
            .px_2()
            .py_1()
            .text_xs()
            .text_color(p.text_tertiary)
            .child("暂无命令运行")
            .into_any_element();
    };
    let duration = summary
        .ended_at
        .map(|end| format!("{}s", ((end - summary.started_at).max(0) as f64) / 1000.0))
        .unwrap_or_else(|| "…".to_string());
    div()
        .id("terminal-run-panel")
        .flex()
        .flex_col()
        .gap_1()
        .px_2()
        .py_1()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_base)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_family("Consolas")
                        .child(summary.command.clone()),
                )
                .when(summary.background, |this| {
                    this.child(div().text_xs().text_color(p.text_tertiary).child("背景"))
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(if summary.state == "failed" {
                            p.danger_text
                        } else {
                            p.text_secondary
                        })
                        .child(state_label(summary.state)),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(format!(
                    "{} → {} · {}",
                    format_time(summary.started_at),
                    summary
                        .ended_at
                        .map(format_time)
                        .unwrap_or_else(|| "进行中".to_string()),
                    duration
                )),
        )
        .child(
            div()
                .text_xs()
                .font_family("Consolas")
                .text_color(p.text_secondary)
                .child(if summary.output.trim().is_empty() {
                    "暂无输出".to_string()
                } else {
                    summary.output.clone()
                }),
        )
        .into_any_element()
}

pub struct TerminalRunPanel {
    workbench: Entity<Workbench>,
}

impl TerminalRunPanel {
    pub fn new(workbench: Entity<Workbench>, _cx: &mut Context<Self>) -> Self {
        Self { workbench }
    }

    fn summary(&self, cx: &App) -> Option<TerminalRunSummary> {
        let wb = self.workbench.read(cx);
        let id = wb.active_id.as_ref()?;
        let transcript = wb.transcripts.get(id)?;
        selected_bash_run(&transcript.messages, wb.focused_hud_run.as_deref())
    }
}

impl Render for TerminalRunPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let summary = self.summary(cx);
        let weak: WeakEntity<Self> = cx.weak_entity();
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let title = summary
            .as_ref()
            .map(|summary| {
                summary
                    .command
                    .lines()
                    .next()
                    .unwrap_or("命令")
                    .to_string()
            })
            .unwrap_or_else(|| "终端运行".to_string());
        div()
            .id("terminal-run-detail")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(32.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .child(
                        my_gpui_kit::MyIcon::new("Terminal")
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .color(p.text_secondary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(p.text_primary)
                            .child(title),
                    )
                    .child(
                        my_gpui_kit::MyIconButton::new("terminal-run-close", "Close")
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .accessibility_label("关闭终端面板")
                            .tooltip("关闭终端面板")
                            .on_click(move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| {
                                        panel.workbench.update(cx, |wb, cx| {
                                            wb.close_side_panel_tab(
                                                crate::workbench::SidePanel::Terminal,
                                            );
                                            cx.notify();
                                        });
                                        cx.notify();
                                    });
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .id("terminal-run-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_3()
                    .child(render_summary(summary.as_ref(), cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bash_message(id: &str, status: Option<&str>, error: bool) -> TranscriptMessage {
        TranscriptMessage {
            id: id.into(),
            role: "toolResult".into(),
            text: String::new(),
            created_at: 1_000,
            tool_name: Some("bash".into()),
            tool_status: status.map(str::to_string),
            is_error: error,
            thinking: String::new(),
            stop_reason: None,
            tool_args: Some(serde_json::json!({"command": "cargo test", "background": true})),
            tool_result: "ok".into(),
            duration_ms: Some(500),
            images: Vec::new(),
            completed_at: Some(1_500),
            streaming: false,
            interrupted: false,
            usage: None,
            output_usage: None,
            thinking_duration_ms: None,
            command: None,
            custom_type: None,
            ..Default::default()
        }
    }

    #[test]
    fn extracts_latest_shell_run_with_state_and_times() {
        let messages = vec![
            bash_message("a", Some("success"), false),
            TranscriptMessage {
                id: "b".into(),
                role: "toolResult".into(),
                text: String::new(),
                created_at: 2_000,
                tool_name: Some("bash".into()),
                tool_status: None,
                is_error: false,
                thinking: String::new(),
                stop_reason: None,
                tool_args: Some(serde_json::json!({"command": "sleep 10"})),
                tool_result: String::new(),
                duration_ms: None,
                images: Vec::new(),
                completed_at: None,
                streaming: false,
                interrupted: false,
                usage: None,
                output_usage: None,
                thinking_duration_ms: None,
                command: None,
                custom_type: None,
                ..Default::default()
            },
        ];
        let run = latest_bash_run(&messages).expect("run");
        assert_eq!(run.id, "b");
        assert_eq!(run.command, "sleep 10");
        assert_eq!(run.state, "running");
        assert_eq!(run.ended_at, None);
        assert!(!run.background);

        let run_a = latest_bash_run(&messages[..1]).expect("run a");
        assert_eq!(run_a.state, "success");
        assert!(run_a.background);
        assert_eq!(run_a.ended_at, Some(1_500));
        assert!(latest_bash_run(&[]).is_none());
    }

    #[test]
    fn selected_run_prefers_hud_choice_and_falls_back_to_latest() {
        let messages = vec![
            bash_message("a", Some("success"), false),
            bash_message("b", Some("success"), false),
        ];
        assert_eq!(selected_bash_run(&messages, Some("a")).unwrap().id, "a");
        assert_eq!(selected_bash_run(&messages, Some("missing")).unwrap().id, "b");
        assert_eq!(selected_bash_run(&messages, None).unwrap().id, "b");
    }

    #[test]
    fn flags_failed_and_cancelled_runs() {
        let failed = bash_message("f", Some("error"), true);
        assert_eq!(latest_bash_run(&[failed]).unwrap().state, "failed");
        let mut cancelled = bash_message("c", None, false);
        cancelled.interrupted = true;
        assert_eq!(latest_bash_run(&[cancelled]).unwrap().state, "cancelled");
    }
}
