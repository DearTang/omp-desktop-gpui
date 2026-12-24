//! 会话对话视图：基于 [`TranscriptStore`] 的行模型增量渲染，行数不变时只重测末行。
//!
//! 为什么不再每帧 `read(cx).transcripts.get(id).cloned()` 整份转录：大会话里每条
//! 消息都是一个闭包捕获整份 `Transcript`，流式帧到达时全部行重渲染，且旧实现只在
//! 数量变化时 reset，无法区分「工具分组 / 轮次小结 / 计划卡」这类结构行。行模型把
//! 结构计算挪到 store，视图只对变化的行调用 `ListState::splice`。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use gpui_component::scroll::ScrollableElement as _;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, Image, ImageFormat,
    InteractiveElement as _, IntoElement, ListAlignment, ListState, ObjectFit,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, TestSupportExt as _, Window,
};
use omp_core::plan_detect::PlanCard;
use omp_core::session_transcript::{Transcript, TranscriptMessage};
use omp_core::turn_stats::{format_duration_long, TurnSummary};

use crate::transcript_store::{RowKind, TranscriptRow, TranscriptStore};
use crate::workbench::{UiEvent, Workbench};

type ImageCache = Rc<RefCell<HashMap<String, Option<Arc<Image>>>>>;

pub struct TranscriptView {
    workbench: Entity<Workbench>,
    list: ListState,
    store: TranscriptStore,
    image_cache: ImageCache,
    lightbox: Option<String>,
    pulse: Option<(String, Instant)>,
    _sub: Subscription,
}

