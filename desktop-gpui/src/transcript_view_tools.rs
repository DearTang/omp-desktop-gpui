use super::*;
use super::tool_args::*;
use super::turn_plan::*;
use super::markdown::*;

// ---------- 工具分类与展示口径（对齐 reference/tauri-4f710ca tool-category.ts / ToolCard.vue） ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolCategory {
    Terminal,
    Edit,
    Read,
    Search,
    Web,
    Agent,
    Media,
    Other,
}

pub fn tool_category_of(name: &str) -> ToolCategory {
    let lowered = name.to_ascii_lowercase();
    if matches!(
        lowered.as_str(),
        "bash"
            | "shell"
            | "terminal"
            | "sh"
            | "zsh"
            | "powershell"
            | "cmd"
            | "run_command"
            | "execute_command"
            | "exec"
    ) {
        return ToolCategory::Terminal;
    }
    // media.* 先于 edit 规则：media.image.edit 含 edit 但不是文件编辑。
    if lowered.starts_with("media.") {
        return ToolCategory::Media;
    }
    // todo 系列先于 edit 规则：todo_write/todowrite 含 write 但不是文件编辑。
    if lowered.starts_with("todo") {
        return ToolCategory::Other;
    }
    if lowered.contains("edit")
        || lowered.contains("write")
        || lowered.contains("patch")
        || lowered.contains("str_replace")
        || lowered.contains("apply")
    {
        return ToolCategory::Edit;
    }
    if matches!(
        lowered.as_str(),
        "read"
            | "read_file"
            | "view"
            | "open_file"
            | "list"
            | "ls"
            | "glob"
            | "directory"
            | "file"
            | "cat"
            | "head"
            | "tail"
    ) {
        return ToolCategory::Read;
    }
    // web 规则必须排在 search 之前：web_search 含 search 但应归 web。
    if lowered.contains("fetch")
        || lowered.contains("web")
        || lowered.contains("http")
        || lowered.contains("request")
        || lowered.contains("url")
        || lowered.contains("browser")
        || lowered.contains("navigate")
        || lowered.contains("curl")
        || lowered.contains("wget")
    {
        return ToolCategory::Web;
    }
    if lowered.contains("search")
        || lowered.contains("grep")
        || lowered.contains("find")
        || lowered.contains("query")
        || lowered.contains("ripgrep")
        || lowered.contains("fuzzy")
    {
        return ToolCategory::Search;
    }
    if matches!(
        lowered.as_str(),
        "task" | "agent" | "subagent" | "dispatch" | "spawn"
    ) {
        return ToolCategory::Agent;
    }
    ToolCategory::Other
}

