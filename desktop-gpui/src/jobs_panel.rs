//! 后台任务 / 服务面板：展示 `omp ps --all --plain --json` 的 daemon 单元，
//! 支持刷新与停止/重启/终止（二次确认后调 `omp ps stop|restart|kill <unit-id>`）。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Render, Styled, TestSupportExt as _, Window,
};
use my_gpui_kit::{MyButton, MyDialog};

pub struct JobsDialog {
    pub workbench: Entity<crate::workbench::Workbench>,
    pub open: bool,
    pub loading: bool,
    pub daemon: omp_core::perf::DaemonUnits,
    epoch: u64,
    /// 待确认的操作：(action, unit id, label)。
    pending: Option<(String, String, String)>,
    busy: bool,
    action_notice: Option<String>,
    action_error: Option<String>,
}

fn action_label(action: &str) -> &'static str {
    match action {
        "stop" => "停止",
        "kill" => "终止",
        "restart" => "重启",
        _ => "操作",
    }
}

impl JobsDialog {
    pub fn new(workbench: Entity<crate::workbench::Workbench>) -> Self {
        Self {
            workbench,
            open: false,
            loading: false,
            daemon: omp_core::perf::DaemonUnits::default(),
            epoch: 0,
            pending: None,
            busy: false,
            action_notice: None,
            action_error: None,
        }
    }

    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        self.pending = None;
        self.action_notice = None;
        self.action_error = None;
        self.refresh(cx);
    }

    /// 后台线程采样本机 + `omp ps`，回来后写入 daemon 单元；过期请求按 epoch 丢弃。
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        self.loading = true;
        let dirs = self.workbench.read(cx).dirs.clone();
        cx.spawn(async move |weak, cx| {
            let snapshot =
                crate::workbench::blocking_task(cx, move || omp_core::perf::snapshot(&dirs)).await;
            let _ = weak.update(cx, |dialog, cx| {
                if dialog.epoch != epoch {
                    return;
                }
                dialog.loading = false;
                if let Some(snapshot) = snapshot {
                    dialog.daemon = snapshot.daemon;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_action(
        &mut self,
        action: &str,
        unit: &omp_core::perf::DaemonUnit,
        cx: &mut Context<Self>,
    ) {
        self.pending = Some((action.to_string(), unit.id.clone(), unit.label.clone()));
        self.action_error = None;
        self.action_notice = None;
        cx.notify();
    }

    fn cancel_action(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        cx.notify();
    }

    /// 确认后后台跑 `omp ps <action> <unit-id>`（project scope 带 `--dir`），完成后刷新。
    fn confirm_action(&mut self, cx: &mut Context<Self>) {
        let Some((action, unit_id, label)) = self.pending.take() else {
            return;
        };
        if self.busy {
            return;
        }
        let Some(unit) = self
            .daemon
            .units
            .iter()
            .find(|unit| unit.id == unit_id)
            .cloned()
        else {
            self.action_error = Some("后台任务单元已不存在，请刷新后重试".into());
            cx.notify();
            return;
        };
        self.busy = true;
        self.action_error = None;
        self.action_notice = None;
        let action_text = action_label(&action).to_string();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { omp_core::perf::control_daemon_unit(&action, &unit) })
                .await;
            let _ = weak.update(cx, |dialog, cx| {
                dialog.busy = false;
                match result {
                    Ok(out) if out.ok => {
                        dialog.action_notice =
                            Some(format!("{action_text}后台任务「{label}」已执行"));
                    }
                    Ok(out) => {
                        dialog.action_error = Some(if out.error.is_empty() {
                            out.output
                        } else {
                            out.error
                        });
                    }
                    Err(error) => dialog.action_error = Some(error),
                }
                dialog.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }
}

impl Render for JobsDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let close = cx.weak_entity();
        let close_x = cx.weak_entity();
        let refresh = cx.weak_entity();
        let refresh_btn = cx.weak_entity();
        let actions = cx.weak_entity();
        let mut body = div().flex().flex_col().gap_2().w_full();
        if self.loading {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("正在查询 omp ps…"),
            );
        } else if !self.daemon.available {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.warning_text)
                    .child(
                        self.daemon
                            .error
                            .clone()
                            .unwrap_or_else(|| "未查到后台服务".into()),
                    ),
            );
        } else if self.daemon.units.is_empty() {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("当前没有运行中的后台服务。"),
            );
        } else {
            for unit in &self.daemon.units {
                let kind = crate::perf_panel::daemon_kind_label(&unit.kind);
                let detail = crate::perf_panel::daemon_detail(unit);
                let unit_for_buttons = unit.clone();
                body = body.child(
                    div()
                        .id(format!("jobs-unit-{}", unit.id))
                        .test_support()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(p.bg_elevated)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(div().text_sm().child(unit.label.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(format!("{kind} · {detail}")),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(unit.state.clone()),
                                )
                                .child(
                                    MyButton::new(format!("jobs-stop-{}", unit.id))
                                        .label("停止")
                                        .small()
                                        .on_click({
                                            let weak = actions.clone();
                                            let unit = unit_for_buttons.clone();
                                            move |_, cx| {
                                                if let Some(dialog) = weak.upgrade() {
                                                    dialog.update(cx, |dialog, cx| {
                                                        dialog.request_action("stop", &unit, cx)
                                                    });
                                                }
                                            }
                                        }),
                                )
                                .child(
                                    MyButton::new(format!("jobs-restart-{}", unit.id))
                                        .label("重启")
                                        .small()
                                        .on_click({
                                            let weak = actions.clone();
                                            let unit = unit_for_buttons.clone();
                                            move |_, cx| {
                                                if let Some(dialog) = weak.upgrade() {
                                                    dialog.update(cx, |dialog, cx| {
                                                        dialog.request_action("restart", &unit, cx)
                                                    });
                                                }
                                            }
                                        }),
                                )
                                .child(
                                    MyButton::new(format!("jobs-kill-{}", unit.id))
                                        .label("终止")
                                        .small()
                                        .danger()
                                        .on_click({
                                            let weak = actions.clone();
                                            let unit = unit_for_buttons;
                                            move |_, cx| {
                                                if let Some(dialog) = weak.upgrade() {
                                                    dialog.update(cx, |dialog, cx| {
                                                        dialog.request_action("kill", &unit, cx)
                                                    });
                                                }
                                            }
                                        }),
                                ),
                        ),
                );
            }
        }
        if let Some((action, _, label)) = &self.pending {
            body = body.child(
                div()
                    .id("jobs-action-confirm-bar")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(p.warning_subtle)
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.warning_text)
                            .whitespace_normal()
                            .child(format!(
                                "确认{}后台任务「{label}」？",
                                action_label(action)
                            )),
                    )
                    .child(
                        MyButton::new("jobs-action-confirm")
                            .label("确认")
                            .small()
                            .primary()
                            .on_click({
                                let weak = actions.clone();
                                move |_, cx| {
                                    if let Some(dialog) = weak.upgrade() {
                                        dialog.update(cx, |dialog, cx| {
                                            dialog.confirm_action(cx)
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        MyButton::new("jobs-action-cancel")
                            .label("取消")
                            .small()
                            .ghost()
                            .on_click({
                                let weak = actions.clone();
                                move |_, cx| {
                                    if let Some(dialog) = weak.upgrade() {
                                        dialog.update(cx, |dialog, cx| {
                                            dialog.cancel_action(cx)
                                        });
                                    }
                                }
                            }),
                    ),
            );
        }
        if let Some(notice) = &self.action_notice {
            body = body.child(
                div()
                    .id("jobs-action-notice")
                    .test_support()
                    .text_xs()
                    .text_color(p.success_text)
                    .child(notice.clone()),
            );
        }
        if let Some(error) = &self.action_error {
            body = body.child(
                div()
                    .id("jobs-action-error")
                    .test_support()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error.clone()),
            );
        }
        body = body.child(
            div().flex().justify_end().w_full().child(
                MyButton::new("jobs-refresh")
                    .label("刷新")
                    .small()
                    .on_click(move |_, cx| {
                        if let Some(dialog) = refresh_btn.upgrade() {
                            dialog.update(cx, |dialog, cx| dialog.refresh(cx));
                        }
                    }),
            ),
        );
        MyDialog::new("jobs-dialog", "后台任务 / 服务")
            .open(self.open)
            .size(my_gpui_kit::DialogSize::Md)
            .confirm_text("刷新")
            .cancel_text("关闭")
            .on_confirm(move |_, cx| {
                if let Some(dialog) = refresh.upgrade() {
                    dialog.update(cx, |dialog, cx| dialog.refresh(cx));
                }
            })
            .on_cancel(move |_, cx| {
                if let Some(dialog) = close.upgrade() {
                    dialog.update(cx, |dialog, cx| dialog.close(cx));
                }
            })
            .on_close(move |_, cx| {
                if let Some(dialog) = close_x.upgrade() {
                    dialog.update(cx, |dialog, cx| dialog.close(cx));
                }
            })
            .child(body)
    }
}