impl TranscriptView {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let list = ListState::new(0, ListAlignment::Bottom, px(320.0));
        list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
        let sub = cx.subscribe(&workbench, |this, _workbench, event: &UiEvent, cx| {
            if let UiEvent::JumpToMessage(id) = event {
                this.pulse = Some((id.clone(), Instant::now()));
                if let Some(index) = this.row_of_message(id, cx) {
                    this.list.scroll_to_reveal_item(index);
                }
                cx.notify();
            }
        });
        // 运行中的状态条计时每秒刷新一次；空闲时不触发重绘。
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(1))
                .await;
            let alive = this.update(cx, |view, cx| {
                let busy = {
                    let workbench = view.workbench.read(cx);
                    workbench
                        .active_id
                        .as_ref()
                        .and_then(|id| workbench.transcripts.get(id))
                        .is_some_and(|transcript| {
                            transcript.busy || transcript.awaiting_response || transcript.retrying
                        })
                };
                if busy {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
        Self {
            workbench,
            list,
            store: TranscriptStore::new(),
            image_cache: Rc::new(RefCell::new(HashMap::new())),
            lightbox: None,
            pulse: None,
            _sub: sub,
        }
    }

    fn row_of_message(&self, message_id: &str, cx: &App) -> Option<usize> {
        let workbench = self.workbench.read(cx);
        let active = workbench.active_id.as_ref()?;
        let transcript = workbench.transcripts.get(active)?;
        let message_index = transcript
            .messages
            .iter()
            .position(|message| message.id == message_id)?;
        self.store.rows().iter().position(|row| match &row.kind {
            RowKind::Message { index } => *index == message_index,
            RowKind::ToolGroup { indices } => indices.contains(&message_index),
            _ => false,
        })
    }

    fn sync(&mut self, cx: &App) {
        let workbench = self.workbench.read(cx);
        let active = workbench.active_id.clone();
        let Some(id) = active else {
            if !self.store.session().is_empty() {
                let empty = Transcript::default();
                if self.store.sync("", &empty).reset {
                    self.list.reset(0);
                }
            }
            return;
        };
        let Some(transcript) = workbench.transcripts.get(&id) else {
            if self.store.session() != id {
                let empty = Transcript::default();
                if self.store.sync(&id, &empty).reset {
                    self.list.reset(0);
                }
            }
            return;
        };
        let synced = self.store.sync(&id, transcript);
        if synced.reset {
            self.list.reset(self.store.rows().len());
            self.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
        } else if let Some(patch) = synced.patch {
            if patch.removed != 0 || patch.inserted != 0 {
                self.list.splice(
                    patch.start..patch.start + patch.removed,
                    patch.inserted,
                );
            }
        }
    }

    fn toggle(&mut self, session: &str, key: &str, cx: &mut Context<Self>) {
        self.store.toggle_expanded(session, key);
        cx.notify();
    }

    fn open_image(&mut self, uri: &str, cx: &mut Context<Self>) {
        self.lightbox = Some(uri.to_owned());
        cx.notify();
    }

    pub fn lightbox_open(&self) -> bool {
        self.lightbox.is_some()
    }

    pub fn close_lightbox(&mut self, cx: &mut Context<Self>) {
        self.lightbox = None;
        cx.notify();
    }
}

impl Render for TranscriptView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(cx);
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let session = self.store.session().to_owned();
        let now = now_ms();
        let total_duration = self.store.total_duration_ms(now);
        let total_tokens = self.store.total_tokens();
        let expand_all = self.store.expand_all(&session);
        let row_count = self.store.rows().len();
        let lightbox = self.lightbox.clone();
        let pulse = self.pulse.clone();
        let list = self.list.clone();
        let view = cx.entity();
        let workbench = self.workbench.clone();
        let image_cache = self.image_cache.clone();

        let (
            messages_count,
            error,
            status_label,
            status_color,
            model,
            thinking,
            context,
            context_color,
            queued,
        ) = {
            let wb = self.workbench.read(cx);
            let Some(transcript) = wb.transcripts.get(&session) else {
                return div().into_any_element();
            };
            let now = now_ms();
            let status = if transcript.compacting {
                transcript
                    .compaction_label
                    .clone()
                    .unwrap_or_else(|| "正在压缩上下文".to_string())
            } else if transcript.retrying {
                match (transcript.retry_attempt, transcript.retry_max) {
                    (Some(attempt), Some(max)) => format!("重试中 {attempt}/{max}"),
                    (Some(attempt), None) => format!("重试中（第 {attempt} 次）"),
                    _ => "重试中".to_string(),
                }
            } else if transcript.busy || transcript.awaiting_response {
                "运行中".to_string()
            } else {
                "空闲".to_string()
            };
            let color = if transcript.retrying || transcript.compacting {
                p.warning
            } else if transcript.busy || transcript.awaiting_response {
                p.accent
            } else {
                p.text_tertiary
            };
            let model = transcript
                .model
                .clone()
                .or_else(|| Some(wb.selected_model.clone()))
                .filter(|model| !model.is_empty());
            let context_pct = transcript.context_percent.or_else(|| {
                match (transcript.context_tokens, transcript.context_window) {
                    (Some(tokens), Some(window)) if window > 0 => {
                        Some(tokens as f64 / window as f64 * 100.0)
                    }
                    _ => None,
                }
            });
            let context = context_pct
                .map(|percent| format!("上下文 {:.0}%", percent))
                .or_else(|| match (transcript.context_tokens, transcript.context_window) {
                    (Some(tokens), None) => Some(format!("上下文 {tokens} tok")),
                    _ => None,
                });
            let context_color = match context_pct {
                Some(percent) if percent >= 85.0 => p.danger_text,
                Some(percent) if percent >= 60.0 => p.warning_text,
                _ => p.text_tertiary,
            };
            let thinking = transcript
                .thinking_level
                .clone()
                .or_else(|| Some(wb.thinking.clone()))
                .filter(|level| !level.is_empty());
            let queued = wb.active_queue().len() as u32 + transcript.queued_count;
            let _ = now;
            (
                transcript.messages.len(),
                transcript.last_error.clone(),
                status,
                color,
                model,
                thinking,
                context,
                context_color,
                queued,
            )
        };

        let session_for_rows = session.clone();
        let view_for_list = view.clone();
        let workbench_for_list = workbench.clone();
        let image_cache_for_list = image_cache.clone();
        let pulse_for_list = pulse.clone();
        let list_el = my_gpui_kit::list(list, move |index, _window, cx| {
            let Some(row) = view_for_list.read(cx).store.rows().get(index).cloned() else {
                return div().into_any_element();
            };
            // 只克隆当前行需要的消息，渲染期间不再持有转录的读借用（闭包里还要可变借用 App）。
            let data = {
                let workbench = workbench_for_list.read(cx);
                let Some(transcript) = workbench.transcripts.get(&session_for_rows) else {
                    return div().into_any_element();
                };
                match &row.kind {
                    RowKind::Message { index } => transcript
                        .messages
                        .get(*index)
                        .cloned()
                        .map(RowData::Message),
                    RowKind::ToolGroup { indices } => {
                        let messages: Vec<TranscriptMessage> = indices
                            .iter()
                            .filter_map(|index| transcript.messages.get(*index).cloned())
                            .collect();
                        (!messages.is_empty()).then_some(RowData::Tools(messages))
                    }
                    RowKind::TurnSummary { summary } => Some(RowData::Summary(summary.clone())),
                    RowKind::PlanCard { card } => Some(RowData::Plan(card.clone())),
                    RowKind::Waiting => Some(RowData::Waiting),
                }
            };
            let Some(data) = data else {
                return div().into_any_element();
            };
            render_row(
                &row,
                data,
                &session_for_rows,
                &view_for_list,
                &workbench_for_list,
                &image_cache_for_list,
                &pulse_for_list,
                cx,
            )
        });

        let list = if row_count == 0 {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(p.text_tertiary)
                .child("当前会话还没有消息")
                .into_any_element()
        } else {
            list_el.flex_1().min_h_0().into_any_element()
        };

        let status_bar = div()
            .id("transcript-status-bar")
            .test_support()
            .h(px(36.0))
            .flex_shrink_0()
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().w(px(7.0)).h(px(7.0)).rounded(px(999.0)).bg(status_color))
                    .child(div().text_xs().text_color(p.text_secondary).child(status_label)),
            )
            .when_some(model, |this, model| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(model),
                )
            })
            .when_some(thinking, |this, thinking| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("思考 {thinking}")),
                )
            })
            .when_some(context, |this, context| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(context_color)
                        .child(context),
                )
            })
            .when(total_duration > 0, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("本会话 {}", format_duration_long(total_duration))),
                )
            })
            .when(total_tokens > 0, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("{total_tokens} tok")),
                )
            })
            .when(queued > 0, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.warning_text)
                        .child(format!("排队 {queued}")),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(format!("{messages_count} 条消息")),
            )
            .child(
                my_gpui_kit::MyButton::new("transcript-expand-all")
                    .label(if expand_all { "收起全部" } else { "展开全部" })
                    .small()
                    .on_click({
                        let view = view.clone();
                        let session = session.clone();
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.store.toggle_expand_all(&session);
                                cx.notify();
                            });
                        }
                    }),
            );

        let mut root = div()
            .id("transcript-view")
            .test_support()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(status_bar);
        if let Some(error) = error {
            root = root.child(
                div()
                    .mx_4()
                    .mt_2()
                    .px_3()
                    .py_2()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.danger)
                    .bg(p.danger_subtle)
                    .text_xs()
                    .text_color(p.danger_text)
                    .whitespace_normal()
                    .child(error),
            );
        }
        root = root.child(list);

        if let Some(uri) = lightbox {
            root = root.child(lightbox_overlay(
                &uri,
                view.clone(),
                &image_cache,
                cx,
            ));
        }
        root.into_any_element()
    }
}