impl ToolCategory {
    pub(super) fn icon(self) -> &'static str {
        match self {
            ToolCategory::Terminal => "Terminal",
            ToolCategory::Edit => "EditPen",
            ToolCategory::Read => "Document",
            ToolCategory::Search => "Search",
            ToolCategory::Web => "Compass",
            ToolCategory::Agent => "Robot",
            ToolCategory::Media => "Picture",
            ToolCategory::Other => "Tools",
        }
    }

    pub(super) fn verbs(self) -> (&'static str, &'static str) {
        match self {
            ToolCategory::Terminal => ("正在执行", "已执行"),
            ToolCategory::Edit => ("正在写入", "已写入"),
            ToolCategory::Read => ("正在读取", "已读取"),
            ToolCategory::Search => ("正在搜索", "已搜索"),
            ToolCategory::Web => ("正在请求", "已请求"),
            ToolCategory::Agent => ("运行中", "已完成"),
            ToolCategory::Media => ("正在生成", "已生成"),
            ToolCategory::Other => ("执行中", "已执行"),
        }
    }

    pub(super) fn headline_keys(self) -> &'static [&'static str] {
        match self {
            ToolCategory::Terminal => &["command", "cmd", "script"],
            ToolCategory::Edit => &["file_path", "filePath", "path", "filename", "file"],
            ToolCategory::Read => &["file_path", "filePath", "path", "pattern", "glob", "url"],
            ToolCategory::Search => &["query", "pattern", "q", "search", "path", "glob"],
            ToolCategory::Web => &["url", "uri", "link", "query", "prompt"],
            ToolCategory::Agent => &["description", "prompt", "subagent_type", "agent_type", "task"],
            ToolCategory::Media => &["prompt", "path", "file_path", "text"],
            ToolCategory::Other => &[],
        }
    }

    pub(super) fn is_material(self) -> bool {
        matches!(
            self,
            ToolCategory::Read | ToolCategory::Search | ToolCategory::Web
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ToolStatus {
    Running,
    Success,
    Error,
    Unknown,
}

pub(super) fn tool_status_of(message: &TranscriptMessage) -> ToolStatus {
    if message.is_error || message.tool_status.as_deref() == Some("error") {
        return ToolStatus::Error;
    }
    // 自动转后台的命令先记 success，结果到达才清 background_job；未清前仍算运行中。
    if message.background_job {
        return ToolStatus::Running;
    }
    match message.tool_status.as_deref() {
        Some("running") => ToolStatus::Running,
        Some("success" | "done") => ToolStatus::Success,
        _ => ToolStatus::Unknown,
    }
}

pub(super) enum ToolSegment {
    Single { message: TranscriptMessage },
    Group { key: String, messages: Vec<TranscriptMessage> },
}

pub(super) fn tool_segments(tools: &[TranscriptMessage]) -> Vec<ToolSegment> {
    let mut segments = Vec::new();
    let mut run: Vec<TranscriptMessage> = Vec::new();
    pub(super) fn flush(run: &mut Vec<TranscriptMessage>, segments: &mut Vec<ToolSegment>) {
        if run.len() >= 2 {
            let key = run[0].id.clone();
            segments.push(ToolSegment::Group {
                key,
                messages: std::mem::take(run),
            });
        } else {
            for message in run.drain(..) {
                segments.push(ToolSegment::Single { message });
            }
        }
    }
    for tool in tools {
        let category = tool_category_of(tool.tool_name.as_deref().unwrap_or_default());
        let groupable = matches!(category, ToolCategory::Read | ToolCategory::Search)
            && tool_status_of(tool) != ToolStatus::Error;
        if groupable {
            run.push(tool.clone());
        } else {
            flush(&mut run, &mut segments);
            segments.push(ToolSegment::Single {
                message: tool.clone(),
            });
        }
    }
    flush(&mut run, &mut segments);
    segments
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tool_group_row(
    row_key: &str,
    group_key: &str,
    messages: &[TranscriptMessage],
    live: bool,
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    store: &TranscriptStore,
    font_size: f32,
    cache: &ImageCache,
    display: ProcessDisplay,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let default_open = display.tool_group_default_open(live);
    let group_open = store.is_expanded_with_default(session, group_key, default_open);
    div()
        .w_full()
        .px_4()
        .py_1()
        .flex()
        .flex_col()
        .child(tool_group_inner(
            group_key,
            messages,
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
        ))
        .id(SharedString::from(format!("tool-group-{row_key}")))
        .test_support()
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tool_group_inner(
    group_key: &str,
    messages: &[TranscriptMessage],
    group_open: bool,
    live: bool,
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    store: &TranscriptStore,
    font_size: f32,
    cache: &ImageCache,
    display: ProcessDisplay,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let tools: Vec<&TranscriptMessage> = messages
        .iter()
        .filter(|message| message.tool_name.is_some())
        .collect();
    // omp 的工具消息也是 role=assistant（tool_name 非空），不能当纯思考步骤。
    let steps: Vec<&TranscriptMessage> = messages
        .iter()
        .filter(|message| message.role == "assistant" && message.tool_name.is_none())
        .collect();
    let read_search_only = !tools.is_empty()
        && steps.is_empty()
        && tools.iter().all(|tool| {
            matches!(
                tool_category_of(tool.tool_name.as_deref().unwrap_or_default()),
                ToolCategory::Read | ToolCategory::Search
            )
        });
    let mut reads = 0usize;
    let mut searches = 0usize;
    let mut running = 0usize;
    for tool in &tools {
        match tool_category_of(tool.tool_name.as_deref().unwrap_or_default()) {
            ToolCategory::Read => reads += 1,
            ToolCategory::Search => searches += 1,
            _ => {}
        }
        if tool_status_of(tool) == ToolStatus::Running {
            running += 1;
        }
    }
    let thinking_live = steps.iter().any(|step| step.streaming);
    let think_count = steps
        .iter()
        .filter(|step| !step.thinking.trim().is_empty())
        .count();
    let mut label = div().flex().items_center().gap_1().text_xs().text_color(p.text_secondary);
    if read_search_only {
        if reads > 0 {
            label = label.child(format!("读取 {reads} 个文件"));
        }
        if reads > 0 && searches > 0 {
            label = label.child(div().text_color(p.text_disabled).child("·"));
        }
        if searches > 0 {
            label = label.child(format!("搜索 {searches} 次"));
        }
    } else if !tools.is_empty() {
        label = label.child(format!("执行工具 {} 次", tools.len()));
    } else if thinking_live {
        label = label.child("深度思考中");
    } else if think_count > 0 {
        label = label.child(format!("深度思考 {think_count} 次"));
    } else {
        label = label.child("深度思考");
    }
    if running > 0 {
        label = label.child(
            div()
                .ml_1()
                .text_color(p.warning_text)
                .child(format!("{running} 个进行中")),
        );
    }
    let preview_names = group_preview_names(&tools);
    let mut header = div()
        .id(SharedString::from(format!("tool-group-header-{group_key}")))
        .flex()
        .items_center()
        .gap_2()
        .self_start()
        .max_w_full()
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(|style| style.bg(p.bg_elevated))
        .child(
            my_gpui_kit::MyIcon::new(if group_open { "ChevronDown" } else { "ChevronRight" })
                .size(px(12.0))
                .color(if group_open {
                    p.text_tertiary
                } else {
                    p.text_disabled
                }),
        )
        .child(
            my_gpui_kit::MyIcon::new(if read_search_only {
                "FolderOpened"
            } else {
                "Tools"
            })
            .size(px(14.0))
            .color(p.text_tertiary),
        )
        .child(label);
    if !preview_names.is_empty() {
        header = header.child(
            div()
                .min_w_0()
                .truncate()
                .font_family("Consolas")
                .text_xs()
                .text_color(p.text_tertiary)
                .child(preview_names),
        );
    }
    header = header.on_click({
        let key = group_key.to_owned();
        let session = session.to_owned();
        let view = view.clone();
        let default_open = display.tool_group_default_open(live);
        move |_, _, cx| {
            view.update(cx, |this, cx| {
                this.toggle(&session, &key, default_open, cx)
            });
        }
    });
    let mut group = div().w_full().flex().flex_col().gap_1().child(header);
    if group_open {
        for message in messages {
            if message.role == "assistant" && message.tool_name.is_none() {
                if let Some(row) =
                    step_thinking_row(message, session, view, store, font_size, display, cx)
                {
                    group = group.child(row);
                }
                continue;
            }
            let key = format!("tool:{}", message.id);
            let expanded = store.is_expanded_with_default(
                session,
                &key,
                display.tool_card_default_expanded(),
            );
            group = group.child(tool_card(
                message,
                expanded,
                display.tool_card_default_expanded(),
                &key,
                live,
                pulsing,
                session,
                view,
                store,
                cache,
                cx,
            ));
        }
    }
    group.into_any_element()
}

/// 步骤组里的无正文助手消息：思考只留一行「深度思考」，点开才显示全文。
pub(super) fn step_thinking_row(
    message: &TranscriptMessage,
    session: &str,
    view: &Entity<TranscriptView>,
    store: &TranscriptStore,
    font_size: f32,
    display: ProcessDisplay,
    cx: &mut App,
) -> Option<my_gpui_kit::AnyElement> {
    let p = my_gpui_kit::palette(cx);
    let mut column = div().w_full().flex().flex_col().gap_1();
    let mut rendered = false;
    if !message.thinking.trim().is_empty() {
        rendered = true;
        let think_key = format!("think:{}", message.id);
        let default_expanded = display.thinking_default_expanded(message.streaming);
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
        if message.streaming {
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
            // 外层挂 id/test_support：overflow_y_scrollbar 会把元素重新挂到自己的 content id 下，
            // 直接写在滚动元素上会让测试查询找不到该 id。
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
    } else if message.streaming {
        rendered = true;
        column = column.child(
            div()
                .px_2()
                .py_0p5()
                .text_xs()
                .text_color(p.text_disabled)
                .child("深度思考中"),
        );
    }
    if message.interrupted {
        rendered = true;
        column = column.child(
            div()
                .text_xs()
                .text_color(p.warning_text)
                .child("回复已中断"),
        );
    } else if message.stop_reason.as_deref() == Some("error") {
        rendered = true;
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
        rendered = true;
        column = column.child(
            div()
                .text_xs()
                .text_color(p.warning_text)
                .child("输出已截断"),
        );
    }
    rendered.then(|| column.into_any_element())
}

pub(super) fn group_preview_names(messages: &[&TranscriptMessage]) -> String {
    const PREVIEW_KEYS: [&str; 5] = ["path", "file", "glob", "pattern", "query"];
    const BASENAME_KEYS: [&str; 3] = ["path", "file", "glob"];
    let mut names = Vec::new();
    for tool in messages {
        let Some(record) = tool.tool_args.as_ref().and_then(tool_args_object) else {
            continue;
        };
        for key in PREVIEW_KEYS {
            let Some(value) = record.get(key).and_then(serde_json::Value::as_str) else {
                continue;
            };
            if value.trim().is_empty() {
                continue;
            }
            if BASENAME_KEYS.contains(&key) {
                names.push(basename(value));
            } else {
                names.push(value.to_owned());
            }
            break;
        }
        if names.len() >= 2 {
            break;
        }
    }
    names.join("、")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tool_card(
    message: &TranscriptMessage,
    expanded: bool,
    default_expanded: bool,
    toggle_key: &str,
    live: bool,
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    store: &TranscriptStore,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let name = message.tool_name.as_deref().unwrap_or("工具");
    let category = tool_category_of(name);
    let status = tool_status_of(message);
    let (running_verb, done_verb) = category.verbs();
    let state_label = match status {
        ToolStatus::Error => "失败",
        ToolStatus::Running => running_verb,
        ToolStatus::Success => done_verb,
        ToolStatus::Unknown => "未知",
    };
    let status_color = match status {
        ToolStatus::Error => p.danger_text,
        ToolStatus::Running => p.accent,
        ToolStatus::Success => p.success_text,
        ToolStatus::Unknown => p.text_tertiary,
    };
    let ask_pairs = ask_pairs(message);
    let headline = tool_headline(message, category, ask_pairs.as_deref());
    let elapsed = tool_elapsed(message, live, now_ms());
    let added = added_lines(message, category, status);

    let mut header = div()
        .id(SharedString::from(format!("tool-header-{}", message.id)))
        .test_support()
        .flex()
        .w_full()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(|style| style.bg(p.bg_elevated))
        .child(
            my_gpui_kit::MyIcon::new(if expanded {
                "ChevronDown"
            } else {
                "ChevronRight"
            })
            .size(px(12.0))
            .color(if expanded {
                p.text_tertiary
            } else {
                p.text_disabled
            }),
        )
        .child(
            my_gpui_kit::MyIcon::new(category.icon())
                .size(px(14.0))
                .color(p.text_tertiary),
        );
    let mut label = div()
        .flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(status_color);
    if status == ToolStatus::Running {
        label = label.child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .rounded(px(999.0))
                .bg(status_color),
        );
    }
    label = label.child(state_label);
    header = header.child(label);
    if let Some(elapsed) = elapsed {
        header = header.child(
            div()
                .flex_shrink_0()
                .font_family("Consolas")
                .text_xs()
                .text_color(status_color)
                .child(elapsed),
        );
    }
    if let Some(truncation) = &message.truncation {
        let tip = truncation_summary(truncation);
        header = header.child(
            my_gpui_kit::MyTooltip::new(
                SharedString::from(format!("tool-truncation-tip-{}", message.id)),
                tip,
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "tool-truncation-{}",
                        message.id
                    )))
                    .test_support()
                    .flex_shrink_0()
                    .px_1()
                    .rounded(px(4.0))
                    .bg(p.warning_subtle)
                    .text_xs()
                    .text_color(p.warning_text)
                    .child("已截断"),
            ),
        );
    }
    header = header.child(
        div()
            .min_w_0()
            .flex_1()
            .truncate()
            .font_family("Consolas")
            .text_xs()
            .text_color(if status == ToolStatus::Error {
                status_color
            } else {
                p.text_tertiary
            })
            .child(headline),
    );
    if let Some(added) = added {
        header = header.child(
            div()
                .flex_shrink_0()
                .font_family("Consolas")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.success_text)
                .child(format!("+{added}")),
        );
    }
    header = header.on_click({
        let key = toggle_key.to_owned();
        let session = session.to_owned();
        let view = view.clone();
        move |_, _, cx| {
            view.update(cx, |this, cx| {
                this.toggle(&session, &key, default_expanded, cx)
            });
        }
    });

    let mut card = div()
        .id(SharedString::from(format!("tool-card-{}", message.id)))
        .test_support()
        .w_full()
        .rounded(px(8.0))
        .bg(if pulsing { p.bg_elevated } else { p.bg_surface })
        .flex()
        .flex_col()
        .child(header);

    if expanded {
        let mut body = div()
            .ml(px(22.0))
            .mr(px(2.0))
            .mt(px(2.0))
            .mb_2()
            .p_2()
            .min_w_0()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .flex()
            .flex_col()
            .gap_2();
        if let Some(pairs) = ask_pairs.as_deref().filter(|pairs| !pairs.is_empty()) {
            let mut qa = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface);
            for pair in pairs {
                let empty = pair.answer.trim().is_empty();
                let mut answer = div()
                    .mt_1()
                    .pl_2()
                    .py_1()
                    .pr_2()
                    .border_l_2()
                    .border_color(if empty { p.text_disabled } else { p.accent })
                    .rounded_r(px(6.0))
                    .text_size(px(14.0))
                    .text_color(if empty { p.text_tertiary } else { p.text_primary });
                if !empty {
                    answer = answer.bg(p.accent_subtle);
                }
                qa = qa
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(p.text_secondary)
                            .whitespace_normal()
                            .child(pair.question.clone()),
                    )
                    .child(answer.child(if empty {
                        "（未作答）".to_string()
                    } else {
                        pair.answer.clone()
                    }));
            }
            body = body.child(qa);
        } else {
            let mut has_content = false;
            if let Some(args) = message.tool_args.as_ref() {
                has_content = true;
                body = body
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("参数"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tool-args-{}", message.id)))
                            .w_full()
                            .p_2()
                            .rounded(px(6.0))
                            .bg(p.bg_base)
                            .font_family("Consolas")
                            .text_xs()
                            .text_color(p.text_primary)
                            .whitespace_normal()
                            .max_h(px(320.0))
                            .overflow_y_scrollbar()
                            .child(tool_args_text(args)),
                    );
            }
            if !message.tool_result.is_empty() {
                has_content = true;
                let lines = message.tool_result.lines().count().max(1);
                let bytes = message.tool_result.len();
                let material = category.is_material();
                let is_long = lines > 24 || bytes > 4000;
                let collapsible = material || is_long;
                let default_out_expanded = !material && !is_long;
                let out_key = format!("tool-out:{}", message.id);
                let out_expanded = if collapsible {
                    store.is_expanded_with_default(session, &out_key, default_out_expanded)
                } else {
                    true
                };
                let mut label_row = div()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("原始输出"),
                    );
                if collapsible {
                    label_row = label_row.child(div().flex_1()).child(
                        div()
                            .id(SharedString::from(format!(
                                "tool-output-toggle-{}",
                                message.id
                            )))
                            .test_support()
                            .text_xs()
                            .text_color(p.accent)
                            .cursor_pointer()
                            .child(if out_expanded {
                                "收起".to_string()
                            } else {
                                format!("展开全文（{lines} 行）")
                            })
                            .on_click({
                                let key = out_key.clone();
                                let session = session.to_owned();
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.toggle(
                                            &session,
                                            &key,
                                            default_out_expanded,
                                            cx,
                                        )
                                    });
                                }
                            }),
                    );
                }
                body = body.child(label_row);
                if out_expanded {
                    // 外层挂 id/test_support：overflow_y_scrollbar 会重挂 content id。
                    body = body.child(
                        div()
                            .id(SharedString::from(format!("tool-output-{}", message.id)))
                            .test_support()
                            .w_full()
                            .child(
                                div()
                                    .w_full()
                                    .p_2()
                                    .rounded(px(6.0))
                                    .bg(p.bg_base)
                                    .font_family("Consolas")
                                    .text_xs()
                                    .text_color(p.text_primary)
                                    .whitespace_normal()
                                    .max_h(px(if material || is_long { 320.0 } else { 480.0 }))
                                    .overflow_y_scrollbar()
                                    .child(message.tool_result.clone()),
                            ),
                    );
                    let copy_output = message.tool_result.clone();
                    body = body.child(
                        my_gpui_kit::MyButton::new(SharedString::from(format!(
                            "tool-output-copy-{}",
                            message.id
                        )))
                        .label("复制输出")
                        .ghost()
                        .small()
                        .on_click(move |_, cx| {
                            my_gpui_kit::services::copy_text(cx, copy_output.clone());
                            my_gpui_kit::services::toast(
                                cx,
                                "已复制输出",
                                my_gpui_kit::ToastOptions {
                                    kind: Some(my_gpui_kit::FeedbackKind::Success),
                                    ..Default::default()
                                },
                            );
                        }),
                    );
                }
            } else if status == ToolStatus::Running {
                has_content = true;
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("正在等待输出…"),
                );
            }
            if let Some(file_output) = &message.file_output {
                has_content = true;
                body = body.child(render_file_output_card(file_output, message, &p, cx));
            }
            if !message.images.is_empty() {
                has_content = true;
                body = body
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!("结果图片（{} 张）", message.images.len())),
                    )
                    .child(image_strip(&message.images, &message.id, cache, view, cx));
            }
            if let Some(details) = &message.browser_details {
                let url = details
                    .get("url")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|url| !url.is_empty());
                let shots: Vec<String> = details
                    .get("screenshots")
                    .and_then(serde_json::Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| {
                                item.get("dest")
                                    .and_then(serde_json::Value::as_str)
                                    .or_else(|| item.as_str())
                            })
                            .map(str::trim)
                            .filter(|dest| !dest.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                if url.is_some() || !shots.is_empty() {
                    has_content = true;
                    body = body.child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("浏览器"),
                    );
                    if let Some(url) = url {
                        let open_url = url.to_owned();
                        body = body.child(
                            div()
                                .flex()
                                .w_full()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "tool-browser-url-{}",
                                            message.id
                                        )))
                                        .test_support()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .font_family("Consolas")
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(open_url.clone()),
                                )
                                .child(
                                    my_gpui_kit::MyButton::new(SharedString::from(format!(
                                        "tool-browser-open-{}",
                                        message.id
                                    )))
                                    .label("在浏览器打开")
                                    .ghost()
                                    .small()
                                    .on_click(move |_, cx| {
                                        if let Err(error) =
                                            omp_core::external_open::open_url(&open_url)
                                        {
                                            my_gpui_kit::services::toast_error(cx, error);
                                        }
                                    }),
                                ),
                        );
                    }
                    if !shots.is_empty() {
                        body = body.child(image_strip(
                            &shots,
                            &format!("browser-{}", message.id),
                            cache,
                            view,
                            cx,
                        ));
                    }
                }
            }
            if !has_content {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("这次调用没有留下参数或输出"),
                );
            }
        }
        card = card.child(body);
    }
    card.into_any_element()
}

