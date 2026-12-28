//! 会话信息栏：会话 ID、名称、人格、路径与导出 / 分享 / 关闭。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};

use crate::workbench::{UiEvent, Workbench};

pub struct SessionInfoBar {
    workbench: Entity<Workbench>,
    editing: bool,
    _sub: Subscription,
}

impl SessionInfoBar {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this, _, event: &UiEvent, cx| {
            if matches!(event, UiEvent::ToggleSessionDetails) {
                this.editing = false;
                cx.notify();
            }
        });
        Self {
            workbench,
            editing: false,
            _sub: sub,
        }
    }
}

impl Render for SessionInfoBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let workbench = self.workbench.clone();
        let view = cx.entity();
        let (session, persona, running, display_title) = {
            let wb = self.workbench.read(cx);
            let session = wb.active_session().cloned();
            let running = wb
                .active_id
                .as_ref()
                .and_then(|id| wb.running.get(id))
                .copied()
                .unwrap_or(false);
            let persona = {
                let id = wb.effective_persona_id();
                wb.personas()
                    .into_iter()
                    .find(|(persona, _)| persona == &id)
                    .map(|(_, name)| name)
                    .unwrap_or_else(|| if id.is_empty() { "默认".into() } else { id })
            };
            // 显示名走内存覆盖：自动命名 / 手动改名的结果不会被目录扫描冲掉。
            let display_title = session
                .as_ref()
                .map(|session| wb.session_display_title(session))
                .unwrap_or_default();
            (session, persona, running, display_title)
        };
        let Some(session) = session else {
            return div().into_any_element();
        };
        let weak = workbench.clone();
        let editing = self.editing;
        let name_input: Entity<gpui_component::input::InputState> =
            window.use_keyed_state("session-info-name", cx, |window, cx| {
                gpui_component::input::InputState::new(window, cx)
            });
        if !editing && name_input.read(cx).value() != display_title {
            name_input.update(cx, |input, cx| {
                input.set_value(display_title.clone(), window, cx)
            });
        }
        let name_read = name_input.clone();
        let id = session.id.clone();
        let cwd = session.cwd.clone();
        let title = if display_title.is_empty() {
            "未命名会话".to_string()
        } else {
            display_title
        };
        let mut bar = div()
            .id("session-info-bar")
            .flex_shrink_0()
            .w_full()
            .px_3()
            .py_1()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .text_xs()
            .child(
                div()
                    .text_color(p.text_tertiary)
                    .child("会话详情"),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(px(240.0))
                    .truncate()
                    .text_color(p.text_primary)
                    .child(title.clone()),
            )
            .child(
                div()
                    .text_color(p.text_tertiary)
                    .child(format!("ID：{}", id)),
            )
            .child(div().text_color(p.text_tertiary).child(format!(
                "{}{}",
                if running { "运行中" } else { "空闲" },
                if session.model.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", session.model)
                }
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_color(p.text_tertiary)
                            .child(format!("人格：{persona}")),
                    )
                    .child(
                        my_gpui_kit::MyIconButton::new("session-info-persona-tip", "InfoFilled")
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .accessibility_label("人格说明")
                            .tooltip(
                                "人格在会话启动时注入系统提示词，会话内不可更改；要换请新建会话。",
                            ),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(p.text_tertiary)
                    .child(cwd.clone()),
            )
            .child(div().flex_1())
            .child(
                my_gpui_kit::MyButton::new("session-info-collapse")
                    .label("收起")
                    .ghost()
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        let id = id.clone();
                        move |_, cx| {
                            weak.update(cx, |wb, cx| {
                                wb.session_ui
                                    .mutate(&id, |state| state.info_open = false);
                                cx.notify();
                            });
                        }
                    }),
            );
        bar = bar
            .child(
                my_gpui_kit::MyButton::new("session-info-copy-id")
                    .label("复制 ID")
                    .ghost()
                    .small()
                    .on_click({
                        let id = id.clone();
                        move |_, cx| {
                            my_gpui_kit::services::copy_text(cx, id.clone());
                            my_gpui_kit::services::toast(
                                cx,
                                "已复制会话 ID",
                                my_gpui_kit::ToastOptions {
                                    kind: Some(my_gpui_kit::FeedbackKind::Success),
                                    ..Default::default()
                                },
                            );
                        }
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("session-info-rename")
                    .label(if editing { "保存" } else { "改名" })
                    .ghost()
                    .small()
                    .on_click({
                        let view = view.clone();
                        let name_read = name_read.clone();
                        let id = id.clone();
                        move |_, cx| {
                            let editing = view.read(cx).editing;
                            if !editing {
                                view.update(cx, |this, cx| {
                                    this.editing = true;
                                    cx.notify();
                                });
                                return;
                            }
                            let name = name_read.read(cx).value().to_string();
                            view.update(cx, |this, cx| {
                                this.editing = false;
                                // 走 workbench.rename：手动改名也要进内存覆盖，
                                // 否则目录扫描会把名字冲回「未命名会话」。
                                let workbench = this.workbench.clone();
                                workbench.update(cx, |wb, cx| {
                                    wb.rename(id.clone(), name);
                                    cx.notify();
                                });
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("session-info-open-dir")
                    .label("打开目录")
                    .ghost()
                    .small()
                    .on_click({
                        let cwd = cwd.clone();
                        move |_, _| {
                            #[cfg(windows)]
                            {
                                let _ = std::process::Command::new("explorer").arg(&cwd).spawn();
                            }
                            #[cfg(not(windows))]
                            let _ = &cwd;
                        }
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("session-info-export")
                    .label("导出会话")
                    .ghost()
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |window, cx| {
                            weak.update(cx, |wb, cx| wb.export_session(window, cx));
                        }
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("session-info-share")
                    .label("分享")
                    .ghost()
                    .small()
                    .disabled(running)
                    .tooltip(if running {
                        "流式输出中暂不可分享"
                    } else {
                        "生成分享链接"
                    })
                    .on_click({
                        let weak = weak.clone();
                        move |window, cx| {
                            weak.update(cx, |wb, cx| wb.share_session(window, cx));
                        }
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("session-info-close")
                    .label("关闭会话")
                    .danger()
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        let id = id.clone();
                        move |_, cx| {
                            let weak_confirm = weak.clone();
                            let id = id.clone();
                            my_gpui_kit::confirm_dialog(
                                cx,
                                my_gpui_kit::ConfirmDialogOptions {
                                    title: "关闭会话".into(),
                                    message: "关闭后会话进程结束，历史记录仍保留在侧栏。".into(),
                                    confirm_button_text: Some("关闭会话".into()),
                                    cancel_button_text: None,
                                    danger: true,
                                    checkbox: None,
                                    content: None,
                                },
                                move |_, cx| {
                                    let id = id.clone();
                                    weak_confirm.update(cx, |wb, cx| {
                                        wb.actor.send(crate::session_actor::Command::Shutdown {
                                            task_id: id,
                                        });
                                        wb.active_id = None;
                                        wb.active_cwd = None;
                                        wb.show_welcome(None, cx);
                                    });
                                },
                            );
                        }
                    }),
            );
        if editing {
            bar = bar.child(div().w(px(200.0)).child(name_input.clone()));
        }
        bar.into_any_element()
    }
}
