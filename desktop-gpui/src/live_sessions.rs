//! 项目栏右侧的「运行中会话」面板：跨项目存活会话的计数与列表。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window,
};

// 面板每帧从 Workbench 读状态，Workbench 变化会重绘它，不需要额外订阅。
use omp_core::catalog::SessionMeta;

use crate::workbench::Workbench;

/// 存活会话的一行视图。
#[derive(Clone, Debug, PartialEq)]
pub struct LiveSession {
    pub session: SessionMeta,
    pub project: String,
    pub keep_alive: bool,
    /// 三档：运行中 / 已完成 / 失败；Stopped 为存活但还没跑过回合（不进计数）。
    pub tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Running,
    Done,
    Failed,
    Stopped,
}

pub struct LiveSessions {
    workbench: Entity<Workbench>,
    _sub: Option<Subscription>,
}

impl LiveSessions {
    pub fn new(workbench: Entity<Workbench>, _cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            _sub: None,
        }
    }
}

impl Render for LiveSessions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let workbench = self.workbench.clone();
        let view = cx.entity();
        let open = self.workbench.read(cx).live_sessions_open;
        let sessions = live_sessions(cx, &self.workbench);
        let running = sessions
            .iter()
            .filter(|item| item.tone == Tone::Running)
            .count();
        let done = sessions
            .iter()
            .filter(|item| item.tone == Tone::Done)
            .count();
        let failed = sessions
            .iter()
            .filter(|item| item.tone == Tone::Failed)
            .count();
        let counts_label = [
            (running, "运行中"),
            (done, "已完成"),
            (failed, "失败"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, label)| format!("{label} {count}"))
        .collect::<Vec<_>>()
        .join(" · ");
        let trigger = div()
            .id("live-sessions-trigger")
            .test_support()
            .h(px(26.0))
            .px(px(4.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .rounded(px(8.0))
            .cursor_pointer()
            .bg(if open { p.bg_elevated } else { p.bg_surface })
            .text_xs()
            .text_color(p.text_secondary)
            .aria_label(if counts_label.is_empty() {
                "运行中会话".to_string()
            } else {
                format!("运行中会话 · {counts_label}")
            })
            .child(
                my_gpui_kit::MyIcon::new("CollectionTag")
                    .size(px(crate::ui_metrics::icon::INLINE)),
            )
            .when(running + done + failed > 0, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.0))
                        .ml(px(2.0))
                        .when(running > 0, |this| {
                            this.child(counter("live-count-running", running, p.success_text))
                        })
                        .when(done > 0, |this| {
                            this.child(counter("live-count-done", done, p.warning_text))
                        })
                        .when(failed > 0, |this| {
                            this.child(counter("live-count-failed", failed, p.danger_text))
                        }),
                )
            });
        let mut list = div()
            .id("live-sessions-list")
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child("运行中会话"),
            );
        if sessions.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("当前没有进程存活的会话"),
            );
        }
        for item in sessions {
            let id = item.session.id.clone();
            let meta = item.session.clone();
            let entity = view.clone();
            let close_entity = view.clone();
            let close_id = id.clone();
            let dot_color = match item.tone {
                Tone::Running => Some(p.success),
                Tone::Done => Some(p.warning),
                Tone::Failed => Some(p.danger),
                Tone::Stopped => None,
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("live-session-{id}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .flex_shrink_0()
                            .rounded(px(3.0))
                            .when_some(dot_color, |this, color| this.bg(color)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .child(if item.session.title.is_empty() {
                                "未命名会话".to_string()
                            } else {
                                item.session.title.clone()
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(item.project.clone()),
                    )
                    .when(item.keep_alive, |this| {
                        this.child(
                            div()
                                .w(px(8.0))
                                .h(px(8.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(p.accent),
                        )
                    })
                    .child(
                        my_gpui_kit::MyIconButton::new(
                            SharedString::from(format!("live-session-close-{id}")),
                            "Close",
                        )
                        .size(px(crate::ui_metrics::icon::BUTTON))
                        .accessibility_label("结束会话")
                        .tooltip("结束会话")
                        .on_click(move |_, cx| {
                            cx.stop_propagation();
                            let id = close_id.clone();
                            close_entity.update(cx, |this, cx| {
                                let workbench = this.workbench.clone();
                                workbench.update(cx, |wb, _| wb.shutdown_session(&id));
                                my_gpui_kit::services::toast(
                                    cx,
                                    "已结束会话进程",
                                    my_gpui_kit::ToastOptions {
                                        kind: Some(my_gpui_kit::FeedbackKind::Success),
                                        ..Default::default()
                                    },
                                );
                            });
                        }),
                    )
                    .on_click(move |_, _, cx| {
                        let meta = meta.clone();
                        entity.update(cx, |this, cx| {
                            this.workbench.update(cx, |wb, cx| {
                                wb.live_sessions_open = false;
                                wb.open_session(&meta, cx);
                            });
                        });
                    }),
            );
        }
        let list_scroll: my_gpui_kit::ScrollHandle = window
            .use_keyed_state("live-sessions-scroll", cx, |_, _| {
                my_gpui_kit::ScrollHandle::new()
            })
            .read(cx)
            .clone();
        let list = crate::overlay::scroll_area(
            "live-sessions-list",
            crate::overlay::overlay_content_height(window, 320.0),
            &list_scroll,
            list,
            cx,
        );
        let weak = workbench;
        my_gpui_kit::MyPopover::new("live-sessions-popover")
            .placement(my_gpui_kit::PopoverPlacement::BottomEnd)
            .controlled()
            .width(px(340.0))
            .open(open)
            .on_open_change(move |open, _window, cx| {
                weak.update(cx, |wb, cx| {
                    wb.live_sessions_open = open;
                    cx.notify();
                });
            })
            .trigger(trigger)
            .content(list)
    }
}

fn counter(id: &'static str, count: usize, color: my_gpui_kit::Hsla) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .h(px(16.0))
        .px(px(5.0))
        .rounded_full()
        .bg(my_gpui_kit::with_alpha(color, 0.14))
        .font_family(crate::MONO_FONT_FAMILY)
        .text_xs()
        .text_color(color)
        .flex()
        .items_center()
        .gap(px(3.0))
        .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(color.opacity(0.9)))
        .child(count.to_string())
}

/// 单个会话的存活判定与三档状态：只看进程存活（alive），空闲但进程还在的会话
/// 同样在列（对应 Tauri `LiveSessionsPanel` 的 `isTaskAlive` + `visibleRunState`）。
fn live_tone(alive: bool, failed: bool, running: bool, has_history: bool) -> Option<Tone> {
    if !alive {
        return None;
    }
    // 运行中优先于历史失败：与侧栏 `run_state` 同口径，旧报错不能让正在跑的会话变红。
    Some(if running {
        Tone::Running
    } else if failed {
        Tone::Failed
    } else if has_history {
        Tone::Done
    } else {
        Tone::Stopped
    })
}

/// 存活会话：只收进程还在跑的（或保活的），排除已归档。
pub fn live_sessions(cx: &App, workbench: &Entity<Workbench>) -> Vec<LiveSession> {
    let workbench = workbench.read(cx);
    let archived = omp_core::sidebar_state::ProjectsState::load(&workbench.dirs)
        .map(|state| state.archived_sessions.clone())
        .unwrap_or_default();
    let mut out: Vec<LiveSession> = workbench
        .sessions
        .iter()
        .filter(|session| !archived.iter().any(|item| &item.id == &session.id))
        .filter(|session| !workbench.is_hidden_prewarm_session(&session.id))
        .filter_map(|session| {
            let tone = live_tone(
                workbench.alive.contains(&session.id),
                workbench.failures.contains_key(&session.id),
                workbench.running.get(&session.id).copied().unwrap_or(false),
                workbench.transcripts.get(&session.id).is_some_and(|transcript| {
                    transcript
                        .messages
                        .iter()
                        .any(|message| message.role == "assistant")
                }),
            )?;
            Some(LiveSession {
                session: session.clone(),
                project: workbench.project_display_name(&session.cwd),
                keep_alive: workbench.keep_alive.contains(&session.id),
                tone,
            })
        })
        .collect();
    out.sort_by(|a, b| a.session.title.cmp(&b.session.title));
    out
}

/// 存活会话上限（`enforceLiveLimit`）：整树内存超过阈值（`armed`）且会话数超过 `limit` 时，
/// 关闭最久未活动的非运行/非保活/非当前会话。未超阈值时不按数量回收。
pub fn enforce_live_limit(workbench: &mut Workbench, limit: usize, armed: bool) -> Vec<String> {
    if !armed {
        return Vec::new();
    }
    // active_id 与 alive 键可能一边是临时 id 一边是真实 id：统一解析后再比较，当前会话永不被驱逐。
    let active = workbench
        .active_id
        .as_deref()
        .map(|id| workbench.resolve_session_id(id).to_owned());
    let candidates: Vec<omp_core::auto_compact::LiveCandidate> = workbench
        .alive
        .iter()
        .filter(|id| !workbench.is_hidden_prewarm_session(id))
        .map(|id| {
            let resolved = workbench.resolve_session_id(id).to_owned();
            omp_core::auto_compact::LiveCandidate {
                tab_id: id.clone(),
                busy: workbench.is_session_busy(&resolved),
                keep_alive: workbench.keep_alive.contains(id)
                    || workbench.keep_alive.contains(&resolved)
                    || active.as_deref() == Some(resolved.as_str()),
                last_frame_at_ms: workbench
                    .last_frame_at
                    .get(id)
                    .or_else(|| workbench.last_frame_at.get(&resolved))
                    .copied()
                    .unwrap_or(0),
            }
        })
        .collect();
    let evicted = omp_core::auto_compact::select_live_evictions(
        &candidates,
        limit,
        active.as_deref(),
    );
    for id in &evicted {
        workbench.shutdown_session(id);
    }
    evicted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_wins_over_stale_failure() {
        // 会话正常运行（running）时，历史遗留的失败标记不能让「运行中会话」面板判成红点。
        assert_eq!(live_tone(true, true, true, true), Some(Tone::Running));
        assert_eq!(live_tone(true, true, true, false), Some(Tone::Running));
    }

    #[test]
    fn idle_but_alive_session_stays_live() {
        // 进程存活、回合已结束（running=false）的会话不能被当成已关闭剔除。
        assert_eq!(live_tone(true, false, false, true), Some(Tone::Done));
        assert_eq!(live_tone(true, false, false, false), Some(Tone::Stopped));
        assert_eq!(live_tone(true, false, true, true), Some(Tone::Running));
        assert_eq!(live_tone(true, true, false, true), Some(Tone::Failed));
        // 进程已退出（alive=false）才不进列表，与保活标记无关。
        assert_eq!(live_tone(false, false, false, true), None);
    }
}
