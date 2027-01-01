//! 转录区顶部状态条：会话状态呼吸点、用时/速度/本会话用量读数、
//! 极速模式、历史芯片、用量限制、取消重试，以及上下文 / 能力 Popover。

use std::time::Duration;

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, tabular_digits, Animation, AnimationExt as _, AnyElement,
    App, Entity, InteractiveElement as _, IntoElement as _, MyButton, MyPopover, MyTooltip,
    ParentElement as _, PopoverPlacement, Styled as _, TestSupportExt as _, Window,
};
use omp_core::session_transcript::Transcript;
use omp_core::turn_stats::{
    average_tokens_per_second, format_duration_long, format_token_count,
    format_tokens_per_second, last_request_speed,
};
use omp_core::usage::SessionLedger;

use crate::process_display::ProcessDisplay;
use crate::session_actor::Command;
use crate::session_panels;
use crate::transcript_view::TranscriptView;
use crate::workbench::Workbench;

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

/// 历史芯片三态：错误 / 加载中 / 截断。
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
    if transcript.history_window_trimmed {
        let retained = transcript.messages.len().min(u32::MAX as usize) as u32;
        let total = transcript.history_total.unwrap_or(transcript.history_retained.unwrap_or(retained));
        return Some(HistoryChip::Truncated { retained, total });
    }
    match (transcript.history_retained, transcript.history_total) {
        (Some(retained), Some(total)) if retained < total => Some(HistoryChip::Truncated {
            retained,
            total,
        }),
        _ => None,
    }
}

/// 会话状态条三态：运行中 / 已完成 / 异常。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionStatus {
    Running,
    Done,
    Failed,
}

impl SessionStatus {
    pub(crate) fn from_state(running: bool, abnormal: bool) -> Self {
        if running {
            Self::Running
        } else if abnormal {
            Self::Failed
        } else {
            Self::Done
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Running => "运行中",
            Self::Done => "已完成",
            Self::Failed => "异常",
        }
    }

    pub(crate) fn color(self, p: &my_gpui_kit::theme::Palette) -> my_gpui_kit::Hsla {
        match self {
            Self::Running => p.success_text,
            Self::Done => p.warning_text,
            Self::Failed => p.danger_text,
        }
    }

    pub(crate) fn pulses(self) -> bool {
        matches!(self, Self::Running)
    }
}

fn session_status_dot(
    session: &str,
    status: SessionStatus,
    color: my_gpui_kit::Hsla,
    cx: &App,
) -> AnyElement {
    let dot = div()
        .id("transcript-status-dot")
        .test_support()
        .flex_none()
        .w(px(10.0))
        .h(px(10.0))
        .flex()
        .items_center()
        .justify_center();
    if status.pulses() && my_gpui_kit::motion_enabled(cx) {
        dot.with_animation(
            format!("transcript-status-pulse-{session}"),
            Animation::new(Duration::from_millis(1600))
                .repeat()
                .with_easing(gpui::ease_in_out),
            move |this, delta| {
                let wave = 1.0 - (2.0 * delta - 1.0).abs();
                this.opacity(0.3 + 0.7 * wave).child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded(px(999.0))
                        .bg(color),
                )
            },
        )
        .into_any_element()
    } else {
        dot.child(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .rounded(px(999.0))
                .bg(color),
        )
        .into_any_element()
    }
}