enum RowData {
    Message(TranscriptMessage),
    Tools(Vec<TranscriptMessage>),
    Summary(TurnSummary),
    Plan(PlanCard),
    Waiting,
}

#[allow(clippy::too_many_arguments)]
fn render_row(
    row: &TranscriptRow,
    data: RowData,
    session: &str,
    view: &Entity<TranscriptView>,
    workbench_entity: &Entity<Workbench>,
    cache: &ImageCache,
    pulse: &Option<(String, Instant)>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    match data {
        RowData::Message(message) => {
            let think_key = format!("{}:think", row.key);
            let think_open = view.read(cx).store.is_expanded(session, &think_key);
            let pulsing = pulse.as_ref().is_some_and(|(id, started)| {
                id == &message.id && started.elapsed() < Duration::from_millis(1400)
            });
            message_row(
                &message,
                think_open,
                pulsing,
                &think_key,
                session,
                view,
                cache,
                cx,
            )
        }
        RowData::Tools(messages) => {
            let pulsing = messages.iter().any(|message| {
                pulse.as_ref().is_some_and(|(id, started)| {
                    id == &message.id && started.elapsed() < Duration::from_millis(1400)
                })
            });
            tool_group_row(row, &messages, pulsing, session, view, cache, cx)
        }
        RowData::Summary(summary) => turn_summary_row(&summary, cx),
        RowData::Plan(card) => plan_card_row(&card, workbench_entity, cx),
        RowData::Waiting => waiting_row(cx),
    }
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn message_row(
    message: &TranscriptMessage,
    think_open: bool,
    pulsing: bool,
    think_key: &str,
    session: &str,
    view: &Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let streaming = message.streaming;
    let interrupted = message.interrupted;
    let bubble_border = if pulsing { p.accent } else { p.border_subtle };

    match message.role.as_str() {
        "user" => {
            let mut bubble = div()
                .id(SharedString::from(format!("msg-{}", message.id)))
                .test_support()
                .max_w(px(680.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(bubble_border)
                .bg(p.accent_subtle)
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .gap_2();
            if !message.text.trim().is_empty() {
                bubble = bubble.child(
                    div()
                        .text_sm()
                        .text_color(p.text_primary)
                        .whitespace_normal()
                        .child(message.text.clone()),
                );
            }
            if !message.images.is_empty() {
                bubble = bubble.child(image_strip(
                    &message.images,
                    &message.id,
                    cache,
                    view,
                    cx,
                ));
            }
            div()
                .w_full()
                .px_4()
                .py_2()
                .flex()
                .justify_end()
                .child(bubble)
                .into_any_element()
        }
        "assistant" => {
            let mut column = div()
                .id(SharedString::from(format!("msg-{}", message.id)))
                .test_support()
                .w_full()
                .flex()
                .flex_col()
                .gap_2();
            if !message.thinking.trim().is_empty() {
                let expanded = think_open;
                let mut block = div()
                    .id(SharedString::from(format!("thinking-{}", message.id)))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!(
                                "{}思考 · {} 字",
                                if expanded { "▾ " } else { "▸ " },
                                message.thinking.chars().count()
                            )),
                    )
                    .on_click({
                        let key = think_key.to_owned();
                        let session = session.to_owned();
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.toggle(&session, &key, cx));
                        }
                    });
                if expanded {
                    block = block.child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .whitespace_normal()
                            .child(message.thinking.clone()),
                    );
                }
                column = column.child(block);
            }
            if !message.text.trim().is_empty() {
                column = column.child(
                    my_gpui_kit::ext::markdown::Markdown::new(
                        SharedString::from(format!("md-{}", message.id)),
                        SharedString::from(message.text.clone()),
                    )
                    .selectable(true),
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
            let mut footer = div().flex().items_center().gap_2().child(
                my_gpui_kit::MyIconButton::new(
                    SharedString::from(format!("copy-{}", message.id)),
                    "CopyDocument",
                )
                .size(px(18.0))
                .accessibility_label("复制")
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
                }),
            );
            if streaming {
                footer = footer.child(
                    div()
                        .text_xs()
                        .text_color(p.accent)
                        .child("生成中…"),
                );
            } else if message.stop_reason.as_deref() == Some("error") {
                footer = footer.child(
                    div()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child("本轮以错误结束"),
                );
            } else if interrupted {
                footer = footer.child(
                    div()
                        .text_xs()
                        .text_color(p.warning_text)
                        .child("已中断"),
                );
            } else if matches!(
                message.stop_reason.as_deref(),
                Some("length") | Some("max_tokens")
            ) {
                footer = footer.child(
                    div()
                        .text_xs()
                        .text_color(p.warning_text)
                        .child("输出已截断"),
                );
            }
            column = column.child(footer);
            div()
                .w_full()
                .px_4()
                .py_2()
                .flex()
                .justify_start()
                .child(column)
                .into_any_element()
        }
        _ => div()
            .id(SharedString::from(format!("msg-{}", message.id)))
            .test_support()
            .mx_4()
            .my_1()
            .px_3()
            .py_1()
            .rounded(px(8.0))
            .border_1()
            .border_color(if message.is_error { p.danger } else { p.border_subtle })
            .bg(p.bg_surface)
            .text_xs()
            .text_color(if message.is_error {
                p.danger_text
            } else {
                p.text_secondary
            })
            .whitespace_normal()
            .child(message.text.clone())
            .into_any_element(),
    }
}

