//! 转录区顶部状态条：对齐 Tauri `TranscriptPane` 的状态点、模型/思考/上下文读数、
//! 三态折叠、历史芯片、用量限制、取消重试、导出 HTML，以及上下文 / 能力 Popover。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AnyElement, App, Entity, InteractiveElement as _,
    IntoElement as _,
    MyButton, MyPopover, MyTooltip, ParentElement as _, PopoverPlacement, Styled as _,
    TestSupportExt as _, Window,
};
use omp_core::session_transcript::Transcript;
use omp_core::turn_stats::{format_duration_long, format_token_count};

use crate::session_panels;
use crate::session_actor::Command;
use crate::transcript_view::TranscriptView;
use crate::workbench::{UiEvent, Workbench};

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 状态条状态机：状态点文案与颜色、重试倒计时、恢复阶段、顾问追赶。
pub(crate) fn status_info(
    starting: bool,
    transcript: &Transcript,
    now: i64,
) -> (String, bool, bool) {
    if starting {
        return ("启动中".into(), false, false);
    }
    if transcript.compacting {
        return (
            transcript
                .compaction_label
                .clone()
                .unwrap_or_else(|| "正在压缩上下文".into()),
            false,
            false,
        );
    }
    let retry_active = transcript.retrying
        || transcript.retry_in_flight
        || transcript.retry_deadline.is_some_and(|deadline| deadline > now);
    if retry_active {
        let label = if transcript.retry_in_flight {
            "重试中…".to_string()
        } else if let Some(deadline) = transcript.retry_deadline.filter(|deadline| *deadline > now) {
            format!("{} 秒后重试", ((deadline - now + 999) / 1000).max(1))
        } else {
            match (transcript.retry_attempt, transcript.retry_max) {
                (Some(attempt), Some(max)) => format!("重试中 {attempt}/{max}"),
                (Some(attempt), None) => format!("重试中（第 {attempt} 次）"),
                _ => "重试中".to_string(),
            }
        };
        return (label, true, false);
    }
    match transcript.recovery_phase.as_deref() {
        Some("recovering") => return ("恢复中".into(), false, false),
        Some("failed") => return ("恢复失败".into(), true, false),
        _ => {}
    }
    if transcript.advisor_catchup {
        return ("顾问追赶中".into(), false, false);
    }
    if transcript.busy || transcript.awaiting_response {
        return ("运行中".into(), false, false);
    }
    ("空闲".into(), false, false)
}

/// 上下文占用色阶：≥70 warning、≥85 alert、≥90 danger（对齐 Tauri）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContextTone {
    Normal,
    Warning,
    Alert,
    Danger,
}

pub(crate) fn context_tone(percent: f64) -> ContextTone {
    if percent >= 90.0 {
        ContextTone::Danger
    } else if percent >= 85.0 {
        ContextTone::Alert
    } else if percent >= 70.0 {
        ContextTone::Warning
    } else {
        ContextTone::Normal
    }
}

/// 状态条按宽度自动收纳档位 0..6（带 24px 滞回，避免宽度抖动时反复折返）。
pub(crate) fn status_hide_level(width: f32, previous: u8) -> u8 {
    const THRESHOLDS: [f32; 6] = [1280.0, 1120.0, 980.0, 860.0, 740.0, 620.0];
    let previous = previous.min(6);
    let mut level = 0u8;
    for threshold in THRESHOLDS {
        if width < threshold {
            level += 1;
        }
    }
    // 切换档位需要跨过 24px 滞回带。
    if level > previous {
        let boundary = THRESHOLDS[previous as usize];
        if width > boundary - 24.0 {
            return previous;
        }
    } else if level < previous {
        let boundary = THRESHOLDS[(previous - 1) as usize];
        if width < boundary + 24.0 {
            return previous;
        }
    }
    level
}

/// 历史芯片三态：错误（重试）/ 加载中 / 截断（查看完整会话）。
pub(crate) enum HistoryChip {
    Error(String),
    Loading { loaded: u32, total: u32 },
    Truncated { retained: u32, total: u32 },
}