/// 状态条左侧读数：top/bottom 同一 usage 口径；平均速度按实际生成耗时计算。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StatusReadouts {
    pub elapsed_ms: i64,
    pub total_tokens: i64,
    pub avg_speed: Option<String>,
    pub current_speed: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn session_readouts(
    ledger: Option<&SessionLedger>,
    stats_output: u64,
    fallback_duration: i64,
    fallback_tokens: i64,
    fallback_output_tokens: i64,
    fallback_output_ms: i64,
    turn_duration_ms: Option<i64>,
    live_speed: Option<f64>,
) -> StatusReadouts {
    let ledger_elapsed = ledger.map(|ledger| ledger.elapsed_ms).unwrap_or(0);
    let elapsed_ms = turn_duration_ms.unwrap_or_else(|| ledger_elapsed.max(fallback_duration));
    let ledger_total = ledger.map(|ledger| ledger.tokens.total as i64).unwrap_or(0);
    let total_tokens = ledger_total.max(fallback_tokens);
    let ledger_output = ledger.map(|ledger| ledger.tokens.output as i64).unwrap_or(0);
    let output_tokens = if fallback_output_tokens > 0 {
        fallback_output_tokens
    } else if ledger_output > 0 {
        ledger_output
    } else {
        stats_output as i64
    };
    let speed_ms = if fallback_output_ms > 0 {
        fallback_output_ms
    } else {
        elapsed_ms
    };
    let avg_speed = (speed_ms > 0 && output_tokens > 0).then(|| {
        format_tokens_per_second(average_tokens_per_second(output_tokens, speed_ms))
    });
    let current_speed = live_speed
        .filter(|speed| speed.is_finite() && *speed > 0.0)
        .map(format_tokens_per_second);
    StatusReadouts {
        elapsed_ms,
        total_tokens,
        avg_speed,
        current_speed,
    }
}

