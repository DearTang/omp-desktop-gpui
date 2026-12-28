//! 等待用户弹窗（extension_ui_request 六类：ask / select / form / input / editor / deck）
//! 的渲染与提交逻辑。作为 `workbench` 的子模块存在，以便直接读写 Workbench 的弹窗状态。
use super::*;

impl Workbench {
    pub(crate) fn render_approval(
        &mut self,
        window: &mut Window,
        approval: &crate::session_actor::PendingApproval,
        weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
        cx: &mut Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        self.approval_subscriptions.clear();
        let request = &approval.request;
        let raw_method: &'static str = match request
            .get("method")
            .or_else(|| request.get("kind"))
            .and_then(|value| value.as_str())
            .unwrap_or("confirm")
        {
            "input" => "input",
            "editor" => "editor",
            "ask" => "ask",
            "form" => "form",
            "select" => "select",
            _ => "confirm",
        };
        // Tauri 口径：带 questions 的帧一律按 ask 渲染（harness 可能以 select 发来）。
        let has_questions = request
            .get("questions")
            .and_then(|value| value.as_array())
            .is_some_and(|items| !items.is_empty());
        let method: &'static str = if raw_method != "ask" && has_questions {
            "ask"
        } else {
            raw_method
        };
        let message = request
            .get("message")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let lines = crate::ui_request::parse_message_lines(&message);
        let info = crate::ui_request::approval_info(&lines);
        let is_approval = crate::ui_request::is_approval_request(request, &info);
        let title = crate::ui_request::request_title(request, &info);
        let request_id = request
            .get("id")
            .or_else(|| request.get("requestId"))
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        // 表单插图预览只服务当前请求：换请求或关掉请求即收起。
        if let Some(state) = cx.try_global::<FormMediaPreviewState>() {
            let mut open = state.open.borrow_mut();
            if open.as_ref().is_some_and(|(_, id, _)| id != &request_id) {
                *open = None;
            }
        }
        self.sync_ask_timeout(&request_id, request);
        // 弹窗游标只服务当前请求（含同题续帧的 select 题签）：换请求即清，避免 HashMap 无限增长。
        let current_select_key = (method == "select")
            .then(|| select_question_key(request, &parse_select_options(request)));
        self.dialog_cursor.retain(|(key, _), _| {
            key == &request_id || current_select_key.as_deref() == Some(key.as_str())
        });
        let task_id = approval.task_id.clone();
        let task_rc = Rc::new(task_id.clone());
        let request_rc = Rc::new(request_id.clone());
        let weak_yes = weak.clone();
        let yes_id = task_rc.clone();
        let yes_request = request_rc.clone();
        let no_id = task_rc.clone();
        let no_request = request_rc.clone();
        // 对齐 Tauri：弹窗整体高度最多占视口约 70%，说明/审批上下文各自限高滚动，
        // 避免长文本把弹窗撑出窗口或把选项与底部按钮挤出可视区。
        let viewport_height = window.viewport_size().height.as_f32();
        let viewport_width = window.viewport_size().width.as_f32();
        let body_max_height = ((viewport_height * 0.7) - 120.0).clamp(180.0, 560.0);
        let context_max_height = (viewport_height * 0.18).clamp(96.0, 160.0);
        // 标题栏可用宽度 ≈ 弹窗宽 - 内边距/关闭按钮；按 7.5px/列保守估算，
        // 保证窄窗口下标题也不换行（换行会让 MyDialog 的关闭按钮垂直居中）。
        let dialog_width = (viewport_width - 32.0).clamp(320.0, 680.0);
        let title_columns = (((dialog_width - 80.0) / 7.5).floor() as usize).max(20);
        let mut dialog = my_gpui_kit::MyDialog::new(
            format!("approval-{request_id}"),
            single_line_dialog_title(&title, title_columns),
        )
            .open(true)
            .custom_width(px(680.0))
            .body_max_height(body_max_height)
            // 对齐 Tauri UiRequestDialog（dismissable=false）：无关闭 X、点遮罩不关，
            // Esc 仍是唯一放弃路径（取消当前请求）。
            .dismissable(false)
            .show_close(false)
            .close_on_click_modal(false)
            .close_on_press_escape(true)
            .confirm_text("确认")
            .cancel_text("取消")
            .on_close({
                let no = weak.clone();
                move |_, cx| {
                    respond_approval_with(
                        no.clone(),
                        no_id.clone(),
                        no_request.clone(),
                        approval_cancel_fields(raw_method),
                        cx,
                    );
                }
            });
        if matches!(method, "input" | "editor") {
            let key = format!("approval-input-{request_id}");
            let secret = approval_input_secret(request);
            let input: FormControl = if secret {
                let state: Entity<my_gpui_kit::component::input::InputState> = window
                    .use_keyed_state(key, cx, |window, cx| {
                        my_gpui_kit::component::input::InputState::new(window, cx)
                    });
                FormControl::Text(state)
            } else {
                let state: Entity<gpui_component::input::TextareaState> =
                    window.use_keyed_state(key, cx, |window, cx| {
                        gpui_component::input::TextareaState::new(window, cx)
                    });
                FormControl::Multiline(state)
            };
            if let FormControl::Text(state) = &input {
                let enter_task = task_rc.clone();
                let enter_request = request_rc.clone();
                let state_for_enter = state.clone();
                let subscription = cx.subscribe(
                    state,
                    move |this,
                          input: Entity<my_gpui_kit::component::input::InputState>,
                          event: &my_gpui_kit::component::input::InputEvent,
                          cx| {
                        if matches!(
                            event,
                            my_gpui_kit::component::input::InputEvent::PressEnter { .. }
                        ) {
                            let value = input.read(cx).value().to_string();
                            this.respond_approval(
                                (*enter_task).clone(),
                                (*enter_request).clone(),
                                approval_fields_input(method, value),
                            );
                            cx.notify();
                        }
                    },
                );
                self.approval_subscriptions.push(subscription);
            }
            let localized = crate::ui_request::localized_message(&message);
            let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
            let input_body = div()
                .flex()
                .flex_col()
                .gap_2()
                .w_full()
                .min_w_0()
                .when(!localized.trim().is_empty(), |this| {
                    this.child(approval_message_block(&localized, context_max_height, p))
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w_full()
                        .min_w_0()
                        .when(secret, |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(my_gpui_kit::rgb(0xf59e0b))
                                    .child("敏感信息已掩码"),
                            )
                        })
                        .child(match &input {
                            FormControl::Text(state) => my_gpui_kit::MyInput::new(state)
                                .id(format!("approval-input-control-{request_id}"))
                                .masked(true)
                                .accessibility_label("审批输入")
                                .into_any_element(),
                            FormControl::Multiline(state) => my_gpui_kit::MyTextArea::new(state)
                                .rows(if method == "editor" { 8 } else { 4 })
                                .accessibility_label("审批输入")
                                .into_any_element(),
                            _ => unreachable!(),
                        }),
                );
            return dialog
                .child(input_body)
                .on_confirm(move |_, cx| {
                    let value = match &input {
                        FormControl::Text(state) => state.read(cx).value().to_string(),
                        FormControl::Multiline(state) => state.read(cx).value().to_string(),
                        _ => unreachable!(),
                    };
                    respond_approval_with(
                        weak_yes.clone(),
                        yes_id.clone(),
                        yes_request.clone(),
                        approval_fields_input(method, value),
                        cx,
                    );
                })
                .into_any_element();
        } else if method == "ask" {
            let (questions, parse_error) = parse_ask_questions(request.get("questions"));
            let fresh = self
                .ask_drafts
                .get(&request_id)
                .is_none_or(|drafts| drafts.len() != questions.len());
            if fresh {
                self.ask_drafts.remove(&request_id);
                self.ask_pages.insert(request_id.clone(), 0);
            }
            let drafts = self
                .ask_drafts
                .entry(request_id.clone())
                .or_insert_with(|| {
                    questions
                        .iter()
                        .map(|question| {
                            let selected = question
                                .recommended
                                .filter(|_| !question.multi)
                                .and_then(|recommended| question.options.get(recommended))
                                .map(|option| option.label.clone())
                                .into_iter()
                                .collect();
                            (
                                Rc::new(std::cell::RefCell::new(selected)),
                                Rc::new(std::cell::RefCell::new(String::new())),
                            )
                        })
                        .collect()
                })
                .clone();
            let page_count = questions.len();
            let page_index = if page_count == 0 {
                0
            } else {
                let page = self.ask_pages.entry(request_id.clone()).or_insert(0);
                if *page >= page_count {
                    *page = 0;
                }
                *page
            };
            let all_complete = questions.iter().enumerate().all(|(index, _)| {
                drafts.get(index).is_some_and(|(selected, custom)| {
                    !custom.borrow().trim().is_empty() || !selected.borrow().is_empty()
                })
            });
            let has_next = page_index + 1 < page_count;
            let card_focus = window
                .use_keyed_state(format!("dialog-keys-focus-{request_id}"), cx, |_, cx| {
                    cx.focus_handle()
                })
                .read(cx)
                .clone();
            // 弹窗打开时 MyDialog 的 ModalFocus 会把焦点送给首个 tab stop（自定义回答输入框），
            // 方向键随之被输入框接管；Tauri 打开时焦点在 body，方向键归弹窗。这里一次性把焦点
            // 放回题目卡片，用户点击输入框后不再抢回。
            let focus_card_once: my_gpui_kit::Entity<bool> = window.use_keyed_state(
                format!("ask-card-focus-{request_id}"),
                cx,
                |_, _| false,
            );
            if !focus_card_once.read(cx) {
                focus_card_once.update(cx, |flag, _| *flag = true);
                let handle = card_focus.clone();
                window.defer(cx, move |window, cx| handle.focus(window, cx));
            }
            let mut rendered = Vec::new();
            let mut ask_keys: Option<(
                usize,
                Vec<Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)>>,
                bool,
                Vec<my_gpui_kit::FocusHandle>,
            )> = None;
            if let Some(question) = questions.get(page_index) {
                let (selected, custom) = drafts[page_index].clone();
                let mut options = Vec::with_capacity(question.options.len());
                // 首帧高亮落在已选项（推荐项/续页已有选择），没有才回第一项。
                let initial_cursor = selected
                    .borrow()
                    .first()
                    .and_then(|label| {
                        question.options.iter().position(|option| &option.label == label)
                    })
                    .unwrap_or(0);
                let cursor = self
                    .dialog_cursor
                    .get(&(request_id.clone(), page_index))
                    .copied()
                    .filter(|cursor| *cursor < question.options.len())
                    .unwrap_or(initial_cursor);
                let mut clicks: Vec<Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)>> =
                    Vec::with_capacity(question.options.len());
                for (option_index, option) in question.options.iter().enumerate() {
                    let chosen = selected.borrow().iter().any(|value| value == &option.label);
                    let highlight = option_index == cursor;
                    let recommended = question.recommended == Some(option_index);
                    let weak_click = weak.clone();
                    let request_click = request_id.clone();
                    let page_click = page_index;
                    let selected_click = selected.clone();
                    let custom_click = custom.clone();
                    let label_click = option.label.clone();
                    let click: Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)> =
                        Rc::new(move |_, cx| {
                            *selected_click.borrow_mut() = vec![label_click.clone()];
                            custom_click.borrow_mut().clear();
                            if let Some(entity) = weak_click.upgrade() {
                                entity.update(&mut *cx, |workbench, _| {
                                    workbench
                                        .pending_ask_clears
                                        .insert((request_click.clone(), page_click));
                                });
                            }
                            stop_ask_timeout_after_edit(weak_click.clone(), &request_click, cx);
                            refresh_approval(weak_click.clone(), cx);
                        });
                    clicks.push(click.clone());
                    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
                    options.push(ask_option_card(
                        format!("ask-{request_id}-{page_index}-{option_index}"),
                        option_index + 1,
                        &option.label,
                        &option.description,
                        chosen,
                        highlight,
                        recommended,
                        click,
                        p,
                    ));
                }
                let other_index = question.options.len() + 1;
                let other: Entity<my_gpui_kit::component::input::InputState> = window
                    .use_keyed_state(
                        format!("ask-custom-{request_id}-{page_index}"),
                        cx,
                        |window, cx| {
                            my_gpui_kit::component::input::InputState::new(window, cx)
                        },
                    );
                ask_keys = Some((
                    cursor,
                    clicks,
                    question.multi,
                    vec![other.read(cx).focus_handle(cx)],
                ));
                if self
                    .pending_ask_clears
                    .remove(&(request_id.clone(), page_index))
                {
                    self.programmatic_input = true;
                    other.update(cx, |input, cx| input.set_value("", window, cx));
                    self.programmatic_input = false;
                }
                let edit_request_id = request_id.clone();
                let enter_task_id = task_id.clone();
                let other_for_change = other.clone();
                let custom_for_change = custom.clone();
                let selected_for_change = selected.clone();
                let questions_for_enter = questions.clone();
                let drafts_for_enter = drafts.clone();
                let subscription = cx.subscribe(
                    &other,
                    move |this,
                          input: Entity<my_gpui_kit::component::input::InputState>,
                          event: &my_gpui_kit::component::input::InputEvent,
                          cx| {
                        if this.programmatic_input {
                            return;
                        }
                        match event {
                            my_gpui_kit::component::input::InputEvent::Focus => {
                                selected_for_change.borrow_mut().clear();
                                cx.notify();
                            }
                            my_gpui_kit::component::input::InputEvent::PressEnter { .. } => {
                                advance_ask_in(
                                    this,
                                    &enter_task_id,
                                    &edit_request_id,
                                    &questions_for_enter,
                                    &drafts_for_enter,
                                );
                                cx.notify();
                            }
                            my_gpui_kit::component::input::InputEvent::Change => {
                                let value = input.read(cx).value().to_string();
                                if !value.is_empty() {
                                    selected_for_change.borrow_mut().clear();
                                }
                                *custom_for_change.borrow_mut() = value;
                                this.stop_ask_timeout(&edit_request_id);
                                cx.notify();
                            }
                            _ => {}
                        }
                    },
                );
                self.approval_subscriptions.push(subscription);
                let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
                let custom_chosen = !custom.borrow().trim().is_empty();
                let custom_row = div()
                    .id(SharedString::from(format!(
                        "ask-custom-row-{request_id}-{page_index}"
                    )))
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(if custom_chosen {
                        p.accent
                    } else {
                        p.border_subtle
                    })
                    .bg(if custom_chosen {
                        p.accent_subtle
                    } else {
                        p.bg_surface
                    })
                    .child(
                        div()
                            .w(px(22.0))
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!("{other_index}.")),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            my_gpui_kit::MyInput::new(&other_for_change)
                                .id(format!("ask-custom-control-{page_index}"))
                                .accessibility_label(format!("第 {} 题自定义回答", page_index + 1))
                                .placeholder("输入你的回答（多项可在此一并说明，回车提交）"),
                        ),
                    );
                let mut card = div()
                    .track_focus(&card_focus)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w_full()
                    .min_w_0()
                    .when(!question.header.trim().is_empty(), |this| {
                        this.child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded(px(999.0))
                                .border_1()
                                .border_color(p.border_subtle)
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(question.header.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .whitespace_normal()
                                    .child(question.label.clone()),
                            )
                            .when(question.multi, |this| {
                                this.child(
                                    div()
                                        .id("ask-multi-hint")
                                        .test_support()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(format!(
                                            "可选多项，请在下方第 {} 项输入框里一并说明",
                                            question.options.len() + 1
                                        )),
                                )
                            }),
                    )
                    .when(!question.help.trim().is_empty(), |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .whitespace_normal()
                                .child(question.help.clone()),
                        )
                    })
                    .children(options)
                    .child(custom_row);
                if page_count > 1 {
                    let prev_id = request_id.clone();
                    let next_id = request_id.clone();
                    let prev_page = page_index.saturating_sub(1);
                    let next_page = (page_index + 1).min(page_count - 1);
                    let weak_prev = weak.clone();
                    let weak_next = weak.clone();
                    card = card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                my_gpui_kit::MyButton::new(format!("ask-prev-{request_id}"))
                                    .label("‹")
                                    .small()
                                    .ghost()
                                    .disabled(page_index == 0)
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_prev.upgrade() {
                                            entity.update(cx, |wb, cx| {
                                                wb.ask_pages.insert(prev_id.clone(), prev_page);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child(format!("{} / {}", page_index + 1, page_count)),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(format!("ask-next-{request_id}"))
                                    .label("›")
                                    .small()
                                    .ghost()
                                    .disabled(!has_next)
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_next.upgrade() {
                                            entity.update(cx, |wb, cx| {
                                                wb.ask_pages.insert(next_id.clone(), next_page);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    );
                }
                rendered.push(card);
            }
            if let Some(error) = parse_error {
                dialog = dialog.header_extra(
                    div()
                        .text_xs()
                        .text_color(my_gpui_kit::rgb(0xf59e0b))
                        .child(error),
                );
            } else if questions.is_empty() {
                dialog = dialog.header_extra(
                    div()
                        .text_xs()
                        .text_color(my_gpui_kit::rgb(0xf59e0b))
                        .child("未解析到 ask 问题"),
                );
            }
            let (remaining, blocked, stopped, running, auto_submitted) =
                self.ask_timeout_view(&request_id);
            let timeout_status = if auto_submitted {
                Some("已按推荐项自动作答".to_string())
            } else if stopped {
                Some("已停止自动作答，等你选择".to_string())
            } else if blocked
                && self.ask_timeout_enabled
                && (method == "ask" || recommended_ask_fields(request).is_some())
            {
                Some("本题没有推荐项，已停下等你选择".to_string())
            } else if running {
                Some(format!(
                    "将在 {} 后按推荐项自动作答",
                    ask_countdown_text(remaining)
                ))
            } else {
                None
            };
            let stop_button = running.then(|| {
                let weak = weak.clone();
                let request_id = request_id.clone();
                my_gpui_kit::MyButton::new(format!("ask-timeout-stop-{request_id}"))
                    .label("我自己选")
                    .small()
                    .ghost_primary()
                    .on_click(move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |workbench, cx| {
                                workbench.stop_ask_timeout_by_user(&request_id, cx)
                            });
                        }
                    })
                    .into_any_element()
            });
            let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
            let body = div()
                .flex()
                .flex_col()
                .gap_3()
                .w_full()
                .min_w_0()
                .when_some(timeout_status, |this, status| {
                    this.child(
                        div()
                            .id("ask-timeout-status")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(if remaining <= Duration::from_secs(30) && running {
                                p.warning_text
                            } else {
                                p.text_tertiary
                            })
                            .child(status)
                            .when_some(stop_button, |this, button| this.child(button)),
                    )
                })
                .children(rendered)
                .when(!all_complete && !has_next && !questions.is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("每题至少选择一个选项或填写自定义回答"),
                    )
                });
            let ask_confirm_disabled = !has_next && !all_complete;
            let weak_confirm = weak.clone();
            let confirm_task = task_rc.clone();
            let confirm_request = request_rc.clone();
            let confirm_questions = Rc::new(questions.clone());
            let confirm_drafts = drafts.clone();
            let weak_cancel = weak.clone();
            let cancel_task = task_rc.clone();
            let cancel_request = request_rc.clone();
            let footer = dialog_footer_bar(
                "点击选项作答，或在下方输入自定义回答（回车提交）",
                vec![
                    my_gpui_kit::MyButton::new(format!(
                        "dialog-cancel-approval-{request_id}"
                    ))
                    .label("取消")
                    .secondary()
                    .on_click(move |_, cx| {
                        respond_approval_with(
                            weak_cancel.clone(),
                            cancel_task.clone(),
                            cancel_request.clone(),
                            approval_cancel_fields(raw_method),
                            cx,
                        );
                    })
                    .into_any_element(),
                    my_gpui_kit::MyButton::new(format!(
                        "dialog-confirm-approval-{request_id}"
                    ))
                    .label(if has_next { "继续" } else { "确认" })
                    .primary()
                    .disabled(ask_confirm_disabled)
                    .on_click(move |_, cx| {
                        ask_advance_with(
                            weak_confirm.clone(),
                            confirm_task.clone(),
                            confirm_request.clone(),
                            confirm_questions.clone(),
                            confirm_drafts.clone(),
                            cx,
                        );
                    })
                    .into_any_element(),
                ],
                cx,
            );
            let panel = dialog.child(body).footer(footer).into_any_element();
            if let Some((cursor, clicks, multi, text_inputs)) = ask_keys {
                return Self::register_dialog_keys(
                    panel,
                    cursor,
                    &weak,
                    (request_id.clone(), page_index),
                    clicks,
                    multi,
                    true,
                    text_inputs,
                );
            }
            return panel;
        } else if method == "form" {
            let html = request
                .get("html")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let (fields, parse_error) = parse_form_html(html);
            let media = parse_form_media(html);
            let controls = window
                .use_keyed_state(format!("form-controls-{request_id}"), cx, |window, cx| {
                    let controls = fields
                        .iter()
                        .enumerate()
                        .map(|(index, field)| {
                            let control = match &field.kind {
                                FormKind::Text if !field.hidden && field.multiline => {
                                    let key = format!("form-textarea-{request_id}-{index}");
                                    let state: Entity<gpui_component::input::TextareaState> =
                                        window.use_keyed_state(key, cx, |window, cx| {
                                            gpui_component::input::TextareaState::new(window, cx)
                                        });
                                    state.update(cx, |state, cx| {
                                        state.set_value(field.value.clone(), window, cx)
                                    });
                                    FormControl::Multiline(state)
                                }
                                FormKind::Text if !field.hidden => {
                                    let key = format!("form-{request_id}-{index}");
                                    let state: Entity<my_gpui_kit::component::input::InputState> =
                                        window.use_keyed_state(key, cx, |window, cx| {
                                            my_gpui_kit::component::input::InputState::new(
                                                window, cx,
                                            )
                                        });
                                    state.update(cx, |state, cx| {
                                        state.set_value(field.value.clone(), window, cx)
                                    });
                                    FormControl::Text(state)
                                }
                                FormKind::Text => FormControl::Hidden(field.value.clone()),
                                FormKind::Unsupported => FormControl::Unsupported,
                                FormKind::Choice => {
                                    FormControl::Choice(Rc::new(FormChoiceState::new(field)))
                                }
                            };
                            (field.name.clone(), control)
                        })
                        .collect::<Vec<_>>();
                    controls
                })
                .read(cx)
                .clone();
            let controls_render = controls.clone();
            let warning = parse_error.map(|error| {
                div()
                    .text_xs()
                    .text_color(my_gpui_kit::rgb(0xf59e0b))
                    .child(error)
            });
            let localized = crate::ui_request::localized_message(&message);
            let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
            // 自适应分页（对齐 Tauri paginateFormSections；GPUI 表单无分区，每个可见字段算一题）。
            let visible: Vec<usize> = fields
                .iter()
                .enumerate()
                .filter(|(_, field)| !field.hidden)
                .map(|(index, _)| index)
                .collect();
            let pages = paginate_form_fields(&fields, &visible);
            let page_count = pages.len().max(1);
            let page_index = self
                .ask_pages
                .get(&request_id)
                .copied()
                .unwrap_or(0)
                .min(page_count - 1);
            let has_next = page_index + 1 < page_count;
            // 必填项未填只提示不阻止提交（omp 会把缺失项标出来），分页圆点同时标出缺填页。
            let missing_pages = form_missing_pages(&fields, &controls, &pages, cx);
            let jump_target = (!missing_pages.is_empty() && !missing_pages.contains(&page_index))
                .then(|| missing_pages[0]);
            let pager = (page_count > 1).then(|| {
                let weak_prev = weak.clone();
                let prev_id = request_id.clone();
                let prev_page = page_index.saturating_sub(1);
                let weak_next = weak.clone();
                let next_id = request_id.clone();
                let next_page = page_index + 1;
                let weak_jump = weak.clone();
                let jump_id = request_id.clone();
                let dots = (page_count <= 8).then(|| {
                    (0..page_count)
                        .map(|index| {
                            let weak_dot = weak.clone();
                            let dot_id = request_id.clone();
                            div()
                                .id(format!("form-page-dot-{request_id}-{index}"))
                                .test_support()
                                .px_1()
                                .cursor_pointer()
                                .text_color(if index == page_index {
                                    p.text_primary
                                } else if missing_pages.contains(&index) {
                                    p.danger_text
                                } else {
                                    p.text_tertiary
                                })
                                .child(format!("{}", index + 1))
                                .on_click(move |_, _, cx| {
                                    if let Some(entity) = weak_dot.upgrade() {
                                        entity.update(cx, |wb, cx| {
                                            wb.ask_pages.insert(dot_id.clone(), index);
                                            cx.notify();
                                        });
                                    }
                                })
                        })
                        .collect::<Vec<_>>()
                });
                div()
                    .id(format!("form-pager-{request_id}"))
                    .test_support()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .w_full()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(format!(
                                "第 {} / {} 页 · 共 {} 题",
                                page_index + 1,
                                page_count,
                                visible.len()
                            ))
                            .when_some(jump_target, |this, target| {
                                this.child(
                                    my_gpui_kit::MyButton::new(format!(
                                        "form-jump-missing-{request_id}"
                                    ))
                                    .label(format!("第 {} 页有未填必填项", target + 1))
                                    .small()
                                    .ghost()
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_jump.upgrade() {
                                            entity.update(cx, |wb, cx| {
                                                wb.ask_pages.insert(jump_id.clone(), target);
                                                cx.notify();
                                            });
                                        }
                                    }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                my_gpui_kit::MyButton::new(format!("form-prev-{request_id}"))
                                    .label("‹")
                                    .small()
                                    .ghost()
                                    .disabled(page_index == 0)
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_prev.upgrade() {
                                            entity.update(cx, |wb, cx| {
                                                wb.ask_pages.insert(prev_id.clone(), prev_page);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .children(dots.unwrap_or_default())
                            .when(page_count > 8, |this| {
                                this.child(div().text_color(p.text_secondary).child(format!(
                                    "{} / {}",
                                    page_index + 1,
                                    page_count
                                )))
                            })
                            .child(
                                my_gpui_kit::MyButton::new(format!("form-next-{request_id}"))
                                    .label("›")
                                    .small()
                                    .ghost()
                                    .disabled(!has_next)
                                    .on_click(move |_, cx| {
                                        if let Some(entity) = weak_next.upgrade() {
                                            entity.update(cx, |wb, cx| {
                                                wb.ask_pages.insert(next_id.clone(), next_page);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    )
            });
            let body = div()
                .flex()
                .flex_col()
                .gap_3()
                .w_full()
                .min_w_0()
                .when(!localized.trim().is_empty(), |this| {
                    this.child(approval_message_block(&localized, context_max_height, p))
                })
                .when_some(warning, |this, warning| this.child(warning))
                .when(!media.is_empty(), |this| {
                    let cwd = self.form_media_cwd(&task_id);
                    this.child(render_form_media(
                        &media,
                        cwd.as_deref(),
                        &request_id,
                        weak,
                        cx,
                    ))
                })
                .when_some(pager, |this, pager| this.child(pager))
                .children(pages.get(page_index).into_iter().flatten().map(|&index| {
                    let field = &fields[index];
                    let control = controls_render
                        .iter()
                        .find(|(name, _)| name == &field.name)
                        .map(|(_, control)| control.clone());
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .child(field.label.clone())
                                .when(field.multiple, |this| {
                                    this.child(div().text_color(p.text_tertiary).child("可多选"))
                                })
                                .when(field.required, |this| {
                                    this.child(div().text_color(p.text_tertiary).child("必填"))
                                }),
                        )
                        .child(match control {
                            Some(FormControl::Text(state)) => {
                                my_gpui_kit::MyInput::new(&state)
                                    .id(format!("form-control-{index}"))
                                    .accessibility_label(field.label.clone())
                                    .disabled(field.disabled)
                                    .into_any_element()
                            }
                            Some(FormControl::Multiline(state)) => {
                                my_gpui_kit::MyTextArea::new(&state)
                                    .rows(4)
                                    .accessibility_label(field.label.clone())
                                    .into_any_element()
                            }
                            Some(FormControl::Unsupported) => div()
                                .text_xs()
                                .text_color(my_gpui_kit::rgb(0xf59e0b))
                                .child(format!(
                                    "控件类型 {} 暂不支持，将不提交该字段",
                                    field.input_type
                                ))
                                .into_any_element(),
                            Some(FormControl::Choice(state)) => render_form_choices(
                                window,
                                &request_id,
                                index,
                                field,
                                &state,
                                weak.clone(),
                                &mut self.approval_subscriptions,
                                cx,
                            )
                            .into_any_element(),
                            Some(FormControl::Hidden(_)) | None => div().into_any_element(),
                        })
                }))
                .when(!missing_pages.is_empty(), |this| {
                    this.child(
                        div()
                            .id(format!("form-incomplete-hint-{request_id}"))
                            .test_support()
                            .text_xs()
                            .text_color(p.warning_text)
                            .child("还有必填项没填，也可以直接提交：omp 会把缺失项标出来。"),
                    )
                });
            let (remaining, blocked, stopped, running, auto_submitted) =
                self.ask_timeout_view(&request_id);
            let timeout_status = if auto_submitted {
                Some("已按推荐项自动作答".to_string())
            } else if stopped {
                Some("已停止自动作答，等你选择".to_string())
            } else if blocked
                && self.ask_timeout_enabled
                && recommended_ask_fields(request).is_some()
            {
                Some("本题没有推荐项，已停下等你选择".to_string())
            } else if running {
                Some(format!(
                    "将在 {} 后按推荐项自动作答",
                    ask_countdown_text(remaining)
                ))
            } else {
                None
            };
            let stop_button = running.then(|| {
                let weak = weak.clone();
                let request_id = request_id.clone();
                my_gpui_kit::MyButton::new(format!("ask-timeout-stop-{request_id}"))
                    .label("我自己选")
                    .small()
                    .on_click(move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |workbench, cx| {
                                workbench.stop_ask_timeout_by_user(&request_id, cx)
                            });
                        }
                    })
                    .into_any_element()
            });
            // 页脚：取消 / 上一页（非首页）/ 下一页或确认；Enter 与 Alt+←/→ 走同一个推进闭包。
            let weak_cancel = weak.clone();
            let cancel_task = task_rc.clone();
            let cancel_request = request_rc.clone();
            let mut actions = vec![
                my_gpui_kit::MyButton::new(format!(
                    "dialog-cancel-approval-{request_id}"
                ))
                .label("取消")
                .secondary()
                .on_click(move |_, cx| {
                    respond_approval_with(
                        weak_cancel.clone(),
                        cancel_task.clone(),
                        cancel_request.clone(),
                        approval_cancel_fields(raw_method),
                        cx,
                    );
                })
                .into_any_element(),
            ];
            if page_count > 1 && page_index > 0 {
                let weak_prev = weak.clone();
                let prev_id = request_id.clone();
                let prev_page = page_index.saturating_sub(1);
                actions.push(
                    my_gpui_kit::MyButton::new(format!("form-prev-page-{request_id}"))
                        .label("上一页")
                        .secondary()
                        .on_click(move |_, cx| {
                            if let Some(entity) = weak_prev.upgrade() {
                                entity.update(cx, |wb, cx| {
                                    wb.ask_pages.insert(prev_id.clone(), prev_page);
                                    cx.notify();
                                });
                            }
                        })
                        .into_any_element(),
                );
            }
            let weak_next = weak.clone();
            let next_id = request_id.clone();
            let next_page = page_index + 1;
            let controls_submit = controls.clone();
            let fields_for_advance = fields.clone();
            let advance: Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)> = Rc::new(
                move |_, cx| {
                    if has_next {
                        if let Some(entity) = weak_next.upgrade() {
                            entity.update(cx, |wb, cx| {
                                wb.ask_pages.insert(next_id.clone(), next_page);
                                cx.notify();
                            });
                        }
                        return;
                    }
                    let fields_by_name: HashMap<_, _> = fields_for_advance
                        .iter()
                        .map(|field| (field.name.as_str(), field))
                        .collect();
                    let data = form_submission_data(&fields_by_name, &controls_submit, cx);
                    respond_approval_with(
                        weak_yes.clone(),
                        yes_id.clone(),
                        yes_request.clone(),
                        serde_json::json!({"data": data}),
                        cx,
                    );
                },
            );
            let advance_button = advance.clone();
            actions.push(
                my_gpui_kit::MyButton::new(format!("dialog-confirm-approval-{request_id}"))
                    .label(if has_next { "下一页" } else { "确认" })
                    .primary()
                    .on_click(move |window, cx| advance_button(window, cx))
                    .into_any_element(),
            );
            let footer = dialog_footer_bar(
                if page_count > 1 {
                    "Esc 取消 · Alt+←/→ 翻页 · ↵ 下页/提交"
                } else {
                    "Esc 取消"
                },
                actions,
                cx,
            );
            let text_inputs: Vec<my_gpui_kit::FocusHandle> = controls
                .iter()
                .zip(fields.iter())
                .enumerate()
                .filter_map(|(index, ((_, control), field))| match control {
                    FormControl::Text(state) => Some(state.read(cx).focus_handle(cx)),
                    FormControl::Multiline(state) => Some(state.read(cx).focus_handle(cx)),
                    FormControl::Choice(_) if field.other => {
                        let key = format!("form-custom-{request_id}-{index}");
                        let state = window.use_keyed_state(
                            key,
                            cx,
                            |window, cx| {
                                my_gpui_kit::component::input::InputState::new(window, cx)
                            },
                        );
                        Some(state.read(cx).focus_handle(cx))
                    }
                    _ => None,
                })
                .collect();
            let panel = dialog
                .child(body)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .when_some(timeout_status, |this, status| {
                            this.child(
                                div()
                                    .id("ask-timeout-status")
                                    .test_support()
                                    .text_xs()
                                    .child(status),
                            )
                        })
                        .when_some(stop_button, |this, button| this.child(button)),
                )
                .footer(footer)
                .into_any_element();
            register_form_keys(
                panel,
                &weak,
                request_id.clone(),
                page_index,
                page_count,
                text_inputs,
                advance,
            )
        } else if method == "select" {
            let options = parse_select_options(request);
            let multi = request
                .get("selectionMarker")
                .and_then(|value| value.as_str())
                == Some("checkbox");
            let checked = select_checked_indices(request, options.len());
            let has_other = options
                .iter()
                .any(|option| crate::ui_request::is_other_option(&option.label));
            let other_value = options
                .iter()
                .find(|option| crate::ui_request::is_other_option(&option.label))
                .map(|option| option.value.clone())
                .unwrap_or_else(|| crate::ui_request::OMP_OTHER_LABEL.to_string());
            let done_value = options
                .iter()
                .find(|option| option.done)
                .map(|option| option.value.clone());
            // done 与 Other 不占卡片位，键盘游标只在可见卡片间循环。
            let visible_count =
                options.len() - usize::from(done_value.is_some()) - usize::from(has_other);
            let initial = select_initial_cursor(request, visible_count);
            // 多选每点一次 omp 就重发一帧新 id 的同一道题：游标按题目签名续存，换题即丢；首帧落在 initialIndex。
            let question_key = select_question_key(request, &options);
            self.dialog_cursor
                .retain(|(key, _), _| !key.starts_with("select:") || key == &question_key);
            let cursor_key = (question_key.clone(), 0);
            let cursor = select_cursor(self.dialog_cursor.get(&cursor_key).copied(), initial, visible_count);
            let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
            let mut body = div().flex().flex_col().gap_3().w_full().min_w_0();
            if is_approval && !info.tool.is_empty() {
                body = body.child(approval_context_block(&info, p, context_max_height));
            } else {
                let localized = crate::ui_request::localized_message(&message);
                if !localized.trim().is_empty() {
                    body = body.child(approval_message_block(
                        &localized,
                        context_max_height,
                        p,
                    ));
                }
            }
            let mut cards = Vec::new();
            let mut picks: Vec<Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)>> = Vec::new();
            for (index, option) in options.iter().enumerate() {
                if option.done || crate::ui_request::is_other_option(&option.label) {
                    continue;
                }
                let visible_index = picks.len();
                // 多选：勾选态由 omp 的 checkedIndices 表达（每点一次重发一帧），键盘高亮是另一回事；单选两者合一。
                let (selected, highlight) = if multi {
                    (checked.contains(&index), visible_index == cursor)
                } else {
                    (visible_index == cursor, false)
                };
                let deny = crate::ui_request::is_deny_option(&option.label);
                let warning = crate::ui_request::is_warning_option(&option.label);
                let label = crate::ui_request::localize_option_label(&option.label, &info.tool);
                let description = crate::ui_request::option_description(
                    &option.label,
                    option.description.as_deref(),
                    is_approval,
                    &info.tool,
                );
                let weak_click = weak.clone();
                let task_click = task_rc.clone();
                let request_click = request_rc.clone();
                let value = option.value.clone();
                let click_key = cursor_key.clone();
                let click: Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)> =
                    Rc::new(move |_, cx| {
                        // 点到哪项，键盘高亮跟到哪项（omp 重发同题时游标不回第一项）。
                        if let Some(entity) = weak_click.upgrade() {
                            entity.update(cx, |workbench, _| {
                                workbench.dialog_cursor.insert(click_key.clone(), visible_index);
                            });
                        }
                        respond_approval_with(
                            weak_click.clone(),
                            task_click.clone(),
                            request_click.clone(),
                            approval_fields_select(value.clone()),
                            cx,
                        );
                    });
                picks.push(click.clone());
                cards.push(select_option_card(
                    format!("approval-select-{request_id}-{index}"),
                    &label,
                    &description,
                    selected,
                    highlight,
                    multi,
                    deny,
                    warning,
                    click,
                    p,
                ));
            }
            // Other 自定义回答行：单选多选都显示（Tauri selectHasOther 不分单多选），有内容即视为选中 Other。
            let mut text_inputs = Vec::new();
            let mut custom_input = None;
            if has_other {
                let input: Entity<my_gpui_kit::component::input::InputState> = window
                    .use_keyed_state(
                        format!("approval-select-custom-{request_id}"),
                        cx,
                        |window, cx| my_gpui_kit::component::input::InputState::new(window, cx),
                    );
                text_inputs.push(input.read(cx).focus_handle(cx));
                custom_input = Some(input.clone());
                let task_enter = task_rc.clone();
                let request_enter = request_rc.clone();
                let other_enter = Rc::new(other_value.clone());
                let subscription = cx.subscribe(
                    &input,
                    move |this,
                          state: Entity<my_gpui_kit::component::input::InputState>,
                          event: &my_gpui_kit::component::input::InputEvent,
                          cx| {
                        if matches!(
                            event,
                            my_gpui_kit::component::input::InputEvent::PressEnter { .. }
                        ) {
                            let value = state.read(cx).value().trim().to_string();
                            if value.is_empty() {
                                return;
                            }
                            this.pending_custom_answer = Some(value);
                            this.respond_approval(
                                (*task_enter).clone(),
                                (*request_enter).clone(),
                                approval_fields_select((*other_enter).clone()),
                            );
                            cx.notify();
                        }
                    },
                );
                self.approval_subscriptions.push(subscription);
                let weak_send = weak.clone();
                let task_send = task_rc.clone();
                let request_send = request_rc.clone();
                let other_send = Rc::new(other_value.clone());
                let input_send = input.clone();
                cards.push(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .w_full()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(18.0))
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(format!("{}.", cards.len() + 1)),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                my_gpui_kit::MyInput::new(&input)
                                    .id(format!("approval-select-custom-control-{request_id}"))
                                    .accessibility_label("自定义回答")
                                    .placeholder("输入你的回答（回车提交）"),
                            ),
                        )
                        .child(
                            my_gpui_kit::MyButton::new(format!(
                                "approval-select-custom-send-{request_id}"
                            ))
                            .label("发送")
                            .small()
                            .secondary()
                            .on_click(move |_, cx| {
                                submit_select_custom(
                                    weak_send.clone(),
                                    task_send.clone(),
                                    request_send.clone(),
                                    other_send.clone(),
                                    input_send.clone(),
                                    cx,
                                );
                            }),
                        )
                        .into_any_element(),
                );
            }
            body = body.children(cards);
            let weak_cancel = weak.clone();
            let cancel_task = task_rc.clone();
            let cancel_request = request_rc.clone();
            let mut actions = vec![
                my_gpui_kit::MyButton::new(format!("dialog-cancel-approval-{request_id}"))
                    .label("取消")
                    .secondary()
                    .on_click(move |_, cx| {
                        respond_approval_with(
                            weak_cancel.clone(),
                            cancel_task.clone(),
                            cancel_request.clone(),
                            approval_cancel_fields(raw_method),
                            cx,
                        );
                    })
                    .into_any_element(),
            ];
            if multi {
                let weak_done = weak.clone();
                let done_task = task_rc.clone();
                let done_request = request_rc.clone();
                let done = done_value.clone();
                let other_done: Rc<str> = Rc::from(other_value.as_str());
                let key_done = Rc::new(question_key.clone());
                let other_checked = options.iter().enumerate().any(|(index, option)| {
                    crate::ui_request::is_other_option(&option.label) && checked.contains(&index)
                });
                actions.push(
                    my_gpui_kit::MyButton::new(format!(
                        "dialog-confirm-approval-{request_id}"
                    ))
                    .label("确认")
                    .primary()
                    .disabled(done_value.is_none())
                    .on_click(move |_, cx| {
                        confirm_multi_select_done(
                            weak_done.clone(),
                            done_task.clone(),
                            done_request.clone(),
                            key_done.clone(),
                            done.clone(),
                            other_done.clone(),
                            custom_input.clone(),
                            other_checked,
                            cx,
                        );
                    })
                    .into_any_element(),
                );
            }
            // 键盘高亮落在可见卡片上（done/Other 不参与），Enter 选中、space 仅多选切换；焦点在输入框时不劫持。
            let hint = if multi {
                "点击勾选，确认提交 · ↑↓ 移动 · Esc 取消"
            } else {
                "点击选项确认 · ↑↓ 移动 · Esc 取消"
            };
            let panel = dialog
                .child(body)
                .footer(dialog_footer_bar(hint, actions, cx))
                .into_any_element();
            return Self::register_dialog_keys(
                panel,
                cursor,
                &weak,
                cursor_key,
                picks,
                multi,
                false,
                text_inputs,
            );
        } else {
            let localized = crate::ui_request::localized_message(&message);
            let weak_no = weak.clone();
            let no_task = task_rc.clone();
            let no_request = request_rc.clone();
            let weak_ok = weak.clone();
            let ok_task = task_rc.clone();
            let ok_request = request_rc.clone();
            let footer = dialog_footer_bar(
                "确认后继续 · Esc 取消",
                vec![
                    my_gpui_kit::MyButton::new(format!(
                        "dialog-cancel-approval-{request_id}"
                    ))
                    .label("否")
                    .secondary()
                    .on_click(move |_, cx| {
                        respond_approval_with(
                            weak_no.clone(),
                            no_task.clone(),
                            no_request.clone(),
                            crate::ui_request::confirm_fields(false),
                            cx,
                        );
                    })
                    .into_any_element(),
                    my_gpui_kit::MyButton::new(format!(
                        "dialog-confirm-approval-{request_id}"
                    ))
                    .label("是")
                    .primary()
                    .on_click(move |_, cx| {
                        respond_approval_with(
                            weak_ok.clone(),
                            ok_task.clone(),
                            ok_request.clone(),
                            crate::ui_request::confirm_fields(true),
                            cx,
                        );
                    })
                    .into_any_element(),
                ],
                cx,
            );
            let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
            dialog
                .custom_width(px(520.0))
                .child(approval_message_block(&localized, context_max_height, p))
                .footer(footer)
                .into_any_element()
        }
    }


}

