//! 后台任务 / 服务面板：展示 `omp ps --all --plain --json` 的 daemon 单元（只读 + 刷新）。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, IntoElement, ParentElement, Render,
    Styled, Window,
};
use my_gpui_kit::{MyButton, MyDialog};

pub struct JobsDialog {
    pub workbench: Entity<crate::workbench::Workbench>,
    pub open: bool,
    pub loading: bool,
    pub daemon: omp_core::perf::DaemonUnits,
    epoch: u64,
}

impl JobsDialog {
    pub fn new(workbench: Entity<crate::workbench::Workbench>) -> Self {
        Self {
            workbench,
            open: false,
            loading: false,
            daemon: omp_core::perf::DaemonUnits::default(),
            epoch: 0,
        }
    }

    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.open = true;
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
                dialog.daemon = snapshot.daemon;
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
                body = body.child(
                    div()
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
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child(unit.state.clone()),
                        ),
                );
            }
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
