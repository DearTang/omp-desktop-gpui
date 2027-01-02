use super::*;
use super::tools::*;
use super::turn_plan::*;
use super::markdown::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_row(
    row: &TranscriptRow,
    data: RowData,
    session: &str,
    view: &Entity<TranscriptView>,
    workbench_entity: &Entity<Workbench>,
    store: &TranscriptStore,
    font_size: f32,
    cache: &ImageCache,
    pulse: &Option<(String, Instant)>,
    display: ProcessDisplay,
    can_recall: bool,
    is_latest_user: bool,
    window: &mut Window,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let is_pulsing = |message: &TranscriptMessage| {
        pulse.as_ref().is_some_and(|(id, started)| {
            id == &message.id && started.elapsed() < Duration::from_millis(1400)
        })
    };
    let fold = row.fold.as_ref();
    let fold_role = fold.map(|fold| fold.role);
    let fold_running = fold.is_some_and(|fold| fold.running);
    let fold_expanded = fold.is_none_or(|fold| row_fold_expanded(fold, session, store, display));
    match data {
        RowData::Message(message) => {
            let pulsing = is_pulsing(&message);
            message_row(
                &message,
                pulsing,
                session,
                font_size,
                cache,
                view,
                workbench_entity,
                can_recall,
                is_latest_user,
                cx,
            )
        }
        RowData::Assistant {
            message,
            tools,
            plan_anchor,
            plan_annotatable,
            live,
        } => {
            let pulsing = is_pulsing(&message) || tools.iter().any(is_pulsing);
            // 轮次运行态优先于会话级 live：后台任务在跑不代表当前轮还在进行。
            let live = fold.map(|fold| fold.running).unwrap_or(live);
            if !fold_expanded {
                match fold_role {
                    // 最终回答永不折叠：隐藏自身思考与工具，只留正文。
                    Some(FoldRole::Final) => assistant_row(
                        &message,
                        &tools,
                        plan_anchor,
                        plan_annotatable,
                        live,
                        pulsing,
                        true,
                        session,
                        view,
                        workbench_entity,
                        store,
                        font_size,
                        cache,
                        display,
                        cx,
                    ),
                    // 过程折叠模式运行中：只保留当前进行中过程行的单行标题。
                    Some(FoldRole::Process)
                        if display == ProcessDisplay::Process
                            && fold_running
                            && (message_running(&message)
                                || tools.iter().any(message_running)) =>
                    {
                        active_process_row_line(&message, &tools, cx)
                    }
                    _ => div().into_any_element(),
                }
            } else {
                assistant_row(
                    &message,
                    &tools,
                    plan_anchor,
                    plan_annotatable,
                    live,
                    pulsing,
                    false,
                    session,
                    view,
                    workbench_entity,
                    store,
                    font_size,
                    cache,
                    display,
                    cx,
                )
            }
        }
        RowData::Tools { messages, live } => {
            let pulsing = messages.iter().any(is_pulsing);
            let live = fold.map(|fold| fold.running).unwrap_or(live);
            let active = fold_running
                && messages.iter().any(message_running);
            if !fold_expanded && !(display == ProcessDisplay::Process && active) {
                div().into_any_element()
            } else {
                let group_key = format!(
                    "group:{}",
                    messages.first().map(|message| message.id.as_str()).unwrap_or("")
                );
                tool_group_row(
                    &row.key,
                    &group_key,
                    &messages,
                    live,
                    pulsing,
                    session,
                    view,
                    store,
                    font_size,
                    cache,
                    display,
                    cx,
                )
            }
        }
        RowData::Summary { summary, activity } => {
            turn_summary_row(&summary, &activity, cx)
        }
        RowData::Plan(card) => plan_card_row(&card, session, workbench_entity, window, cx),
        RowData::Fold { fold, activity } => {
            fold_header_row(&fold, &activity, session, view, store, display, cx)
        }
        RowData::RunningStatus { label, warning } => running_status_row(&label, warning, cx),
    }
    .into_any_element()
}

