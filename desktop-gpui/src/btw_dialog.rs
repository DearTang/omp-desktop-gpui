//! 侧问对话框：主回合不中断的旁路提问，回答经 `btw_delta` / `btw_record` 帧流式到达。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::Value;

use crate::workbench::{UiEvent, Workbench};

/// 一轮追问。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BtwTurn {
    pub question: String,
    pub answer: String,
    pub status: String,
}

/// 一条侧问记录。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BtwRecord {
    pub id: String,
    pub question: String,
    pub answer: String,
    pub status: String,
    pub inject: Option<String>,
    pub turns: Vec<BtwTurn>,
}

impl BtwRecord {
    /// 最新一轮的回答：有追问就取最后一条，否则取主回答。
    pub fn latest_answer(&self) -> &str {
        self.turns
            .last()
            .map(|turn| turn.answer.as_str())
            .unwrap_or(&self.answer)
    }

    pub fn running(&self) -> bool {
        let status = self
            .turns
            .last()
            .map(|turn| turn.status.as_str())
            .unwrap_or(&self.status);
        matches!(status, "running" | "streaming" | "pending")
    }
}

pub struct BtwDialog {
    workbench: Entity<Workbench>,
    records: Vec<BtwRecord>,
    draft: String,
    loaded: bool,
    error: Option<String>,
    _sub: Subscription,
}

impl BtwDialog {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this, _, event: &UiEvent, cx| match event {
            UiEvent::OpenBtw => {
                this.loaded = false;
                this.error = None;
                cx.notify();
            }
            UiEvent::RpcResult {
                command, result, ..
            } if command == "get_btw_history" => {
                match result {
                    Ok(payload) => {
                        this.records = parse_history(payload);
                        this.loaded = true;
                        this.error = None;
                    }
                    Err(error) => {
                        this.error = Some(format!("读取侧问历史失败：{error}"));
                        this.loaded = true;
                    }
                }
                cx.notify();
            }
            UiEvent::RpcResult {
                command, result, ..
            } if command == "btw_cancel" => {
                if let Err(error) = result {
                    this.error = Some(format!("取消失败：{error}"));
                    cx.notify();
                }
            }
            UiEvent::Frame { frame, .. } => {
                if merge_frame(&mut this.records, frame) {
                    cx.notify();
                }
            }
            _ => {}
        });
        Self {
            workbench,
            records: Vec::new(),
            draft: String::new(),
            loaded: false,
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
            self.error = Some("当前没有打开的会话".into());
            return;
        };
        self.loaded = true;
        self.workbench
            .read(cx)
            .actor
            .send(crate::session_actor::Command::Rpc {
                task_id,
                command: "get_btw_history".into(),
                params: Value::Null,
                tag: "btw-history".into(),
            });
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let question = self.draft.trim().to_owned();
        if question.is_empty() {
            return;
        }
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            self.error = Some("当前没有打开的会话".into());
            cx.notify();
            return;
        };
        self.draft.clear();
        self.workbench
            .read(cx)
            .actor
            .send(crate::session_actor::Command::Rpc {
                task_id,
                command: "btw".into(),
                params: serde_json::json!({ "question": question }),
                tag: "btw-ask".into(),
            });
        cx.notify();
    }

    fn cancel(&mut self, record_id: &str, cx: &mut Context<Self>) {
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            return;
        };
        self.workbench
            .read(cx)
            .actor
            .send(crate::session_actor::Command::Rpc {
                task_id,
                command: "btw_cancel".into(),
                params: serde_json::json!({ "recordId": record_id }),
                tag: "btw-cancel".into(),
            });
    }

    fn inject(&mut self, text: String, cx: &mut Context<Self>) {
        let draft = self.workbench.read(cx).draft_text();
        self.workbench.update(cx, |wb, cx| {
            wb.set_draft(format!("{draft}{text}"), cx);
            wb.btw_open = false;
        });
        cx.notify();
    }
}