impl Workbench {
    /// 弹窗键盘高亮游标（夹在选项范围内）。
    pub(crate) fn dialog_cursor(&self, key: (String, usize), count: usize) -> usize {
        self.dialog_cursor
            .get(&key)
            .copied()
            .unwrap_or(0)
            .min(count.saturating_sub(1))
    }

    /// 窗口级键盘导航（对应 Tauri 挂在 document 上的 keydown）：↑↓←→ 移动高亮，
    /// Enter 选中，space 仅多选时切换。Esc 与 Tab 圈闭由 MyDialog 负责。
    /// 焦点在文本输入框（自定义回答等）时整段放行：方向键归光标、Enter 归输入，与 Tauri
    /// onSelectKeydown / onAskKeydown 的 input/textarea 豁免一致。
    pub(crate) fn register_dialog_keys(
        panel: my_gpui_kit::AnyElement,
        cursor: usize,
        weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
        key: (String, usize),
        picks: Vec<Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)>>,
        multi: bool,
        move_selects: bool,
        text_inputs: Vec<my_gpui_kit::FocusHandle>,
    ) -> my_gpui_kit::AnyElement {
        let count = picks.len();
        let weak = weak.clone();
        // 包在弹窗外层：GPUI 键盘事件沿 root→焦点路径派发，弹窗焦点陷阱在降级后聚焦
        // 对话框根，只有 dialog 的祖先节点能收到事件（画布子节点不在路径上）。
        my_gpui_kit::div()
        .on_key_down(move |event: &my_gpui_kit::KeyDownEvent, window, cx| {
            // 长按重复的 keydown 照常移动（Tauri 走浏览器原生重复，不拦）。
            if count == 0 {
                return;
            }
            if text_inputs.iter().any(|handle| handle.is_focused(window)) {
                return;
            }
            let keystroke = &event.keystroke;
            if keystroke.modifiers.control
                || keystroke.modifiers.alt
                || keystroke.modifiers.platform
                || keystroke.modifiers.function
            {
                return;
            }
            let next = match keystroke.key.as_str() {
                "up" | "left" => Some((cursor + count - 1) % count),
                "down" | "right" => Some((cursor + 1) % count),
                _ => None,
            };
            if let Some(next) = next {
                cx.stop_propagation();
                weak.update(cx, |wb, cx| {
                    wb.dialog_cursor.insert(key.clone(), next);
                    cx.notify();
                });
                // ask 与 Tauri 一致「移动即选中」；select 移动只搬高亮不提交。
                if move_selects {
                    picks[next](window, cx);
                }
                return;
            }
            let pick = match keystroke.key.as_str() {
                "enter" => true,
                "space" => multi,
                _ => false,
            };
            if pick {
                cx.stop_propagation();
                picks[cursor](window, cx);
            }
        })
        .child(panel)
        .into_any_element()
    }
}