pub(super) fn render_file_output_card(
    output: &ToolFileOutput,
    message: &TranscriptMessage,
    p: &my_gpui_kit::Palette,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let mut card = div()
        .id(SharedString::from(format!("tool-file-output-{}", message.id)))
        .test_support()
        .w_full()
        .p_2()
        .rounded(px(6.0))
        .border_1()
        .flex()
        .flex_col()
        .gap_1();
    match output {
        ToolFileOutput::Saved { path, lines, bytes } => {
            let meta = match (lines, bytes) {
                (Some(lines), Some(bytes)) => format!("{lines} 行 · {bytes} 字节"),
                (Some(lines), None) => format!("{lines} 行"),
                (None, Some(bytes)) => format!("{bytes} 字节"),
                (None, None) => String::new(),
            };
            let copy_path = path.clone();
            let reveal_path = path.clone();
            card = card
                .border_color(p.success)
                .bg(p.success_subtle)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.success_text)
                        .child("输出已落盘"),
                )
                .child(
                    div()
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(p.text_secondary)
                        .whitespace_normal()
                        .child(path.clone()),
                )
                .child(if meta.is_empty() {
                    div().text_xs().text_color(p.text_tertiary)
                } else {
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(meta)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            my_gpui_kit::MyButton::new(SharedString::from(format!(
                                "tool-file-output-copy-{}",
                                message.id
                            )))
                            .label("复制路径")
                            .ghost()
                            .small()
                            .on_click(move |_, cx| {
                                my_gpui_kit::services::copy_text(cx, copy_path.clone());
                                my_gpui_kit::services::toast(
                                    cx,
                                    "已复制路径",
                                    my_gpui_kit::ToastOptions {
                                        kind: Some(my_gpui_kit::FeedbackKind::Success),
                                        ..Default::default()
                                    },
                                );
                            }),
                        )
                        .child(
                            my_gpui_kit::MyButton::new(SharedString::from(format!(
                                "tool-file-output-reveal-{}",
                                message.id
                            )))
                            .label("打开文件夹")
                            .ghost()
                            .small()
                            .on_click(move |_, _cx| {
                                let _ = omp_core::external_open::reveal_in_file_manager(
                                    std::path::Path::new(&reveal_path),
                                );
                            }),
                        ),
                )
        }
        ToolFileOutput::Failed { reason } => {
            card = card
                .border_color(p.warning)
                .bg(p.warning_subtle)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.warning_text)
                        .child("输出落盘失败"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .whitespace_normal()
                        .child(if reason.trim().is_empty() {
                            "未提供失败原因".to_string()
                        } else {
                            reason.clone()
                        }),
                );
        }
    }
    card.into_any_element()
}