impl Render for BtwDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.workbench.read(cx).btw_open;
        if open {
            self.load(cx);
        }
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let workbench = self.workbench.clone();
        let view = cx.entity();
        let error = self.error.clone();
        let input: Entity<gpui_component::input::InputState> =
            window.use_keyed_state("btw-input", cx, |window, cx| {
                gpui_component::input::InputState::new(window, cx)
            });
        let input_read = input.clone();
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_1()
            .w_full()
            .min_w_0()
            .max_h(px(520.0));
        if let Some(error) = error {
            body = body.child(
                my_gpui_kit::MyAlert::new("btw-error", error).tone(my_gpui_kit::MyTone::Danger),
            );
        }
        if self.records.is_empty() {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("还没有侧问。侧问不打断主回合，回答也不会进入主对话。"),
            );
        }
        for record in self.records.clone() {
            let view_cancel = view.clone();
            let view_inject = view.clone();
            let id = record.id.clone();
            let inject = record.inject.clone();
            body = body.child(
                div()
                    .id(SharedString::from(format!("btw-record-{}", record.id)))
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
                            .text_xs()
                            .text_color(p.accent)
                            .whitespace_normal()
                            .child(format!("问：{}", record.question)),
                    )
                    .child(
                        my_gpui_kit::ext::markdown::Markdown::new(
                            SharedString::from(format!("btw-md-{}", record.id)),
                            SharedString::from(record.latest_answer().to_owned()),
                        )
                        .selectable(true),
                    )
                    .when(record.running(), |this| {
                        this.child(
                            my_gpui_kit::MyButton::new(SharedString::from(format!(
                                "btw-stop-{}",
                                record.id
                            )))
                            .label("停止")
                            .ghost()
                            .small()
                            .on_click(move |_, cx| {
                                let id = id.clone();
                                view_cancel.update(cx, |this, cx| this.cancel(&id, cx));
                            }),
                        )
                    })
                    .when_some(inject, |this, inject| {
                        this.child(
                            div()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(p.accent)
                                .bg(p.accent_subtle)
                                .p_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_xs().text_color(p.accent).child("可注入指令"))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .whitespace_normal()
                                        .child(inject.clone()),
                                )
                                .child(
                                    my_gpui_kit::MyButton::new(SharedString::from(format!(
                                        "btw-inject-{}",
                                        record.id
                                    )))
                                    .label("插入到输入框")
                                    .ghost()
                                    .small()
                                    .on_click(
                                        move |_, cx| {
                                            let text = inject.clone();
                                            view_inject
                                                .update(cx, |this, cx| this.inject(text, cx));
                                        },
                                    ),
                                ),
                        )
                    }),
            );
        }
        let workbench_close = workbench.clone();
        my_gpui_kit::MyDialog::new("btw-dialog", "侧问")
            .size(my_gpui_kit::DialogSize::Lg)
            .hide_footer(true)
            .open(open)
            .body_max_height(640.0)
            .on_close(move |_, cx| {
                workbench_close.update(cx, |wb, cx| {
                    wb.btw_open = false;
                    cx.notify();
                });
            })
            .child(
                body.child(
                    div()
                        .flex()
                        .items_end()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(input.clone()))
                        .child(
                            my_gpui_kit::MyButton::new("btw-ask")
                                .label("提问")
                                .primary()
                                .small()
                                .on_click({
                                    let view = view.clone();
                                    let input = input_read.clone();
                                    move |_, cx| {
                                        let text = input.read(cx).value().to_string();
                                        view.update(cx, |this, cx| {
                                            this.draft = text;
                                            this.ask(cx);
                                        });
                                    }
                                }),
                        ),
                ),
            )
    }
}

/// `get_btw_history` 的 payload → 记录列表，按时间正序。
pub fn parse_history(payload: &Value) -> Vec<BtwRecord> {
    let records = payload
        .get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out: Vec<BtwRecord> = records.iter().filter_map(parse_record).collect();
    out.reverse();
    out
}

pub fn parse_record(raw: &Value) -> Option<BtwRecord> {
    let id = raw.get("id").and_then(Value::as_str)?.to_owned();
    let turns = raw
        .get("followUps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| BtwTurn {
            question: item
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            answer: item
                .get("answer")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            status: item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
        .collect();
    let answer = raw
        .get("answer")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let inject = raw
        .get("inject")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned);
    Some(BtwRecord {
        id,
        question: raw
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        answer,
        status: raw
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        inject,
        turns,
    })
}

/// 归并一帧 `btw_delta` / `btw_record`；返回是否有变化。
pub fn merge_frame(records: &mut Vec<BtwRecord>, frame: &Value) -> bool {
    match frame
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "btw_record" => {
            let Some(raw) = frame.get("record") else {
                return false;
            };
            let Some(mut record) = parse_record(raw) else {
                return false;
            };
            // 帧顶层 inject 优先于记录里的（omp 19.4.3+）。
            if let Some(inject) = frame
                .get("inject")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
            {
                record.inject = Some(inject.to_owned());
            }
            match records.iter_mut().find(|item| item.id == record.id) {
                Some(existing) => *existing = record,
                None => records.push(record),
            }
            true
        }
        "btw_delta" => {
            let Some(id) = frame.get("recordId").and_then(Value::as_str) else {
                return false;
            };
            let Some(delta) = frame.get("delta").and_then(Value::as_str) else {
                return false;
            };
            // 首帧竞态：增量可能先于 btw_record 到达，此时丢弃，随后的全量帧会补齐。
            let Some(record) = records.iter_mut().find(|item| item.id == id) else {
                return false;
            };
            match record.turns.last_mut() {
                Some(turn) => turn.answer.push_str(delta),
                None => record.answer.push_str(delta),
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn history_is_reversed_to_chronological() {
        let payload = json!({"records":[
            {"id":"b","question":"第二","answer":"答二","status":"complete"},
            {"id":"a","question":"第一","answer":"答一","status":"complete"}
        ]});
        let records = parse_history(&payload);
        assert_eq!(records[0].id, "a");
        assert_eq!(records[1].id, "b");
    }

    #[test]
    fn record_frame_overrides_and_delta_appends() {
        let mut records = Vec::new();
        assert!(merge_frame(
            &mut records,
            &json!({"type":"btw_record","record":{"id":"r1","question":"q","answer":"","status":"running"}})
        ));
        assert!(merge_frame(
            &mut records,
            &json!({"type":"btw_delta","recordId":"r1","delta":"第一段"})
        ));
        assert_eq!(records[0].answer, "第一段");
        assert!(merge_frame(
            &mut records,
            &json!({"type":"btw_record","record":{"id":"r1","question":"q","answer":"完整回答","status":"complete"},"inject":"注入内容"})
        ));
        assert_eq!(records[0].answer, "完整回答");
        assert_eq!(records[0].inject.as_deref(), Some("注入内容"));
        assert_eq!(records.len(), 1);
    }

    #[test]
    fn delta_without_record_is_dropped() {
        let mut records = Vec::new();
        assert!(!merge_frame(
            &mut records,
            &json!({"type":"btw_delta","recordId":"missing","delta":"x"})
        ));
        assert!(records.is_empty());
    }

    #[test]
    fn latest_answer_prefers_last_follow_up() {
        let record = BtwRecord {
            answer: "首答".into(),
            turns: vec![BtwTurn {
                answer: "追问答".into(),
                status: "complete".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(record.latest_answer(), "追问答");
        assert!(!record.running());
    }
}