/// 表单键盘（Tauri onFormKeydown）：Alt+←/→ 翻页、Enter 下一页/提交；焦点在输入框里一律放行。
pub(crate) fn register_form_keys(
    panel: my_gpui_kit::AnyElement,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    request_id: String,
    page_index: usize,
    page_count: usize,
    text_inputs: Vec<my_gpui_kit::FocusHandle>,
    advance: Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)>,
) -> my_gpui_kit::AnyElement {
    let weak = weak.clone();
    // 同 register_dialog_keys：监听器挂在弹窗祖先节点，焦点在对话框内即可收到。
    my_gpui_kit::div()
        .on_key_down(move |event: &my_gpui_kit::KeyDownEvent, window, cx| {
                    if text_inputs.iter().any(|handle| handle.is_focused(window)) {
                        return;
                    }
                    let keystroke = &event.keystroke;
                    let alt = keystroke.modifiers.alt
                        && !keystroke.modifiers.control
                        && !keystroke.modifiers.platform;
                    if alt && page_count > 1 && matches!(keystroke.key.as_str(), "left" | "right") {
                        let target = if keystroke.key == "right" {
                            (page_index + 1).min(page_count - 1)
                        } else {
                            page_index.saturating_sub(1)
                        };
                        if target != page_index {
                            cx.stop_propagation();
                            weak.update(cx, |wb, cx| {
                                wb.ask_pages.insert(request_id.clone(), target);
                                cx.notify();
                            });
                        }
                        return;
                    }
                    if keystroke.key == "enter" {
                        cx.stop_propagation();
                        advance(window, cx);
                    }
        })
        .child(panel)
        .into_any_element()
}

