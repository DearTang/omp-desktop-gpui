use super::*;
use super::tool_args::*;
use super::markdown::*;

pub(super) struct AskPair {
    pub(super) question: String,
    pub(super) answer: String,
}

pub(super) fn ask_pairs(message: &TranscriptMessage) -> Option<Vec<AskPair>> {
    let name = message.tool_name.as_deref().unwrap_or_default();
    if !short_tool_name(name).eq_ignore_ascii_case("ask") && !name.eq_ignore_ascii_case("ask") {
        return None;
    }
    let args = tool_args_object(message.tool_args.as_ref()?)?;
    let output = {
        let text = message.tool_result.trim();
        if text.is_empty() {
            None
        } else {
            serde_json::from_str::<serde_json::Value>(text)
                .ok()
                .and_then(|value| value.as_object().cloned())
        }
    };
    let mut questions: Vec<(String, String)> = Vec::new();
    if let Some(items) = args.get("questions").and_then(serde_json::Value::as_array) {
        for (index, item) in items.iter().enumerate() {
            let Some(question) = item.get("question").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let id = item
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| index.to_string());
            questions.push((id, question.to_owned()));
        }
    } else if let Some(question) = args.get("question").and_then(serde_json::Value::as_str) {
        let id = args
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| "0".to_owned());
        questions.push((id, question.to_owned()));
    }
    if questions.is_empty() {
        return None;
    }
    let answer_list = output
        .as_ref()
        .and_then(|result| {
            result
                .get("answers")
                .and_then(serde_json::Value::as_array)
                .or_else(|| result.get("results").and_then(serde_json::Value::as_array))
        })
        .cloned()
        .unwrap_or_default();
    let mut answers: HashMap<String, (Vec<String>, Option<String>)> = HashMap::new();
    for entry in &answer_list {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let selected = entry
            .get("selectedOptions")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let custom = entry
            .get("customInput")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let id = entry
            .get("id")
            .and_then(serde_json::Value::as_str)
            .or_else(|| entry.get("question").and_then(serde_json::Value::as_str));
        if let Some(id) = id.filter(|id| !id.is_empty()) {
            answers.insert(id.to_owned(), (selected, custom));
        }
    }
    if !message.tool_result.trim().is_empty() && answers.is_empty() {
        return None;
    }
    let has_answer_ids = answer_list.iter().any(|entry| {
        entry
            .as_object()
            .and_then(|entry| entry.get("id"))
            .and_then(serde_json::Value::as_str)
            .is_some()
    });
    let mut pairs = Vec::with_capacity(questions.len());
    for (index, (id, question)) in questions.into_iter().enumerate() {
        let positional = if !has_answer_ids {
            answer_list.get(index).and_then(|entry| entry.as_object())
        } else {
            None
        };
        let positional_answer = positional.map(|entry| {
            let selected = entry
                .get("selectedOptions")
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let custom = entry
                .get("customInput")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            (selected, custom)
        });
        let hit = answers
            .get(&id)
            .or_else(|| answers.get(&question))
            .or(positional_answer.as_ref());
        let answer = hit
            .map(|(selected, custom)| {
                let selected = selected.join("、");
                [Some(selected), custom.clone()]
                    .into_iter()
                    .flatten()
                    .filter(|part| !part.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join(" ｜ ")
            })
            .unwrap_or_default();
        pairs.push(AskPair { question, answer });
    }
    Some(pairs)
}

pub(super) fn status_spinner(color: my_gpui_kit::Hsla, cx: &App) -> my_gpui_kit::AnyElement {
    let motion = my_gpui_kit::motion_enabled(cx);
    my_gpui_kit::MyIcon::new("LoaderCircle")
        .size(px(14.0))
        .color(color)
        .spin(motion)
        .into_any_element()
}

pub(super) fn status_check(color: my_gpui_kit::Hsla) -> my_gpui_kit::AnyElement {
    my_gpui_kit::MyIcon::new("CircleCheck")
        .size(px(14.0))
        .color(color)
        .into_any_element()
}

pub(super) fn status_error(color: my_gpui_kit::Hsla) -> my_gpui_kit::AnyElement {
    my_gpui_kit::MyIcon::new("Warning")
        .size(px(14.0))
        .color(color)
        .into_any_element()
}

