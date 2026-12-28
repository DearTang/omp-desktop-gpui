//! 侧问对话框：主回合不中断的旁路提问，回答经 `btw_delta` / `btw_record` 帧流式到达。
//!
//! 对齐 Tauri 版 `reference/tauri-4f710ca/src/views/workbench/components/BtwPanel.vue`：
//! 输入面是多行自适应文本框（Enter 发送 / Shift+Enter 换行）+ 附件芯片 + 「起草可注入
//! 主会话的指令」勾选 + 追问目标；记录区按话题渲染问答；可注入指令既能插入主输入框，
//! 也能直接发给主会话（omp `steer`）。

use my_gpui_kit::{
    component::scroll::ScrollableElement as _,
    div, prelude::FluentBuilder as _, px, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use serde_json::Value;

use crate::workbench::{UiEvent, Workbench};

/// 侧问输入框的最小行数（与 Tauri 版 autosize minRows 一致）。
pub const BTW_INPUT_MIN_ROWS: usize = 2;
/// 侧问输入框的最大行数（超过后内部滚动）。
pub const BTW_INPUT_MAX_ROWS: usize = 6;
/// 附件清单在提问正文里的标题（对齐 Tauri `omp.attachLabel`）。
pub const BTW_ATTACH_LABEL: &str = "附件（OMP 可按路径读取）";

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
    /// 本轮错误信息（omp 在记录里回传）。
    pub error: Option<String>,
}

impl BtwRecord {
    /// 最新一轮的回答：有追问就取最后一条，否则取主回答。
    pub fn latest_answer(&self) -> &str {
        self.turns
            .last()
            .map(|turn| turn.answer.as_str())
            .unwrap_or(&self.answer)
    }

    /// 最新一轮的状态：有追问就取最后一条，否则取记录自身。
    pub fn latest_status(&self) -> &str {
        self.turns
            .last()
            .map(|turn| turn.status.as_str())
            .unwrap_or(&self.status)
    }

    pub fn running(&self) -> bool {
        matches!(self.latest_status(), "running" | "streaming" | "pending")
    }

    /// 该话题是否处于可追问状态（未在跑）。
    pub fn answerable(&self) -> bool {
        !self.running()
    }
}

/// 侧问记录 → 与主转录同构的问答序列（问题 user / 回答 assistant）。
///
/// 与 Tauri 版 `btwMessages` 同构：追问轮次按序展开成独立的消息对，
/// 不把多轮塞进一条回答——否则「哪一问答哪一问」的对应关系就没了。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtwMessage {
    pub id: String,
    pub question: String,
    pub answer: String,
    /// 该轮是否仍在流式输出。
    pub streaming: bool,
}

/// 把记录摊平成问答序列。
pub fn expand_messages(record: &BtwRecord) -> Vec<BtwMessage> {
    let mut out = Vec::new();
    let has_follow_ups = !record.turns.is_empty();
    out.push(BtwMessage {
        id: format!("{}:q", record.id),
        question: record.question.clone(),
        answer: String::new(),
        streaming: false,
    });
    // 首轮已抽出可注入卡片时，剥离正文里的 <inject> 块，避免重复与裸露标签。
    let first_text = if !has_follow_ups {
        strip_inject(&record.answer)
    } else {
        record.answer.clone()
    };
    if !first_text.is_empty() || record.status != "running" {
        out.push(BtwMessage {
            id: format!("{}:a", record.id),
            question: String::new(),
            answer: first_text,
            streaming: record.status == "running",
        });
    }
    for (index, turn) in record.turns.iter().enumerate() {
        out.push(BtwMessage {
            id: format!("{}:f{}:q", record.id, index),
            question: turn.question.clone(),
            answer: String::new(),
            streaming: false,
        });
        let is_last = index + 1 == record.turns.len();
        let text = if is_last {
            strip_inject(&turn.answer)
        } else {
            turn.answer.clone()
        };
        if !text.is_empty() || turn.status == "running" {
            out.push(BtwMessage {
                id: format!("{}:f{}:a", record.id, index),
                question: String::new(),
                answer: text,
                streaming: turn.status == "running",
            });
        }
    }
    out
}