/// 表单自适应分页（Tauri paginateFormSections 的字段粒度版本：GPUI 表单没有分区，每个可见字段算一题）：
/// 题 ≤3、无重题且总行数 ≤9 时一页看完；否则重题（多行文本 / 选项行数 >4）独占一页，
/// 轻题每页 ≤2 题且同页 ≤6 行。行数：选择题 = 选项数 +「其他」，多行文本 = 3，其余 = 1。
pub(crate) fn paginate_form_fields(fields: &[FormField], visible: &[usize]) -> Vec<Vec<usize>> {
    let rows = |index: usize| match &fields[index].kind {
        FormKind::Choice => fields[index].options.len() + usize::from(fields[index].other),
        _ => {
            if fields[index].multiline {
                3
            } else {
                1
            }
        }
    };
    let heavy = |index: usize| fields[index].multiline || rows(index) > 4;
    if visible.len() <= 1 {
        return vec![visible.to_vec()];
    }
    let total_rows: usize = visible.iter().copied().map(rows).sum();
    if visible.len() <= 3 && !visible.iter().copied().any(heavy) && total_rows <= 9 {
        return vec![visible.to_vec()];
    }
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut current_rows = 0;
    for &index in visible {
        if heavy(index) {
            if !current.is_empty() {
                pages.push(std::mem::take(&mut current));
                current_rows = 0;
            }
            pages.push(vec![index]);
            continue;
        }
        if current.len() >= 2 || (!current.is_empty() && current_rows + rows(index) > 6) {
            pages.push(std::mem::take(&mut current));
            current_rows = 0;
        }
        current.push(index);
        current_rows += rows(index);
    }
    if !current.is_empty() {
        pages.push(current);
    }
    pages
}

/// 必填项未填（Tauri isFieldMissingRequired）：一个选项都没选且没填「其他」，或文本为空。
pub(crate) fn form_field_missing_required(
    field: &FormField,
    control: &FormControl,
    cx: &my_gpui_kit::App,
) -> bool {
    if !field.required {
        return false;
    }
    match control {
        FormControl::Text(state) => state.read(cx).value().trim().is_empty(),
        FormControl::Multiline(state) => state.read(cx).value().trim().is_empty(),
        FormControl::Hidden(value) => value.trim().is_empty(),
        FormControl::Unsupported => false,
        FormControl::Choice(state) => form_choice_missing_required(field, state),
    }
}

/// 必填选择项：一个选项都没选且没填「其他」。
pub(crate) fn form_choice_missing_required(field: &FormField, state: &FormChoiceState) -> bool {
    let nothing = if field.multiple {
        state.multi.borrow().is_empty()
    } else {
        state.single.get() == 0
    };
    nothing && !(field.other && !state.custom.borrow().trim().is_empty())
}

/// 含未填必填项的页码（0 基）：分页圆点标红 + 「第 N 页有未填必填项」跳转。
pub(crate) fn form_missing_pages(
    fields: &[FormField],
    controls: &[(String, FormControl)],
    pages: &[Vec<usize>],
    cx: &my_gpui_kit::App,
) -> Vec<usize> {
    pages
        .iter()
        .enumerate()
        .filter(|(_, page)| {
            page.iter().any(|&index| {
                fields.get(index).is_some_and(|field| {
                    controls
                        .iter()
                        .find(|(name, _)| name == &field.name)
                        .is_some_and(|(_, control)| form_field_missing_required(field, control, cx))
                })
            })
        })
        .map(|(index, _)| index)
        .collect()
}

/// 表单插图（Tauri form-media）：`<img src>` 与内联 `<svg>`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FormMedia {
    /// `img` 或 `svg`。
    pub(crate) kind: &'static str,
    /// img 为 src，svg 为整段 `<svg>…</svg>`。
    pub(crate) src: String,
    pub(crate) alt: String,
}

pub(crate) fn parse_form_media(html: &str) -> Vec<FormMedia> {
    let mut media = Vec::new();
    let mut cursor = 0;
    while media.len() < MAX_FIELDS {
        let (start, kind) = match (
            find_ascii_case_insensitive(html, cursor, "<img"),
            find_ascii_case_insensitive(html, cursor, "<svg"),
        ) {
            (None, None) => break,
            (Some(only), None) => (only, "img"),
            (None, Some(only)) => (only, "svg"),
            (Some(image), Some(svg)) => {
                if image <= svg {
                    (image, "img")
                } else {
                    (svg, "svg")
                }
            }
        };
        let Some((end, _)) = tag_end(html, start) else {
            break;
        };
        if kind == "img" {
            let attrs = parse_attrs(&html[start + 1..end]);
            let attr = |key: &str| {
                attrs
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| decode_entities(value))
                    .unwrap_or_default()
            };
            let src = attr("src");
            if !src.trim().is_empty() {
                media.push(FormMedia {
                    kind,
                    alt: attr("alt"),
                    src,
                });
            }
            cursor = end + 1;
        } else {
            let self_closing = html[start + 1..end].trim_end().ends_with('/');
            let close = if self_closing {
                end + 1
            } else {
                find_ascii_case_insensitive(html, end + 1, "</svg")
                    .and_then(|pos| tag_end(html, pos))
                    .map_or(html.len(), |(end, _)| end + 1)
            };
            media.push(FormMedia {
                kind,
                src: html[start..close].to_string(),
                alt: String::new(),
            });
            cursor = close;
        }
    }
    media
}

#[derive(Clone)]
enum FormMediaSource {
    Uri(my_gpui_kit::SharedString),
    Image(std::sync::Arc<my_gpui_kit::Image>),
    Missing,
}

/// 当前点开的表单插图预览：owner workbench + request id + media 下标。
#[derive(Default)]
struct FormMediaPreviewState {
    open: std::cell::RefCell<Option<(u64, String, usize)>>,
}
impl my_gpui_kit::Global for FormMediaPreviewState {}

fn open_form_media_preview(
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    request_id: &str,
    index: usize,
    cx: &mut my_gpui_kit::App,
) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let owner = entity.entity_id().as_u64();
    cx.default_global::<FormMediaPreviewState>()
        .open
        .replace(Some((owner, request_id.to_string(), index)));
    entity.update(cx, |_, cx| cx.notify());
}

fn close_form_media_preview(
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &mut my_gpui_kit::App,
) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let owner = entity.entity_id().as_u64();
    if let Some(state) = cx.try_global::<FormMediaPreviewState>() {
        let mut open = state.open.borrow_mut();
        if open.as_ref().is_some_and(|(state_owner, _, _)| *state_owner == owner) {
            *open = None;
        }
    }
    entity.update(cx, |_, cx| cx.notify());
}