pub fn render_status_bar(
    workbench: Entity<Workbench>,
    view: Entity<TranscriptView>,
    session: String,
    now: i64,
    total_duration: i64,
    total_tokens: i64,
    total_output_tokens: i64,
    total_output_duration_ms: i64,
    hide_level: u8,
    details_expanded: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let p = my_gpui_kit::palette(cx);

    let (
        context_used,
        context_window,
        context_percent,
        usage_limit,
        history,
        history_busy,
        retry_active,
        context_open,
        capability_open,
        fast,
        safety,
        compaction,
        readouts,
        status,
        running,
    ) = {
        let wb = workbench.read(cx);
        let Some(transcript) = wb.transcripts.get(&session) else {
            return div().into_any_element();
        };
        let context_used = transcript.context_tokens;
        let context_window = transcript.context_window;
        let context_percent = transcript.context_percent.or_else(|| {
            match (context_used, context_window) {
                (Some(tokens), Some(window)) if window > 0 => {
                    Some(tokens as f64 / window as f64 * 100.0)
                }
                _ => None,
            }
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
        let compaction = transcript.compaction_boundaries;
        let history = history_chip(transcript);
        let history_busy = transcript.history_loading;
        let retry_active = (transcript.retrying
            || transcript.retry_in_flight
            || transcript.retry_deadline.is_some_and(|deadline| deadline > now))
            && !wb.running.get(&session).copied().unwrap_or(false);
        let running = wb.running.get(&session).copied().unwrap_or(false)
            || wb.is_session_starting(&session)
            || transcript.busy
            || transcript.awaiting_response
            || transcript.compacting
            || transcript.advisor_catchup
            || transcript.recovery_phase.as_deref() == Some("recovering")
            || retry_active;
        let abnormal = wb.is_abnormal_session(&session)
            || wb.connection_lost.contains(&session)
            || transcript.recovery_phase.as_deref() == Some("failed");
        let status = SessionStatus::from_state(running, abnormal);
        let live_speed = last_request_speed(
            &transcript.messages,
            transcript.live_output_tokens,
            now,
        );
        // 只在本轮确实进行时算“当前回合用时”：压缩、顾问追赶、启动中不算回合。
        let turn_active = transcript.busy
            || transcript.awaiting_response
            || transcript.retrying
            || transcript.retry_in_flight
            || transcript.retry_deadline.is_some_and(|deadline| deadline > now)
            || (wb.running.get(&session).copied().unwrap_or(false)
                && !transcript.compacting
                && !transcript.advisor_catchup
                && transcript.recovery_phase.is_none());
        let turn_duration_ms = if turn_active {
            transcript
                .messages
                .iter()
                .rev()
                .find(|message| message.role == "user")
                .filter(|message| message.created_at > 0)
                .map(|message| (now - message.created_at).max(0))
        } else {
            None
        };
        let readouts = session_readouts(
            wb.session_ledger.as_ref(),
            wb.session_stats.as_ref().map(|stats| stats.output).unwrap_or(0),
            total_duration,
            total_tokens,
            total_output_tokens,
            total_output_duration_ms,
            turn_duration_ms,
            live_speed,
        );
        (
            context_used,
            context_window,
            context_percent,
            usage_limit,
            history,
            history_busy,
            retry_active,
            wb.context_open,
            wb.capability_open,
            wb.active_fast_mode(),
            safety_chip(wb.mode_label()),
            compaction,
            readouts,
            status,
            running,
        )
    };

    let context_color = match context_percent.map(context_tone) {
        Some(ContextTone::Danger) => p.danger_text,
        Some(ContextTone::Alert) => p.warning_text,
        Some(ContextTone::Warning) => p.warning_text,
        _ => p.accent,
    };
    let context_alert = context_percent.is_some_and(|percent| percent >= 85.0);
    let context_label = match (context_used, context_window) {
        (Some(used), Some(window)) if used > 0 && window > 0 => format!(
            "{}/{}",
            format_token_count(used as i64),
            format_token_count(window as i64)
        ),
        _ => context_percent
            .map(|percent| format!("{percent:.1}%"))
            .unwrap_or_else(|| "—".into()),
    };
    let context_tooltip = match (context_used, context_window, context_percent) {
        (Some(used), Some(window), Some(percent)) => format!(
            "上下文容量 {:.1}%（{} / {} tok）",
            percent,
            format_token_count(used as i64),
            format_token_count(window as i64)
        ),
        (_, _, Some(percent)) => format!("上下文容量 {:.1}%", percent),
        _ => "上下文容量".into(),
    };
    let context_fill = context_percent
        .map(|percent| ((percent / 100.0).clamp(0.0, 1.0) * 44.0) as f32)
        .unwrap_or(0.0);

    let history_kind = history.as_ref();
    let history_action = if history_busy {
        None
    } else {
        match history_kind {
            Some(HistoryChip::Error(_)) => Some((false, "重试")),
            Some(HistoryChip::Truncated { .. }) => Some((true, "查看完整会话")),
            _ => None,
        }
    };

    let status_color = status.color(&p);
    let show_details_toggle = workbench.read(cx).process_display != ProcessDisplay::Never;
    let view_toggle = view.clone();
    let mut readouts_group = div()
        .id("transcript-readouts")
        .test_support()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_3()
        .whitespace_nowrap()
        .child(
            div()
                .id("transcript-session-status")
                .test_support()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(status_color)
                .child(session_status_dot(&session, status, status_color, cx))
                .child(
                    div()
                        .id("transcript-status-label")
                        .test_support()
                        .child(status.label()),
                )
                .when(
                    readouts.elapsed_ms > 0 && hide_level < 3,
                    |this| {
                        this.child(
                            MyTooltip::new(
                                "transcript-duration-tip",
                                if running {
                                    "当前回合用时（从本轮提问起算）"
                                } else {
                                    "本会话累计用时（各问题耗时之和，不含提问间空闲）"
                                },
                            )
                            .child(
                                div()
                                    .id("transcript-duration")
                                    .font_features(tabular_digits())
                                    .child(format_duration_long(readouts.elapsed_ms)),
                            ),
                        )
                    },
                ),
        );
    if (readouts.avg_speed.is_some() || readouts.current_speed.is_some()) && hide_level < 2 {
        readouts_group = readouts_group.child(
            div()
                .id("transcript-speed")
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(p.text_tertiary)
                .font_features(tabular_digits())
                .when_some(readouts.avg_speed.clone(), |this, avg| {
                    this.child(
                        MyTooltip::new(
                            "transcript-speed-avg-tip",
                            "平均速度：输出 token ÷ 实际生成耗时（扣除首 token 等待 TTFT，不含工具执行与等待；无数据时退回累计用时）",
                        )
                        .child(div().child(format!("平均 {avg} tok/s"))),
                    )
                })
                .when(
                    readouts.avg_speed.is_some() && readouts.current_speed.is_some(),
                    |this| this.child(div().child("|")),
                )
                .when_some(readouts.current_speed.clone(), |this, now| {
                    this.child(
                        MyTooltip::new(
                            "transcript-speed-now-tip",
                            "实时速度：最后一次请求的平均输出速度（输出 token ÷ 请求耗时；流式请求按当前已输出与已耗时实时计算，无新输出时回退上一次请求，不归 0）",
                        )
                        .child(div().child(format!("实时 {now} tok/s"))),
                    )
                }),
        );
    }
    if readouts.total_tokens > 0 && hide_level < 6 {
        readouts_group = readouts_group.child(
            MyTooltip::new(
                "transcript-tokens-tip",
                "本会话累计用量（含输入、输出与缓存读写；与底部同口径）",
            )
            .child(
                div()
                    .id("transcript-tokens")
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .font_features(tabular_digits())
                    .child(format!(
                        "本会话 {} tokens",
                        format_token_count(readouts.total_tokens)
                    )),
            ),
        );
    }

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
        .child(readouts_group)
        .when(show_details_toggle, |this| {
            this.child(
                MyButton::new("transcript-details-toggle")
                    .label(if details_expanded {
                        "收起详情"
                    } else {
                        "展开详情"
                    })
                    .small()
                    .on_click(move |_, cx| {
                        view_toggle.update(cx, |view, cx| view.toggle_details(cx));
                    }),
            )
        })
        .when(fast, |this| {
            this.child(
                div()
                    .id("transcript-fast-mode")
                    .px_1p5()
                    .rounded(px(4.0))
                    .bg(p.accent_subtle)
                    .text_xs()
                    .text_color(p.accent)
                    .child("极速模式"),
            )
        })
        .when_some(safety, |this, (label, detail, warn)| {
            this.child(
                MyTooltip::new("transcript-safety-tip", detail).child(
                    div()
                        .id("transcript-safety-chip")
                        .test_support()
                        .px_1p5()
                        .rounded(px(4.0))
                        .text_xs()
                        .text_color(if warn { p.warning_text } else { p.text_secondary })
                        .child(label),
                ),
            )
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
        .when_some(usage_limit, |this, (label, detail)| {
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
        .when(hide_level < 5, |this| {
            this.when_some(history.as_ref(), |this, chip| match chip {
                HistoryChip::Error(error) => this.child(
                    MyTooltip::new(
                        "transcript-history-tip",
                        format!("历史未完整加载，对话可能不连续：{error}"),
                    )
                    .child(
                        div()
                            .id("transcript-history-chip")
                            .text_xs()
                            .text_color(p.warning_text)
                            .child("历史未完整加载"),
                    ),
                ),
                HistoryChip::Loading { loaded, total } => this.child(
                    div()
                        .id("transcript-history-chip")
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("加载历史 {loaded}/{total}")),
                ),
                HistoryChip::Truncated { retained, total } => this.child(
                    MyTooltip::new(
                        "transcript-history-tip",
                        format!(
                            "内存中保留最近 {retained} 条，历史共 {total} 条；更早内容可查看完整会话"
                        ),
                    )
                    .child(
                        div()
                            .id("transcript-history-chip")
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!("已加载 {retained}/{total}")),
                    ),
                ),
            })
        })
        .when_some(history_action.filter(|_| hide_level < 5), |this, (full, label)| {
            let workbench = workbench.clone();
            this.child(
                MyButton::new("transcript-history-action")
                    .label(label)
                    .small()
                    .on_click(move |_, cx| {
                        let task_id = workbench.read(cx).active_id.clone().unwrap_or_default();
                        workbench.update(cx, |wb, cx| {
                            let _ = wb.actor.send(Command::ReloadHistory { task_id, full });
                            cx.notify();
                        });
                    }),
            )
        })
        .child(div().flex_1())
        .when(context_alert, |this| {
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
        });

    // 上下文 / 能力 Popover：保留触发按钮 id，受控开合写回 workbench 字段。
    let wb_weak = workbench.downgrade();
    let view_weak = view.downgrade();
    let trigger = MyButton::new("transcript-context-panel")
        .tooltip(context_tooltip)
        .small()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .relative()
                        .w(px(44.0))
                        .h(px(6.0))
                        .rounded(px(999.0))
                        .bg(p.bg_elevated)
                        .overflow_hidden()
                        .child(div().h_full().w(px(context_fill)).bg(context_color))
                        .when_some(compaction, |this, bounds| {
                            let marker_left = |percent: f64| {
                                ((percent / 100.0).clamp(0.0, 1.0) * 44.0) as f32
                            };
                            this.when(bounds.threshold_percent.is_finite(), |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .left(px(marker_left(bounds.threshold_percent)))
                                        .top(px(0.0))
                                        .w(px(1.5))
                                        .h(px(6.0))
                                        .bg(p.warning_text),
                                )
                            })
                            .when_some(
                                bounds
                                    .speculation_percent
                                    .filter(|percent| percent.is_finite()),
                                |this, percent| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .left(px(marker_left(percent)))
                                            .top(px(0.0))
                                            .w(px(1.0))
                                            .h(px(6.0))
                                            .bg(p.text_tertiary),
                                    )
                                },
                            )
                        }),
                )
                .child(div().child(context_label))
                .child(div().child(if context_open { "▴" } else { "▾" })),
        );
    let context_scroll: my_gpui_kit::ScrollHandle = window
        .use_keyed_state("context-panel-popover-scroll", cx, |_, _| {
            my_gpui_kit::ScrollHandle::new()
        })
        .read(cx)
        .clone();
    let content = if context_open {
        crate::overlay::scroll_area(
            "context-panel-popover-content",
            crate::overlay::overlay_content_height(window, 420.0),
            &context_scroll,
            session_panels::context_popover_content(wb_weak.clone(), window, cx),
            cx,
        )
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
    let capability_scroll: my_gpui_kit::ScrollHandle = window
        .use_keyed_state("capability-panel-popover-scroll", cx, |_, _| {
            my_gpui_kit::ScrollHandle::new()
        })
        .read(cx)
        .clone();
    let content = if capability_open {
        crate::overlay::scroll_area(
            "capability-panel-popover-content",
            crate::overlay::overlay_content_height(window, 420.0),
            &capability_scroll,
            session_panels::capability_popover_content(wb_weak.clone(), window, cx),
            cx,
        )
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

/// 审批档位芯片：模式 → (标签, 说明, 是否高风险强调)；未知模式不显示。
pub(crate) fn safety_chip(mode_label: &str) -> Option<(&'static str, &'static str, bool)> {
    match crate::workbench::approval_mode(mode_label)? {
        "always-ask" => Some((
            "审批：逐项确认",
            "写入与危险命令前逐项确认（规划 / 确认模式）",
            false,
        )),
        "write" => Some((
            "审批：编辑自动",
            "允许直接编辑文件，危险命令仍需确认（编辑模式）",
            false,
        )),
        "yolo" => Some((
            "审批：完全访问",
            "完全访问档：直接执行任务与必要命令，不再请求确认（完全模式）",
            true,
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omp_core::session_transcript::Transcript;
    use omp_core::usage::{SessionLedger, UsageTokens};

    #[test]
    fn 会话状态三态运行优先且仅运行中呼吸() {
        assert_eq!(SessionStatus::from_state(true, true), SessionStatus::Running);
        assert_eq!(SessionStatus::from_state(false, true), SessionStatus::Failed);
        assert_eq!(SessionStatus::from_state(false, false), SessionStatus::Done);
        assert_eq!(SessionStatus::Running.label(), "运行中");
        assert_eq!(SessionStatus::Done.label(), "已完成");
        assert_eq!(SessionStatus::Failed.label(), "异常");
        assert!(SessionStatus::Running.pulses());
        assert!(!SessionStatus::Done.pulses());
        assert!(!SessionStatus::Failed.pulses());
    }

    #[test]
    fn 会话状态颜色使用主题语义色() {
        fn assert_color_eq(actual: my_gpui_kit::Hsla, expected: my_gpui_kit::Hsla) {
            assert_eq!(
                (actual.h, actual.s, actual.l, actual.a),
                (expected.h, expected.s, expected.l, expected.a)
            );
        }

        let dark = my_gpui_kit::theme::Palette::dark(180.0);
        assert_color_eq(SessionStatus::Running.color(&dark), dark.success_text);
        assert_color_eq(SessionStatus::Done.color(&dark), dark.warning_text);
        assert_color_eq(SessionStatus::Failed.color(&dark), dark.danger_text);

        let light = my_gpui_kit::theme::Palette::light(270.0);
        assert_color_eq(SessionStatus::Running.color(&light), light.success_text);
        assert_color_eq(SessionStatus::Done.color(&light), light.warning_text);
        assert_color_eq(SessionStatus::Failed.color(&light), light.danger_text);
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
        transcript.history_window_trimmed = true;
        assert!(matches!(
            history_chip(&transcript),
            Some(HistoryChip::Truncated { retained: 0, total: 10 })
        ));
        transcript.history_window_trimmed = false;
        assert!(history_chip(&transcript).is_none());
    }

    #[test]
    fn 审批档位芯片覆盖四种模式并标出完全访问风险() {
        assert_eq!(safety_chip("规划").map(|chip| chip.0), Some("审批：逐项确认"));
        assert_eq!(safety_chip("确认").map(|chip| chip.0), Some("审批：逐项确认"));
        assert_eq!(safety_chip("编辑").map(|chip| chip.0), Some("审批：编辑自动"));
        let yolo = safety_chip("完全").expect("完全模式必须有芯片");
        assert_eq!(yolo.0, "审批：完全访问");
        assert!(yolo.2, "完全访问档必须用风险色强调");
        assert!(safety_chip("未知").is_none());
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

    #[test]
    fn 状态读数优先账本且平均速度只算输出() {
        let ledger = SessionLedger {
            tokens: UsageTokens {
                input: 1_000,
                output: 1_000,
                total: 2_000,
                ..Default::default()
            },
            elapsed_ms: 4_000,
            by_model: Vec::new(),
        };
        let readouts = session_readouts(
            Some(&ledger),
            500,
            9_000,
            1_500,
            800,
            2_000,
            Some(5_000),
            Some(12.4),
        );
        assert_eq!(readouts.elapsed_ms, 5_000, "运行中显示当前回合用时");
        assert_eq!(readouts.total_tokens, 2_000, "总用量取账本与实时较大值");
        assert_eq!(readouts.avg_speed.as_deref(), Some("400"), "平均速度按生成耗时");
        assert_eq!(readouts.current_speed.as_deref(), Some("12"));

        let idle = session_readouts(
            Some(&ledger),
            500,
            9_000,
            1_500,
            800,
            2_000,
            None,
            Some(12.4),
        );
        assert_eq!(idle.elapsed_ms, 9_000, "空闲显示账本与回合耗时较大值");

        let live = session_readouts(
            Some(&ledger),
            0,
            1_000,
            3_000,
            800,
            2_000,
            Some(1_000),
            None,
        );
        assert_eq!(live.total_tokens, 3_000, "账本落后时顶部与底部实时值一致");
        assert!(live.current_speed.is_none(), "没有最后一次请求数据时不显示 0");

        let fallback = session_readouts(None, 800, 2_000, 5_000, 0, 0, None, None);
        assert_eq!(fallback.elapsed_ms, 2_000);
        assert_eq!(fallback.total_tokens, 5_000);
        assert_eq!(fallback.avg_speed.as_deref(), Some("400"));
        assert!(fallback.current_speed.is_none());
    }
}