fn tool_group_row(
    row: &TranscriptRow,
    messages: &[TranscriptMessage],
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    if messages.len() == 1 {
        let message = &messages[0];
        let key = format!("{}:tool", row.key);
        let expanded = view.read(cx).store.is_expanded(session, &key);
        return tool_card(message, expanded, &key, pulsing, session, view, cache, cx);
    }
    let group_open = view.read(cx).store.is_expanded(session, &row.key);
    let running = messages
        .iter()
        .filter(|message| message.tool_status.as_deref() == Some("running"))
        .count();
    let failed = messages.iter().filter(|message| message.is_error).count();
    let summary = if failed > 0 {
        format!("{} 个工具调用 · {failed} 个失败", messages.len())
    } else if running > 0 {
        format!("{} 个工具调用 · {running} 个运行中", messages.len())
    } else {
        format!("{} 个工具调用", messages.len())
    };
    let mut container = div()
        .id(SharedString::from(format!("tool-group-{}", row.key)))
        .test_support()
        .mx_4()
        .my_2()
        .flex()
        .flex_col()
        .gap_1()
        .border_1()
        .border_color(if pulsing { p.accent } else { p.border_subtle })
        .rounded(px(8.0))
        .bg(p.bg_surface);
    container = container.child(
        div()
            .id(SharedString::from(format!("tool-group-header-{}", row.key)))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .cursor_pointer()
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(summary),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if group_open { "▾" } else { "▸" }),
            )
            .on_click({
                let key = row.key.clone();
                let session = session.to_owned();
                let view = view.clone();
                move |_, _, cx| {
                    view.update(cx, |this, cx| this.toggle(&session, &key, cx));
                }
            }),
    );
    if group_open {
        for message in messages {
            let key = format!("{}:tool:{}", row.key, message.id);
            let expanded = view.read(cx).store.is_expanded(session, &key);
            container = container.child(
                div().px_2().child(tool_card(
                    message,
                    expanded,
                    &key,
                    false,
                    session,
                    view,
                    cache,
                    cx,
                )),
            );
        }
    }
    container.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn tool_card(
    message: &TranscriptMessage,
    expanded: bool,
    toggle_key: &str,
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let name = message.tool_name.as_deref().unwrap_or("工具");
    let running = message.tool_status.as_deref() == Some("running");
    let verb = if message.is_error {
        "执行失败"
    } else if running {
        "正在执行"
    } else {
        "已执行"
    };
    let summary = tool_summary(name, message.tool_args.as_ref());
    let stats = edit_stats(&message.tool_result);
    let duration = message
        .duration_ms
        .filter(|_| !running)
        .map(format_duration);
    let mut header = div()
        .id(SharedString::from(format!("tool-header-{}", message.id)))
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .cursor_pointer()
        .child(
            div()
                .text_xs()
                .text_color(if message.is_error {
                    p.danger_text
                } else {
                    p.text_tertiary
                })
                .child(format!("{} · {verb}", short_tool_name(name))),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_xs()
                .text_color(p.text_secondary)
                .child(summary),
        );
    if let Some((added, removed)) = stats {
        header = header.child(
            div()
                .text_xs()
                .text_color(p.success_text)
                .child(format!("+{added} -{removed}")),
        );
    }
    if let Some(duration) = duration {
        header = header.child(div().text_xs().text_color(p.text_tertiary).child(duration));
    }
    header = header.child(
        div()
            .text_xs()
            .text_color(p.text_tertiary)
            .child(if expanded { "▾" } else { "▸" }),
    );
    let mut card = div()
        .id(SharedString::from(format!("tool-card-{}", message.id)))
        .test_support()
        .w_full()
        .pb_2()
        .rounded(px(8.0))
        .border_1()
        .border_color(if message.is_error {
            p.danger
        } else if pulsing {
            p.accent
        } else {
            p.border_subtle
        })
        .bg(p.bg_surface)
        .flex()
        .flex_col()
        .child(header.on_click({
            let key = toggle_key.to_owned();
            let session = session.to_owned();
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.toggle(&session, &key, cx));
            }
        }));
    if !message.images.is_empty() {
        card = card.child(
            div().px_3().pb_2().child(image_strip(
                &message.images,
                &message.id,
                cache,
                view,
                cx,
            )),
        );
    }
    if expanded {
        if let Some(args) = message.tool_args.as_ref() {
            let pretty = serde_json::to_string_pretty(args).unwrap_or_else(|_| args.to_string());
            card = card.child(
                div()
                    .mx_3()
                    .mb_2()
                    .p_2()
                    .rounded(px(6.0))
                    .bg(p.bg_base)
                    .text_xs()
                    .font_family("Consolas")
                    .whitespace_normal()
                    .child(pretty),
            );
        }
        if !message.tool_result.is_empty() {
            card = card.child(
                div()
                    .id(SharedString::from(format!("tool-output-{}", message.id)))
                    .mx_3()
                    .mb_2()
                    .p_2()
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .rounded(px(6.0))
                    .bg(p.bg_base)
                    .text_xs()
                    .font_family("Consolas")
                    .whitespace_normal()
                    .child(message.tool_result.clone()),
            );
        }
        if message.tool_result.is_empty()
            && message.tool_args.is_none()
            && message.images.is_empty()
        {
            card = card.child(
                div()
                    .mx_3()
                    .mb_2()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("这次调用没有留下参数或输出"),
            );
        }
    }
    card.into_any_element()
}