fn set_form_media_preview_index(
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    request_id: &str,
    index: usize,
    cx: &mut my_gpui_kit::App,
) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let owner = entity.entity_id().as_u64();
    if let Some(state) = cx.try_global::<FormMediaPreviewState>() {
        let mut open = state.open.borrow_mut();
        if open
            .as_ref()
            .is_some_and(|(state_owner, id, _)| *state_owner == owner && id == request_id)
        {
            *open = Some((owner, request_id.to_string(), index));
        }
    }
    entity.update(cx, |_, cx| cx.notify());
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = |byte: u8| (byte as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                out.push((hi * 16 + lo) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

fn has_uri_scheme(src: &str) -> bool {
    let mut chars = src.chars();
    if !chars.next().is_some_and(|ch| ch.is_ascii_alphabetic()) {
        return false;
    }
    for ch in chars {
        if ch == ':' {
            return true;
        }
        if !(ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-')) {
            return false;
        }
    }
    false
}

/// Tauri localMediaPath：file:// 去前缀、`/C:` 去斜杠、百分号解码；
/// 绝对路径直用，相对路径按会话 cwd 展开，无 cwd 拒绝。
pub(crate) fn resolve_local_media_path(src: &str, cwd: Option<&str>) -> Option<String> {
    let mut raw = src;
    if raw
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file://"))
    {
        raw = &raw[7..];
        let bytes = raw.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            raw = &raw[1..];
        }
    }
    let decoded = percent_decode(raw);
    let path = decoded.as_str();
    if path.starts_with('/') || path.starts_with("\\\\") || is_windows_drive_path(path) {
        return Some(path.to_string());
    }
    let cwd = cwd?.trim();
    if cwd.is_empty() {
        return None;
    }
    Some(format!("{}/{}", cwd.trim_end_matches(['/', '\\']), path))
}

/// 对齐 Tauri resolveMediaUrl：内联 SVG / data: / 本地图读成 Image，http(s) 直接显示；
/// 其他协议与读不到的文件返回 Missing 由调用方显示占位。
/// shortcut: 本地图在渲染时同步读盘，图片很大时会卡一帧，Tauri 是异步读。
fn form_media_source(item: &FormMedia, cwd: Option<&str>) -> FormMediaSource {
    use my_gpui_kit::ImageFormat;
    use std::sync::Arc;
    if item.kind == "svg" {
        return FormMediaSource::Image(Arc::new(my_gpui_kit::Image::from_bytes(
            ImageFormat::Svg,
            sanitize_svg(&item.src).into_bytes(),
        )));
    }
    let has_prefix = |prefix: &str| {
        item.src
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    if has_prefix("data:") {
        return decode_data_image(&item.src[5..])
            .map(FormMediaSource::Image)
            .unwrap_or(FormMediaSource::Missing);
    }
    if has_prefix("http://") || has_prefix("https://") {
        return FormMediaSource::Uri(my_gpui_kit::SharedString::from(item.src.clone()));
    }
    if has_uri_scheme(&item.src) && !has_prefix("file:") && !is_windows_drive_path(&item.src) {
        return FormMediaSource::Missing;
    }
    let Some(path) = resolve_local_media_path(&item.src, cwd) else {
        return FormMediaSource::Missing;
    };
    let path = std::path::Path::new(&path);
    if !crate::welcome_view::is_image_path(path) {
        return FormMediaSource::Missing;
    }
    match crate::welcome_view::read_image_base64(path) {
        Ok((name, data)) => crate::welcome_view::decode_attachment_image(&name, &data)
            .map(FormMediaSource::Image)
            .unwrap_or(FormMediaSource::Missing),
        Err(_) => FormMediaSource::Missing,
    }
}

fn decode_data_image(rest: &str) -> Option<std::sync::Arc<my_gpui_kit::Image>> {
    use base64::Engine as _;
    use my_gpui_kit::ImageFormat;
    let (meta, payload) = rest.split_once(',')?;
    let base64 = meta.ends_with(";base64");
    let mime = meta.split(';').next().unwrap_or("");
    let format = match mime {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        "image/gif" => ImageFormat::Gif,
        "image/bmp" => ImageFormat::Bmp,
        "image/svg+xml" => ImageFormat::Svg,
        _ => return None,
    };
    let bytes = if base64 {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(payload.as_bytes())
            .ok()?;
        if mime == "image/svg+xml" {
            sanitize_svg(&String::from_utf8_lossy(&decoded)).into_bytes()
        } else {
            decoded
        }
    } else if mime == "image/svg+xml" {
        sanitize_svg(&percent_decode(payload)).into_bytes()
    } else {
        return None;
    };
    Some(std::sync::Arc::new(my_gpui_kit::Image::from_bytes(format, bytes)))
}

/// 内联 SVG 去掉 `<script>`、`<foreignObject>` 与 on* 事件属性（Tauri resolveMediaUrl 同样剥这些）。
pub(crate) fn sanitize_svg(svg: &str) -> String {
    let mut out = String::new();
    let mut rest = svg;
    while let Some(start) = rest.find('<') {
        let Some((end, _)) = tag_end(rest, start) else {
            break;
        };
        out.push_str(&rest[..start]);
        let tag = &rest[start + 1..end];
        let name: String = tag
            .trim_start()
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        let closing = tag.trim_start().starts_with('/');
        if matches!(name.as_str(), "script" | "foreignobject") {
            if !closing {
                let close_tag = if name == "script" {
                    "</script"
                } else {
                    "</foreignobject"
                };
                let skip_to = find_ascii_case_insensitive(rest, end + 1, close_tag)
                    .and_then(|pos| tag_end(rest, pos))
                    .map_or(rest.len(), |(end, _)| end + 1);
                rest = &rest[skip_to..];
                continue;
            }
            rest = &rest[end + 1..];
            continue;
        }
        out.push('<');
        out.push_str(&strip_event_attrs(tag));
        out.push('>');
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 去掉 on*="…" 事件属性，其余字节原样保留（SVG 属性大小写敏感，不能重建标签）。
fn strip_event_attrs(tag: &str) -> String {
    let bytes = tag.as_bytes();
    let mut out = String::new();
    let mut kept = 0;
    let mut index = 0;
    while index < bytes.len() {
        let starts_event = index > 0
            && bytes[index - 1].is_ascii_whitespace()
            && bytes[index].eq_ignore_ascii_case(&b'o')
            && bytes
                .get(index + 1)
                .is_some_and(|byte| byte.eq_ignore_ascii_case(&b'n'));
        if !starts_event {
            index += 1;
            continue;
        }
        out.push_str(&tag[kept..index]);
        let mut cursor = index + 2;
        while cursor < bytes.len() && !bytes[cursor].is_ascii_whitespace() && bytes[cursor] != b'=' {
            cursor += 1;
        }
        let mut probe = cursor;
        while probe < bytes.len() && bytes[probe].is_ascii_whitespace() {
            probe += 1;
        }
        if bytes.get(probe) == Some(&b'=') {
            cursor = probe + 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if matches!(bytes.get(cursor), Some(b'\'') | Some(b'"')) {
                let quote = bytes[cursor];
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor] != quote {
                    cursor += 1;
                }
                cursor = (cursor + 1).min(bytes.len());
            } else {
                while cursor < bytes.len() && !bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
            }
        }
        kept = cursor;
        index = cursor;
    }
    out.push_str(&tag[kept..]);
    out
}

struct ResolvedFormMedia {
    name: String,
    source: FormMediaSource,
}

fn resolved_form_media(media: &[FormMedia], cwd: Option<&str>) -> Vec<ResolvedFormMedia> {
    media
        .iter()
        .map(|item| ResolvedFormMedia {
            name: if item.kind == "svg" {
                "SVG".to_string()
            } else if !item.alt.is_empty() {
                item.alt.clone()
            } else {
                item.src.clone()
            },
            source: form_media_source(item, cwd),
        })
        .collect()
}

/// 表单插图行：加载不了的显示「图片未加载：{name}」占位（Tauri form-media-missing）；
/// 加载成功的缩略图可点开预览。
pub(crate) fn render_form_media(
    media: &[FormMedia],
    cwd: Option<&str>,
    request_id: &str,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &my_gpui_kit::App,
) -> my_gpui_kit::AnyElement {
    use my_gpui_kit::StyledImage as _;
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let resolved = resolved_form_media(media, cwd);
    div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(resolved.iter().enumerate().map(|(index, item)| {
            let name = item.name.as_str();
            let fit = |image: my_gpui_kit::Img| {
                image
                    .object_fit(my_gpui_kit::ObjectFit::Contain)
                    .max_w(my_gpui_kit::px(320.0))
                    .max_h(my_gpui_kit::px(240.0))
                    .into_any_element()
            };
            let image = match &item.source {
                FormMediaSource::Uri(uri) => fit(my_gpui_kit::img(uri.clone())),
                FormMediaSource::Image(image) => fit(my_gpui_kit::img(image.clone())),
                FormMediaSource::Missing => {
                    return div()
                        .id(format!("form-media-{index}"))
                        .test_support()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("图片未加载：{name}"))
                        .into_any_element()
                }
            };
            let weak_click = weak.clone();
            let click_id = request_id.to_string();
            div()
                .id(format!("form-media-{index}"))
                .test_support()
                .min_w(my_gpui_kit::px(48.0))
                .min_h(my_gpui_kit::px(48.0))
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    open_form_media_preview(&weak_click, &click_id, index, cx)
                })
                .child(image)
                .into_any_element()
        }))
        .into_any_element()
}

impl Workbench {
    fn form_media_cwd(&self, task_id: &str) -> Option<String> {
        self.sessions
            .iter()
            .find(|session| session.id == task_id)
            .map(|session| session.cwd.trim().to_string())
            .filter(|cwd| !cwd.is_empty())
            .or_else(|| {
                self.active_cwd
                    .as_deref()
                    .map(str::trim)
                    .filter(|cwd| !cwd.is_empty())
                    .map(str::to_string)
            })
    }

    /// 点开表单插图后的预览弹窗（对齐 Tauri AppImageViewer）：同表单已加载插图可前后翻看。
    pub(crate) fn render_form_media_preview(
        &self,
        approval: &crate::session_actor::PendingApproval,
        weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
        cx: &mut Context<Self>,
    ) -> Option<my_gpui_kit::AnyElement> {
        use my_gpui_kit::StyledImage as _;
        let request = &approval.request;
        let method = request
            .get("method")
            .or_else(|| request.get("kind"))
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if method != "form" {
            return None;
        }
        let owner = weak.upgrade()?.entity_id().as_u64();
        let request_id = approval_id(approval);
        let (state_owner, state_request, index) = {
            let state = cx.try_global::<FormMediaPreviewState>()?;
            state.open.borrow().clone()?
        };
        if state_owner != owner || state_request != request_id {
            return None;
        }
        let html = request
            .get("html")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let media = parse_form_media(html);
        let cwd = self.form_media_cwd(&approval.task_id);
        let resolved = resolved_form_media(&media, cwd.as_deref());
        let loaded: Vec<usize> = resolved
            .iter()
            .enumerate()
            .filter(|(_, item)| !matches!(item.source, FormMediaSource::Missing))
            .map(|(index, _)| index)
            .collect();
        let position = loaded.iter().position(|item| *item == index)?;
        let current = resolved.get(index)?;
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let fit = |image: my_gpui_kit::Img| {
            image
                .object_fit(my_gpui_kit::ObjectFit::Contain)
                .max_w(my_gpui_kit::px(880.0))
                .max_h(my_gpui_kit::px(640.0))
                .into_any_element()
        };
        let content = match &current.source {
            FormMediaSource::Uri(uri) => fit(my_gpui_kit::img(uri.clone())),
            FormMediaSource::Image(image) => fit(my_gpui_kit::img(image.clone())),
            FormMediaSource::Missing => div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("图片未加载")
                .into_any_element(),
        };
        let nav = (loaded.len() > 1).then(|| {
            let prev_index = loaded[(position + loaded.len() - 1) % loaded.len()];
            let next_index = loaded[(position + 1) % loaded.len()];
            let prev_weak = weak.clone();
            let prev_id = request_id.clone();
            let next_weak = weak.clone();
            let next_id = request_id.clone();
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new("form-media-preview-prev")
                        .label("上一张")
                        .small()
                        .secondary()
                        .on_click(move |_, cx| {
                            set_form_media_preview_index(&prev_weak, &prev_id, prev_index, cx)
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("{} / {}", position + 1, loaded.len())),
                )
                .child(
                    my_gpui_kit::MyButton::new("form-media-preview-next")
                        .label("下一张")
                        .small()
                        .secondary()
                        .on_click(move |_, cx| {
                            set_form_media_preview_index(&next_weak, &next_id, next_index, cx)
                        }),
                )
                .into_any_element()
        });
        let close_weak = weak.clone();
        let body = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .w_full()
            .min_w_0()
            .child(content)
            .when_some(nav, |this, nav| this.child(nav))
            .into_any_element();
        Some(
            my_gpui_kit::MyDialog::new(
                format!("form-media-preview-{request_id}"),
                format!("图片预览 · {}", current.name),
            )
            .open(true)
            .size(my_gpui_kit::DialogSize::Lg)
            .hide_footer(true)
            .on_close(move |_, cx| close_form_media_preview(&close_weak, cx))
            .child(body)
            .into_any_element(),
        )
    }
}

pub(crate) fn dialog_footer_bar(
    hint: &str,
    actions: Vec<my_gpui_kit::AnyElement>,
    cx: &mut my_gpui_kit::App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .w_full()
        .child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .whitespace_normal()
                .child(hint.to_string()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .children(actions),
        )
        .into_any_element()
}

/// 标题压成单行并按显示宽度截断，避免 MyDialog 标题换行后把右上角关闭按钮挤到中间。
pub(crate) fn single_line_dialog_title(title: &str, max_columns: usize) -> String {
    let single = title
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' || ch == '\t' { ' ' } else { ch })
        .collect::<String>();
    let mut used = 0usize;
    let mut out = String::new();
    for ch in single.trim().chars() {
        let width = if ch.is_ascii() { 1 } else { 2 };
        if used + width > max_columns {
            return format!("{}…", out.trim_end());
        }
        out.push(ch);
        used += width;
    }
    out
}

/// 弹窗说明块：限高并在内部滚动，避免长说明把选项和底部按钮挤出弹窗。
pub(crate) fn approval_message_block(
    text: &str,
    max_height: f32,
    p: my_gpui_kit::Palette,
) -> my_gpui_kit::AnyElement {
    div()
        .w_full()
        .min_w_0()
        .max_h(px(max_height))
        .overflow_y_scrollbar()
        .text_sm()
        .text_color(p.text_primary)
        .whitespace_normal()
        .child(text.to_owned())
        .into_any_element()
}


pub(crate) fn approval_context_block(
    info: &crate::ui_request::ApprovalInfo,
    p: my_gpui_kit::Palette,
    max_height: f32,
) -> my_gpui_kit::AnyElement {
    let mut root = div().flex().flex_col().gap_3().w_full().min_w_0();
    if !info.tool.is_empty() || info.mcp {
        let mut chips = div().flex().items_center().gap_2().flex_wrap();
        if !info.tool.is_empty() {
            chips = chips.child(
                div()
                    .flex()
                    .id("approval-tool-chip")
                    .test_support()
                    .items_center()
                    .gap_1()
                    .h(px(22.0))
                    .px_2()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(p.border_base)
                    .bg(p.bg_elevated)
                    .child(MyIcon::new("Tools").size(px(14.0)).color(p.accent))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .font_family("Consolas")
                            .text_color(p.text_primary)
                            .child(info.tool.clone()),
                    ),
            );
        }
        if info.mcp {
            chips = chips.child(
                div()
                    .flex()
                    .id("approval-mcp-chip")
                    .test_support()
                    .items_center()
                    .h(px(22.0))
                    .px_2()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(p.border_base)
                    .bg(p.bg_elevated)
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("MCP 服务器工具"),
            );
        }
        root = root.child(chips);
    }
    let mut context = div().flex().flex_col().gap_3().w_full().min_w_0();
    if !info.details.is_empty() {
        context = context.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .w_full()
                .min_w_0()
                .children(info.details.iter().map(|line| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .w_full()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(p.text_tertiary)
                                .child(line.label),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .max_h(px(88.0))
                                .overflow_y_scrollbar()
                                .p_2()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(p.border_subtle)
                                .bg(p.bg_base)
                                .text_xs()
                                .font_family("Consolas")
                                .text_color(p.text_primary)
                                .whitespace_normal()
                                .child(line.text.clone()),
                        )
                })),
        );
    }
    if !info.extra.is_empty() {
        context = context.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .w_full()
                .min_w_0()
                .children(info.extra.iter().map(|line| {
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .whitespace_normal()
                        .child(line.text.clone())
                })),
        );
    }
    if !info.details.is_empty() || !info.extra.is_empty() {
        root = root.child(
            context
                .max_h(px(max_height))
                .overflow_y_scrollbar(),
        );
    }
    root.into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn ask_option_card(
    id: String,
    index: usize,
    label: &str,
    description: &str,
    chosen: bool,
    highlight: bool,
    recommended: bool,
    on_click: Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)>,
    p: my_gpui_kit::Palette,
) -> my_gpui_kit::AnyElement {
    div()
        .id(SharedString::from(id))
        .test_support()
        .flex()
        .items_start()
        .gap_2()
        .w_full()
        .min_w_0()
        .p_2()
        .rounded(px(8.0))
        .border_1()
        .border_color(if chosen || highlight {
            p.accent
        } else {
            p.border_subtle
        })
        .bg(if chosen { p.accent_subtle } else { p.bg_base })
        .cursor_pointer()
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(
            div()
                .w(px(22.0))
                .text_xs()
                .text_color(p.text_tertiary)
                .child(format!("{index}.")),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .w_full()
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(p.text_primary)
                                .whitespace_normal()
                                .child(label.to_string()),
                        )
                        .when(recommended, |this| {
                            this.child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(999.0))
                                    .bg(p.accent)
                                    .text_xs()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.accent_fg)
                                    .child("推荐"),
                            )
                        }),
                )
                .when(!description.trim().is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .whitespace_normal()
                            .child(description.to_string()),
                    )
                }),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