/// 每轮唯一的固定高度状态行：运行中显示实时活动，完成后原地变为单行摘要。
#[allow(clippy::too_many_arguments)]
pub(super) fn turn_status_line(
    p: my_gpui_kit::Palette,
    id: SharedString,
    icon: my_gpui_kit::AnyElement,
    text: String,
    tone: my_gpui_kit::Hsla,
    tokens: Option<i64>,
    click: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
) -> my_gpui_kit::AnyElement {
    let clickable = click.is_some();
    let aria = text.clone();
    let mut inner = div()
        .flex()
        .items_center()
        .gap_2()
        .w_full()
        .min_w_0()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .when(clickable, |this| {
            this.cursor_pointer().hover(|style| style.bg(p.bg_elevated))
        })
        .child(icon)
        .when_some(tokens, |this, tokens| {
            this.child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .font_features(tabular_digits())
                    .child(format!("本轮 Tokens {}", format_token_count(tokens))),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(tone)
                .child(text),
        );
    let mut row = div()
        .id(id)
        .test_support()
        .w_full()
        .h(px(28.0))
        .px_4()
        .flex()
        .items_center()
        .aria_label(aria);
    if let Some(click) = click {
        row = row
            .role(Role::Button)
            .cursor_pointer()
            .on_click(move |_, window, cx| click(window, cx));
    }
    row.child(inner).into_any_element()
}

pub(super) fn turn_summary_row(
    summary: &TurnSummary,
    activity: &str,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let duration = if summary.running {
        (now_ms() - summary.start_at).max(0)
    } else {
        summary.duration_ms
    };
    let failed = summary.failed && !summary.running;
    let tone = if summary.running {
        p.warning_text
    } else if failed {
        p.danger_text
    } else {
        p.text_secondary
    };
    let icon = if summary.running {
        status_spinner(p.warning_text, cx)
    } else if failed {
        status_error(p.danger_text)
    } else {
        status_check(p.text_tertiary)
    };
    let text = if summary.running {
        format!("执行中 · {activity}")
    } else {
        let mut text = if failed {
            format!("异常 · 耗时 {}", format_duration_long(duration))
        } else {
            format!("已完成 · 耗时 {}", format_duration_long(duration))
        };
        if summary.background_jobs > 0 {
            text.push_str(&format!(
                " · {} 个后台任务运行中",
                summary.background_jobs
            ));
        }
        text
    };
    turn_status_line(
        p,
        SharedString::from(format!("turn-{}", summary.anchor_id)),
        icon,
        text,
        tone,
        summary.tokens,
        None,
    )
}

pub(super) fn plan_card_row(
    card: &PlanCard,
    session: &str,
    workbench: &Entity<Workbench>,
    window: &mut Window,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let pending = card.pending;
    let mut inner = div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(px(8.0))
        .border_1()
        .border_color(if pending { p.accent } else { p.border_subtle })
        .bg(if pending {
            p.accent_subtle
        } else {
            p.bg_elevated
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    my_gpui_kit::MyIcon::new("Tickets")
                        .size(px(13.0))
                        .color(p.accent),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(if pending { "计划待确认" } else { "实施计划" }),
                ),
        );
    if pending {
        inner = inner
            .child(
                my_gpui_kit::MyButton::new(SharedString::from(format!(
                    "plan-confirm-{}",
                    card.plan_id
                )))
                .label("按计划执行")
                .primary()
                .small()
                .on_click({
                    let workbench = workbench.clone();
                    move |window, cx| {
                        workbench.update(cx, |wb, cx| {
                            wb.confirm_plan(window, cx);
                        });
                    }
                }),
            )
            .child(
                my_gpui_kit::MyButton::new(SharedString::from(format!(
                    "plan-adjust-{}",
                    card.plan_id
                )))
                .label("调整计划")
                .secondary()
                .outline()
                .small()
                .on_click({
                    let workbench = workbench.clone();
                    move |window, cx| {
                        workbench.update(cx, |wb, cx| {
                            wb.focus_draft("请调整计划：", window, cx);
                        });
                    }
                }),
            );
    }
    let mut card_column = div()
        .id(SharedString::from(format!("plan-{}", card.plan_id)))
        .test_support()
        .w_full()
        .px_4()
        .py_1()
        .flex()
        .flex_col()
        .child(inner);
    if pending {
        card_column = card_column.child(plan_annotate_panel(card, session, workbench, window, cx));
    }
    card_column.into_any_element()
}

/// 待确认计划的批注面板：点正文任一块写意见，攒在卡片下方，一键「按批注修订」发回。
pub(super) fn plan_annotate_panel(
    card: &PlanCard,
    session: &str,
    workbench: &Entity<Workbench>,
    window: &mut Window,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let draft = workbench
        .read(cx)
        .session_ui
        .peek(session)
        .and_then(|state| state.plan_notes.get(&card.plan_id))
        .cloned()
        .unwrap_or_default();
    let plan_note_count = draft
        .blocks
        .values()
        .filter(|note| !note.note.trim().is_empty())
        .count();
    let has_content = plan_note_count > 0 || !draft.global.trim().is_empty();

    let mut head = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            my_gpui_kit::MyIcon::new("EditPen")
                .size(px(13.0))
                .color(p.accent),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.text_secondary)
                .child(if plan_note_count > 0 {
                    format!("已写 {plan_note_count} 条批注")
                } else {
                    "点计划里任意一段可单独提意见".to_string()
                }),
        )
        .child(div().flex_1());
    if has_content {
        let clear_wb = workbench.clone();
        let clear_session = session.to_owned();
        let clear_id = card.plan_id.clone();
        head = head.child(
            my_gpui_kit::MyButton::new(SharedString::from(format!(
                "plan-annotate-clear-{}",
                card.plan_id
            )))
            .label("清空批注")
            .ghost()
            .small()
            .on_click(move |_, cx| {
                let wb = clear_wb.clone();
                let session = clear_session.clone();
                let plan_id = clear_id.clone();
                my_gpui_kit::services::confirm_dialog(
                    cx,
                    my_gpui_kit::ConfirmDialogOptions {
                        title: "清空批注".into(),
                        message: "清空当前这版计划的全部批注？".into(),
                        ..Default::default()
                    },
                    move |_, cx| {
                        wb.update(cx, |wb, cx| {
                            wb.clear_plan_notes(&session, &plan_id, cx);
                        });
                    },
                );
            }),
        );
    }
    head = head.child(
        my_gpui_kit::MyButton::new(SharedString::from(format!(
            "plan-annotate-send-{}",
            card.plan_id
        )))
        .label("按批注修订")
        .primary()
        .small()
        .disabled(!has_content)
        .on_click({
            let workbench = workbench.clone();
            let session = session.to_owned();
            let plan_id = card.plan_id.clone();
            move |_, cx| {
                workbench.update(cx, |wb, cx| {
                    wb.send_plan_annotations(&session, &plan_id, cx);
                });
            }
        }),
    );

    let mut panel = div()
        .id(SharedString::from(format!("plan-annotate-{}", card.plan_id)))
        .test_support()
        .mt_2()
        .p_2()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.bg_surface)
        .flex()
        .flex_col()
        .gap_2()
        .child(head);

    for note in draft.blocks.values() {
        let input: Entity<my_gpui_kit::TextareaState> = window.use_keyed_state(
            (
                SharedString::from(format!("plan-note-{}", card.plan_id)),
                note.block,
            ),
            cx,
            |window, cx| my_gpui_kit::TextareaState::new(window, cx),
        );
        if input.read(cx).value().to_string() != note.note {
            input.update(cx, |state, cx| {
                state.set_value(note.note.clone(), window, cx);
            });
        }
        let remove_wb = workbench.clone();
        let remove_session = session.to_owned();
        let remove_id = card.plan_id.clone();
        let remove_block = note.block;
        let change_wb = workbench.clone();
        let change_session = session.to_owned();
        let change_id = card.plan_id.clone();
        let change_block = note.block;
        panel = panel.child(
            div()
                .id(SharedString::from(format!(
                    "plan-note-{}-{}",
                    card.plan_id, note.block
                )))
                .test_support()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .whitespace_normal()
                                .child(note.excerpt.clone()),
                        )
                        .child(
                            my_gpui_kit::MyIconButton::new(
                                SharedString::from(format!(
                                    "plan-note-remove-{}-{}",
                                    card.plan_id, note.block
                                )),
                                "Close",
                            )
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .color(p.text_tertiary)
                            .accessibility_label("删除这条批注")
                            .tooltip("删除这条批注")
                            .on_click(move |_, cx| {
                                remove_wb.update(cx, |wb, cx| {
                                    wb.remove_plan_note(
                                        &remove_session,
                                        &remove_id,
                                        remove_block,
                                        cx,
                                    );
                                });
                            }),
                        ),
                )
                .child(
                    my_gpui_kit::MyTextArea::new(&input)
                        .placeholder("这段要怎么改？")
                        .rows(2)
                        .on_change(move |value: String, _, cx| {
                            change_wb.update(cx, |wb, cx| {
                                wb.set_plan_note_text(
                                    &change_session,
                                    &change_id,
                                    change_block,
                                    value,
                                    cx,
                                );
                            });
                        }),
                ),
        );
    }

    let global_input: Entity<my_gpui_kit::TextareaState> = window.use_keyed_state(
        (
            SharedString::from(format!("plan-note-global-{}", card.plan_id)),
            0,
        ),
        cx,
        |window, cx| my_gpui_kit::TextareaState::new(window, cx),
    );
    if global_input.read(cx).value().to_string() != draft.global {
        global_input.update(cx, |state, cx| {
            state.set_value(draft.global.clone(), window, cx);
        });
    }
    let global_wb = workbench.clone();
    let global_session = session.to_owned();
    let global_id = card.plan_id.clone();
    panel
        .child(
            div()
                .id(SharedString::from(format!(
                    "plan-note-global-{}",
                    card.plan_id
                )))
                .test_support()
                .child(
                    my_gpui_kit::MyTextArea::new(&global_input)
                        .placeholder("整份计划的补充意见（可选）")
                        .rows(1)
                        .on_change(move |value: String, _, cx| {
                            global_wb.update(cx, |wb, cx| {
                                wb.set_plan_global_note(&global_session, &global_id, value, cx);
                            });
                        }),
                ),
        )
        .into_any_element()
}