/// 过程折叠模式运行中保留的那一条：单行标题，不展开细节。
pub(super) fn active_process_row_line(
    message: &TranscriptMessage,
    tools: &[TranscriptMessage],
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let label = if message.streaming && !message.text.trim().is_empty() {
        "生成回复中"
    } else if message.streaming {
        "深度思考中"
    } else if message.tool_status.as_deref() == Some("running")
        || tools.iter().any(message_running)
    {
        "执行工具中"
    } else {
        "处理中"
    };
    let motion = my_gpui_kit::motion_enabled(cx);
    div()
        .w_full()
        .px_4()
        .py_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_0p5()
                .text_xs()
                .text_color(p.text_secondary)
                .child(
                    my_gpui_kit::MyIcon::new("LoaderCircle")
                        .size(px(14.0))
                        .color(p.accent)
                        .spin(motion),
                )
                .child(label),
        )
        .into_any_element()
}

/// 会话正文字号（px）：读工作台当前值（快捷键可实时调整）。
pub(super) fn session_font_size(workbench: &Entity<Workbench>, cx: &App) -> f32 {
    let size = workbench.read(cx).session_font_size;
    crate::font_size::clamp_px(
        size,
        crate::font_size::SESSION_FONT_MIN_PX,
        crate::font_size::SESSION_FONT_MAX_PX,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn message_row(
    message: &TranscriptMessage,
    pulsing: bool,
    session: &str,
    font_size: f32,
    cache: &ImageCache,
    view: &Entity<TranscriptView>,
    workbench_entity: &Entity<Workbench>,
    can_recall: bool,
    is_latest_user: bool,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let line_height = crate::font_size::session_line_height(font_size);
    match message.role.as_str() {
        "user" => {
            let display = strip_mode_directives(&message.text);
            // 闲时/撤回按钮只收敛到最新一条问题，避免撤回中间问题时误切走后续回合。
            let recall_button = my_gpui_kit::MyIconButton::new(
                SharedString::from(format!("recall-{}", message.id)),
                "RefreshLeft",
            )
            .size(px(crate::ui_metrics::icon::BUTTON))
            .color(p.text_tertiary)
            .disabled(!can_recall)
            .accessibility_label("撤回")
            .tooltip("撤回该问题并回填输入栏")
            .on_click({
                let workbench = workbench_entity.clone();
                let text = message.text.clone();
                move |_, cx| {
                    workbench.update(cx, |wb, cx| wb.recall_question(&text, cx));
                }
            });
            let idle_button = my_gpui_kit::MyIconButton::new(
                SharedString::from(format!("idle-save-{}", message.id)),
                "AlarmClock",
            )
            .size(px(crate::ui_metrics::icon::BUTTON))
            .color(p.text_tertiary)
            .accessibility_label("撤回并添加闲时")
            .tooltip("撤回并添加闲时")
            .on_click({
                let workbench = workbench_entity.clone();
                let text = message.text.clone();
                move |_, cx| {
                    workbench.update(cx, |wb, cx| {
                        wb.request_save_idle_with_recall(text.clone(), true, cx);
                    });
                }
            });
            let mut main = div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap_1();
            if !display.trim().is_empty() {
                main = main.child(
                    div()
                        .text_size(px(font_size))
                        .line_height(px(line_height))
                        .text_color(p.text_primary)
                        .whitespace_normal()
                        .child(display.to_owned()),
                );
            }
            if !message.images.is_empty() {
                main = main.child(image_strip(
                    &message.images,
                    &message.id,
                    cache,
                    view,
                    cx,
                ));
            }
            div()
                .id(SharedString::from(format!("msg-{}", message.id)))
                .test_support()
                .w_full()
                .px_4()
                .py_2()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .py_2()
                        .pl_3()
                        .pr_3()
                        .border_l_2()
                        .border_color(if pulsing { p.accent_active } else { p.accent })
                        .rounded_r(px(8.0))
                        .bg(p.accent_subtle)
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family("Consolas")
                                        .text_size(px(font_size))
                                        .line_height(px(line_height))
                                        .text_color(p.accent)
                                        .child(">"),
                                )
                                .child(main),
                        )
                        .when(is_latest_user, |this| {
                            this.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .justify_end()
                                    .gap_0p5()
                                    .child(recall_button)
                                    .child(idle_button),
                            )
                        }),
                )
                .into_any_element()
        }
        "system" => {
            let workflow = message.custom_type.as_deref();
            if matches!(workflow, Some("workflow-result" | "workflows")) {
                let label = if workflow == Some("workflow-result") {
                    "工作流结果"
                } else {
                    "工作流命令"
                };
                return div()
                    .id(SharedString::from(format!("msg-{}", message.id)))
                    .test_support()
                    .w_full()
                    .px_4()
                    .py_1()
                    .child(
                        div()
                            .w_full()
                            .p_2()
                            .px_3()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(p.border_subtle)
                            .bg(p.bg_surface)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_secondary)
                                    .child(label),
                            )
                            .child(crate::transcript_markdown::configure(
                                my_gpui_kit::ext::markdown::Markdown::new(
                                    SharedString::from(format!("md-{}", message.id)),
                                    SharedString::from(crate::transcript_markdown::linkify_paths(
                                        &message.text,
                                    )),
                                )
                                .selectable(true),
                                view.clone(),
                                session,
                            )),
                    )
                    .into_any_element();
            }
            div()
                .id(SharedString::from(format!("msg-{}", message.id)))
                .test_support()
                .w_full()
                .px_4()
                .py_1()
                .flex()
                .justify_center()
                .child(
                    div()
                        .max_w(px(720.0))
                        .px_3()
                        .py_1()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.bg_surface)
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .whitespace_normal()
                        .child(message.text.clone()),
                )
                .into_any_element()
        }
        "command" => {
            let mut block = div()
                .id(SharedString::from(format!("msg-{}", message.id)))
                .test_support()
                .w_full()
                .flex()
                .flex_col()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .overflow_hidden();
            if let Some(command) = message.command.as_deref().filter(|c| !c.trim().is_empty()) {
                block = block.child(
                    div()
                        .px_3()
                        .py_1()
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(command.to_owned()),
                );
            }
            block = block.child(
                div()
                    .id(SharedString::from(format!("command-output-{}", message.id)))
                    .px_3()
                    .py_2()
                    .font_family("Consolas")
                    .text_size(px(font_size))
                    .line_height(px(crate::font_size::session_line_height(
                        font_size,
                    )))
                    .text_color(p.text_primary)
                    .whitespace_normal()
                    .max_h(px(320.0))
                    .overflow_y_scrollbar()
                    .child(message.text.clone()),
            );
            div()
                .w_full()
                .px_4()
                .py_1()
                .child(block)
                .into_any_element()
        }
        _ => div()
            .id(SharedString::from(format!("msg-{}", message.id)))
            .test_support()
            .w_full()
            .px_4()
            .py_1()
            .flex()
            .justify_center()
            .child(
                div()
                    .max_w(px(720.0))
                    .px_3()
                    .py_1()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_surface)
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .whitespace_normal()
                    .child(message.text.clone()),
            )
            .into_any_element(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn assistant_row(
    message: &TranscriptMessage,
    tools: &[TranscriptMessage],
    plan_anchor: bool,
    plan_annotatable: bool,
    live: bool,
    pulsing: bool,
    folded: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    workbench: &Entity<Workbench>,
    store: &TranscriptStore,
    font_size: f32,
    cache: &ImageCache,
    display: ProcessDisplay,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let streaming = message.streaming;
    let interrupted = message.interrupted;
    let msg_group = SharedString::from(format!("msg-group-{}", message.id));

    let mut column = div()
        .id(SharedString::from(format!("msg-{}", message.id)))
        .test_support()
        .group(msg_group.clone())
        .w_full()
        .flex()
        .flex_col()
        .gap_2();

    // ---------- 深度思考（折叠态整块隐藏；默认收起，只留单行标题） ----------
    if !folded && !message.thinking.trim().is_empty() {
        let think_key = format!("think:{}", message.id);
        let show_live = streaming && message.text.trim().is_empty();
        let default_expanded = display.thinking_default_expanded(show_live);
        let expanded = store.is_expanded_with_default(session, &think_key, default_expanded);
        let mut header = div()
            .id(SharedString::from(format!("thinking-{}", message.id)))
            .test_support()
            .flex()
            .w_full()
            .items_center()
            .gap_2()
            .px_2()
            .py_0p5()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|style| style.bg(p.bg_surface))
            .child(
                my_gpui_kit::MyIcon::new(if expanded {
                    "ChevronDown"
                } else {
                    "ChevronRight"
                })
                .size(px(12.0))
                .color(p.text_disabled),
            )
            .child(
                my_gpui_kit::MyIcon::new("Cpu")
                    .size(px(14.0))
                    .color(p.text_disabled),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_disabled)
                    .child("深度思考"),
            );
        if let Some(duration) = message.thinking_duration_ms {
            header = header.child(
                div()
                    .text_xs()
                    .text_color(p.text_disabled)
                    .child(format!("思考耗时 {}", format_duration_long(duration))),
            );
        }
        if show_live {
            header = header.child(
                div()
                    .text_xs()
                    .text_color(p.warning_text)
                    .child("深度思考中"),
            );
        }
        header = header.on_click({
            let key = think_key.clone();
            let session = session.to_owned();
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.toggle(&session, &key, default_expanded, cx)
                });
            }
        });
        column = column.child(header);
        if expanded {
            // 外层挂 id/test_support：overflow_y_scrollbar 会重挂 content id。
            column = column.child(
                div()
                    .id(SharedString::from(format!("thinking-body-{}", message.id)))
                    .test_support()
                    .w_full()
                    .child(
                        div()
                            .w_full()
                            .pl_3()
                            .py_2()
                            .border_l_2()
                            .border_color(p.border_subtle)
                            .font_family("Consolas")
                            .text_size(px(font_size))
                            .line_height(px(crate::font_size::session_line_height(
                                font_size,
                            )))
                            .text_color(p.text_tertiary)
                            .whitespace_normal()
                            .max_h(px(280.0))
                            .overflow_y_scrollbar()
                            .child(message.thinking.clone()),
                    ),
            );
        }
    }

    // ---------- 正文（长文按段折叠） ----------
    if !message.text.trim().is_empty() {
        let fold_allowed = !plan_annotatable
            && !plan_anchor
            && !omp_core::plan_detect::is_plan_message(&message.role, &message.text);
        let prose = strip_code_fences(&message.text);
        let long = fold_allowed && prose_is_long(&prose);
        let default_collapsed = long && !is_structured_doc(&prose);
        let fold_key = format!("md:{}", message.id);
        let fold_expanded = if long {
            store.is_expanded_with_default(session, &fold_key, !default_collapsed)
        } else {
            true
        };
        let collapsed_preview = long && !fold_expanded;
        let segment_count = if long {
            markdown_segments(&message.text).len()
        } else {
            0
        };
        let display_text = if collapsed_preview {
            markdown_preview(&message.text)
        } else {
            message.text.clone()
        };
        let md_children: Vec<my_gpui_kit::AnyElement> = if plan_annotatable {
            plan_annotated_segments(message, session, view, workbench, cx)
        } else {
            let (plain, svg_blocks) = crate::svg_chart::split_svg_blocks(&display_text);
            let mut children: Vec<my_gpui_kit::AnyElement> = Vec::new();
            if svg_blocks.is_empty() {
                children.push(
                    crate::transcript_markdown::configure(
                        my_gpui_kit::ext::markdown::Markdown::new(
                            SharedString::from(format!("md-{}", message.id)),
                            SharedString::from(crate::transcript_markdown::linkify_paths(
                                &display_text,
                            )),
                        )
                        .selectable(true),
                        view.clone(),
                        session,
                    )
                    .into_any_element(),
                );
            } else {
                if !plain.trim().is_empty() {
                    children.push(
                        crate::transcript_markdown::configure(
                            my_gpui_kit::ext::markdown::Markdown::new(
                                SharedString::from(format!("md-{}-plain", message.id)),
                                SharedString::from(crate::transcript_markdown::linkify_paths(
                                    &plain,
                                )),
                            )
                            .selectable(true),
                            view.clone(),
                            session,
                        )
                        .into_any_element(),
                    );
                }
                let export_dir = workbench.read(cx).dirs.data_dir().join("exports");
                for (index, block) in svg_blocks.iter().enumerate() {
                    children.push(crate::svg_chart::render_svg_card(
                        block,
                        index,
                        &message.id,
                        &export_dir,
                        cx,
                    ));
                }
            }
            children
        };
        let md = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(font_size))
            .line_height(px(crate::font_size::session_line_height(
                font_size,
            )))
            .children(md_children);
        // 复制按钮悬浮在正文右上角，悬停本消息才显现；无正文的消息不渲染。
        let copy_button = my_gpui_kit::MyIconButton::new(
            SharedString::from(format!("copy-{}", message.id)),
            "CopyDocument",
        )
        .size(px(crate::ui_metrics::icon::BUTTON))
        .color(p.text_tertiary)
        .accessibility_label("复制")
        .tooltip("复制")
        .on_click({
            let text = message.text.clone();
            move |_, cx| {
                my_gpui_kit::services::copy_text(cx, text.clone());
                my_gpui_kit::services::toast(
                    cx,
                    "已复制",
                    my_gpui_kit::ToastOptions {
                        kind: Some(my_gpui_kit::FeedbackKind::Success),
                        ..Default::default()
                    },
                );
            }
        });
        let md_with_copy = div()
            .relative()
            .w_full()
            .child(md)
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .right(px(0.0))
                    .rounded(px(6.0))
                    .bg(p.bg_surface)
                    .opacity(0.0)
                    .group_hover(msg_group.clone(), |style| style.opacity(1.0))
                    .child(copy_button),
            );
        if collapsed_preview {
            column = column.child(
                div()
                    .w_full()
                    .max_h(px(260.0))
                    .overflow_hidden()
                    .child(md_with_copy),
            );
        } else {
            column = column.child(md_with_copy);
        }
        if long {
            let (toggle_id, label, collapse_spacing) = if collapsed_preview {
                (
                    format!("md-expand-{}", message.id),
                    format!("展开全部长内容（共 {segment_count} 段）"),
                    false,
                )
            } else {
                (format!("md-collapse-{}", message.id), "收起长内容".to_string(), true)
            };
            let button = div()
                .id(SharedString::from(toggle_id))
                .test_support()
                .flex()
                .items_center()
                .gap_1()
                .px_1p5()
                .py_0p5()
                .rounded(px(6.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .text_xs()
                .text_color(p.text_tertiary)
                .cursor_pointer()
                .hover(|style| style.text_color(p.accent).bg(p.bg_elevated))
                .child(label)
                .on_click({
                    let key = fold_key.clone();
                    let session = session.to_owned();
                    let view = view.clone();
                    let default = !default_collapsed;
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.toggle(&session, &key, default, cx));
                    }
                });
            column = column.child(if collapse_spacing {
                div().w_full().mt_2().flex().child(button)
            } else {
                div().w_full().flex().child(button)
            });
        }
    }

    if interrupted {
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(p.warning_text)
                .child(
                    my_gpui_kit::MyIcon::new("Warning")
                        .size(px(14.0))
                        .color(p.warning_text),
                )
                .child("回复已中断"),
        );
    } else if message.stop_reason.as_deref() == Some("error") {
        column = column.child(
            div()
                .text_xs()
                .text_color(p.danger_text)
                .child("本轮以错误结束"),
        );
    } else if matches!(
        message.stop_reason.as_deref(),
        Some("length") | Some("max_tokens")
    ) {
        column = column.child(
            div()
                .text_xs()
                .text_color(p.warning_text)
                .child("输出已截断"),
        );
    }

    if !message.images.is_empty() {
        column = column.child(image_strip(
            &message.images,
            &message.id,
            cache,
            view,
            cx,
        ));
    }

    // ---------- 工具卡（相邻读/搜类 ≥2 且非失败收组） ----------
    if !folded && !tools.is_empty() {
        let mut tool_list = div().w_full().flex().flex_col().gap_1();
        for segment in tool_segments(tools) {
            match segment {
                ToolSegment::Single { message: tool } => {
                    let key = format!("tool:{}", tool.id);
                    let expanded = store.is_expanded_with_default(
                        session,
                        &key,
                        display.tool_card_default_expanded(),
                    );
                    let tool_pulse = pulsing;
                    tool_list = tool_list.child(tool_card(
                        &tool,
                        expanded,
                        display.tool_card_default_expanded(),
                        &key,
                        live,
                        tool_pulse,
                        session,
                        view,
                        store,
                        cache,
                        cx,
                    ));
                }
                ToolSegment::Group { key, messages } => {
                    let group_key = format!("group:{key}");
                    let group_open = store.is_expanded_with_default(
                        session,
                        &group_key,
                        display.tool_group_default_open(live),
                    );
                    tool_list = tool_list.child(tool_group_inner(
                        &group_key,
                        &messages,
                        group_open,
                        live,
                        pulsing,
                        session,
                        view,
                        store,
                        font_size,
                        cache,
                        display,
                        cx,
                    ));
                }
            }
        }
        column = column.child(tool_list);
    }

    // ---------- 流式状态 ----------
    if streaming {
        column = column.child(
            div()
                .text_xs()
                .text_color(p.accent)
                .child("生成中…"),
        );
    }

    div()
        .w_full()
        .px_4()
        .py_2()
        .flex()
        .justify_start()
        .child(column)
        .into_any_element()
}