pub(super) fn tool_elapsed(message: &TranscriptMessage, live: bool, now: i64) -> Option<String> {
    let started = message
        .started_at
        .filter(|value| *value > 0)
        .unwrap_or(message.created_at);
    if tool_status_of(message) == ToolStatus::Running && live && started > 0 {
        return Some(format_ms((now - started).max(0)));
    }
    if let Some(duration) = message.duration_ms {
        return Some(format_ms(duration));
    }
    if let Some(ended) = message.ended_at.filter(|ended| started > 0 && *ended > started) {
        return Some(format_ms(ended - started));
    }
    None
}

/// 解析 core-frames 的截断描述为可读 tooltip 文案。
pub fn truncation_summary(truncation: &ToolTruncation) -> String {
    let mut parts = Vec::new();
    if let Some(lines) = truncation.elided_lines {
        if lines > 0 {
            parts.push(format!("省略 {lines} 行"));
        }
    }
    if let Some(bytes) = truncation.elided_bytes {
        if bytes > 0 {
            parts.push(format!("省略 {bytes} 字节"));
        }
    }
    if let (Some(total), Some(output)) = (truncation.total_lines, truncation.output_lines) {
        if output < total {
            parts.push(format!("原 {total} 行，仅输出 {output} 行"));
        }
    }
    if let Some(by) = truncation.truncated_by.as_deref() {
        let label = match by {
            "lines" => "按行截断",
            "bytes" => "按字节截断",
            "chars" => "按字符截断",
            "middle" => "中间省略",
            other => other,
        };
        parts.push(label.to_string());
    }
    if let Some(columns) = truncation.column_truncated_lines {
        if columns > 0 {
            let max = truncation
                .column_max
                .map(|value| format!("（上限 {value} 列）"))
                .unwrap_or_default();
            parts.push(format!("{columns} 行超宽被裁{max}"));
        }
    }
    if let Some(minimized) = &truncation.minimized {
        let before = minimized
            .input_bytes
            .map(|value| value.to_string())
            .unwrap_or_else(|| "?".to_string());
        let after = minimized
            .output_bytes
            .map(|value| value.to_string())
            .unwrap_or_else(|| "?".to_string());
        let filter = minimized
            .filter
            .as_deref()
            .map(|filter| format!("（{filter}）"))
            .unwrap_or_default();
        parts.push(format!("最小化过滤{filter} {before} → {after} 字节"));
    }
    if parts.is_empty() {
        "输出已被截断".to_string()
    } else {
        parts.join("；")
    }
}

pub(super) fn format_ms(ms: i64) -> String {
    let ms = ms.max(0);
    let total_seconds = ((ms as f64) / 1000.0).round() as i64;
    if total_seconds < 60 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!(
            "{}m{:02}s",
            total_seconds / 60,
            total_seconds % 60
        )
    }
}