fn turn_summary_row(summary: &TurnSummary, cx: &mut App) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let duration = if summary.running {
        (now_ms() - summary.start_at).max(0)
    } else {
        summary.duration_ms
    };
    let color = if summary.running {
        p.warning_text
    } else {
        p.success_text
    };
    let mut line = div()
        .id(SharedString::from(format!("turn-{}", summary.anchor_id)))
        .test_support()
        .mx_4()
        .my_1()
        .flex()
        .items_center()
        .gap_2()
        .text_xs()
        .text_color(color)
        .child(format!(
            "{}本轮小结 · {}",
            if summary.running { "进行中 · " } else { "" },
            format_duration_long(duration)
        ));
    if let Some(tokens) = summary.tokens {
        let per_second = omp_core::turn_stats::average_tokens_per_second(
            tokens,
            duration.max(1),
        );
        line = line.child(format!("· {tokens} tok"));
        if per_second > 0.0 {
            line = line.child(format!("· {per_second:.1} tok/s"));
        }
    }
    line.into_any_element()
}

fn plan_card_row(
    card: &PlanCard,
    workbench: &Entity<Workbench>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let lines: Vec<String> = card.text.lines().map(|line| line.to_string()).collect();
    let preview = if lines.len() > 12 {
        let head: Vec<String> = lines.iter().take(12).cloned().collect();
        format!("{}\n… 其余 {} 行", head.join("\n"), lines.len() - 12)
    } else {
        card.text.clone()
    };
    let mut body = div()
        .id(SharedString::from(format!("plan-{}", card.plan_id)))
        .test_support()
        .mx_4()
        .my_2()
        .p_3()
        .rounded(px(10.0))
        .border_1()
        .border_color(if card.pending { p.accent } else { p.border_subtle })
        .bg(p.bg_surface)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text_primary)
                        .child(if card.pending { "待确认的计划" } else { "实施计划" }),
                )
                .when(card.pending, |this| {
                    this.child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded(px(999.0))
                            .bg(p.accent_subtle)
                            .text_xs()
                            .text_color(p.accent)
                            .child("待确认"),
                    )
                }),
        )
        .child(
            div()
                .p_2()
                .rounded(px(6.0))
                .bg(p.bg_base)
                .text_xs()
                .text_color(p.text_secondary)
                .whitespace_normal()
                .child(preview),
        );
    if card.pending {
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    my_gpui_kit::MyButton::new(SharedString::from(format!(
                        "plan-confirm-{}",
                        card.plan_id
                    )))
                    .label("按计划执行")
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
                    .label("调整建议")
                    .on_click({
                        let workbench = workbench.clone();
                        move |window, cx| {
                            workbench.update(cx, |wb, cx| {
                                wb.focus_draft("请调整计划：", window, cx);
                            });
                        }
                    }),
                ),
        );
    }
    body.into_any_element()
}