/// 从回答正文里剥离已闭合的 `<inject>…</inject>` 块。
///
/// 口径与 Tauri 版 `stripBtwInject` 一致：只拆**最后一个已闭合**的块，
/// 正文里顺口提到标签字样不会误吞真正的指令块。
pub fn strip_inject(answer: &str) -> String {
    const OPEN: &str = "<inject>";
    const CLOSE: &str = "</inject>";
    let Some(last_close) = answer.rfind(CLOSE) else {
        return answer.to_owned();
    };
    let Some(open) = answer[..last_close].rfind(OPEN) else {
        return answer.to_owned();
    };
    let Some(close) = answer[open + OPEN.len()..].find(CLOSE) else {
        return answer.to_owned();
    };
    let close = open + OPEN.len() + close;
    let inject = &answer[open + OPEN.len()..close];
    if inject.trim().is_empty() {
        return answer.to_owned();
    }
    let before = answer[..open].trim_end();
    let after = answer[close + CLOSE.len()..].trim_start();
    [before, after]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 组装提问正文：正文 + 附件清单（omp 按路径读取附件）。
pub fn compose_question(body: &str, attachments: &[String]) -> String {
    let body = body.trim();
    if attachments.is_empty() {
        return body.to_owned();
    }
    let mut question = body.to_owned();
    question.push_str("\n\n");
    question.push_str(BTW_ATTACH_LABEL);
    question.push('\n');
    for path in attachments {
        question.push_str("- ");
        question.push_str(path);
        question.push('\n');
    }
    question.trim_end().to_owned()
}

/// 按路径去重加入附件，返回实际新增数量。
pub fn add_attachment_paths(attachments: &mut Vec<String>, paths: Vec<String>) -> usize {
    let mut added = 0;
    for raw in paths {
        let path = raw.trim();
        if path.is_empty() || attachments.iter().any(|item| item == path) {
            continue;
        }
        attachments.push(path.to_owned());
        added += 1;
    }
    added
}

/// 从回答正文里提取已闭合且非空的 `<inject>…</inject>` 指令文本。
///
/// `get_btw_history` 落盘记录不带顶层 inject，只能从回答正文兜底提取。
pub fn extract_inject(answer: &str) -> Option<String> {
    const OPEN: &str = "<inject>";
    const CLOSE: &str = "</inject>";
    let Some(last_close) = answer.rfind(CLOSE) else {
        return None;
    };
    let Some(open) = answer[..last_close].rfind(OPEN) else {
        return None;
    };
    let Some(close) = answer[open + OPEN.len()..].find(CLOSE) else {
        return None;
    };
    let close = open + OPEN.len() + close;
    let text = answer[open + OPEN.len()..close].trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub struct BtwDialog {
    workbench: Entity<Workbench>,
    records: Vec<BtwRecord>,
    /// 提问正文（输入框内容）。
    draft: String,
    /// 待提问的附件路径（按路径去重；omp RPC btw 只收 question 文本，图片也走这条通道）。
    attachments: Vec<String>,
    /// 本次提问是否让 omp 起草可注入主会话的指令（omp `btw.inject`，19.4.3+）。
    inject_draft: bool,
    /// 追问目标话题 id（空串 = 新话题）。
    active_id: String,
    /// 输入框实体（渲染时按 key 缓存；订阅靠它做 Enter 发送）。
    input: Option<Entity<gpui_component::input::TextareaState>>,
    input_subscription: Option<Subscription>,
    /// 提问成功后需要清空输入框（清空需要 Window，事件回调里没有，交给渲染帧做）。
    pending_clear: bool,
    /// 提问在途（等 RPC 应答）：连点「提问」不应重复发。
    sending: bool,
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
                // 面板可能一直开着（不按会话重建）：换会话时清掉追问目标与草稿，
                // 否则话题 id 属于上一个会话，继续追问会发错会话。
                this.active_id.clear();
                this.attachments.clear();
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
            UiEvent::RpcResult {
                command, result, ..
            } if command == "btw" => {
                this.sending = false;
                match result {
                    Ok(_) => {
                        this.error = None;
                        this.pending_clear = true;
                        this.attachments.clear();
                        this.inject_draft = false;
                        cx.notify();
                    }
                    Err(error) => {
                        this.error = Some(format!("提问失败：{error}"));
                        cx.notify();
                    }
                }
            }
            UiEvent::RpcResult {
                command,
                tag,
                result,
                ..
            } if command == "steer" && tag == "btw-inject-main" => {
                match result {
                    Ok(_) => my_gpui_kit::services::toast(
                        cx,
                        "已发送到主会话",
                        my_gpui_kit::services::ToastOptions {
                            kind: Some(my_gpui_kit::services::FeedbackKind::Success),
                            ..Default::default()
                        },
                    ),
                    Err(error) => my_gpui_kit::services::toast(
                        cx,
                        format!("发送失败：{error}"),
                        my_gpui_kit::services::ToastOptions {
                            kind: Some(my_gpui_kit::services::FeedbackKind::Error),
                            ..Default::default()
                        },
                    ),
                }
                cx.notify();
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
            attachments: Vec::new(),
            inject_draft: false,
            active_id: String::new(),
            input: None,
            input_subscription: None,
            pending_clear: false,
            sending: false,
            loaded: false,
            error: None,
            _sub: sub,
        }
    }

    /// 任一话题仍在跑：omp 一次只跑一个侧问，新提问会被拒。
    fn busy(&self) -> bool {
        self.records.iter().any(BtwRecord::running)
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

    /// 组装提问正文：正文 + 附件清单（omp 按路径读取附件）。
    fn compose_question(&self) -> String {
        compose_question(&self.draft, &self.attachments)
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let question = self.compose_question();
        if question.trim().is_empty() {
            return;
        }
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            self.error = Some("当前没有打开的会话".into());
            cx.notify();
            return;
        };
        if self.busy() {
            self.error = Some("已有侧问在回答，等它结束再提问".into());
            cx.notify();
            return;
        }
        if self.sending {
            return;
        }
        let mut params = serde_json::json!({ "question": question });
        if !self.active_id.is_empty() {
            params["recordId"] = Value::String(self.active_id.clone());
        }
        if self.inject_draft {
            params["inject"] = Value::Bool(true);
        }
        // 正文、附件与注入选项都等 RPC 成功后再清空，失败时用户可直接重发。
        self.error = None;
        self.sending = true;
        self.workbench
            .read(cx)
            .actor
            .send(crate::session_actor::Command::Rpc {
                task_id,
                command: "btw".into(),
                params,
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

    /// 把可注入指令插入主会话输入框（用户自己再发送）。
    fn inject(&mut self, text: String, cx: &mut Context<Self>) {
        let draft = self.workbench.read(cx).draft_text();
        self.workbench.update(cx, |wb, cx| {
            let next = if draft.trim().is_empty() {
                text
            } else if draft.ends_with('\n') {
                format!("{draft}{text}")
            } else {
                format!("{draft}\n{text}")
            };
            wb.set_draft(next, cx);
            wb.btw_open = false;
        });
        cx.notify();
    }

    /// 把可注入指令直接发给主会话（omp `steer`：插入当前回合，不打断工具链）。
    fn send_to_main(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(task_id) = self.workbench.read(cx).active_id.clone() else {
            self.error = Some("当前没有打开的会话".into());
            cx.notify();
            return;
        };
        self.workbench
            .read(cx)
            .actor
            .send(crate::session_actor::Command::Rpc {
                task_id,
                command: "steer".into(),
                params: serde_json::json!({ "message": text }),
                tag: "btw-inject-main".into(),
            });
        cx.notify();
    }

    /// 切换追问目标：再发送即成为该话题的追问。
    fn toggle_reply_target(&mut self, record_id: &str, cx: &mut Context<Self>) {
        if self.active_id == record_id {
            self.active_id.clear();
        } else {
            self.active_id = record_id.to_owned();
        }
        cx.notify();
    }

    /// 按路径去重加入附件，返回实际新增数量。
    fn add_attachment_paths(&mut self, paths: Vec<String>) -> usize {
        add_attachment_paths(&mut self.attachments, paths)
    }

    fn remove_attachment(&mut self, index: usize) {
        if index < self.attachments.len() {
            self.attachments.remove(index);
        }
    }

    /// 附件芯片上的文件名（悬停给全路径）。
    fn attachment_name(path: &str) -> String {
        path.rsplit(['\\', '/']).next().unwrap_or(path).to_owned()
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
        let busy = self.busy();
        // 输入框用多行文本域：侧问常要写几行上下文，单行输入框写不下也看不清。
        let input: Entity<gpui_component::input::TextareaState> =
            window.use_keyed_state("btw-input", cx, |window, cx| {
                gpui_component::input::TextareaState::new(window, cx)
            });
        // Enter 发送 / Shift+Enter 换行：与主输入栏同口径。
        input.update(cx, |state, cx| {
            state.set_submit_on_enter(true, cx);
        });
        if self.input.as_ref().map(Entity::entity_id) != Some(input.entity_id()) {
            self.input = Some(input.clone());
            self.input_subscription = Some(cx.subscribe(
                &input,
                |this,
                 input: Entity<gpui_component::input::TextareaState>,
                 event: &my_gpui_kit::component::input::InputEvent,
                 cx| {
                    match event {
                        my_gpui_kit::component::input::InputEvent::PressEnter {
                            secondary,
                            shift,
                        } => {
                            // Shift+Enter 是换行；输入法组字中的回车不发送。
                            if *shift || *secondary {
                                return;
                            }
                            if input.read(cx).is_composing() {
                                return;
                            }
                            let text = input.read(cx).value().to_string();
                            this.draft = text;
                            this.ask(cx);
                        }
                        my_gpui_kit::component::input::InputEvent::Change => {
                            // 输入框是提问正文的唯一来源：同步到 draft，
                            // 免得「提问」按钮读的是另一份副本。
                            this.draft = input.read(cx).value().to_string();
                            cx.notify();
                        }                        _ => {}
                    }
                },
            ));
        }
        // 提问成功后清空输入框（需要 Window，只能在渲染帧做）。
        if self.pending_clear {
            self.pending_clear = false;
            input.update(cx, |state, cx| {
                state.set_value("", window, cx);
            });
            self.draft.clear();
        }
        {
            let state = input.read(cx);
            let placeholder = if busy {
                "已有侧问在回答，等它结束…"
            } else if self.active_id.is_empty() {
                "问一个不打断主线的问题…"
            } else {
                "继续追问这个话题…"
            };
            let current = state.presentation().placeholder().clone();
            if current.as_ref() != placeholder {
                let placeholder = my_gpui_kit::SharedString::from(placeholder);
                input.update(cx, |state, cx| {
                    state.set_placeholder(placeholder, window, cx);
                });
            }
        }
        // 输入区整体：多行文本域 + 附件芯片 + 操作条（附件 / 起草注入 / 发送）。
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w_0()
            .h(px(560.0))
            .max_h(px(560.0));
        if let Some(error) = error {
            body = body.child(
                my_gpui_kit::MyAlert::new("btw-error", error).tone(my_gpui_kit::MyTone::Danger),
            );
        }
        body = body.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("主回合继续跑，这里另起一条短对话问问题。回答不进入主转录，也不会成为会话上下文。"),
        );
        // 记录区：问答流 + 话题操作 + 可注入指令卡片。
        let mut list = div()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap_3();
        if self.records.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("还没有侧问记录。"),
            );
        }
        for record in self.records.clone() {
            let view_cancel = view.clone();
            let view_inject = view.clone();
            let view_send = view.clone();
            let view_reply = view.clone();
            let id = record.id.clone();
            let reply_id = record.id.clone();
            let reply_active = self.active_id == record.id;
            let inject = record.inject.clone();
            let error_text = record.error.clone();
            let mut thread = div()
                .flex()
                .flex_col()
                .gap_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .p_2();
            for message in expand_messages(&record) {
                if !message.question.is_empty() {
                    thread = thread.child(
                        div()
                            .id(SharedString::from(format!("btw-q-{}", message.id)))
                            .text_xs()
                            .text_color(p.accent)
                            .whitespace_normal()
                            .child(format!("问：{}", message.question)),
                    );
                    continue;
                }
                if message.answer.is_empty() && !message.streaming {
                    continue;
                }
                thread = thread.child(
                    my_gpui_kit::ext::markdown::Markdown::new(
                        SharedString::from(format!("btw-md-{}", message.id)),
                        SharedString::from(message.answer.clone()),
                    )
                    .selectable(true),
                );
            }
            // 话题操作行：状态 + 取消 / 追问。
            thread = thread.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(status_label(record.latest_status())),
                    )
                    .child(div().flex_1())
                    .when(record.running(), |this| {
                        this.child(
                            my_gpui_kit::MyButton::new(SharedString::from(format!(
                                "btw-stop-{id}"
                            )))
                            .label("停止")
                            .ghost()
                            .small()
                            .on_click({
                                let id = id.clone();
                                move |_, cx| {
                                    let id = id.clone();
                                    view_cancel.update(cx, |this, cx| this.cancel(&id, cx));
                                }
                            }),
                        )
                    })
                    .when(record.answerable(), |this| {
                        this.child(
                            my_gpui_kit::MyButton::new(SharedString::from(format!(
                                "btw-reply-{reply_id}"
                            )))
                            .label(if reply_active { "正在追问" } else { "追问" })
                            .ghost()
                            .small()
                            .on_click(move |_, cx| {
                                let id = reply_id.clone();
                                view_reply.update(cx, |this, cx| this.toggle_reply_target(&id, cx));
                            }),
                        )
                    }),
            );
            if let Some(error_text) = error_text {
                thread = thread.child(
                    div()
                        .text_xs()
                        .text_color(p.danger_text)
                        .whitespace_normal()
                        .child(error_text),
                );
            }
            // 可注入指令：既能插入主输入框，也能直接发给主会话。
            if let Some(inject) = inject {
                thread = thread.child(
                    div()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.surface_translucent_hover)
                        .p_2()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_xs().text_color(p.text_secondary).child("可注入指令"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_primary)
                                .whitespace_normal()
                                .child(inject.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    my_gpui_kit::MyButton::new(SharedString::from(format!(
                                        "btw-inject-{id}"
                                    )))
                                    .label("插入到输入框")
                                    .ghost()
                                    .small()
                                    .on_click({
                                        let text = inject.clone();
                                        move |_, cx| {
                                            let text = text.clone();
                                            view_inject.update(cx, |this, cx| this.inject(text, cx));
                                        }
                                    }),
                                )
                                .child(
                                    my_gpui_kit::MyButton::new(SharedString::from(format!(
                                        "btw-send-main-{id}"
                                    )))
                                    .label("发送到主会话")
                                    .ghost()
                                    .small()
                                    .on_click({
                                        let text = inject.clone();
                                        move |_, cx| {
                                            let text = text.clone();
                                            view_send.update(cx, |this, cx| {
                                                this.send_to_main(text, cx)
                                            });
                                        }
                                    }),
                                ),
                        ),
                );
            }
            list = list.child(
                div()
                    .id(SharedString::from(format!("btw-record-{}", record.id)))
                    .flex()
                    .flex_col()
                    .child(thread),
            );
        }
        body = body.child(list);
        // 输入面：追问目标提示 + 附件芯片 + 文本域 + 操作条。
        let mut compose = div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_shrink_0()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .p_2();
        if !self.active_id.is_empty() {
            let view_clear = view.clone();
            compose = compose.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("正在追问这个话题"),
                    )
                    .child(
                        my_gpui_kit::MyButton::new("btw-clear-target")
                            .label("改为新话题")
                            .ghost()
                            .small()
                            .on_click(move |_, cx| {
                                view_clear.update(cx, |this, cx| {
                                    this.active_id.clear();
                                    cx.notify();
                                });
                            }),
                    ),
            );
        }
        if !self.attachments.is_empty() {
            let mut chips = div().flex().flex_wrap().gap_1();
            for (index, path) in self.attachments.clone().iter().enumerate() {
                let view_remove = view.clone();
                let name = Self::attachment_name(path);
                let full = path.clone();
                chips = chips.child(
                    div()
                        .id(SharedString::from(format!("btw-attach-{index}")))
                        .rounded(px(4.0))
                        .bg(p.bg_elevated)
                        .px_2()
                        .py(px(2.0))
                        .flex()
                        .items_center()
                        .gap_1()
                        .max_w(px(240.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .truncate()
                                .child(name),
                        )
                        .child(
                            my_gpui_kit::MyButton::new(SharedString::from(format!(
                                "btw-attach-remove-{index}"
                            )))
                            .label("×")
                            .ghost()
                            .compact()
                            .on_click(move |_, cx| {
                                view_remove.update(cx, |this, cx| this.remove_attachment(index));
                            }),
                        )
                        .child(div().hidden().child(full)),
                );
            }
            compose = compose.child(chips);
        }
        let lines = input
            .read(cx)
            .value()
            .split('\n')
            .count()
            .max(1)
            .clamp(BTW_INPUT_MIN_ROWS, BTW_INPUT_MAX_ROWS);
        let height = px(22.0 + 20.0 * lines as f32);
        compose = compose.child(
            div()
                .id("btw-input")
                .test_support()
                .min_h(px(62.0))
                .max_h(px(142.0))
                .overflow_hidden()
                .child(
                    my_gpui_kit::component::input::Textarea::new(&input)
                        .appearance(false)
                        .bordered(false)
                        .disabled(busy)
                        .h(height)
                        .aria_label("侧问输入")
                        .on_paste({
                            let view = view.clone();
                            move |item, _window, cx| {
                                let paths: Vec<String> = item
                                    .entries()
                                    .iter()
                                    .filter_map(|entry| match entry {
                                        my_gpui_kit::ClipboardEntry::ExternalPaths(paths) => {
                                            Some(paths.paths().to_vec())
                                        }
                                        _ => None,
                                    })
                                    .flatten()
                                    .map(|path| path.to_string_lossy().to_string())
                                    .collect();
                                if paths.is_empty() {
                                    return false;
                                }
                                view.update(cx, |this, cx| {
                                    let added = this.add_attachment_paths(paths);
                                    if added > 0 {
                                        my_gpui_kit::services::toast(
                                            cx,
                                            format!("已添加 {added} 个附件"),
                                            my_gpui_kit::services::ToastOptions {
                                                kind: Some(
                                                    my_gpui_kit::services::FeedbackKind::Success,
                                                ),
                                                ..Default::default()
                                            },
                                        );
                                    }
                                    cx.notify();
                                });
                                true
                            }
                        }),
                ),
        );
        // 操作条：添加附件 / 起草可注入指令 / 发送。
        let view_attach = view.clone();
        let mut bar = div().flex().items_center().gap_2().flex_wrap();
        bar = bar.child(
            my_gpui_kit::MyButton::new("btw-attach")
                .label("添加附件")
                .ghost()
                .small()
                .disabled(busy)
                .on_click(move |window, cx| {
                    let view = view_attach.clone();
                    my_gpui_kit::ext::file_dialog::open_file(
                        window,
                        cx,
                        my_gpui_kit::ext::OpenFileOptions::new()
                            .multiple(true)
                            .prompt("添加侧问附件"),
                        move |paths, _, cx| {
                            let my_gpui_kit::ext::FileDialogOutcome::Picked(paths) = paths else {
                                return;
                            };
                            let paths: Vec<String> = paths
                                .into_iter()
                                .map(|path| path.to_string_lossy().to_string())
                                .collect();
                            view.update(cx, |this, cx| {
                                let added = this.add_attachment_paths(paths);
                                if added > 0 {
                                    my_gpui_kit::services::toast(
                                        cx,
                                        format!("已添加 {added} 个附件"),
                                        my_gpui_kit::services::ToastOptions {
                                            kind: Some(
                                                my_gpui_kit::services::FeedbackKind::Success,
                                            ),
                                            ..Default::default()
                                        },
                                    );
                                }
                                cx.notify();
                            });
                        },
                    );
                }),
        );
        bar = bar.child(
            my_gpui_kit::MyCheckbox::new("btw-inject-draft")
                .label("起草可注入主会话的指令")
                .checked(self.inject_draft)
                .disabled(busy)
                .on_change({
                    let view = view.clone();
                    move |checked, _, cx| {
                        view.update(cx, |this, cx| {
                            this.inject_draft = checked;
                            cx.notify();
                        });
                    }
                }),
        );
        bar = bar.child(div().flex_1());
        bar = bar.child(
            my_gpui_kit::MyButton::new("btw-ask")
                .label("提问")
                .primary()
                .small()
                .disabled(busy)
                .on_click({
                    let view = view.clone();
                    move |_, cx| {
                        view.update(cx, |this, cx| this.ask(cx));
                    }
                }),
        );
        compose = compose.child(bar);
        body = body.child(compose);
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
            .child(body)
    }
}