/// 选项卡片：selected 驱动勾选标记，selected 或 highlight（键盘游标）驱动边框与底色。
pub(crate) fn select_option_card(
    id: String,
    label: &str,
    description: &str,
    selected: bool,
    highlight: bool,
    checkbox: bool,
    deny: bool,
    warning: bool,
    on_click: Rc<dyn Fn(&mut Window, &mut my_gpui_kit::App)>,
    p: my_gpui_kit::Palette,
) -> my_gpui_kit::AnyElement {
    let active_color = if deny { p.danger } else { p.accent };
    let border = if selected || highlight {
        active_color
    } else {
        p.border_subtle
    };
    let background = if selected || highlight {
        if deny {
            p.danger_subtle
        } else {
            p.accent_subtle
        }
    } else {
        p.bg_surface
    };
    let marker = if checkbox {
        div()
            .w(px(14.0))
            .h(px(14.0))
            .mt(px(2.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .border_1()
            .border_color(if selected {
                active_color
            } else {
                p.control_border
            })
            .bg(if selected { active_color } else { p.bg_elevated })
            .when(selected, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(if deny { p.danger_fg } else { p.accent_fg })
                        .child("✓"),
                )
            })
    } else {
        div()
            .w(px(14.0))
            .h(px(14.0))
            .mt(px(2.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(999.0))
            .border_1()
            .border_color(if selected {
                active_color
            } else {
                p.control_border
            })
            .when(selected, |this| {
                this.child(div().w(px(6.0)).h(px(6.0)).rounded(px(999.0)).bg(active_color))
            })
    };
    div()
        .id(SharedString::from(id))
        .test_support()
        .flex()
        .items_start()
        .gap_3()
        .w_full()
        .min_w_0()
        .p_3()
        .rounded(px(8.0))
        .border_1()
        .border_color(border)
        .bg(background)
        .cursor_pointer()
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(marker)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(if warning {
                            p.danger_text
                        } else {
                            p.text_primary
                        })
                        .whitespace_normal()
                        .child(label.to_string()),
                )
                .when(!description.trim().is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(if warning {
                                p.danger_text
                            } else {
                                p.text_tertiary
                            })
                            .whitespace_normal()
                            .child(description.to_string()),
                    )
                }),
        )
        .into_any_element()
}


pub(crate) fn advance_ask_in(
    workbench: &mut Workbench,
    task_id: &str,
    request_id: &str,
    questions: &[AskQuestion],
    controls: &[AskDraft],
) {
    let page = workbench
        .ask_pages
        .get(request_id)
        .copied()
        .unwrap_or(0);
    if page + 1 < questions.len() {
        workbench
            .ask_pages
            .insert(request_id.to_string(), page + 1);
        return;
    }
    if validate_ask_answers(questions, controls).is_err() {
        return;
    }
    let fields = approval_ask_fields(questions, controls);
    workbench.respond_approval(task_id.to_string(), request_id.to_string(), fields);
}

pub(crate) fn ask_advance_with(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    task_id: Rc<String>,
    request_id: Rc<String>,
    questions: Rc<Vec<AskQuestion>>,
    controls: Vec<AskDraft>,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |workbench, cx| {
            advance_ask_in(workbench, &task_id, &request_id, &questions, &controls);
            cx.notify();
        });
    }
}


/// select 首帧光标：initialIndex 越界或缺失都按 0（夹到末项会把已不存在的选项伪装成正常焦点）。
pub(crate) fn select_initial_cursor(request: &serde_json::Value, visible_count: usize) -> usize {
    request
        .get("initialIndex")
        .and_then(|value| value.as_u64().and_then(|index| usize::try_from(index).ok()))
        .filter(|index| *index < visible_count)
        .unwrap_or(0)
}

/// 已存游标（同题续帧）优先，越界或缺失回退首帧光标。
pub(crate) fn select_cursor(stored: Option<usize>, initial: usize, visible_count: usize) -> usize {
    stored.filter(|cursor| *cursor < visible_count).unwrap_or(initial)
}

/// 多选同题续帧的签名：标记、题干、可勾选项序列一致即同一道题（Tauri isSameSelectQuestion）。
pub(crate) fn select_question_key(
    request: &serde_json::Value,
    options: &[SelectOption],
) -> String {
    let labels: Vec<&str> = options
        .iter()
        .filter(|option| {
            !option.done && !crate::ui_request::is_other_option(&option.label)
        })
        .map(|option| option.label.as_str())
        .collect();
    format!(
        "select:{}\u{1}{}\u{1}{}",
        request
            .get("selectionMarker")
            .and_then(|value| value.as_str())
            .unwrap_or(""),
        request
            .get("message")
            .and_then(|value| value.as_str())
            .unwrap_or(""),
        labels.join("\u{1}")
    )
}

/// 多选「确认」：自定义文本非空而 omp 侧 Other 未勾时先走 Other 链（应答 Other → omp 发
/// input/editor 收文本 → 重发带 Other 勾的 select → Workbench 收到同题即自动应答收卷行），
/// 用户点一次完成全部；否则直接应答收卷行。与 Tauri confirmMultiSelectDone 一致。
/// shortcut: 应答 Other 后弹窗短暂消失，omp 重发同题时输入框草稿不回显（文本已在 omp 侧），
/// 待草稿改由 Workbench 按题目签名保存后升级。
#[allow(clippy::too_many_arguments)]
pub(crate) fn confirm_multi_select_done(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    task_id: Rc<String>,
    request_id: Rc<String>,
    question_key: Rc<String>,
    done: Option<String>,
    other_value: Rc<str>,
    custom: Option<Entity<my_gpui_kit::component::input::InputState>>,
    other_checked: bool,
    cx: &mut my_gpui_kit::App,
) {
    let custom = custom
        .map(|input| input.read(cx).value().trim().to_string())
        .unwrap_or_default();
    if !custom.is_empty() && !other_checked {
        if let Some(entity) = weak.upgrade() {
            entity.update(cx, |workbench, _| {
                workbench.pending_custom_answer = Some(custom);
                workbench.pending_multi_finish = Some((*question_key).clone());
            });
        }
        respond_approval_with(
            weak,
            task_id,
            request_id,
            approval_fields_select(other_value.to_string()),
            cx,
        );
        return;
    }
    if let Some(done) = done {
        respond_approval_with(weak, task_id, request_id, approval_fields_select(done), cx);
    }
}

pub(crate) fn submit_select_custom(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    task_id: Rc<String>,
    request_id: Rc<String>,
    other_value: Rc<String>,
    input: Entity<my_gpui_kit::component::input::InputState>,
    cx: &mut my_gpui_kit::App,
) {
    let value = input.read(cx).value().trim().to_string();
    if value.is_empty() {
        return;
    }
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |workbench, _| {
            workbench.pending_custom_answer = Some(value);
        });
    }
    respond_approval_with(
        weak,
        task_id,
        request_id,
        approval_fields_select((*other_value).clone()),
        cx,
    );
}


pub(crate) fn submit_input_approval(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    task_id: Rc<String>,
    request_id: Rc<String>,
    method: &'static str,
    input: Entity<my_gpui_kit::component::input::InputState>,
    cx: &mut my_gpui_kit::App,
) {
    let value = input.read(cx).value().to_string();
    respond_approval_with(
        weak,
        task_id,
        request_id,
        approval_fields_input(method, value),
        cx,
    );
}


pub(crate) fn approval_cancel_fields(method: &str) -> serde_json::Value {
    crate::ui_request::cancel_fields(method)
}
pub(crate) fn approval_fields_select(value: String) -> serde_json::Value {
    crate::ui_request::value_fields(value)
}
#[derive(Clone, Debug)]
pub(crate) struct SelectOption {
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) description: Option<String>,
    pub(crate) done: bool,
}
pub(crate) fn select_checked_indices(request: &serde_json::Value, option_count: usize) -> Vec<usize> {
    request
        .get("checkedIndices")
        .or_else(|| request.get("checked_indices"))
        .and_then(|value| value.as_array())
        .map(|indices| {
            indices
                .iter()
                .filter_map(|index| index.as_u64().and_then(|index| usize::try_from(index).ok()))
                .filter(|index| *index < option_count)
                .collect()
        })
        .unwrap_or_default()
}
pub(crate) fn clean_select_label(label: &str) -> String {
    let mut clean = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if ch != '\r' {
            clean.push(ch);
        }
    }
    clean.trim().to_string()
}
pub(crate) fn is_select_done_label(label: &str) -> bool {
    let clean = clean_select_label(label);
    clean == "Next →" || clean.ends_with("Done selecting")
}
pub(crate) fn parse_select_options(request: &serde_json::Value) -> Vec<SelectOption> {
    let Some(raw) = request
        .get("options")
        .or_else(|| request.get("choices"))
        .and_then(|value| value.as_array())
    else {
        return Vec::new();
    };
    let details = request
        .get("optionDetails")
        .and_then(|value| value.as_array());
    raw.iter()
        .take(MAX_OPTIONS)
        .enumerate()
        .filter_map(|(index, option)| {
            let text = |key: &str| {
                option
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            };
            let detail_description = || {
                details
                    .and_then(|details| details.get(index))
                    .and_then(|detail| detail.get("description"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            };
            let (label, value, description) = if let Some(label) = option.as_str() {
                (label.to_string(), label.to_string(), detail_description())
            } else {
                let label = text("label")
                    .or_else(|| text("name"))
                    .or_else(|| text("title"))
                    .or_else(|| text("value"))?;
                let value = text("value")
                    .or_else(|| text("id"))
                    .or_else(|| text("name"))
                    .unwrap_or_else(|| label.clone());
                let description = text("description")
                    .or_else(|| text("hint"))
                    .or_else(detail_description);
                (label, value, description)
            };
            Some(SelectOption {
                done: is_select_done_label(&label),
                label: clean_select_label(&label),
                value,
                description,
            })
        })
        .collect()
}
pub(crate) fn respond_approval_with(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    task_id: Rc<String>,
    request_id: Rc<String>,
    fields: serde_json::Value,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |wb, _| {
            wb.respond_approval((*task_id).clone(), (*request_id).clone(), fields)
        });
    }
}

pub(crate) fn stop_ask_timeout_by_user(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    request_id: &str,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |workbench, cx| {
            workbench.stop_ask_timeout_by_user(request_id, cx)
        });
    }
}

pub(crate) fn stop_ask_timeout_after_edit(
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    request_id: &str,
    cx: &mut my_gpui_kit::App,
) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |workbench, _| workbench.stop_ask_timeout(request_id));
    }
}

pub(crate) fn ask_countdown_text(remaining: Duration) -> String {
    let seconds = remaining.as_secs();
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

pub(crate) fn refresh_approval(weak: Rc<my_gpui_kit::WeakEntity<Workbench>>, cx: &mut my_gpui_kit::App) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |_, cx| cx.notify());
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FormKind {
    Text,
    Choice,
    Unsupported,
}
#[derive(Clone, Debug)]
pub(crate) struct FormOption {
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) checked: bool,
    pub(crate) disabled: bool,
}
#[derive(Clone, Debug)]
pub(crate) struct FormField {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) kind: FormKind,
    pub(crate) input_type: String,
    pub(crate) options: Vec<FormOption>,
    pub(crate) multiple: bool,
    pub(crate) multiline: bool,
    pub(crate) numeric: bool,
    pub(crate) hidden: bool,
    pub(crate) disabled: bool,
    pub(crate) required: bool,
    pub(crate) other: bool,
    pub(crate) placeholder: String,
}
impl FormField {
    pub(crate) fn unsupported(name: String, label: String, input_type: String) -> Self {
        Self {
            name,
            label,
            kind: FormKind::Unsupported,
            input_type,
            value: String::new(),
            options: Vec::new(),
            multiple: false,
            multiline: false,
            numeric: false,
            hidden: false,
            disabled: false,
            required: false,
            other: false,
            placeholder: String::new(),
        }
    }
}
#[derive(Clone)]
pub(crate) enum FormControl {
    Text(Entity<my_gpui_kit::component::input::InputState>),
    Multiline(Entity<gpui_component::input::TextareaState>),
    Hidden(String),
    Unsupported,
    Choice(Rc<FormChoiceState>),
}
pub(crate) struct FormChoiceState {
    pub(crate) single: std::cell::Cell<usize>,
    pub(crate) multi: std::cell::RefCell<Vec<usize>>,
    pub(crate) custom: std::cell::RefCell<String>,
}
impl FormChoiceState {
    pub(crate) fn new(field: &FormField) -> Self {
        let checked: Vec<_> = field
            .options
            .iter()
            .enumerate()
            .filter(|(_, option)| option.checked)
            .map(|(index, _)| index)
            .collect();
        Self {
            single: std::cell::Cell::new(checked.first().copied().map_or(0, |index| index + 1)),
            multi: std::cell::RefCell::new(checked),
            custom: std::cell::RefCell::new(String::new()),
        }
    }
}
pub(crate) fn render_form_choices(
    window: &mut Window,
    request_id: &str,
    index: usize,
    field: &FormField,
    state: &Rc<FormChoiceState>,
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    subscriptions: &mut Vec<Subscription>,
    cx: &mut Context<Workbench>,
) -> impl IntoElement {
    let timer_request_id = request_id.to_string();
    let mut controls = Vec::with_capacity(field.options.len());
    for (option_index, option) in field.options.iter().enumerate() {
        let checked = if field.multiple {
            state.multi.borrow().contains(&option_index)
        } else {
            state.single.get() == option_index + 1
        };
        if field.multiple {
            let state = state.clone();
            let option_index = option_index;
            let timer_request_id = timer_request_id.clone();
            controls.push(
                my_gpui_kit::MyCheckbox::new(format!("form-{request_id}-{index}-{option_index}"))
                    .label(option.label.clone())
                    .checked(checked)
                    .disabled(option.disabled)
                    .on_change({
                        let weak = weak.clone();
                        move |checked, _, cx| {
                            let mut selected = state.multi.borrow_mut();
                            if checked {
                                if !selected.contains(&option_index) {
                                    selected.push(option_index);
                                }
                            } else {
                                selected.retain(|value| *value != option_index);
                            }
                            drop(selected);
                            stop_ask_timeout_after_edit(weak.clone(), &timer_request_id, cx);
                            refresh_approval(weak.clone(), cx);
                        }
                    })
                    .into_any_element(),
            );
        } else {
            let state = state.clone();
            let timer_request_id = timer_request_id.clone();
            controls.push(
                my_gpui_kit::MyRadio::new(
                    format!("form-{request_id}-{index}-{option_index}"),
                    option.label.clone(),
                )
                .checked(checked)
                .disabled(option.disabled)
                .on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        state.single.set(option_index + 1);
                        state.custom.borrow_mut().clear();
                        stop_ask_timeout_after_edit(weak.clone(), &timer_request_id, cx);
                        refresh_approval(weak.clone(), cx);
                    }
                })
                .into_any_element(),
            );
        }
    }
    let element = div().flex().flex_col().gap_1().children(controls);
    if field.other {
        let custom = state.custom.clone();
        let choice_state = state.clone();
        let multiple = field.multiple;
        let timer_request_id = timer_request_id.clone();
        let key = format!("form-custom-{request_id}-{index}");
        let custom_state: Entity<my_gpui_kit::component::input::InputState> = window
            .use_keyed_state(key, cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            });
        let subscription = cx.subscribe(
            &custom_state,
            move |this,
                  input: Entity<my_gpui_kit::component::input::InputState>,
                  _: &my_gpui_kit::component::input::InputEvent,
                  cx| {
                let value = input.read(cx).value().to_string();
                if !multiple && !value.is_empty() {
                    choice_state.single.set(0);
                }
                *custom.borrow_mut() = value;
                this.stop_ask_timeout(&timer_request_id);
                cx.notify();
            },
        );
        subscriptions.push(subscription);
        element.child(my_gpui_kit::MyInput::new(&custom_state).placeholder("Other（自定义回答）"))
    } else {
        element
    }
}