fn waiting_row(cx: &mut App) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    div()
        .id("transcript-waiting")
        .test_support()
        .mx_4()
        .my_2()
        .px_3()
        .py_2()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.bg_surface)
        .flex()
        .items_center()
        .gap_2()
        .child(div().w(px(6.0)).h(px(6.0)).rounded(px(999.0)).bg(p.accent))
        .child(
            div()
                .text_xs()
                .text_color(p.text_secondary)
                .child("等待模型响应…"),
        )
        .into_any_element()
}

fn image_strip(
    images: &[String],
    id_prefix: &str,
    cache: &ImageCache,
    view: &Entity<TranscriptView>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(images.iter().enumerate().map(|(index, uri)| {
            let key = format!("{id_prefix}-{index}");
            thumbnail(uri, &key, cache, view, cx)
        }))
        .into_any_element()
}

fn thumbnail(
    uri: &str,
    key: &str,
    cache: &ImageCache,
    view: &Entity<TranscriptView>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let content: my_gpui_kit::AnyElement = match cached_image(cache, uri) {
        Some(image) => my_gpui_kit::img(image)
            .object_fit(ObjectFit::Cover)
            .w(px(96.0))
            .h(px(72.0))
            .into_any_element(),
        None => my_gpui_kit::img(SharedString::from(uri.to_string()))
            .object_fit(ObjectFit::Cover)
            .w(px(96.0))
            .h(px(72.0))
            .into_any_element(),
    };
    div()
        .id(SharedString::from(format!("thumb-{key}")))
        .w(px(96.0))
        .h(px(72.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(p.border_subtle)
        .overflow_hidden()
        .cursor_pointer()
        .child(content)
        .on_click({
            let uri = uri.to_owned();
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.open_image(&uri, cx));
            }
        })
        .into_any_element()
}

