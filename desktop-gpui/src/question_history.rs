//! 历史问题面板：从 `get_tree` 里抽出用户提问，支持跳转、复制、开新分支。
//!
//! `get_tree` 拿不到时回落到当前消息流里的用户消息，并在界面角落注明。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use serde_json::Value;
use my_gpui_kit::TestSupportExt as _;

use crate::workbench::{strip_mode_directives, UiEvent, Workbench};

/// 一条历史提问。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestionEntry {
    /// 对应的消息 id；树里拿不到时为空。
    pub message_id: String,
    pub text: String,
    pub created_at: i64,
    pub branch: String,
}

pub struct QuestionHistoryDialog {
    workbench: Entity<Workbench>,
    entries: Vec<QuestionEntry>,
    loaded: bool,
    loaded_file: Option<String>,
    load_generation: u64,
    loading: bool,
    fell_back: bool,
    error: Option<String>,
    _sub: Subscription,
}

impl QuestionHistoryDialog {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this, _, event: &UiEvent, cx| match event {
            UiEvent::OpenQuestionHistory => {
                this.loaded = false;
                this.loaded_file = None;
                this.load_generation = this.load_generation.wrapping_add(1);
                this.loading = false;
                this.fell_back = false;
                this.error = None;
                cx.notify();
            }
            _ => {}
        });
        Self {
            workbench,
            entries: Vec::new(),
            loaded: false,
            loaded_file: None,
            load_generation: 0,
            loading: false,
            fell_back: false,
            error: None,
            _sub: sub,
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let file = self
            .workbench
            .read(cx)
            .active_session()
            .map(|session| session.file.clone())
            .filter(|file| !file.trim().is_empty());
        if self.loaded && self.loaded_file == file {
            return;
        }
        self.loaded = true;
        self.loaded_file = file.clone();
        self.load_generation = self.load_generation.wrapping_add(1);
        let generation = self.load_generation;
        // 先拿当前消息流兜底（只有尾巴一页，长会话可能没有用户消息）。
        self.entries = fallback_from_transcript(cx, &self.workbench);
        let Some(file) = file else {
            self.loading = false;
            self.fell_back = true;
            return;
        };
        self.loading = true;
        // 优先走 RPC `get_tree`（结果写回 workbench.question_tree，render 优先使用）；失败再用本地文件。
        self.workbench.update(cx, |wb, cx| wb.request_question_tree(cx));
        cx.spawn(async move |this, cx| {
            let result = crate::workbench::blocking_task(cx, move || {
                omp_core::catalog::user_questions(&file, 2000)
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            let _ = this.update(cx, |dialog, cx| {
                if dialog.load_generation != generation {
                    return;
                }
                dialog.loading = false;
                match result {
                    Ok(questions) if !questions.is_empty() => {
                        dialog.entries = questions
                            .into_iter()
                            .map(|question| QuestionEntry {
                                message_id: question.id,
                                text: strip_mode_directives(&question.text).to_owned(),
                                created_at: question.created_at,
                                branch: String::new(),
                            })
                            .collect();
                        dialog.fell_back = false;
                        dialog.error = None;
                    }
                    Ok(_) => {
                        dialog.fell_back = true;
                    }
                    Err(error) => {
                        dialog.error = Some(format!(
                            "历史未完整加载，对话可能不连续：{error}"
                        ));
                        dialog.fell_back = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for QuestionHistoryDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.workbench.read(cx).history_open;
        if open {
            self.load(cx);
        }
        let p = my_gpui_kit::palette(cx);
        let workbench = self.workbench.clone();
        let view = cx.entity();
        // 会话树 RPC 优先（get_tree）：拿到就用它解析，失败/旧版本回退本地文件解析。
        let tree_entries = self
            .workbench
            .read(cx)
            .question_tree
            .as_ref()
            .map(parse_tree)
            .filter(|entries| !entries.is_empty());
        let from_tree = tree_entries.is_some();
        let entries = tree_entries.unwrap_or_else(|| self.entries.clone());
        let latest_entry_id = entries
            .last()
            .map(|entry| (entry.message_id.clone(), entry.created_at, entry.text.clone()));
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_1()
            .w_full()
            .min_w_0()
            .max_h(px(520.0));
        if let Some(error) = self.error.clone() {
            body = body.child(
                my_gpui_kit::MyAlert::new("history-error", error)
                    .tone(my_gpui_kit::MyTone::Warning),
            );
        }
        if self.loading {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .id("history-loading")
                    .test_support()
                    .child(format!(
                        "正在加载历史 {}…",
                        self.entries.len()
                    )),
            );
        }
        let jump_disabled = self.loading || self.fell_back;
        if self.fell_back {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .id("history-fell-back")
                    .test_support()
                    .child("历史未完整加载，对话可能不连续"),
            );
        }
        if entries.is_empty() && !self.loading {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("还没有历史提问。"),
            );
        }
        for entry in entries.clone() {
            let view_jump = view.clone();
            let view_branch = view.clone();
            let view_idle = view.clone();
            let view_recall = view.clone();
            let text = entry.text.clone();
            let created_at = entry.created_at;
            let branch_text = entry.text.clone();
            let is_latest = latest_entry_id.as_ref().is_some_and(|(id, at, body)| {
                id == &entry.message_id && *at == entry.created_at && body == &entry.text
            });
            // get_tree 条目的 message_id 即 tree entry id（可作 fork / navigate_tree 的 entryId）；本地解析无此语义。
            let fork_entry =
                (from_tree && !entry.message_id.is_empty()).then(|| entry.message_id.clone());
            let icon_size = px(crate::ui_metrics::icon::BUTTON);
            let jump_button = my_gpui_kit::MyIconButton::new(
                SharedString::from(format!("history-jump-{}", entry.message_id)),
                "Location",
            )
            .size(icon_size)
            .color(p.text_secondary)
            .disabled(jump_disabled)
            .label("跳转到该问题")
            .on_click(move |_, cx| {
                // 会话运行中：完整历史可能仍在增长，按 Tauri 口径提示稍后重试。
                let wb = view_jump.read(cx).workbench.read(cx);
                let busy = wb
                    .active_id
                    .as_ref()
                    .and_then(|id| wb.running.get(id))
                    .copied()
                    .unwrap_or(false);
                if busy {
                    my_gpui_kit::services::toast_info(
                        cx,
                        "会话正在运行中，暂无法加载完整历史；本轮结束后再点重试",
                    );
                    return;
                }
                view_jump.update(cx, |this, cx| {
                    this.workbench.update(cx, |wb, cx| {
                        jump_to_question(wb, created_at, cx);
                        cx.notify();
                    });
                });
            });
            let copy_button = my_gpui_kit::MyIconButton::new(
                SharedString::from(format!(
                    "history-copy-{}-{}",
                    entry.message_id, entry.created_at
                )),
                "CopyDocument",
            )
            .size(icon_size)
            .color(p.text_secondary)
            .label("复制")
            .on_click(move |_, cx| {
                my_gpui_kit::services::copy_text(cx, text.clone());
                my_gpui_kit::services::toast_success(cx, "已复制");
            });
            let idle_button = is_latest.then(|| {
                my_gpui_kit::MyIconButton::new(
                    SharedString::from(format!(
                        "history-idle-{}-{}",
                        entry.message_id, entry.created_at
                    )),
                    "AlarmClock",
                )
                .size(icon_size)
                .color(p.text_secondary)
                .label("撤回并添加闲时")
                .on_click({
                    let workbench = workbench.clone();
                    let text = entry.text.clone();
                    move |_, cx| {
                        workbench.update(cx, |wb, cx| {
                            wb.request_save_idle_with_recall(text.clone(), true, cx);
                        });
                        view_idle.update(cx, |_, cx| cx.notify());
                    }
                })
            });
            let recall_button = (is_latest && fork_entry.is_some()).then(|| {
                let entry_id = fork_entry.clone().unwrap_or_default();
                my_gpui_kit::MyIconButton::new(
                    SharedString::from(format!(
                        "history-recall-{}-{}",
                        entry.message_id, entry.created_at
                    )),
                    "RefreshLeft",
                )
                .size(icon_size)
                .color(p.text_secondary)
                .label("撤回")
                .tooltip("撤回该问题并回填输入栏")
                .on_click(move |_, cx| {
                    let wb = view_recall.read(cx).workbench.read(cx);
                    let busy = wb
                        .active_id
                        .as_ref()
                        .is_some_and(|id| wb.is_session_busy(id));
                    if busy {
                        my_gpui_kit::services::toast_warning(cx, "等待当前回合结束后再撤回");
                        return;
                    }
                    view_recall.update(cx, |this, cx| {
                        this.workbench.update(cx, |wb, cx| {
                            wb.history_open = false;
                            wb.navigate_tree_from_entry(&entry_id, "app-ui-recall", cx);
                        });
                        cx.notify();
                    });
                })
            });
            let branch_button = my_gpui_kit::MyIconButton::new(
                SharedString::from(format!(
                    "history-branch-{}-{}",
                    entry.message_id, entry.created_at
                )),
                "Share",
            )
            .size(icon_size)
            .color(p.text_secondary)
            .label("从此问题开新分支")
            .on_click(move |_, cx| {
                // 同文件切分支（navigate_tree，老 omp 自动回退 fork）；无 entryId 时退回新建草稿。
                if let Some(entry_id) = fork_entry.clone() {
                    view_branch.update(cx, |this, cx| {
                        this.workbench.update(cx, |wb, cx| {
                            wb.history_open = false;
                            wb.navigate_tree_from_entry(&entry_id, "app-ui-navigate", cx);
                        });
                        cx.notify();
                    });
                    return;
                }
                let text = branch_text.clone();
                view_branch.update(cx, |this, cx| {
                    let cwd = this
                        .workbench
                        .read(cx)
                        .active_cwd
                        .clone()
                        .or_else(|| {
                            this.workbench
                                .read(cx)
                                .active_session()
                                .map(|session| session.cwd.clone())
                        });
                    this.workbench.update(cx, |wb, cx| {
                        wb.history_open = false;
                        wb.show_welcome(cwd, cx);
                        wb.set_draft(text, cx);
                    });
                });
            });
            body = body.child(
                div()
                    .id(SharedString::from(format!(
                        "history-entry-{}-{}",
                        entry.message_id, entry.created_at
                    )))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_surface)
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .w_full()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child(relative_time(entry.created_at)),
                            )
                            .when(!entry.branch.is_empty(), |this| {
                                this.child(
                                    div()
                                        .px_1()
                                        .rounded(px(4.0))
                                        .bg(p.bg_elevated)
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(entry.branch.clone()),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_0p5()
                                    .child(jump_button)
                                    .child(copy_button)
                                    .children(recall_button)
                                    .children(idle_button)
                                    .child(branch_button),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .line_height(px(20.0))
                            .text_color(p.text_primary)
                            .whitespace_normal()
                            .child(truncate(&entry.text, 160)),
                    ),
            );
        }
        my_gpui_kit::MyDialog::new("history-dialog", "历史问题")
            .size(my_gpui_kit::DialogSize::Lg)
            .hide_footer(true)
            .open(open)
            .on_close({
                let workbench = workbench.clone();
                move |_, cx| {
                    workbench.update(cx, |wb, cx| {
                        wb.history_open = false;
                        cx.notify();
                    });
                }
            })
            .child(body)
    }
}

/// 跳转到历史提问：统一委托 [`Workbench::request_prompt_jump`]，由工作台切换到目标会话
/// 并在其转录就绪后按时间定位，不在当前消息流里内联判定。
fn jump_to_question(workbench: &mut Workbench, created_at: i64, cx: &mut Context<Workbench>) {
    workbench.history_open = false;
    match workbench.active_id.clone() {
        Some(session_id) => workbench.request_prompt_jump(session_id, created_at, cx),
        None => my_gpui_kit::services::toast(
            cx,
            "请先选择会话后再跳转",
            my_gpui_kit::ToastOptions {
                kind: Some(my_gpui_kit::FeedbackKind::Warning),
                ..Default::default()
            },
        ),
    }
}

/// 从 `get_tree` 的 payload 里抽出用户提问。
pub fn parse_tree(payload: &Value) -> Vec<QuestionEntry> {
    // omp `get_tree` 原始形状：`{ tree: [{ entry: { type, id, timestamp, message: { role, content } }, children }], leafId }`。
    if let Some(tree) = payload.get("tree").and_then(Value::as_array) {
        let mut out = Vec::new();
        collect_raw_tree(tree, &mut out);
        out.sort_by_key(|entry| entry.created_at);
        return out;
    }
    // 兼容简化形状：`entries` / `nodes` 直接列 `{ role, text, branch }`。
    let items = payload
        .get("entries")
        .or_else(|| payload.get("nodes"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for item in &items {
        collect_entry(item, &mut out, "");
    }
    out.sort_by_key(|entry| entry.created_at);
    out
}

fn collect_raw_tree(nodes: &[Value], out: &mut Vec<QuestionEntry>) {
    // 显式栈遍历：omp 会话树是近似线性的深链（深度 ≈ 条目数），递归会爆 UI 线程栈。
    let mut stack: Vec<&Value> = nodes.iter().rev().collect();
    while let Some(node) = stack.pop() {
        if let Some(entry) = node.get("entry") {
            let kind = entry.get("type").and_then(Value::as_str).unwrap_or_default();
            let message = entry.get("message");
            let role = message
                .and_then(|message| message.get("role"))
                .and_then(Value::as_str);
            let question = if kind == "message" && role == Some("user") {
                message
                    .and_then(|message| message.get("content"))
                    .map(content_text)
                    .unwrap_or_default()
            } else if kind == "custom_message" {
                omp_core::session_transcript::skill_prompt_text(entry).unwrap_or_default()
            } else {
                String::new()
            };
            let text = strip_mode_directives(&question).trim().to_owned();
            if !text.is_empty() {
                out.push(QuestionEntry {
                    message_id: entry
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    text,
                    created_at: entry
                        .get("timestamp")
                        .map(parse_tree_timestamp)
                        .unwrap_or_default(),
                    branch: String::new(),
                });
            }
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children.iter().rev() {
                stack.push(child);
            }
        }
    }
}

/// 消息 content 可能是字符串或分段数组（`[{ type: "text", text: "..." }]`）。
fn content_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| part.as_str())
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn parse_tree_timestamp(value: &Value) -> i64 {
    match value {
        Value::String(text) => chrono::DateTime::parse_from_rfc3339(text)
            .map(|time| time.timestamp_millis())
            .unwrap_or_default(),
        Value::Number(number) => number.as_i64().unwrap_or_default(),
        _ => 0,
    }
}

fn collect_entry(node: &Value, out: &mut Vec<QuestionEntry>, branch: &str) {
    let label = node
        .get("branch")
        .or_else(|| node.get("branchName"))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or(branch);
    let role = node
        .get("role")
        .and_then(Value::as_str)
        .or_else(|| node.get("kind").and_then(Value::as_str));
    let text = strip_mode_directives(
        node.get("text")
            .or_else(|| node.get("content"))
            .or_else(|| node.get("preview"))
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    if matches!(role, Some("user")) && !text.trim().is_empty() {
        out.push(QuestionEntry {
            message_id: node
                .get("id")
                .or_else(|| node.get("messageId"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            text: text.to_owned(),
            created_at: node
                .get("timestamp")
                .or_else(|| node.get("createdAt"))
                .and_then(Value::as_i64)
                .unwrap_or_default(),
            branch: label.to_owned(),
        });
    }
    for key in ["children", "entries", "messages"] {
        if let Some(children) = node.get(key).and_then(Value::as_array) {
            for child in children {
                collect_entry(child, out, label);
            }
        }
    }
}

fn fallback_from_transcript(cx: &App, workbench: &Entity<Workbench>) -> Vec<QuestionEntry> {
    let workbench = workbench.read(cx);
    workbench
        .active_id
        .as_ref()
        .and_then(|id| workbench.transcripts.get(id))
        .map(|transcript| {
            transcript
                .messages
                .iter()
                .filter(|message| message.role == "user")
                .map(|message| QuestionEntry {
                    message_id: message.id.clone(),
                    text: strip_mode_directives(&message.text).to_owned(),
                    created_at: message.created_at,
                    branch: String::new(),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn truncate(text: &str, limit: usize) -> String {
    let mut out: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        out.push('…');
    }
    out
}

pub(crate) fn relative_time(timestamp: i64) -> String {
    if timestamp <= 0 {
        return String::new();
    }
    let now = crate::workbench::now_ms();
    let delta = (now - timestamp).max(0);
    if delta < 60_000 {
        "刚刚".into()
    } else if delta < 3_600_000 {
        format!("{} 分钟前", delta / 60_000)
    } else if delta < 86_400_000 {
        format!("{} 小时前", delta / 3_600_000)
    } else {
        format!("{} 天前", delta / 86_400_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tree_extracts_user_nodes_with_branch() {
        let payload = json!({"entries":[
            {"id":"m1","role":"user","text":"第一个问题","timestamp":100},
            {"id":"b1","branch":"feature/x","children":[
                {"id":"m2","role":"user","text":"分支里的问题","timestamp":200},
                {"id":"m3","role":"assistant","text":"回答"}
            ]}
        ]});
        let entries = parse_tree(&payload);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "第一个问题");
        assert_eq!(entries[1].branch, "feature/x");
    }

    #[test]
    fn tree_parses_omp_raw_session_tree_shape() {
        // omp `get_tree` 真实返回：tree 是原始 SessionTreeNode 数组，消息在 entry.message 里。
        let payload = json!({
            "leafId": "e4",
            "tree": [{
                "entry": {"type": "message", "id": "e1", "parentId": null, "timestamp": "2026-12-21T03:11:15.079Z",
                          "message": {"role": "user", "content": [{"type": "text", "text": "第一个问题"}]}},
                "children": [{
                    "entry": {"type": "message", "id": "e2", "parentId": "e1", "timestamp": "2026-12-21T03:11:16.000Z",
                              "message": {"role": "assistant", "content": "回答"}},
                    "children": [{
                        "entry": {"type": "model_change", "id": "e3", "parentId": "e2", "timestamp": "2026-12-21T03:11:17.000Z"},
                        "children": [{
                            "entry": {"type": "message", "id": "e4", "parentId": "e3", "timestamp": "2026-12-21T03:11:18.000Z",
                                      "message": {"role": "user", "content": "第二个问题"}},
                            "children": []
                        }]
                    }]
                }]
            }]
        });
        let entries = parse_tree(&payload);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].message_id, "e1");
        assert_eq!(entries[0].text, "第一个问题");
        assert!(entries[0].created_at > 0);
        assert_eq!(entries[1].message_id, "e4");
        assert_eq!(entries[1].text, "第二个问题");
    }

    #[test]
    fn truncate_adds_ellipsis_only_when_needed() {
        assert_eq!(truncate("短", 10), "短");
        assert!(truncate(&"长".repeat(20), 5).ends_with('…'));
    }

    #[test]
    fn tree_parses_skill_prompt_custom_message_as_question() {
        let payload = json!({"leafId": "c1", "tree": [{
            "entry": {
                "type": "custom_message", "id": "c1", "parentId": null,
                "timestamp": "2026-12-30T01:14:34.000Z",
                "customType": "skill-prompt", "display": true, "attribution": "user",
                "details": {"name": "review", "prompt": "[完全访问档：直接执行任务与必要命令，不再请求确认。]\n先判断任务复杂度；复杂任务先给出实施计划并等待确认，简单任务直接执行。\n检查这段代码", "args": "检查这段代码"},
                "content": "[IMPORTANT: User invoked the \"review\" skill; follow its instructions. Full skill below.]\n# 整份技能"
            },
            "children": []
        }]});
        let entries = parse_tree(&payload);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].message_id, "c1");
        assert_eq!(entries[0].text, "检查这段代码");
        assert!(entries[0].created_at > 0);
    }

    #[test]
    fn user_questions_strip_mode_directives() {
        let payload = json!({"entries":[
            {
                "id":"m1",
                "role":"user",
                "text":"[完全访问档：直接执行任务与必要命令，不再请求确认。]\n先判断任务复杂度；复杂任务先给出实施计划并等待确认，简单任务直接执行。\n改一下",
                "timestamp":100
            },
            {"id":"m2","role":"user","text":"正常问题","timestamp":200}
        ]});
        let entries = parse_tree(&payload);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "改一下");
        assert_eq!(entries[1].text, "正常问题");
    }

    #[my_gpui_kit::test]
    fn jump_to_question_delegates_to_workbench_request_prompt_jump(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use gpui::AppContext as _;
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};
        use std::cell::RefCell;
        use std::rc::Rc;

        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "question-history-jump-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        assert!(omp_core::app_state::initialize(&dirs));
        cx.update(|app| my_gpui_kit::init(app));
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: None,
            install_state: crate::app::InstallState::Missing,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench = cx.update(|cx| cx.new(|_| Workbench::new(dirs, status)));
        let jumps: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let captured = jumps.clone();
        let _sub = cx.update(|app| {
            app.subscribe(&workbench, move |_, event: &UiEvent, _| {
                if let UiEvent::JumpToMessage(id) = event {
                    captured.borrow_mut().push(id.clone());
                }
            })
        });
        // 当前会话转录尚未加载：由 request_prompt_jump 挂起，不立即派发也不报错。
        workbench.update(cx, |wb, _| {
            wb.sessions.push(SessionMeta {
                id: "pending".into(),
                title: "待恢复任务".into(),
                cwd: temp.path().to_string_lossy().into_owned(),
                ..Default::default()
            });
            wb.active_id = Some("pending".into());
            wb.history_open = true;
        });
        workbench.update(cx, |wb, cx| jump_to_question(wb, 10_000, cx));
        cx.update(|cx| {
            let wb = workbench.read(cx);
            assert!(!wb.history_open, "跳转应关闭历史问题面板");
            assert_eq!(wb.active_id.as_deref(), Some("pending"));
        });
        assert!(
            jumps.borrow().is_empty(),
            "转录未就绪时应挂起，不立即派发 JumpToMessage"
        );

        // 当前会话转录已就绪且时间命中：立即派发 JumpToMessage。
        let ready_ts = 20_400;
        workbench.update(cx, |wb, _| {
            wb.sessions.push(SessionMeta {
                id: "ready".into(),
                title: "就绪任务".into(),
                cwd: temp.path().to_string_lossy().into_owned(),
                ..Default::default()
            });
            wb.active_id = Some("ready".into());
            let mut transcript = Transcript::default();
            transcript.messages = vec![TranscriptMessage {
                id: "u-hit".into(),
                role: "user".into(),
                text: "问题".into(),
                created_at: ready_ts,
                ..Default::default()
            }];
            wb.transcripts.insert("ready".into(), transcript);
        });
        workbench.update(cx, |wb, cx| jump_to_question(wb, ready_ts + 300, cx));
        assert_eq!(jumps.borrow().as_slice(), ["u-hit"]);
    }
}