pub(crate) fn ask_drafts_match_recommendation(questions: &[AskQuestion], controls: &[AskDraft]) -> bool {
    if questions.len() != controls.len() {
        return false;
    }
    questions
        .iter()
        .zip(controls)
        .all(|(question, (selected, custom))| {
            if !custom.borrow().trim().is_empty() {
                return false;
            }
            let Some(recommended) = question
                .recommended
                .and_then(|index| question.options.get(index))
            else {
                return false;
            };
            let selected = selected.borrow();
            (question.multi && selected.is_empty())
                || (selected.len() == 1 && selected[0] == recommended.label)
        })
}

pub(crate) fn approval_id(approval: &crate::session_actor::PendingApproval) -> String {
    approval
        .request
        .get("id")
        .or_else(|| approval.request.get("requestId"))
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string()
}

pub(crate) struct AskTimeout {
    pub(crate) remaining: Duration,
    pub(crate) payload: Option<serde_json::Value>,
    pub(crate) eligible: bool,
    pub(crate) enabled: bool,
    pub(crate) stopped: bool,
    pub(crate) submitted: bool,
}

impl AskTimeout {
    pub(crate) fn new(request: &serde_json::Value, minutes: i64, enabled: bool) -> Self {
        let payload = recommended_ask_fields(request);
        let eligible = payload.is_some();
        let remaining = if enabled && eligible {
            Duration::from_secs(minutes.max(1) as u64 * 60)
        } else {
            Duration::ZERO
        };
        Self {
            remaining,
            payload,
            eligible,
            enabled,
            stopped: false,
            submitted: false,
        }
    }

    pub(crate) fn tick(&mut self) {
        if !self.enabled
            || !self.eligible
            || self.stopped
            || self.submitted
            || self.remaining.is_zero()
        {
            return;
        }
        self.remaining = self.remaining.saturating_sub(Duration::from_secs(1));
    }

    pub(crate) fn stop_for_edit(&mut self) {
        self.stopped = true;
    }

    pub(crate) fn stop_by_user(&mut self) {
        self.stopped = true;
    }

    pub(crate) fn take_submission(&mut self) -> Option<serde_json::Value> {
        if !self.enabled
            || !self.eligible
            || self.stopped
            || self.submitted
            || !self.remaining.is_zero()
        {
            return None;
        }
        self.submitted = true;
        self.payload.take()
    }

    pub(crate) fn remaining(&self) -> Duration {
        self.remaining
    }

    pub(crate) fn blocked(&self) -> bool {
        !self.eligible
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stopped
    }

    pub(crate) fn running(&self) -> bool {
        self.enabled
            && self.eligible
            && !self.stopped
            && !self.submitted
            && !self.remaining.is_zero()
    }

    pub(crate) fn auto_submitted(&self) -> bool {
        self.submitted
    }
}

pub(crate) fn recommended_ask_fields(request: &serde_json::Value) -> Option<serde_json::Value> {
    let method = request
        .get("method")
        .or_else(|| request.get("kind"))
        .and_then(|value| value.as_str());
    if method == Some("form") {
        return recommended_form_fields(request);
    }
    if method.is_some_and(|method| method != "ask") {
        return None;
    }
    if request.get("questions").is_none() && method.is_none() {
        return None;
    }
    let raw_questions = request
        .get("questions")
        .and_then(serde_json::Value::as_array);
    let (questions, error) = parse_ask_questions(request.get("questions"));
    if error.is_some()
        || questions.is_empty()
        || raw_questions.is_some_and(|raw| raw.len() != questions.len())
    {
        return None;
    }
    let answers: Vec<_> = questions
        .iter()
        .map(|question| {
            let label = question
                .recommended
                .and_then(|index| question.options.get(index))
                .map(|option| option.label.clone())?;
            Some(serde_json::json!({
                "id": question.id,
                "selectedOptions": [label],
            }))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(serde_json::json!({"answers": answers}))
}

pub(crate) fn recommended_form_fields(request: &serde_json::Value) -> Option<serde_json::Value> {
    let html = request.get("html").and_then(serde_json::Value::as_str)?;
    let (fields, error) = parse_form_html(html);
    if error.is_some()
        || fields.is_empty()
        || !fields.iter().all(|field| {
            field.kind == FormKind::Choice
                && field.input_type != "select"
                && !field.disabled
                && field
                    .options
                    .iter()
                    .any(|option| option.checked && !option.disabled)
        })
    {
        return None;
    }
    automatic_form_fields(request)
}

type AskDraft = (
    Rc<std::cell::RefCell<Vec<String>>>,
    Rc<std::cell::RefCell<String>>,
);

#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct AskOption {
    pub(crate) label: String,
    pub(crate) description: String,
}

#[derive(Default, Clone)]
pub(crate) struct AskQuestion {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) header: String,
    pub(crate) help: String,
    pub(crate) options: Vec<AskOption>,
    pub(crate) multi: bool,
    pub(crate) recommended: Option<usize>,
}
pub(crate) fn parse_ask_questions(raw: Option<&serde_json::Value>) -> (Vec<AskQuestion>, Option<String>) {
    let raw = raw.and_then(|value| value.get("questions").or(Some(value)));
    let Some(raw) = raw.and_then(serde_json::Value::as_array) else {
        return (Vec::new(), None);
    };
    let mut questions = Vec::new();
    for item in raw.iter().take(MAX_FIELDS) {
        let Some(item) = item.as_object() else {
            continue;
        };
        let Some(id) = item
            .get("id")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let mut question = AskQuestion {
            id: id.into(),
            label: text_field(item, "question")
                .or_else(|| text_field(item, "header"))
                .unwrap_or_default(),
            header: text_field(item, "header").unwrap_or_default(),
            help: text_field(item, "help")
                .or_else(|| text_field(item, "description"))
                .unwrap_or_default(),
            multi: item
                .get("multi")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            recommended: item
                .get("recommended")
                .and_then(serde_json::Value::as_u64)
                .and_then(|index| usize::try_from(index).ok()),
            options: Vec::new(),
        };
        if let Some(options) = item.get("options").and_then(serde_json::Value::as_array) {
            for option in options.iter().take(MAX_OPTIONS) {
                let (label, description) = if let Some(label) = option.as_str() {
                    (label.to_string(), String::new())
                } else {
                    let Some(label) = option
                        .get("label")
                        .and_then(serde_json::Value::as_str)
                        .or_else(|| option.get("name").and_then(serde_json::Value::as_str))
                    else {
                        continue;
                    };
                    (
                        label.to_string(),
                        text_field(option.as_object().unwrap(), "description")
                            .or_else(|| text_field(option.as_object().unwrap(), "hint"))
                            .unwrap_or_default(),
                    )
                };
                if !label.is_empty() && label != crate::ui_request::OMP_OTHER_LABEL {
                    question.options.push(AskOption { label, description });
                }
            }
        }
        questions.push(question);
    }
    (questions, None)
}
pub(crate) fn text_field(record: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<String> {
    record
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}
pub(crate) fn validate_ask_answers(
    questions: &[AskQuestion],
    controls: &[(
        Rc<std::cell::RefCell<Vec<String>>>,
        Rc<std::cell::RefCell<String>>,
    )],
) -> Result<(), usize> {
    for (index, (_, (selected, custom))) in questions.iter().zip(controls).enumerate() {
        if custom.borrow().trim().is_empty() && selected.borrow().is_empty() {
            return Err(index);
        }
    }
    if questions.len() != controls.len() {
        return Err(questions.len().min(controls.len()));
    }
    Ok(())
}
pub(crate) fn automatic_ask_fields(request: &serde_json::Value) -> Option<serde_json::Value> {
    let (questions, error) = parse_ask_questions(request.get("questions"));
    if error.is_some() || questions.is_empty() {
        return None;
    }
    let answers: Vec<_> = questions
        .iter()
        .map(|question| {
            question
                .recommended
                .and_then(|index| question.options.get(index))
                .map(|option| {
                    serde_json::json!({
                        "id": question.id,
                        "selectedOptions": [option.label],
                    })
                })
                .unwrap_or_else(|| {
                    serde_json::json!({
                        "id": question.id,
                        "selectedOptions": [],
                        "customInput": "未指定推荐答案，请按最佳判断继续。",
                    })
                })
        })
        .collect();
    Some(serde_json::json!({"answers": answers}))
}

pub(crate) fn automatic_form_fields(request: &serde_json::Value) -> Option<serde_json::Value> {
    let html = request.get("html").and_then(serde_json::Value::as_str)?;
    let (fields, error) = parse_form_html(html);
    if error.is_some() || fields.is_empty() {
        return None;
    }
    let mut data = serde_json::Map::new();
    for field in &fields {
        if field.disabled || matches!(field.kind, FormKind::Unsupported) {
            continue;
        }
        let value = match &field.kind {
            FormKind::Text => serde_json::Value::String(field.value.clone()),
            FormKind::Choice => {
                let selected: Vec<_> = field
                    .options
                    .iter()
                    .filter(|option| option.checked)
                    .map(|option| option.value.clone())
                    .collect();
                if field.required && selected.is_empty() {
                    return None;
                }
                if selected.is_empty() {
                    continue;
                }
                if field.multiple && field.options.len() > 1 {
                    serde_json::json!(selected)
                } else {
                    serde_json::Value::String(selected[0].clone())
                }
            }
            FormKind::Unsupported => continue,
        };
        if field.required && value.as_str().is_some_and(|text| text.trim().is_empty()) {
            return None;
        }
        data.insert(field.name.clone(), value);
    }
    Some(serde_json::json!({"data": data}))
}

pub(crate) fn approval_ask_fields(
    questions: &[AskQuestion],
    controls: &[(
        Rc<std::cell::RefCell<Vec<String>>>,
        Rc<std::cell::RefCell<String>>,
    )],
) -> serde_json::Value {
    let answers: Vec<_> = questions
        .iter()
        .zip(controls)
        .map(|(question, (selected, custom))| {
            let custom = custom.borrow().trim().to_string();
            if custom.is_empty() {
                serde_json::json!({"id": question.id, "selectedOptions": *selected.borrow()})
            } else {
                serde_json::json!({"id": question.id, "selectedOptions": [], "customInput": custom})
            }
        })
        .collect();
    serde_json::json!({"answers": answers})
}

pub(crate) const FORM_HTML_MAX: usize = 512 * 1024;
pub(crate) const FORM_TAGS_MAX: usize = 2048;
pub(crate) const FORM_DEPTH_MAX: usize = 32;
pub(crate) const MAX_FIELDS: usize = 128;
pub(crate) const MAX_OPTIONS: usize = 256;

pub(crate) fn parse_form_html(html: &str) -> (Vec<FormField>, Option<String>) {
    if html.len() > FORM_HTML_MAX {
        return (
            Vec::new(),
            Some("表单 HTML 超过 512 KiB 上限，未解析".into()),
        );
    }
    let mut fields: Vec<FormField> = Vec::new();
    let mut grouped: HashMap<String, usize> = HashMap::new();
    let mut labels: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let mut tags = 0usize;
    let mut cursor = 0usize;
    let mut error = None;
    while cursor < html.len() {
        let Some(relative) = html[cursor..].find('<') else {
            break;
        };
        let start = cursor + relative;
        let Some((end, closing)) = tag_end(html, start) else {
            error = Some("表单 HTML 存在未闭合标签，已忽略损坏部分".into());
            break;
        };
        let tag = &html[start + 1..end];
        let closing = closing || tag.starts_with('/');
        let name_src = tag.strip_prefix('/').unwrap_or(tag);
        let name_end = name_src
            .as_bytes()
            .iter()
            .position(|c| c.is_ascii_whitespace() || *c == b'/' || *c == b'>')
            .unwrap_or(name_src.len());
        let name = name_src[..name_end].to_ascii_lowercase();
        if tag.starts_with('!') || tag.starts_with('?') {
            cursor = end + 1;
            continue;
        }
        let attrs = parse_attrs(tag);
        tags += 1;
        if tags > FORM_TAGS_MAX {
            error = Some("表单标签数量超过上限，已忽略超出部分".into());
            break;
        }
        if closing {
            if matches!(
                name.as_str(),
                "div" | "p" | "section" | "fieldset" | "form" | "label"
            ) && depth > 0
            {
                depth -= 1;
            }
            cursor = end + 1;
            continue;
        }
        if name == "label" {
            labels.push(flatten_text(&decode_entities(&label_text(tag, html, end))));
        }
        let label = labels.last().cloned().unwrap_or_default();
        let field_name = attrs
            .iter()
            .find(|(key, _)| key == "name")
            .map(|(_, value)| decode_entities(value))
            .unwrap_or_default();
        let attr = |key: &str| {
            attrs
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| decode_entities(value))
        };
        let has = |key: &str| attrs.iter().any(|(name, _)| name == key);
        if name == "textarea" && !field_name.is_empty() && fields.len() < MAX_FIELDS {
            let content_start = end + 1;
            let close = find_ascii_case_insensitive(html, content_start, "</textarea");
            let (value, next) = match close {
                Some(close) => (
                    &html[content_start..close],
                    tag_end(html, close)
                        .map(|(end, _)| end + 1)
                        .unwrap_or(html.len()),
                ),
                None => (&html[content_start..], html.len()),
            };
            fields.push(FormField {
                label: fallback_label(&field_name, label),
                kind: FormKind::Text,
                input_type: "textarea".into(),
                value: decode_entities(value),
                multiline: true,
                placeholder: attr("placeholder").unwrap_or_default(),
                required: has("required"),
                disabled: has("disabled"),
                ..FormField::unsupported(field_name.clone(), String::new(), "textarea".into())
            });
            cursor = next;
            continue;
        } else if name == "select" && !field_name.is_empty() && fields.len() < MAX_FIELDS {
            let content_end =
                find_ascii_case_insensitive(html, end + 1, "</select").unwrap_or(html.len());
            let mut options = Vec::new();
            let mut option_cursor = end + 1;
            while option_cursor < content_end && options.len() < MAX_OPTIONS {
                let Some(next) = find_option_tag(html, option_cursor, content_end) else {
                    break;
                };
                let Some((tag_close, tag_closing)) = tag_end(html, next) else {
                    break;
                };
                let raw = &html[next + 1..tag_close];
                let option_attrs = parse_attrs(raw);
                if !tag_closing
                    && raw_name(raw).eq_ignore_ascii_case("option")
                    && !option_attrs.iter().any(|(key, _)| key == "name")
                {
                    let text_start = tag_close + 1;
                    let text_end = find_ascii_case_insensitive(html, text_start, "</option")
                        .unwrap_or(content_end);
                    let text = flatten_text(&decode_entities(&html[text_start..text_end]));
                    let value = option_attrs
                        .iter()
                        .find(|(key, _)| key == "value")
                        .map(|(_, value)| decode_entities(value))
                        .unwrap_or_else(|| text.clone());
                    options.push(FormOption {
                        label: text,
                        value,
                        checked: option_attrs.iter().any(|(key, _)| key == "selected"),
                        disabled: option_attrs.iter().any(|(key, _)| key == "disabled"),
                    });
                    option_cursor = text_end + 1;
                    continue;
                }
                option_cursor = tag_close + 1;
            }
            if !has("multiple") && !options.iter().any(|option| option.checked) {
                if let Some(first) = options.iter_mut().find(|option| !option.disabled) {
                    first.checked = true;
                }
            }
            fields.push(FormField {
                name: field_name.clone(),
                label: fallback_label(&field_name, label),
                kind: FormKind::Choice,
                input_type: "select".into(),
                options,
                multiple: has("multiple"),
                required: has("required"),
                disabled: has("disabled"),
                ..FormField::unsupported(field_name.clone(), String::new(), "select".into())
            });
            cursor = if content_end < html.len() {
                tag_end(html, content_end)
                    .map(|(end, _)| end + 1)
                    .unwrap_or(html.len())
            } else {
                html.len()
            };
            continue;
        } else if name == "input" && !field_name.is_empty() {
            let input_type = attr("type")
                .unwrap_or_else(|| "text".into())
                .to_ascii_lowercase();
            let value = attr("value").unwrap_or_default();
            let label = fallback_label(&field_name, label);
            if matches!(input_type.as_str(), "radio" | "checkbox") {
                let multi = input_type == "checkbox";
                let option = FormOption {
                    label: if label.is_empty() {
                        value.clone()
                    } else {
                        label.clone()
                    },
                    value: if value.is_empty() { "on".into() } else { value },
                    checked: has("checked"),
                    disabled: has("disabled"),
                };
                if let Some(&index) = grouped.get(&field_name) {
                    if fields[index].multiple == multi && fields[index].options.len() < MAX_OPTIONS
                    {
                        fields[index].options.push(option);
                    }
                    if has("required") {
                        fields[index].required = true;
                    }
                    if has("disabled") {
                        fields[index].disabled = true;
                    }
                } else if fields.len() < MAX_FIELDS {
                    grouped.insert(field_name.clone(), fields.len());
                    fields.push(FormField {
                        name: field_name.clone(),
                        label,
                        kind: FormKind::Choice,
                        input_type,
                        options: vec![option],
                        multiple: multi,
                        required: has("required"),
                        disabled: has("disabled"),
                        ..FormField::unsupported(field_name.clone(), String::new(), String::new())
                    });
                }
            } else if matches!(input_type.as_str(), "button" | "submit" | "reset" | "image") {
                // 非表单值控件，与 Web 解析一致。
            } else if matches!(
                input_type.as_str(),
                "text" | "number" | "email" | "url" | "tel" | "search" | "hidden" | "range"
            ) && fields.len() < MAX_FIELDS
            {
                fields.push(FormField {
                    name: field_name.clone(),
                    label,
                    kind: FormKind::Text,
                    input_type: input_type.clone(),
                    value,
                    hidden: input_type == "hidden",
                    numeric: matches!(input_type.as_str(), "number" | "range"),
                    placeholder: attr("placeholder").unwrap_or_default(),
                    required: has("required"),
                    disabled: has("disabled"),
                    ..FormField::unsupported(field_name.clone(), String::new(), input_type)
                });
            } else if fields.len() < MAX_FIELDS {
                fields.push(FormField::unsupported(field_name, label, input_type));
            }
        }
        if matches!(
            name.as_str(),
            "div" | "p" | "section" | "fieldset" | "form" | "label"
        ) {
            depth += 1;
        }
        if depth > FORM_DEPTH_MAX {
            error = Some("表单嵌套深度超过上限，已忽略后续内容".into());
            break;
        }
        cursor = end + 1;
    }
    for field in &mut fields {
        if field.kind == FormKind::Choice
            && field.input_type != "select"
            && field.options.len() >= 2
            && !field.options.iter().any(|option| {
                option
                    .label
                    .trim_start()
                    .to_ascii_lowercase()
                    .starts_with("other")
            })
        {
            field.other = true;
        }
    }
    (fields, error)
}
pub(crate) fn label_text(_tag: &str, html: &str, open_end: usize) -> String {
    let close = find_ascii_case_insensitive(html, open_end + 1, "</label").unwrap_or(html.len());
    let mut text = String::new();
    let mut cursor = open_end + 1;
    while cursor < close {
        let Some(relative) = html[cursor..close].find('<') else {
            text.push_str(&html[cursor..close]);
            break;
        };
        let start = cursor + relative;
        text.push_str(&html[cursor..start]);
        let Some((end, _)) = tag_end(html, start) else {
            break;
        };
        let raw = &html[start + 1..end];
        if raw_name(raw).eq_ignore_ascii_case("br") {
            text.push(' ');
        }
        cursor = end + 1;
    }
    text
}
pub(crate) fn find_option_tag(html: &str, from: usize, end: usize) -> Option<usize> {
    let mut cursor = from;
    while cursor < end {
        let next = html[cursor..end].find('<').map(|index| cursor + index)?;
        let tag = &html[next + 1..end];
        let name = raw_name(tag);
        if name.eq_ignore_ascii_case("option") || name.eq_ignore_ascii_case("/option") {
            return Some(next);
        }
        cursor = next + 1;
    }
    None
}
pub(crate) fn raw_name(tag: &str) -> &str {
    let end = tag
        .as_bytes()
        .iter()
        .position(|c| c.is_ascii_whitespace() || *c == b'/' || *c == b'>')
        .unwrap_or(tag.len());
    &tag[..end]
}
pub(crate) fn fallback_label(name: &str, label: String) -> String {
    if label.trim().is_empty() {
        name.replace(['_', '-'], " ")
    } else {
        label
    }
}
pub(crate) fn flatten_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
pub(crate) fn find_ascii_case_insensitive(haystack: &str, from: usize, needle: &str) -> Option<usize> {
    let hay = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() {
        return (from <= hay.len()).then_some(from);
    }
    if from > hay.len() || needle.len() > hay.len() - from {
        return None;
    }
    let first = needle[0].to_ascii_lowercase();
    let mut index = from;
    while index + needle.len() <= hay.len() {
        if hay[index].to_ascii_lowercase() == first
            && hay[index..index + needle.len()]
                .iter()
                .zip(needle)
                .all(|(a, b)| a.to_ascii_lowercase() == b.to_ascii_lowercase())
        {
            return Some(index);
        }
        index += 1;
    }
    None
}
pub(crate) fn tag_end(html: &str, start: usize) -> Option<(usize, bool)> {
    let bytes = html.as_bytes();
    let mut quote = None;
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' | b'"' if quote.is_none() => quote = Some(bytes[index]),
            value if quote == Some(value) => quote = None,
            b'>' if quote.is_none() => {
                return Some((index, html[start + 1..index].starts_with('/')))
            }
            _ => {}
        }
        index += 1;
    }
    None
}
pub(crate) fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        let Some(end) = rest[1..].find(';').map(|index| index + 2) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end - 1];
        let mut scalar = None;
        if entity == "amp" {
            scalar = Some('&');
        } else if entity == "lt" {
            scalar = Some('<');
        } else if entity == "gt" {
            scalar = Some('>');
        } else if entity == "quot" {
            scalar = Some('"');
        } else if entity == "apos" {
            scalar = Some('\'');
        } else if entity == "nbsp" {
            scalar = Some('\u{a0}');
        } else if let Some(number) = entity.strip_prefix('#') {
            scalar = if let Some(hex) = number
                .strip_prefix('x')
                .or_else(|| number.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()
            } else {
                number.parse().ok()
            }
            .and_then(char::from_u32);
        }
        if let Some(scalar) = scalar {
            out.push(scalar);
        } else {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}
