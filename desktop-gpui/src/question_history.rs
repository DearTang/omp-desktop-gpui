//! 历史问题面板：从 `get_tree` 里抽出用户提问，支持跳转、复制、开新分支。
//!
//! `get_tree` 拿不到时回落到当前消息流里的用户消息，并在界面角落注明。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use serde_json::Value;

use crate::workbench::{UiEvent, Workbench};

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
    fell_back: bool,
    error: Option<String>,
    _sub: Subscription,
}

impl QuestionHistoryDialog {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this, _, event: &UiEvent, cx| match event {
            UiEvent::OpenQuestionHistory => {
                this.loaded = false;
                this.fell_back = false;
                this.error = None;
                cx.notify();
            }
            UiEvent::RpcResult {
                command, result, ..
            } if command == "get_tree" => {
                match result {
                    Ok(payload) => {
                        this.entries = parse_tree(payload);
                        this.loaded = true;
                        this.fell_back = this.entries.is_empty();
                    }
                    Err(error) => {
                        this.error = Some(format!("读取历史问题失败：{error}"));
                        this.loaded = true;
                        this.fell_back = true;
                    }
                }
                if this.fell_back {
                    this.entries = fallback_from_transcript(cx, &this.workbench);
                }
                cx.notify();
            }
            _ => {}
        });
        Self {
            workbench,
            entries: Vec::new(),
            loaded: false,
            fell_back: false,
            error: None,
            _sub: sub,
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.loaded {
            return;
        }
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            self.loaded = true;
            self.fell_back = true;
            self.entries = fallback_from_transcript(cx, &self.workbench);
            return;
        };
        self.loaded = true;
        self.workbench
            .read(cx)
            .actor
            .send(crate::session_actor::Command::Rpc {
                task_id,
                command: "get_tree".into(),
                params: Value::Null,
                tag: "history-tree".into(),
            });
    }
}

impl Render for QuestionHistoryDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.workbench.read(cx).history_open;
        if open {
            self.load(cx);
        }
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let workbench = self.workbench.clone();
        let view = cx.entity();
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
        if self.fell_back {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("已回落到当前消息流"),
            );
        }
        if self.entries.is_empty() {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("还没有历史提问。"),
            );
        }
        for entry in self.entries.clone() {
            let view_jump = view.clone();
            let view_branch = view.clone();
            let text = entry.text.clone();
            let message_id = entry.message_id.clone();
            let branch_text = entry.text.clone();
            body = body.child(
                div()
                    .id(SharedString::from(format!(
                        "history-entry-{}-{}",
                        entry.message_id, entry.created_at
                    )))
                    .rounded(px(8.0))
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
                                my_gpui_kit::MyButton::new(SharedString::from(format!(
                                    "history-jump-{}",
                                    entry.message_id
                                )))
                                .label("跳转")
                                .ghost()
                                .small()
                                .on_click(move |_, cx| {
                                    let id = message_id.clone();
                                    view_jump.update(cx, |this, cx| {
                                        this.workbench.update(cx, |wb, cx| {
                                            wb.history_open = false;
                                            cx.emit(UiEvent::JumpToMessage(id));
                                            cx.notify();
                                        });
                                    });
                                }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(SharedString::from(format!(
                                    "history-copy-{}-{}",
                                    entry.message_id, entry.created_at
                                )))
                                .label("复制")
                                .ghost()
                                .small()
                                .on_click(move |_, cx| {
                                    my_gpui_kit::services::copy_text(cx, text.clone());
                                    my_gpui_kit::services::toast(
                                        cx,
                                        "已复制",
                                        my_gpui_kit::ToastOptions {
                                            kind: Some(my_gpui_kit::FeedbackKind::Success),
                                            ..Default::default()
                                        },
                                    );
                                }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(SharedString::from(format!(
                                    "history-branch-{}-{}",
                                    entry.message_id, entry.created_at
                                )))
                                .label("分支")
                                .ghost()
                                .small()
                                .on_click(move |_, cx| {
                                    let text = branch_text.clone();
                                    view_branch.update(cx, |this, cx| {
                                        let cwd =
                                            this.workbench.read(cx).active_cwd.clone().or_else(
                                                || {
                                                    this.workbench
                                                        .read(cx)
                                                        .active_session()
                                                        .map(|session| session.cwd.clone())
                                                },
                                            );
                                        this.workbench.update(cx, |wb, cx| {
                                            wb.history_open = false;
                                            wb.show_welcome(cwd, cx);
                                            wb.set_draft(text, cx);
                                        });
                                    });
                                }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_primary)
                            .whitespace_normal()
                            .child(truncate(&entry.text, 120)),
                    ),
            );
        }
        my_gpui_kit::MyDialog::new("history-dialog", "历史问题")
            .size(my_gpui_kit::DialogSize::Lg)
            .hide_footer(true)
            .open(open)
            .body_max_height(640.0)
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

/// 从 `get_tree` 的 payload 里抽出用户提问。
pub fn parse_tree(payload: &Value) -> Vec<QuestionEntry> {
    let items = payload
        .get("entries")
        .or_else(|| payload.get("nodes"))
        .or_else(|| payload.get("tree"))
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
    let text = node
        .get("text")
        .or_else(|| node.get("content"))
        .or_else(|| node.get("preview"))
        .and_then(Value::as_str)
        .unwrap_or_default();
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
                    text: message.text.clone(),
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
    fn truncate_adds_ellipsis_only_when_needed() {
        assert_eq!(truncate("短", 10), "短");
        assert!(truncate(&"长".repeat(20), 5).ends_with('…'));
    }
}