/// 侧问状态的中文文案（对齐 Tauri 版 `omp.btwStatus*`）。
pub fn status_label(status: &str) -> &'static str {
    match status {
        "running" => "回答中",
        "complete" => "已完成",
        "cancelled" => "已取消",
        "error" => "出错",
        "interrupted" => "已中断",
        _ => "未知",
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
    let turns: Vec<BtwTurn> = raw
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
    let status = raw
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    // 优先用记录里的 inject；落盘记录不带顶层 inject，从最新已完结轮次的
    // <inject> 块兜底提取（与 Tauri 版 parseBtwRecord 同口径）。
    let explicit = raw
        .get("inject")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    let latest_status = turns
        .last()
        .map(|turn| turn.status.as_str())
        .unwrap_or(status.as_str());
    let latest_answer = turns
        .last()
        .map(|turn| turn.answer.as_str())
        .unwrap_or(answer.as_str());
    let inject = explicit.or_else(|| {
        (latest_status == "complete")
            .then(|| extract_inject(latest_answer))
            .flatten()
    });
    Some(BtwRecord {
        id,
        question: raw
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        answer,
        status,
        inject,
        turns,
        error: raw
            .get("error")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned),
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

    #[test]
    fn follow_up_turns_expand_into_separate_qa_pairs() {
        let record = BtwRecord {
            id: "r1".into(),
            question: "首问".into(),
            answer: "首答".into(),
            status: "complete".into(),
            turns: vec![BtwTurn {
                question: "追问".into(),
                answer: "追答".into(),
                status: "complete".into(),
            }],
            ..Default::default()
        };
        let messages = expand_messages(&record);
        let questions: Vec<&str> = messages
            .iter()
            .filter(|message| !message.question.is_empty())
            .map(|message| message.question.as_str())
            .collect();
        let answers: Vec<&str> = messages
            .iter()
            .filter(|message| message.question.is_empty())
            .map(|message| message.answer.as_str())
            .collect();
        assert_eq!(questions, ["首问", "追问"]);
        assert_eq!(answers, ["首答", "追答"]);
    }

    #[test]
    fn inject_block_is_stripped_and_extracted() {
        let answer = "正文\n<inject>改用 rg 搜索</inject>\n尾声";
        assert_eq!(strip_inject(answer), "正文\n\n尾声");
        assert_eq!(
            extract_inject(answer).as_deref(),
            Some("改用 rg 搜索")
        );
        // 未闭合的块不拆，也不提取。
        assert_eq!(strip_inject("正文 <inject>未闭合"), "正文 <inject>未闭合");
        assert_eq!(extract_inject("正文 <inject>未闭合"), None);
        // 正文里提到标签字样不会误吞。
        assert_eq!(extract_inject("请用 <inject> 包裹指令"), None);
    }

    #[test]
    fn history_record_extracts_inject_from_closed_block() {
        let payload = json!({"records":[
            {"id":"a","question":"第一","answer":"正文\n<inject>执行步骤</inject>","status":"complete"}
        ]});
        let records = parse_history(&payload);
        assert_eq!(records[0].inject.as_deref(), Some("执行步骤"));
    }

    #[test]
    fn record_error_is_kept() {
        let payload = json!({"records":[
            {"id":"a","question":"第一","answer":"","status":"error","error":"模型不可用"}
        ]});
        let records = parse_history(&payload);
        assert_eq!(records[0].error.as_deref(), Some("模型不可用"));
        assert_eq!(records[0].latest_status(), "error");
        assert!(!records[0].running());
    }

    #[test]
    fn question_composes_attachments_into_body() {
        let question = compose_question("看看这个", &["F:/a.png".into(), "F:/b.txt".into()]);
        assert!(question.starts_with("看看这个"));
        assert!(question.contains(BTW_ATTACH_LABEL));
        assert!(question.contains("- F:/a.png"));
        assert!(question.contains("- F:/b.txt"));
        // 无附件时就是正文本身。
        assert_eq!(compose_question("只看正文", &[]), "只看正文");
    }

    #[test]
    fn attachment_paths_are_deduplicated() {
        let mut attachments: Vec<String> = Vec::new();
        assert_eq!(add_attachment_paths(&mut attachments, vec!["F:/a.png".into()]), 1);
        assert_eq!(add_attachment_paths(&mut attachments, vec!["F:/a.png".into()]), 0);
        assert_eq!(add_attachment_paths(&mut attachments, vec!["  ".into()]), 0);
        assert_eq!(add_attachment_paths(&mut attachments, vec!["F:/b.png".into()]), 1);
        assert_eq!(attachments.len(), 2);
    }
}