pub(crate) fn parse_attrs(tag: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = tag.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len()
            && (bytes[index].is_ascii_whitespace() || bytes[index] == b'<' || bytes[index] == b'>')
        {
            index += 1;
        }
        let start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric()
                || bytes[index] == b'-'
                || bytes[index] == b'_'
                || bytes[index] == b':')
        {
            index += 1;
        }
        if start == index {
            index += 1;
            continue;
        }
        let key = tag[start..index].to_ascii_lowercase();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let mut value = String::new();
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'\'' || bytes[index] == b'"') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                value = tag[value_start..index].to_string();
                if index < bytes.len() {
                    index += 1;
                }
            } else {
                let value_start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'>'
                {
                    index += 1;
                }
                value = tag[value_start..index].to_string();
            }
        }
        attrs.push((key, value));
    }
    attrs
}
pub(crate) fn form_submission_data(
    fields: &HashMap<&str, &FormField>,
    controls: &[(String, FormControl)],
    cx: &my_gpui_kit::App,
) -> serde_json::Map<String, serde_json::Value> {
    let mut data = serde_json::Map::new();
    for (name, control) in controls {
        let Some(field) = fields.get(name.as_str()) else {
            continue;
        };
        let value = match control {
            FormControl::Text(state) => form_text_value(field, &state.read(cx).value().to_string()),
            FormControl::Multiline(state) => {
                form_text_value(field, &state.read(cx).value().to_string())
            }
            FormControl::Hidden(value) => serde_json::Value::String(value.clone()),
            FormControl::Unsupported => continue,
            FormControl::Choice(state) => form_choice_value(field, state),
        };
        data.insert(name.clone(), value);
    }
    data
}
pub(crate) fn form_text_value(field: &FormField, text: &str) -> serde_json::Value {
    if field.numeric {
        text.parse::<serde_json::Number>()
            .ok()
            .map(serde_json::Value::Number)
            .unwrap_or_else(|| serde_json::Value::String(text.into()))
    } else {
        serde_json::Value::String(text.into())
    }
}
pub(crate) fn form_choice_value(field: &FormField, state: &FormChoiceState) -> serde_json::Value {
    let mut chosen: Vec<String> = if field.multiple {
        let mut indices = state.multi.borrow().iter().copied().collect::<Vec<_>>();
        indices.sort_unstable();
        indices
            .into_iter()
            .filter_map(|index| field.options.get(index))
            .map(|option| option.value.clone())
            .collect()
    } else {
        state
            .single
            .get()
            .checked_sub(1)
            .and_then(|index| field.options.get(index))
            .map(|option| vec![option.value.clone()])
            .unwrap_or_default()
    };
    let custom = state.custom.borrow().trim().to_string();
    if !custom.is_empty() {
        if field.multiple {
            if !chosen.contains(&custom) {
                chosen.push(custom.clone());
            }
        } else {
            chosen = vec![custom];
        }
    }
    if chosen.is_empty() {
        serde_json::Value::Null
    } else if field.multiple {
        serde_json::json!(chosen)
    } else {
        serde_json::Value::String(chosen.remove(0))
    }
}


pub(crate) fn approval_input_secret(request: &serde_json::Value) -> bool {
    request.get("secret").and_then(|value| value.as_bool()) == Some(true)
}

pub(crate) fn choice_menu(
    id: &'static str,
    _default: &'static str,
    weak: Rc<my_gpui_kit::WeakEntity<Workbench>>,
    selected: String,
    choices: &'static [&'static str],
    event: fn(&'static str) -> UiEvent,
    cx: &my_gpui_kit::App,
) -> impl IntoElement {
    let selected_label = selected.clone();
    let weak = weak.clone();
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let mut menu = my_gpui_kit::MyDropdown::new(id, selected)
        .width(px(110.0))
        .trigger(
            div()
                .h(px(26.0))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_base)
                .bg(p.bg_elevated)
                .text_sm()
                .child(selected_label)
                .child(my_gpui_kit::MyIcon::new("ChevronDown").size(px(crate::ui_metrics::icon::CHEVRON))),
        );
    for choice in choices {
        let callback = event;
        let weak_inner = weak.clone();
        menu = menu.item(
            my_gpui_kit::MyDropdownItem::new(*choice)
                .on_click(move |_, cx| emit_to(weak_inner.clone(), callback(choice), cx)),
        );
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

    #[test]
    fn resolve_local_media_path_handles_file_urls_relative_and_percent_encoding() {
        assert_eq!(
            resolve_local_media_path("file:///C:/im/%E5%9B%BE%201.png", None).as_deref(),
            Some("C:/im/图 1.png")
        );
        assert_eq!(
            resolve_local_media_path("C:\\im\\a.png", None).as_deref(),
            Some("C:\\im\\a.png")
        );
        assert_eq!(
            resolve_local_media_path("imgs/a.png", Some("C:/proj/")).as_deref(),
            Some("C:/proj/imgs/a.png")
        );
        assert_eq!(resolve_local_media_path("imgs/a.png", None), None);
        assert_eq!(
            resolve_local_media_path("/tmp/a.png", None).as_deref(),
            Some("/tmp/a.png")
        );
    }

    #[test]
    fn form_media_loads_local_image_and_rejects_other_schemes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pic.png");
        let bytes = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.decode(PNG_1X1).unwrap()
        };
        std::fs::write(&path, &bytes).unwrap();
        let media = parse_form_media(
            "<form><img src=\"pic.png\" alt=\"本地图\"><img src=\"https://a/b.png\">\
             <img src=\"ftp://x/a.png\"></form>",
        );
        let resolved = resolved_form_media(&media, Some(dir.path().to_str().unwrap()));
        assert_eq!(resolved.len(), 3);
        assert!(matches!(resolved[0].source, FormMediaSource::Image(_)));
        assert_eq!(resolved[0].name, "本地图");
        assert!(matches!(resolved[1].source, FormMediaSource::Uri(_)));
        assert!(matches!(resolved[2].source, FormMediaSource::Missing));

        let file_url = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
        let media = parse_form_media(&format!("<img src=\"{file_url}\">"));
        let resolved = resolved_form_media(&media, None);
        assert!(
            matches!(resolved[0].source, FormMediaSource::Image(_)),
            "file:/// 绝对路径应直接读图"
        );
    }

    #[test]
    fn form_media_decodes_data_svg_and_sanitizes_it() {
        let media = parse_form_media(
            "<img src=\"data:image/svg+xml;charset=utf-8,%3Csvg%20onload%3D%22x%22%3E%3Cscript%3Ebad()%3C%2Fscript%3E%3Ccircle%20r%3D%221%22%2F%3E%3C%2Fsvg%3E\">",
        );
        let resolved = resolved_form_media(&media, None);
        assert!(matches!(resolved[0].source, FormMediaSource::Image(_)));
        let svg = parse_form_media("<svg onload=\"x\"><script>bad()</script><circle r=\"1\"/></svg>");
        let resolved = resolved_form_media(&svg, None);
        assert!(matches!(resolved[0].source, FormMediaSource::Image(_)));
        assert_eq!(resolved[0].name, "SVG");
        let missing = parse_form_media("<img src=\"data:image/png;base64,%%%\">");
        let resolved = resolved_form_media(&missing, None);
        assert!(matches!(resolved[0].source, FormMediaSource::Missing));
    }
}