fn lightbox_overlay(
    uri: &str,
    view: Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let content: my_gpui_kit::AnyElement = match cached_image(cache, uri) {
        Some(image) => my_gpui_kit::img(image)
            .object_fit(ObjectFit::Contain)
            .max_w(px(1100.0))
            .max_h(px(820.0))
            .into_any_element(),
        None => my_gpui_kit::img(SharedString::from(uri.to_string()))
            .object_fit(ObjectFit::Contain)
            .max_w(px(1100.0))
            .max_h(px(820.0))
            .into_any_element(),
    };
    div()
            .id("transcript-image-lightbox")
            .test_support()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(my_gpui_kit::rgba(0x000000b8))
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.close_lightbox(cx));
            }
        })
        .child(content)
        .child(
            div()
                .absolute()
                .top_2()
                .right_2()
                .child(
                    my_gpui_kit::MyIconButton::new("transcript-lightbox-close", "Close")
                        .size(px(28.0))
                        .accessibility_label("关闭图片预览")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| this.close_lightbox(cx));
                            }
                        }),
                ),
        )
        .child(
            div()
                .absolute()
                .bottom_2()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded(px(999.0))
                        .bg(my_gpui_kit::rgba(0x000000a0))
                        .text_xs()
                        .text_color(p.text_primary)
                        .child("点击空白处或按 Esc 关闭"),
                ),
        )
        .into_any_element()
}

fn cached_image(cache: &ImageCache, uri: &str) -> Option<Arc<Image>> {
    if let Some(found) = cache.borrow().get(uri) {
        return found.clone();
    }
    let parsed = decode_data_image(uri);
    cache.borrow_mut().insert(uri.to_owned(), parsed.clone());
    parsed
}

fn decode_data_image(uri: &str) -> Option<Arc<Image>> {
    let rest = uri.strip_prefix("data:")?;
    let (header, payload) = rest.split_once(";base64,")?;
    let format = match header {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        "image/gif" => ImageFormat::Gif,
        "image/bmp" => ImageFormat::Bmp,
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.as_bytes())
        .ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 工具名去掉命名空间前缀，只留最后一段。
pub fn short_tool_name(name: &str) -> &str {
    name.rsplit(['.', '/', ':']).next().unwrap_or(name)
}

/// 工具卡摘要：路径 > 命令 > 查询 > 模式，都没有时退回参数首行。
pub fn tool_summary(name: &str, args: Option<&serde_json::Value>) -> String {
    let Some(args) = args else {
        return name.to_string();
    };
    for key in [
        "file_path",
        "notebook_path",
        "path",
        "command",
        "cmd",
        "pattern",
        "query",
        "url",
        "description",
    ] {
        if let Some(value) = args.get(key).and_then(serde_json::Value::as_str) {
            let line = value.lines().next().unwrap_or(value);
            return line.chars().take(120).collect();
        }
    }
    let text = args.to_string();
    text.chars().take(120).collect()
}

/// 从工具输出里解析改动行数：`+N -M`、`N insertions(+), M deletions(-)`。
pub fn edit_stats(output: &str) -> Option<(usize, usize)> {
    let mut added = None;
    let mut removed = None;
    for token in output.split_whitespace() {
        if let Some(rest) = token.strip_prefix('+') {
            if let Ok(value) = rest.parse::<usize>() {
                added = Some(value);
            }
        } else if let Some(rest) = token.strip_prefix('-') {
            if let Ok(value) = rest.parse::<usize>() {
                removed = Some(value);
            }
        }
    }
    if let (Some(added), Some(removed)) = (added, removed) {
        return Some((added, removed));
    }
    let insertions = output
        .split_whitespace()
        .position(|token| token.starts_with("insertion"))
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| output.split_whitespace().nth(index))
        .and_then(|token| token.parse::<usize>().ok());
    let deletions = output
        .split_whitespace()
        .position(|token| token.starts_with("deletion"))
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| output.split_whitespace().nth(index))
        .and_then(|token| token.parse::<usize>().ok());
    match (insertions, deletions) {
        (Some(added), Some(removed)) => Some((added, removed)),
        (Some(added), None) => Some((added, 0)),
        _ => None,
    }
}

