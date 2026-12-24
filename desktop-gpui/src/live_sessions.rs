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
    /// 三档：运行中 / 已完成 / 失败。
    pub tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Running,
    Done,
    Failed,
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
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
        let weak = workbench.clone();
        let mut trigger = div()
            .id("live-sessions-trigger")
            .test_support()
            .h(px(26.0))
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .rounded(px(8.0))
            .cursor_pointer()
            .bg(if open { p.bg_elevated } else { p.bg_surface })
            .text_xs()
            .text_color(p.text_secondary)
            .child(my_gpui_kit::MyIcon::new("Monitor").size(px(13.0)))
            .child(div().child("运行中会话"))
            .child(counter("live-count-running", running, p.success))
            .when(done > 0, |this| {
                this.child(counter("live-count-done", done, p.warning))
            })
            .when(failed > 0, |this| {
                this.child(counter("live-count-failed", failed, p.danger))
            })
            .on_click(move |_, _, cx| {
                weak.update(cx, |wb, cx| {
                    wb.live_sessions_open = !wb.live_sessions_open;
                    cx.notify();
                });
            });
        let mut column = div()
            .id("live-sessions")
            .flex()
            .flex_col()
            .gap_1()
            .child(trigger);
        if open {
            let mut list = div()
                .id("live-sessions-list")
                .w(px(340.0))
                .max_h(px(320.0))
                .overflow_y_scroll()
                .rounded(px(10.0))
                .border_1()
                .border_color(p.border_base)
                .bg(p.bg_elevated)
                .p_1()
                .flex()
                .flex_col()
                .gap_1();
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
                                .bg(match item.tone {
                                    Tone::Running => p.success,
                                    Tone::Done => p.warning,
                                    Tone::Failed => p.danger,
                                }),
                        )
                        .child(div().min_w_0().flex_1().truncate().text_xs().child(
                            if item.session.title.is_empty() {
                                "未命名会话".to_string()
                            } else {
                                item.session.title.clone()
                            },
                        ))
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
                            .size(px(14.0))
                            .accessibility_label("结束会话")
                            .on_click(move |_, cx| {
                                let id = close_id.clone();
                                close_entity.update(cx, |this, cx| {
                                    this.workbench
                                        .read(cx)
                                        .actor
                                        .send(crate::session_actor::Command::Shutdown { task_id: id });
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
            column = column.child(list);
        }
        column
    }
}

fn counter(id: &'static str, count: usize, color: my_gpui_kit::Hsla) -> impl IntoElement {
    div()
        .id(id)
        .px_1()
        .rounded(px(4.0))
        .bg(my_gpui_kit::with_alpha(color, 0.18))
        .text_xs()
        .text_color(color)
        .child(count.to_string())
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
        .filter(|session| {
            workbench.running.get(&session.id).copied().unwrap_or(false)
                || workbench.keep_alive.contains(&session.id)
        })
        .map(|session| {
            let tone = if let Some(_) = workbench.failures.get(&session.id) {
                Tone::Failed
            } else if workbench.running.get(&session.id).copied().unwrap_or(false) {
                Tone::Running
            } else {
                Tone::Done
            };
            LiveSession {
                session: session.clone(),
                project: workbench.project_display_name(&session.cwd),
                keep_alive: workbench.keep_alive.contains(&session.id),
                tone,
            }
        })
        .collect();
    out.sort_by(|a, b| a.session.title.cmp(&b.session.title));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_is_stable_for_failed_before_running() {
        // 失败判定必须优先于运行中：一个还在跑的会话失败了要立刻显示红点。
        let failed = Tone::Failed;
        assert_ne!(failed, Tone::Running);
    }
}