pub(crate) fn history_chip(transcript: &Transcript) -> Option<HistoryChip> {
    if let Some(error) = transcript.history_error.clone() {
        return Some(HistoryChip::Error(error));
    }
    if transcript.history_loading {
        return Some(HistoryChip::Loading {
            loaded: transcript.history_loaded.unwrap_or(0),
            total: transcript.history_total.unwrap_or(0),
        });
    }
    match (transcript.history_retained, transcript.history_total) {
        (Some(retained), Some(total)) if retained < total => Some(HistoryChip::Truncated {
            retained,
            total,
        }),
        _ => None,
    }
}

pub fn render_status_bar(
    workbench: Entity<Workbench>,
    view: Entity<TranscriptView>,
    session: String,
    now: i64,
    total_duration: i64,
    total_tokens: i64,
    exporting_html: bool,
    hide_level: u8,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;

    let (
        message_count,
        total_tokens_display,
        status_label,
        status_warning,
        model,
        thinking,
        context,
        context_percent,
        usage_limit,
        history,
        speed,
        prose_only,
        force_expanded,
        retry_active,
        context_open,
        capability_open,
        fast,
    ) = {
        let wb = workbench.read(cx);
        let Some(transcript) = wb.transcripts.get(&session) else {
            return div().into_any_element();
        };
        let starting = wb.is_session_starting(&session)
            && transcript.messages.is_empty()
            && !transcript.busy
            && !transcript.awaiting_response
            && !transcript.compacting
            && !transcript.retrying
            && transcript.last_error.is_none();
        let (status_label, status_warning, _) = status_info(starting, transcript, now);
        let model = transcript
            .model
            .clone()
            .or_else(|| Some(wb.selected_model.clone()))
            .filter(|model| !model.is_empty());
        let thinking = transcript
            .thinking_level
            .clone()
            .or_else(|| Some(wb.thinking.clone()))
            .filter(|level| !level.is_empty());
        let context_percent = transcript.context_percent.or_else(|| {
            match (transcript.context_tokens, transcript.context_window) {
                (Some(tokens), Some(window)) if window > 0 => {
                    Some(tokens as f64 / window as f64 * 100.0)
                }
                _ => None,
            }
        });
        let context = context_percent
            .map(|percent| format!("上下文 {:.1}%", percent))
            .or_else(|| match (transcript.context_tokens, transcript.context_window) {
                (Some(tokens), None) => {
                    Some(format!("上下文 {} tok", format_token_count(tokens as i64)))
                }
                _ => None,
            });
        let usage_limit = transcript.usage_limit.as_ref().map(|limit| {
            let label = match limit.stage.as_str() {
                "wrap_up" => "收尾宽限".to_string(),
                "low_priority" => "低优先级".to_string(),
                other => other.to_string(),
            };
            let mut detail = format!("阶段：{label}");
            if let Some(left) = limit.allowance_left_percent {
                detail.push_str(&format!("，额度剩余 {:.0}%", left));
            }
            if let Some(resets) = limit.resets_at_sec {
                let minutes = (resets / 60) % 1440;
                detail.push_str(&format!("，约 {:02}:{:02} 重置", minutes / 60, minutes % 60));
            }
            if limit.extra_usage {
                detail.push_str("，已启用额外用量");
            }
            (label, detail)
        });
        let history = history_chip(transcript);
        let speed = transcript
            .tokens_per_second
            .filter(|speed| speed.is_finite() && *speed > 0.0)
            .map(|speed| omp_core::turn_stats::format_tokens_per_second(speed));
        let ui = wb.session_ui.peek(&session);
        let prose_only = ui.is_some_and(|state| state.prose_only);
        let force_expanded = ui.and_then(|state| state.force_expanded);
        let retry_active = (transcript.retrying
            || transcript.retry_in_flight
            || transcript.retry_deadline.is_some_and(|deadline| deadline > now))
            && !wb.running.get(&session).copied().unwrap_or(false);
        (
            transcript.messages.len(),
            total_tokens,
            status_label,
            status_warning,
            model,
            thinking,
            context,
            context_percent,
            usage_limit,
            history,
            speed,
            prose_only,
            force_expanded,
            retry_active,
            wb.context_open,
            wb.capability_open,
            wb.active_fast_mode(),
        )
    };
    let _ = message_count;
    let avg_speed = (total_duration > 0 && total_tokens > 0).then(|| {
        omp_core::turn_stats::format_tokens_per_second(
            omp_core::turn_stats::average_tokens_per_second(total_tokens, total_duration),
        )
    });
    let speed_label = match (&avg_speed, &speed) {
        (Some(avg), Some(now)) => Some(format!("均 {avg} ｜ 现 {now}")),
        (None, Some(now)) => Some(format!("现 {now}")),
        (Some(avg), None) => Some(format!("均 {avg}")),
        (None, None) => None,
    };
    let speed_tip = format!(
        "平均速度 = 本会话累计 tokens / 累计运行时长；当前速度取引擎最近一次上报。均 {} ｜ 现 {}",
        avg_speed.as_deref().unwrap_or("—"),
        speed.as_deref().unwrap_or("—")
    );
    let status_color = if status_label == "恢复失败" {
        p.danger_text
    } else if status_warning {
        p.warning
    } else if status_label == "空闲" {
        p.text_tertiary
    } else {
        p.accent
    };
    let context_color = match context_percent.map(context_tone) {
        Some(ContextTone::Danger) => p.danger_text,
        Some(ContextTone::Alert) => p.warning_text,
        Some(ContextTone::Warning) => p.warning_text,
        _ => p.text_tertiary,
    };
    let context_alert = context_percent.is_some_and(|percent| percent >= 85.0);
    let context_tooltip = context_percent.map(|percent| {
        let used = workbench
            .read(cx)
            .transcripts
            .get(&session)
            .and_then(|transcript| transcript.context_tokens);
        let window_tokens = workbench
            .read(cx)
            .transcripts
            .get(&session)
            .and_then(|transcript| transcript.context_window);
        match (used, window_tokens) {
            (Some(used), Some(window)) => format!(
                "上下文占用 {:.1}%（{} / {} tok）",
                percent,
                format_token_count(used as i64),
                format_token_count(window as i64)
            ),
            _ => format!("上下文占用 {:.1}%", percent),
        }
    });

    let mut bar = div()
        .id("transcript-status-bar")
        .test_support()
        .h(px(36.0))
        .flex_shrink_0()
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_color(p.border_subtle)
        .bg(p.bg_surface)
        .child(
            div()
                .id("transcript-status-dot")
                .flex()
                .items_center()
                .gap_1()
                .child(div().w(px(7.0)).h(px(7.0)).rounded(px(999.0)).bg(status_color))
                .child(div().text_xs().text_color(p.text_secondary).child(status_label)),
        )
        .when_some(model, |this, model| {
            this.child(
                div()
                    .id("transcript-model")
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(model),
            )
        })
        .when(hide_level < 1, |this| {
            this.when_some(thinking, |this, thinking| {
                this.child(
                    div()
                        .id("transcript-thinking")
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("思考 {thinking}")),
                )
            })
        })
        .when_some(context, |this, context| {
            let item = div()
                .id("transcript-context")
                .text_xs()
                .text_color(context_color)
                .child(context);
            match context_tooltip {
                Some(tip) => this.child(MyTooltip::new("transcript-context-tip", tip).child(item)),
                None => this.child(item),
            }
        })
        .when(hide_level < 3, |this| {
            this.when_some(speed_label.clone(), |this, speed| {
                this.child(
                    MyTooltip::new("transcript-speed-tip", speed_tip.clone())
                        .child(
                            div()
                                .id("transcript-speed")
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(speed),
                        ),
                )
            })
        })
        .when(fast && hide_level < 4, |this| {
            this.child(
                div()
                    .id("transcript-fast-mode")
                    .px_1p5()
                    .rounded(px(4.0))
                    .bg(p.accent_subtle)
                    .text_xs()
                    .text_color(p.accent)
                    .child("快速模式"),
            )
        })
        .when(hide_level < 5, |this| {
            this.when_some(usage_limit, |this, (label, detail)| {
                this.child(
                    MyTooltip::new("transcript-usage-limit-tip", detail).child(
                        div()
                            .id("transcript-usage-limit")
                            .text_xs()
                            .text_color(p.warning_text)
                            .child(label),
                    ),
                )
            })
        })
        .when_some(history, |this, chip| {
            let workbench = workbench.clone();
            match chip {
                HistoryChip::Error(error) => this.child(
                    MyTooltip::new("transcript-history-tip", error).child(
                        MyButton::new("transcript-history-chip")
                            .label("重试")
                            .small()
                            .on_click(move |_, cx| {
                                let task_id = workbench.read(cx).active_id.clone().unwrap_or_default();
                                workbench.update(cx, |wb, cx| {
                                    let _ = wb.actor.send(Command::ReloadHistory {
                                        task_id,
                                        full: false,
                                    });
                                    cx.notify();
                                });
                            }),
                    ),
                ),
                HistoryChip::Loading { loaded, total } => this.child(
                    div()
                        .id("transcript-history-chip")
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("正在加载历史 {loaded}/{total}")),
                ),
                HistoryChip::Truncated { retained, total } => {
                    let workbench = workbench.clone();
                    this.child(
                        MyTooltip::new(
                            "transcript-history-tip",
                            format!("历史已截断，当前保留 {retained}/{total} 条"),
                        )
                        .child(
                            MyButton::new("transcript-history-chip")
                                .label("查看完整会话")
                                .small()
                                .on_click(move |_, cx| {
                                    let task_id =
                                        workbench.read(cx).active_id.clone().unwrap_or_default();
                                    workbench.update(cx, |wb, cx| {
                                        let _ = wb.actor.send(Command::ReloadHistory {
                                            task_id,
                                            full: true,
                                        });
                                        cx.notify();
                                    });
                                }),
                        ),
                    )
                }
            }
        })
        .when(retry_active, |this| {
            let workbench = workbench.clone();
            let session = session.clone();
            this.child(
                MyButton::new("transcript-abort-retry")
                    .label("取消重试")
                    .small()
                    .on_click(move |_, cx| {
                        let task_id = session.clone();
                        workbench.update(cx, |wb, cx| {
                            let _ = wb.actor.send(Command::Rpc {
                                task_id,
                                command: "abort_retry".into(),
                                params: serde_json::json!({}),
                                tag: "abort-retry".into(),
                            });
                            cx.notify();
                        });
                    }),
            )
        })
        .when(context_alert && hide_level < 5, |this| {
            let workbench = workbench.clone();
            this.child(
                MyButton::new("transcript-compact-alert")
                    .label("压缩上下文")
                    .small()
                    .on_click(move |_, cx| {
                        let workbench = workbench.clone();
                        workbench.update(cx, |wb, cx| wb.run_slash_command("/compact", cx));
                    }),
            )
        })
        .when(total_duration > 0 && hide_level < 4, |this| {
            this.child(
                MyTooltip::new(
                    "transcript-duration-tip",
                    format!(
                        "本会话累计运行 {}（仅统计回合耗时，不含等待输入）",
                        format_duration_long(total_duration)
                    ),
                )
                .child(
                    div()
                        .id("transcript-duration")
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("本会话 {}", format_duration_long(total_duration))),
                ),
            )
        })
        .when(total_tokens_display > 0 && hide_level < 2, |this| {
            this.child(
                MyTooltip::new(
                    "transcript-tokens-tip",
                    "本会话累计 token 用量（输入与输出合计，来自引擎用量上报）",
                )
                .child(
                    div()
                        .id("transcript-tokens")
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!(
                            "{} tok",
                            format_token_count(total_tokens_display as i64)
                        )),
                ),
            )
        })
        .child(div().flex_1())
        .child(MyButton::new("transcript-export-html").label("导出 HTML").small().on_click({
            let view = view.clone();
            let workbench = workbench.downgrade();
            let session = session.clone();
            move |window, cx| {
                view.update(cx, |view, cx| view.set_exporting_html(true, cx));
                let output_session = session.clone();
                let workbench = workbench.clone();
                my_gpui_kit::ext::file_dialog::save_file(
                    window,
                    cx,
                    my_gpui_kit::ext::SaveFileOptions::new()
                        .suggested_name(format!("{session}.html"))
                        .prompt("导出会话为 HTML"),
                    move |outcome, _, cx| {
                        let Some(workbench) = workbench.upgrade() else {
                            return;
                        };
                        if let my_gpui_kit::ext::FileDialogOutcome::Picked(path) = outcome {
                            let output = path.to_string_lossy().to_string();
                            workbench.update(cx, |wb, cx| {
                                let _ = wb.actor.send(Command::Rpc {
                                    task_id: output_session.clone(),
                                    command: "export_html".into(),
                                    params: serde_json::json!({ "outputPath": output }),
                                    tag: "app-ui-export-html".into(),
                                });
                                cx.notify();
                            });
                        }
                    },
                );
            }
        }))
        .when(exporting_html, |this| {
            this.child(
                div()
                    .id("transcript-exporting")
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("正在导出…"),
            )
        })
        .child({
            let workbench = workbench.clone();
            MyButton::new("transcript-prose-only")
                .label(if prose_only { "显示工具卡" } else { "只看对话" })
                .small()
                .on_click(move |_, cx| {
                    let workbench = workbench.clone();
                    workbench.update(cx, |wb, cx| wb.toggle_prose_only(cx));
                })
        })
        .child({
            let workbench = workbench.clone();
            MyButton::new("transcript-expand-all")
                .label(match force_expanded {
                    None => "自动",
                    Some(true) => "展开全部",
                    Some(false) => "折叠全部",
                })
                .small()
                .on_click({
                    let workbench = workbench.clone();
                    let view = view.clone();
                    let session = session.clone();
                    move |_, cx| {
                        let next = match force_expanded {
                            None => Some(true),
                            Some(true) => Some(false),
                            Some(false) => None,
                        };
                        workbench.update(cx, |wb, cx| {
                            wb.session_ui.mutate(&session, |state| {
                                state.force_expanded = next;
                            });
                            cx.notify();
                        });
                        view.update(cx, |view, cx| {
                            view.sync_force_expanded(cx);
                            cx.notify();
                        });
                    }
                })
        });

    // 上下文 / 能力 Popover：保留触发按钮 id，受控开合写回 workbench 字段。
    let wb_weak = workbench.downgrade();
    let view_weak = view.downgrade();
    let context_trigger_label = match context_percent {
        Some(percent) => format!(
            "上下文 {:.1}% {}",
            percent,
            if context_open { "▴" } else { "▾" }
        ),
        None => format!("上下文 {}", if context_open { "▴" } else { "▾" }),
    };
    let trigger = MyButton::new("transcript-context-panel")
        .label(context_trigger_label)
        .small();
    let content = if context_open {
        session_panels::context_popover_content(wb_weak.clone(), window, cx)
    } else {
        div().into_any_element()
    };
    let wb_for_change = wb_weak.clone();
    let view_for_change = view_weak.clone();
    bar = bar.child(
        MyPopover::new("context-panel-popover")
            .trigger(trigger)
            .placement(PopoverPlacement::TopEnd)
            .width(340.0)
            .controlled()
            .open(context_open)
            .on_open_change(move |next, _window, cx| {
                if let Some(workbench) = wb_for_change.upgrade() {
                    workbench.update(cx, |wb, cx| {
                        wb.context_open = next;
                        cx.notify();
                    });
                }
                if let Some(view) = view_for_change.upgrade() {
                    view.update(cx, |_, cx| cx.notify());
                }
            })
            .content(content),
    );

    let wb_weak = workbench.downgrade();
    let view_weak = view.downgrade();
    let trigger = MyButton::new("transcript-capability-panel")
        .label("能力")
        .small();
    let content = if capability_open {
        session_panels::capability_popover_content(wb_weak.clone(), window, cx)
    } else {
        div().into_any_element()
    };
    let wb_for_change = wb_weak.clone();
    let view_for_change = view_weak.clone();
    bar = bar.child(
        MyPopover::new("capability-panel-popover")
            .trigger(trigger)
            .placement(PopoverPlacement::TopEnd)
            .width(340.0)
            .controlled()
            .open(capability_open)
            .on_open_change(move |next, _window, cx| {
                if let Some(workbench) = wb_for_change.upgrade() {
                    workbench.update(cx, |wb, cx| {
                        wb.capability_open = next;
                        cx.notify();
                    });
                }
                if let Some(view) = view_for_change.upgrade() {
                    view.update(cx, |_, cx| cx.notify());
                }
            })
            .content(content),
    );

    bar.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use omp_core::session_transcript::Transcript;

    #[test]
    fn 状态信息覆盖启动压缩重试恢复顾问与空闲() {
        let mut transcript = Transcript::default();
        assert_eq!(status_info(true, &transcript, 1000).0, "启动中");
        transcript.compacting = true;
        transcript.compaction_label = Some("正在压缩上下文".into());
        assert_eq!(status_info(false, &transcript, 1000).0, "正在压缩上下文");
        transcript.compacting = false;
        transcript.retry_in_flight = true;
        assert_eq!(status_info(false, &transcript, 1000).0, "重试中…");
        transcript.retry_in_flight = false;
        transcript.retry_deadline = Some(3500);
        assert_eq!(status_info(false, &transcript, 1000).0, "3 秒后重试");
        transcript.retry_deadline = None;
        transcript.retrying = true;
        transcript.retry_attempt = Some(2);
        transcript.retry_max = Some(5);
        assert_eq!(status_info(false, &transcript, 1000).0, "重试中 2/5");
        transcript.retrying = false;
        transcript.recovery_phase = Some("recovering".into());
        assert_eq!(status_info(false, &transcript, 1000).0, "恢复中");
        transcript.recovery_phase = Some("failed".into());
        assert_eq!(status_info(false, &transcript, 1000).0, "恢复失败");
        transcript.recovery_phase = None;
        transcript.advisor_catchup = true;
        assert_eq!(status_info(false, &transcript, 1000).0, "顾问追赶中");
        transcript.advisor_catchup = false;
        transcript.busy = true;
        assert_eq!(status_info(false, &transcript, 1000).0, "运行中");
        transcript.busy = false;
        assert_eq!(status_info(false, &transcript, 1000).0, "空闲");
    }

    #[test]
    fn 上下文占用色阶按七十与八十五与九十阈值切换() {
        assert_eq!(context_tone(69.9), ContextTone::Normal);
        assert_eq!(context_tone(70.0), ContextTone::Warning);
        assert_eq!(context_tone(84.9), ContextTone::Warning);
        assert_eq!(context_tone(85.0), ContextTone::Alert);
        assert_eq!(context_tone(89.9), ContextTone::Alert);
        assert_eq!(context_tone(90.0), ContextTone::Danger);
    }

    #[test]
    fn 历史芯片覆盖加载错误截断三态() {
        let mut transcript = Transcript::default();
        assert!(history_chip(&transcript).is_none());
        transcript.history_loading = true;
        transcript.history_loaded = Some(3);
        transcript.history_total = Some(10);
        assert!(matches!(
            history_chip(&transcript),
            Some(HistoryChip::Loading { loaded: 3, total: 10 })
        ));
        transcript.history_loading = false;
        transcript.history_error = Some("超时".into());
        assert!(matches!(
            &history_chip(&transcript),
            Some(HistoryChip::Error(error)) if error == "超时"
        ));
        transcript.history_error = None;
        transcript.history_retained = Some(4);
        transcript.history_total = Some(10);
        assert!(matches!(
            history_chip(&transcript),
            Some(HistoryChip::Truncated { retained: 4, total: 10 })
        ));
        transcript.history_retained = Some(10);
        assert!(history_chip(&transcript).is_none());
    }

    #[test]
    fn 状态条宽度收纳带二十四像素滞回() {
        assert_eq!(status_hide_level(1300.0, 0), 0);
        assert_eq!(status_hide_level(1270.0, 0), 0);
        assert_eq!(status_hide_level(1250.0, 0), 1);
        assert_eq!(status_hide_level(1265.0, 1), 1);
        assert_eq!(status_hide_level(1300.0, 1), 1);
        assert_eq!(status_hide_level(1320.0, 1), 0);
    }
}