/// 可批注计划正文：按块（标题 / 段落 / 列表 / 代码围栏）分段渲染，点块添加该块批注。
pub(super) fn plan_annotated_segments(
    message: &TranscriptMessage,
    session: &str,
    view: &Entity<TranscriptView>,
    workbench: &Entity<Workbench>,
    cx: &mut App,
) -> Vec<my_gpui_kit::AnyElement> {
    let p = my_gpui_kit::palette(cx);
    let draft = workbench
        .read(cx)
        .session_ui
        .peek(session)
        .and_then(|state| state.plan_notes.get(&message.id))
        .cloned()
        .unwrap_or_default();
    let export_dir = workbench.read(cx).dirs.data_dir().join("exports");
    let segments = markdown_segments(&message.text);
    let mut children = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        let block = index + 1;
        let noted = draft.blocks.contains_key(&block);
        let excerpt = omp_core::plan_annotations::excerpt_of(segment);
        let mut body: Vec<my_gpui_kit::AnyElement> = Vec::new();
        let (plain, svg_blocks) = crate::svg_chart::split_svg_blocks(segment);
        if !svg_blocks.is_empty() && plain.trim().is_empty() {
            for svg in &svg_blocks {
                body.push(crate::svg_chart::render_svg_card(
                    svg,
                    index,
                    &message.id,
                    &export_dir,
                    cx,
                ));
            }
        } else {
            body.push(
                crate::transcript_markdown::configure(
                    my_gpui_kit::ext::markdown::Markdown::new(
                        SharedString::from(format!("md-{}-b{block}", message.id)),
                        SharedString::from(crate::transcript_markdown::linkify_paths(segment)),
                    )
                    .selectable(true),
                    view.clone(),
                    session,
                )
                .into_any_element(),
            );
        }
        let wb = workbench.clone();
        let session_key = session.to_owned();
        let plan_key = message.id.clone();
        children.push(
            div()
                .id(SharedString::from(format!(
                    "plan-block-{}-{block}",
                    message.id
                )))
                .test_support()
                .w_full()
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .border_1()
                .border_color(if noted { p.accent } else { p.bg_base })
                .bg(if noted { p.accent_subtle } else { p.bg_base })
                .hover(|style| style.border_color(p.border_strong).bg(p.bg_surface))
                .cursor_pointer()
                .flex()
                .flex_col()
                .gap_2()
                .children(body)
                .on_click(move |_, _, cx| {
                    wb.update(cx, |wb, cx| {
                        wb.add_plan_note(&session_key, &plan_key, block, &excerpt, cx)
                    });
                })
                .into_any_element(),
        );
    }
    children
}