fn format_duration(ms: i64) -> String {
    if ms < 1000 {
        format!("{ms} 毫秒")
    } else if ms < 60_000 {
        format!("{:.1} 秒", ms as f64 / 1000.0)
    } else {
        format!("{} 分 {} 秒", ms / 60_000, (ms % 60_000) / 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summary_prefers_path_then_command() {
        assert_eq!(
            tool_summary(
                "Edit",
                Some(&json!({"file_path": "src/a.rs", "command": "x"}))
            ),
            "src/a.rs"
        );
        assert_eq!(
            tool_summary("Bash", Some(&json!({"command": "cargo test\nmore"}))),
            "cargo test"
        );
        assert_eq!(tool_summary("Read", None), "Read");
    }

    #[test]
    fn edit_stats_reads_both_formats() {
        assert_eq!(edit_stats("done +12 -3"), Some((12, 3)));
        assert_eq!(
            edit_stats("1 file changed, 4 insertions(+), 2 deletions(-)"),
            Some((4, 2))
        );
        assert_eq!(edit_stats("no numbers here"), None);
    }

    #[test]
    fn short_name_drops_namespace() {
        assert_eq!(short_tool_name("mcp.server.read_file"), "read_file");
        assert_eq!(short_tool_name("Bash"), "Bash");
    }

    #[my_gpui_kit::test]
    fn renders_status_plan_tools_and_turn_summary(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-transcript-test",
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
            omp_executable: Some("omp.exe".into()),
            install_state: crate::app::InstallState::Ready,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let workbench_cell = Rc::new(RefCell::new(None));
        let workbench_build = workbench_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                my_gpui_kit::component::Root::new(wb, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        cx.run_until_parked();

        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.model = Some("test-model".into());
        transcript.thinking_level = Some("high".into());
        transcript.context_tokens = Some(12_000);
        transcript.context_window = Some(80_000);
        transcript.context_percent = Some(15.0);
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "帮我优化会话窗口".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "t1".into(),
                role: "tool".into(),
                text: "读取完成".into(),
                tool_name: Some("read_file".into()),
                tool_status: Some("success".into()),
                tool_args: Some(serde_json::json!({"path": "src/main.rs"})),
                tool_result: "fn main() {}".into(),
                created_at: base + 100,
                completed_at: Some(base + 400),
                duration_ms: Some(300),
                ..Default::default()
            },
            TranscriptMessage {
                id: "t2".into(),
                role: "tool".into(),
                text: "检查完成".into(),
                tool_name: Some("shell".into()),
                tool_status: Some("success".into()),
                tool_args: Some(serde_json::json!({"command": "cargo check"})),
                tool_result: "ok".into(),
                created_at: base + 500,
                completed_at: Some(base + 900),
                duration_ms: Some(400),
                ..Default::default()
            },
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                text: "## 实施计划\n\n- 第一步\n- 第二步".into(),
                created_at: base + 1_000,
                completed_at: Some(base + 5_000),
                usage: Some(420),
                ..Default::default()
            },
        ];

        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "会话窗口优化".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        // 虚拟列表第一帧测量行高，第二帧才把可见行登记到测试树。
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update_window(window, |_, window, _| {
            if let Ok(path) = std::env::var("GPUI_TRANSCRIPT_SCREENSHOT") {
                if let Ok(image) = window.render_to_image() {
                    let _ = image.save(path);
                }
            }
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            for id in [
                "transcript-status-bar",
                "msg-u1",
                "msg-a1",
                "tool-group-tools:1:t1",
                "turn-a1",
                "plan-a1",
                "plan-confirm-a1",
            ] {
                assert!(window.try_find(id).is_some(), "missing {id}");
            }
            assert!(window.try_find("transcript-waiting").is_none());
        })
        .unwrap();
    }
}
