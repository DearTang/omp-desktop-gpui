//! 会话对话视图：基于 [`TranscriptStore`] 的行模型增量渲染，行数不变时只重测末行。
//!
//! 展示口径对齐 Tauri 版 `TranscriptPane` / `MessageRow` / `ToolCard` / `ToolGroupRow`：
//! 用户消息是左侧强调竖线 + `>` 引导的整宽块；助手消息无气泡，思考折叠 + Markdown
//! + 中断提示 + 内嵌工具卡；相邻读/搜类工具（≥2 且非失败）收成紧凑组行；最新一轮
//! 工具卡默认展开、老轮次默认折叠；超长正文按段落折叠；轮末显示 Tokens / 耗时胶囊。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use gpui_component::scroll::ScrollableElement as _;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, FontWeight, Image, ImageFormat,
    InteractiveElement as _, IntoElement, ListAlignment, ListState, ObjectFit,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, TestSupportExt as _, Window,
};
use omp_core::plan_detect::PlanCard;
use omp_core::session_transcript::{
    ToolFileOutput, ToolTruncation, Transcript, TranscriptMessage,
};
use omp_core::turn_stats::{
    average_tokens_per_second, format_duration_long, format_token_count,
    format_tokens_per_second, TurnSummary,
};

use crate::transcript_store::{RowKind, TranscriptRow, TranscriptStore};
use crate::workbench::{strip_mode_directives, UiEvent, Workbench};

type ImageCache = Rc<RefCell<HashMap<String, Option<Arc<Image>>>>>;

pub struct TranscriptView {
    workbench: Entity<Workbench>,
    list: ListState,
    store: TranscriptStore,
    image_cache: ImageCache,
    lightbox: Option<String>,
    pulse: Option<(String, Instant)>,
    waiting_started: Option<Instant>,
    exporting_html: bool,
    full_render: bool,
    pinned: bool,
    status_hide_level: u8,
    _sub: Subscription,
}

impl TranscriptView {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        // 对齐 Tauri：内容不足一屏时贴顶（左上）排列；溢出后靠 FollowMode::Tail 仍自动贴底跟随。
        let list = ListState::new(0, ListAlignment::Top, px(320.0));
        list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
        let scroll_view = cx.weak_entity();
        list.set_scroll_handler(move |event, _window, cx| {
            let pinned = event.is_following_tail;
            if let Some(view) = scroll_view.upgrade() {
                view.update(cx, |view, cx| {
                    if view.pinned != pinned {
                        view.pinned = pinned;
                        cx.notify();
                    }
                });
            }
        });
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
                    let live = workbench.live_turn_active(now_ms());
                    let timed = workbench
                        .active_id
                        .as_ref()
                        .and_then(|id| workbench.transcripts.get(id))
                        .is_some_and(|transcript| {
                            transcript.busy
                                || transcript.awaiting_response
                                || transcript.retrying
                                || transcript.retry_in_flight
                                || transcript.retry_deadline.is_some()
                                || transcript.history_loading
                                || transcript.recovery_phase.is_some()
                        });
                    live || timed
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
            waiting_started: None,
            exporting_html: false,
            full_render: false,
            pinned: true,
            status_hide_level: 0,
            _sub: sub,
        }
    }

    pub(crate) fn collapse_state(&self, session: &str, key: &str, default: bool) -> bool {
        self.store.is_expanded_with_default(session, key, default)
    }

    pub(crate) fn set_collapse(&mut self, session: &str, key: &str, expanded: bool) {
        self.store.set_collapse(session, key, expanded);
        self.remeasure_rows();
    }

    pub(crate) fn workbench_entity(&self) -> &Entity<Workbench> {
        &self.workbench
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
            RowKind::Assistant { message, tools, .. } => {
                *message == message_index || tools.contains(&message_index)
            }
            RowKind::ToolGroup { indices, .. } => indices.contains(&message_index),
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
        let prose_only = workbench
            .session_ui
            .peek(&id)
            .is_some_and(|state| state.prose_only);
        let force_expanded = workbench
            .session_ui
            .peek(&id)
            .and_then(|state| state.force_expanded);
        let force_changed = self.store.set_force_expanded(&id, force_expanded);
        let synced = self.store.sync_with_prose(&id, transcript, prose_only);
        if synced.reset {
            self.list.reset(self.store.rows().len());
            self.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
        } else if let Some(patch) = synced.patch {
            if patch.removed != 0 || patch.inserted != 0 {
                self.list.splice(
                    patch.start..patch.start + patch.removed,
                    patch.inserted,
                );
            } else if force_changed {
                self.remeasure_rows();
            }
        } else if force_changed {
            self.remeasure_rows();
        }
    }

    fn remeasure_rows(&self) {
        let count = self.store.rows().len();
        if count > 0 {
            self.list.remeasure_items(0..count);
        }
    }

    fn toggle(&mut self, session: &str, key: &str, default: bool, cx: &mut Context<Self>) {
        self.store.toggle_expanded_with_default(session, key, default);
        self.remeasure_rows();
        cx.notify();
    }

    fn open_image(&mut self, uri: &str, cx: &mut Context<Self>) {
        self.lightbox = Some(uri.to_owned());
        cx.notify();
    }

    pub fn exporting_html(&self) -> bool {
        self.exporting_html
    }

    pub fn set_exporting_html(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.exporting_html = busy;
        cx.notify();
    }

    pub(crate) fn sync_force_expanded(&mut self, cx: &App) {
        let session = self.store.session().to_owned();
        let value = self
            .workbench
            .read(cx)
            .session_ui
            .peek(&session)
            .and_then(|state| state.force_expanded);
        if self.store.set_force_expanded(&session, value) {
            self.remeasure_rows();
        }
    }

    pub(crate) fn total_duration_ms(&self, now: i64) -> i64 {
        self.store.total_duration_ms(now)
    }

    pub(crate) fn total_tokens(&self) -> i64 {
        self.store.total_tokens()
    }

    pub fn lightbox_open(&self) -> bool {
        self.lightbox.is_some()
    }

    pub fn close_lightbox(&mut self, cx: &mut Context<Self>) {
        self.lightbox = None;
        cx.notify();
    }

    pub fn row_count(&self) -> usize {
        self.store.rows().len()
    }

    pub fn full_render_enabled(&self) -> bool {
        self.full_render
    }

    pub fn is_pinned(&self) -> bool {
        self.pinned
    }

    fn waiting_started(&mut self) -> Option<Instant> {
        if self
            .store
            .rows()
            .iter()
            .any(|row| matches!(row.kind, RowKind::Waiting))
        {
            Some(*self.waiting_started.get_or_insert_with(Instant::now))
        } else {
            self.waiting_started = None;
            None
        }
    }

    pub fn toggle_full_render(&mut self, cx: &mut Context<Self>) {
        self.full_render = !self.full_render;
        cx.notify();
    }

    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
        self.list.scroll_to_end();
        self.pinned = true;
        cx.notify();
    }
}

impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(cx);
        let waiting_started = self.waiting_started();
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let session = self.store.session().to_owned();
        let row_count = self.store.rows().len();
        let lightbox = self.lightbox.clone();
        let pulse = self.pulse.clone();
        let list = self.list.clone();
        let view = cx.entity();
        let workbench = self.workbench.clone();
        let image_cache = self.image_cache.clone();

        let (error, starting) = {
            let wb = self.workbench.read(cx);
            let Some(transcript) = wb.transcripts.get(&session) else {
                return div().into_any_element();
            };
            let starting = wb.is_session_starting(&session)
                && transcript.messages.is_empty()
                && !transcript.busy
                && !transcript.awaiting_response
                && !transcript.compacting
                && !transcript.retrying
                && transcript.last_error.is_none();
            (transcript.last_error.clone(), starting)
        };

        let session_for_rows = session.clone();
        let view_for_list = view.clone();
        let workbench_for_list = workbench.clone();
        let image_cache_for_list = image_cache.clone();
        let pulse_for_list = pulse.clone();
        let waiting_started_for_list = waiting_started;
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
                let live =
                    transcript.busy || transcript.awaiting_response || transcript.retrying;
                build_row_data(&row, transcript, live)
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
                waiting_started_for_list,
                cx,
            )
        });

        let (history_loading, history_loaded, history_total, history_error, recovery_failed) = {
            let wb = self.workbench.read(cx);
            match wb.transcripts.get(&session) {
                Some(transcript) => (
                    transcript.history_loading,
                    transcript.history_loaded.unwrap_or(0),
                    transcript.history_total.unwrap_or(0),
                    transcript.history_error.clone(),
                    transcript.recovery_phase.as_deref() == Some("failed"),
                ),
                None => (false, 0, 0, None, false),
            }
        };
        let list = if row_count == 0 {
            if starting {
                // 对齐 Tauri：启动提示贴在消息区顶部居中，无边框卡片，不占据整块垂直中心。
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt_4()
                    .child(
                        div()
                            .id("transcript-starting")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded(px(999.0))
                                    .bg(p.accent),
                            )
                            .child("正在启动会话…"),
                    )
                    .into_any_element()
            } else if let Some(error) = history_error {
                let workbench = workbench.clone();
                div()
                    .id("transcript-history-error")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_sm()
                    .text_color(p.danger_text)
                    .child(format!("历史加载失败：{error}"))
                    .child(
                        my_gpui_kit::MyButton::new("transcript-history-retry-empty")
                            .label("重试")
                            .small()
                            .on_click(move |_, cx| {
                                let task_id = workbench
                                    .read(cx)
                                    .active_id
                                    .clone()
                                    .unwrap_or_default();
                                workbench.update(cx, |wb, cx| {
                                    let _ = wb.actor.send(
                                        crate::session_actor::Command::ReloadHistory {
                                            task_id,
                                            full: false,
                                        },
                                    );
                                    cx.notify();
                                });
                            }),
                    )
                    .into_any_element()
            } else if history_loading {
                div()
                    .id("transcript-history-loading")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(p.text_tertiary)
                    .child(format!("正在加载历史 {history_loaded}/{history_total}"))
                    .into_any_element()
            } else if recovery_failed {
                div()
                    .id("transcript-recovery-failed")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(p.danger_text)
                    .child("会话恢复失败")
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(p.text_tertiary)
                    .child("发送第一条消息开始会话")
                    .into_any_element()
            }
        } else if self.full_render {
            let session_full = session.clone();
            let view_full = view.clone();
            let wb_full = workbench.clone();
            let cache_full = image_cache.clone();
            let pulse_full = pulse.clone();
            let mut column = div()
                .id("transcript-full-list")
                .test_support()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_y_scroll();
            for index in 0..row_count {
                let Some(row) = self.store.rows().get(index).cloned() else {
                    break;
                };
                let data = {
                    let wb = wb_full.read(cx);
                    let Some(transcript) = wb.transcripts.get(&session_full) else {
                        break;
                    };
                    let live =
                        transcript.busy || transcript.awaiting_response || transcript.retrying;
                    build_row_data(&row, transcript, live)
                };
                let Some(data) = data else { continue };
                column = column.child(render_row(
                    &row,
                    data,
                    &session_full,
                    &view_full,
                    &wb_full,
                    &cache_full,
                    &pulse_full,
                    waiting_started,
                    cx,
                ));
            }
            column.into_any_element()
        } else {
            list_el.flex_1().min_h_0().into_any_element()
        };

        let info_bar_expanded = workbench.read(cx).info_bar_expanded(&session);
        // 收起时整条状态栏不渲染（对齐 Tauri 的 `v-show="infoBarExpanded"`）：
        // 顶栏会话名药丸上的箭头就是展开入口，不再占一行放“展开”按钮。
        let status_bar = if info_bar_expanded {
            let now = now_ms();
            let total_duration = self.total_duration_ms(now);
            let total_tokens = self.total_tokens();
            let width: f32 = window.viewport_size().width.into();
            let hide_level = crate::transcript_status_bar::status_hide_level(
                width,
                self.status_hide_level,
            );
            self.status_hide_level = hide_level;
            Some(crate::transcript_status_bar::render_status_bar(
                workbench.clone(),
                view.clone(),
                session.clone(),
                now,
                total_duration,
                total_tokens,
                self.exporting_html(),
                hide_level,
                window,
                cx,
            ))
        } else {
            None
        };

        let mut root = div()
            .id("transcript-view")
            .test_support()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .when_some(status_bar, |this, bar| this.child(bar));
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

struct WaitingData {
    label: String,
    warning: bool,
}

fn waiting_data(transcript: &Transcript) -> WaitingData {
    let now = now_ms();
    if transcript.retry_in_flight {
        return WaitingData {
            label: "正在重试…".to_string(),
            warning: true,
        };
    }
    if let Some(deadline) = transcript.retry_deadline.filter(|deadline| *deadline > now) {
        let seconds = ((deadline - now + 999) / 1000).max(1);
        return WaitingData {
            label: format!("{} 秒后重试", seconds),
            warning: true,
        };
    }
    if transcript.retrying {
        let label = match (transcript.retry_attempt, transcript.retry_max) {
            (Some(attempt), Some(max)) => format!("正在重试（第 {attempt}/{max} 次）"),
            (Some(attempt), None) => format!("正在重试（第 {attempt} 次）"),
            _ => "正在重试".to_string(),
        };
        return WaitingData {
            label,
            warning: true,
        };
    }
    match transcript.recovery_phase.as_deref() {
        Some("recovering") => {
            return WaitingData {
                label: "正在恢复会话…".to_string(),
                warning: false,
            }
        }
        Some("failed") => {
            return WaitingData {
                label: "会话恢复失败".to_string(),
                warning: true,
            }
        }
        _ => {}
    }
    if transcript.advisor_catchup {
        return WaitingData {
            label: "顾问追赶中…".to_string(),
            warning: false,
        };
    }
    WaitingData {
        label: "思考中".to_string(),
        warning: false,
    }
}

enum RowData {
    Message(TranscriptMessage),
    Assistant {
        message: TranscriptMessage,
        tools: Vec<TranscriptMessage>,
        latest: bool,
        plan_anchor: bool,
        live: bool,
    },
    Tools {
        messages: Vec<TranscriptMessage>,
        latest: bool,
        live: bool,
    },
    Summary {
        summary: TurnSummary,
        background_jobs: u32,
        running: bool,
    },
    Plan(PlanCard),
    Waiting(WaitingData),
}

fn build_row_data(row: &TranscriptRow, transcript: &Transcript, live: bool) -> Option<RowData> {
    match &row.kind {
        RowKind::Message { index } => transcript
            .messages
            .get(*index)
            .cloned()
            .map(RowData::Message),
        RowKind::Assistant {
            message,
            tools,
            latest,
            plan_anchor,
        } => transcript.messages.get(*message).cloned().map(|message| {
            let tool_messages = tools
                .iter()
                .filter_map(|index| transcript.messages.get(*index).cloned())
                .collect();
            RowData::Assistant {
                message,
                tools: tool_messages,
                latest: *latest,
                plan_anchor: *plan_anchor,
                live,
            }
        }),
        RowKind::ToolGroup { indices, latest } => {
            let messages: Vec<TranscriptMessage> = indices
                .iter()
                .filter_map(|index| transcript.messages.get(*index).cloned())
                .collect();
            (!messages.is_empty()).then_some(RowData::Tools {
                messages,
                latest: *latest,
                live,
            })
        }
        RowKind::TurnSummary { summary } => Some(RowData::Summary {
            summary: summary.clone(),
            background_jobs: transcript.background_jobs,
            running: summary.running,
        }),
        RowKind::PlanCard { card } => Some(RowData::Plan(card.clone())),
        RowKind::Waiting => Some(RowData::Waiting(waiting_data(transcript))),
    }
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
    waiting_started: Option<Instant>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let is_pulsing = |message: &TranscriptMessage| {
        pulse.as_ref().is_some_and(|(id, started)| {
            id == &message.id && started.elapsed() < Duration::from_millis(1400)
        })
    };
    match data {
        RowData::Message(message) => {
            let pulsing = is_pulsing(&message);
            message_row(&message, pulsing, cache, view, cx)
        }
        RowData::Assistant {
            message,
            tools,
            latest,
            plan_anchor,
            live,
        } => {
            let pulsing = is_pulsing(&message) || tools.iter().any(is_pulsing);
            assistant_row(
                &message,
                &tools,
                latest,
                plan_anchor,
                live,
                pulsing,
                session,
                view,
                cache,
                cx,
            )
        }
        RowData::Tools {
            messages,
            latest,
            live,
        } => {
            let pulsing = messages.iter().any(is_pulsing);
            let group_key = format!(
                "group:{}",
                messages.first().map(|message| message.id.as_str()).unwrap_or("")
            );
            tool_group_row(
                &row.key,
                &group_key,
                &messages,
                latest,
                live,
                pulsing,
                session,
                view,
                cache,
                cx,
            )
        }
        RowData::Summary {
            summary,
            background_jobs,
            running,
        } => turn_summary_row(&summary, background_jobs, running, cx),
        RowData::Plan(card) => plan_card_row(&card, session, workbench_entity, cx),
        RowData::Waiting(data) => waiting_row(data, waiting_started, cx),
    }
    .into_any_element()
}

/// 会话正文字号（px）：读工作台当前值（快捷键可实时调整）。
fn session_font_size(view: &Entity<TranscriptView>, cx: &App) -> f32 {
    let size = view.read(cx).workbench.read(cx).session_font_size;
    crate::font_size::clamp_px(
        size,
        crate::font_size::SESSION_FONT_MIN_PX,
        crate::font_size::SESSION_FONT_MAX_PX,
    )
}

#[allow(clippy::too_many_arguments)]
fn message_row(
    message: &TranscriptMessage,
    pulsing: bool,
    cache: &ImageCache,
    view: &Entity<TranscriptView>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let font_size = session_font_size(view, cx);
    let line_height = crate::font_size::session_line_height(font_size);
    match message.role.as_str() {
        "user" => {
            let display = strip_mode_directives(&message.text);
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
                        .items_baseline()
                        .gap_2()
                        .py_2()
                        .pl_3()
                        .pr_3()
                        .border_l_2()
                        .border_color(if pulsing { p.accent_active } else { p.accent })
                        .rounded_r(px(8.0))
                        .bg(p.accent_subtle)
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
                .into_any_element()
        }
        "system" => {
            let session = view.read(cx).store.session().to_owned();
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
                                    SharedString::from(message.text.clone()),
                                )
                                .selectable(true),
                                view.clone(),
                                &session,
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
                    .text_size(px(session_font_size(view, cx)))
                    .line_height(px(crate::font_size::session_line_height(
                        session_font_size(view, cx),
                    )))
                    .text_color(p.text_primary)
                    .whitespace_normal()
                    .max_h(px(320.0))
                    .overflow_y_scroll()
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
fn assistant_row(
    message: &TranscriptMessage,
    tools: &[TranscriptMessage],
    latest: bool,
    plan_anchor: bool,
    live: bool,
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let streaming = message.streaming;
    let interrupted = message.interrupted;

    let mut column = div()
        .id(SharedString::from(format!("msg-{}", message.id)))
        .test_support()
        .w_full()
        .flex()
        .flex_col()
        .gap_2();

    // ---------- 思考过程（默认收起，单行显示摘要） ----------
    if !message.thinking.trim().is_empty() {
        let think_key = format!("think:{}", message.id);
        let expanded = view
            .read(cx)
            .store
            .is_expanded_with_default(session, &think_key, false);
        let summary = thinking_summary(&message.thinking);
        let show_live = streaming && message.text.trim().is_empty();
        let mut header = div()
            .id(SharedString::from(format!("thinking-{}", message.id)))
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
                    .child("思考过程"),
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
                    .child("正在思考"),
            );
        } else if !expanded && !summary.is_empty() {
            header = header.child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(summary),
            );
        }
        header = header.on_click({
            let key = think_key.clone();
            let session = session.to_owned();
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.toggle(&session, &key, false, cx));
            }
        });
        column = column.child(header);
        if expanded {
            column = column.child(
                div()
                    .id(SharedString::from(format!("thinking-body-{}", message.id)))
                    .w_full()
                    .pl_3()
                    .py_2()
                    .border_l_2()
                    .border_color(p.border_subtle)
                    .font_family("Consolas")
                    .text_size(px(session_font_size(view, cx)))
                    .line_height(px(crate::font_size::session_line_height(
                        session_font_size(view, cx),
                    )))
                    .text_color(p.text_tertiary)
                    .whitespace_normal()
                    .max_h(px(280.0))
                    .overflow_y_scroll()
                    .child(message.thinking.clone()),
            );
        }
    }

    // ---------- 正文（长文按段折叠） ----------
    if !message.text.trim().is_empty() {
        let fold_allowed = !plan_anchor
            && !omp_core::plan_detect::is_plan_message(&message.role, &message.text);
        let prose = strip_code_fences(&message.text);
        let long = fold_allowed && prose_is_long(&prose);
        let default_collapsed = long && !is_structured_doc(&prose);
        let fold_key = format!("md:{}", message.id);
        let fold_expanded = if long {
            view.read(cx)
                .store
                .is_expanded_with_default(session, &fold_key, !default_collapsed)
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
        let (plain, svg_blocks) = crate::svg_chart::split_svg_blocks(&display_text);
        let mut md_children: Vec<my_gpui_kit::AnyElement> = Vec::new();
        if svg_blocks.is_empty() {
            md_children.push(
                crate::transcript_markdown::configure(
                    my_gpui_kit::ext::markdown::Markdown::new(
                        SharedString::from(format!("md-{}", message.id)),
                        SharedString::from(display_text.clone()),
                    )
                    .selectable(true),
                    view.clone(),
                    session,
                )
                .into_any_element(),
            );
        } else {
            if !plain.trim().is_empty() {
                md_children.push(
                    crate::transcript_markdown::configure(
                        my_gpui_kit::ext::markdown::Markdown::new(
                            SharedString::from(format!("md-{}-plain", message.id)),
                            SharedString::from(plain),
                        )
                        .selectable(true),
                        view.clone(),
                        session,
                    )
                    .into_any_element(),
                );
            }
            let export_dir = view
                .read(cx)
                .workbench
                .read(cx)
                .dirs
                .data_dir()
                .join("exports");
            for (index, block) in svg_blocks.iter().enumerate() {
                md_children.push(crate::svg_chart::render_svg_card(
                    block,
                    index,
                    &message.id,
                    &export_dir,
                    cx,
                ));
            }
        }
        let md = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(session_font_size(view, cx)))
            .line_height(px(crate::font_size::session_line_height(
                session_font_size(view, cx),
            )))
            .children(md_children);
        if collapsed_preview {
            column = column.child(
                div()
                    .w_full()
                    .max_h(px(260.0))
                    .overflow_hidden()
                    .child(md),
            );
        } else {
            column = column.child(md);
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
    if !tools.is_empty() {
        let mut tool_list = div().w_full().flex().flex_col().gap_1();
        for segment in tool_segments(tools) {
            match segment {
                ToolSegment::Single { message: tool } => {
                    let key = format!("tool:{}", tool.id);
                    let expanded = view
                        .read(cx)
                        .store
                        .is_expanded_with_default(session, &key, latest);
                    let tool_pulse = pulsing;
                    tool_list = tool_list.child(tool_card(
                        &tool,
                        expanded,
                        &key,
                        latest,
                        live,
                        tool_pulse,
                        session,
                        view,
                        cache,
                        cx,
                    ));
                }
                ToolSegment::Group { key, messages } => {
                    let group_key = format!("group:{key}");
                    let group_open = view
                        .read(cx)
                        .store
                        .is_expanded_with_default(session, &group_key, false);
                    tool_list = tool_list.child(tool_group_inner(
                        &group_key,
                        &messages,
                        group_open,
                        latest,
                        live,
                        pulsing,
                        session,
                        view,
                        cache,
                        cx,
                    ));
                }
            }
        }
        column = column.child(tool_list);
    }

    // ---------- 复制与状态 ----------
    let mut footer = div().flex().items_center().gap_2().child(
        my_gpui_kit::MyIconButton::new(
            SharedString::from(format!("copy-{}", message.id)),
            "CopyDocument",
        )
        .size(px(crate::ui_metrics::icon::BUTTON))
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
        }),
    );
    if streaming {
        footer = footer.child(
            div()
                .text_xs()
                .text_color(p.accent)
                .child("生成中…"),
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

// ---------- 工具分类与展示口径（对齐 reference/tauri-4f710ca tool-category.ts / ToolCard.vue） ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolCategory {
    Terminal,
    Edit,
    Read,
    Search,
    Web,
    Agent,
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
    fn icon(self) -> &'static str {
        match self {
            ToolCategory::Terminal => "Terminal",
            ToolCategory::Edit => "EditPen",
            ToolCategory::Read => "Document",
            ToolCategory::Search => "Search",
            ToolCategory::Web => "Compass",
            ToolCategory::Agent => "Robot",
            ToolCategory::Other => "Tools",
        }
    }

    fn verbs(self) -> (&'static str, &'static str) {
        match self {
            ToolCategory::Terminal => ("正在执行", "已执行"),
            ToolCategory::Edit => ("正在写入", "已写入"),
            ToolCategory::Read => ("正在读取", "已读取"),
            ToolCategory::Search => ("正在搜索", "已搜索"),
            ToolCategory::Web => ("正在请求", "已请求"),
            ToolCategory::Agent => ("运行中", "已完成"),
            ToolCategory::Other => ("执行中", "已执行"),
        }
    }

    fn headline_keys(self) -> &'static [&'static str] {
        match self {
            ToolCategory::Terminal => &["command", "cmd", "script"],
            ToolCategory::Edit => &["file_path", "filePath", "path", "filename", "file"],
            ToolCategory::Read => &["file_path", "filePath", "path", "pattern", "glob", "url"],
            ToolCategory::Search => &["query", "pattern", "q", "search", "path", "glob"],
            ToolCategory::Web => &["url", "uri", "link", "query", "prompt"],
            ToolCategory::Agent => &["description", "prompt", "subagent_type", "agent_type", "task"],
            ToolCategory::Other => &[],
        }
    }

    fn is_material(self) -> bool {
        matches!(
            self,
            ToolCategory::Read | ToolCategory::Search | ToolCategory::Web
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolStatus {
    Running,
    Success,
    Error,
    Unknown,
}

fn tool_status_of(message: &TranscriptMessage) -> ToolStatus {
    if message.is_error || message.tool_status.as_deref() == Some("error") {
        return ToolStatus::Error;
    }
    match message.tool_status.as_deref() {
        Some("running") => ToolStatus::Running,
        Some("success" | "done") => ToolStatus::Success,
        _ => ToolStatus::Unknown,
    }
}

enum ToolSegment {
    Single { message: TranscriptMessage },
    Group { key: String, messages: Vec<TranscriptMessage> },
}

fn tool_segments(tools: &[TranscriptMessage]) -> Vec<ToolSegment> {
    let mut segments = Vec::new();
    let mut run: Vec<TranscriptMessage> = Vec::new();
    fn flush(run: &mut Vec<TranscriptMessage>, segments: &mut Vec<ToolSegment>) {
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
fn tool_group_row(
    row_key: &str,
    group_key: &str,
    messages: &[TranscriptMessage],
    latest: bool,
    live: bool,
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let group_open = view
        .read(cx)
        .store
        .is_expanded_with_default(session, group_key, false);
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
            latest,
            live,
            pulsing,
            session,
            view,
            cache,
            cx,
        ))
        .id(SharedString::from(format!("tool-group-{row_key}")))
        .test_support()
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn tool_group_inner(
    group_key: &str,
    messages: &[TranscriptMessage],
    group_open: bool,
    latest: bool,
    live: bool,
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let mut reads = 0usize;
    let mut searches = 0usize;
    let mut running = 0usize;
    for tool in messages {
        match tool_category_of(tool.tool_name.as_deref().unwrap_or_default()) {
            ToolCategory::Read => reads += 1,
            ToolCategory::Search => searches += 1,
            _ => {}
        }
        if tool_status_of(tool) == ToolStatus::Running {
            running += 1;
        }
    }
    let mut label = div().flex().items_center().gap_1().text_xs().text_color(p.text_secondary);
    if reads > 0 {
        label = label.child(format!("读取 {reads} 个文件"));
    }
    if reads > 0 && searches > 0 {
        label = label.child(div().text_color(p.text_disabled).child("·"));
    }
    if searches > 0 {
        label = label.child(format!("搜索 {searches} 次"));
    }
    if running > 0 {
        label = label.child(
            div()
                .ml_1()
                .text_color(p.warning_text)
                .child(format!("{running} 个进行中")),
        );
    }
    let preview_names = group_preview_names(messages);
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
            my_gpui_kit::MyIcon::new("FolderOpened")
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
        move |_, _, cx| {
            view.update(cx, |this, cx| this.toggle(&session, &key, false, cx));
        }
    });
    let mut group = div().w_full().flex().flex_col().gap_1().child(header);
    if group_open {
        for tool in messages {
            let key = format!("tool:{}", tool.id);
            let expanded = view
                .read(cx)
                .store
                .is_expanded_with_default(session, &key, latest);
            group = group.child(tool_card(
                tool,
                expanded,
                &key,
                latest,
                live,
                pulsing,
                session,
                view,
                cache,
                cx,
            ));
        }
    }
    group.into_any_element()
}

fn group_preview_names(messages: &[TranscriptMessage]) -> String {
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
fn tool_card(
    message: &TranscriptMessage,
    expanded: bool,
    toggle_key: &str,
    default_expanded: bool,
    live: bool,
    pulsing: bool,
    session: &str,
    view: &Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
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
                            .overflow_y_scroll()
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
                    view.read(cx).store.is_expanded_with_default(
                        session,
                        &out_key,
                        default_out_expanded,
                    )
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
                    body = body.child(
                        div()
                            .id(SharedString::from(format!("tool-output-{}", message.id)))
                            .test_support()
                            .w_full()
                            .p_2()
                            .rounded(px(6.0))
                            .bg(p.bg_base)
                            .font_family("Consolas")
                            .text_xs()
                            .text_color(p.text_primary)
                            .whitespace_normal()
                            .max_h(px(if material || is_long { 320.0 } else { 480.0 }))
                            .overflow_y_scroll()
                            .child(message.tool_result.clone()),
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

fn render_file_output_card(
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
                                #[cfg(windows)]
                                let _ = std::process::Command::new("explorer")
                                    .arg(format!("/select,{reveal_path}"))
                                    .spawn();
                                #[cfg(not(windows))]
                                let _ = crate::app::open_path(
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

fn tool_elapsed(message: &TranscriptMessage, live: bool, now: i64) -> Option<String> {
    if let Some(duration) = message.duration_ms {
        return Some(format_ms(duration));
    }
    let started = message
        .started_at
        .filter(|value| *value > 0)
        .unwrap_or(message.created_at);
    if tool_status_of(message) == ToolStatus::Running && live && started > 0 {
        return Some(format_ms((now - started).max(0)));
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

fn format_ms(ms: i64) -> String {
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

fn tool_args_object(value: &serde_json::Value) -> Option<serde_json::Map<String, serde_json::Value>> {
    match value {
        serde_json::Value::Object(map) => Some(map.clone()),
        serde_json::Value::String(text) => {
            let trimmed = text.trim();
            if !trimmed.starts_with('{') {
                return None;
            }
            serde_json::from_str::<serde_json::Value>(trimmed)
                .ok()
                .and_then(|value| value.as_object().cloned())
        }
        _ => None,
    }
}

fn tool_args_text(args: &serde_json::Value) -> String {
    match args {
        serde_json::Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

fn basename(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .last()
        .map(str::to_owned)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_owned())
}

fn truncate_chars(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

fn tool_headline(
    message: &TranscriptMessage,
    category: ToolCategory,
    ask_pairs: Option<&[AskPair]>,
) -> String {
    if tool_status_of(message) == ToolStatus::Error {
        if let Some(line) = message
            .tool_result
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
        {
            return truncate_chars(line, 120);
        }
    }
    if let Some(pairs) = ask_pairs {
        if let Some(first) = pairs.first() {
            return truncate_chars(&first.question, 120);
        }
    }
    let Some(args) = message.tool_args.as_ref() else {
        return String::new();
    };
    if let Some(record) = tool_args_object(args) {
        for key in category.headline_keys() {
            if let Some(value) = record.get(*key).and_then(serde_json::Value::as_str) {
                if !value.trim().is_empty() {
                    return truncate_chars(&basename(value), 120);
                }
            }
        }
        if category == ToolCategory::Edit {
            let paths = edit_input_paths(&record);
            if let Some(first) = paths.first() {
                let name = basename(first);
                let summary = if paths.len() > 1 {
                    format!("{name} (+{})", paths.len() - 1)
                } else {
                    name
                };
                return truncate_chars(&summary, 120);
            }
        }
        for value in record.values() {
            if let Some(value) = value.as_str() {
                if !value.trim().is_empty() {
                    return truncate_chars(&basename(value), 120);
                }
            }
        }
        return String::new();
    }
    truncate_chars(&tool_args_text(args), 120)
}

fn edit_input_paths(record: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    let payload = record
        .get("input")
        .or_else(|| record.get("patch"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let payload = payload.strip_prefix('\u{FEFF}').unwrap_or(payload);
    if payload.is_empty() {
        return Vec::new();
    }
    let mut paths = Vec::new();
    for raw_line in payload.lines() {
        let line = raw_line.trim_end_matches('\r');
        if matches!(line.trim_end(), "@@:end" | "*** End Patch") {
            break;
        }
        let candidate = if let Some(rest) = line.strip_prefix("@@:open ") {
            Some(rest.trim())
        } else if let Some(rest) = line
            .strip_prefix("*** Add File:")
            .or_else(|| line.strip_prefix("*** Update File:"))
            .or_else(|| line.strip_prefix("*** Delete File:"))
            .or_else(|| line.strip_prefix("*** Move to:"))
        {
            Some(rest.trim())
        } else if let Some(rest) = line.strip_prefix("MV ") {
            Some(rest.trim())
        } else if let Some(rest) = line.strip_prefix('[') {
            rest.strip_suffix(']').and_then(|inner| {
                let (path, tag) = inner.rsplit_once('#')?;
                (tag.len() == 4 && tag.chars().all(|c| c.is_ascii_hexdigit())).then_some(path)
            })
        } else {
            None
        };
        if let Some(path) = candidate {
            let path = path
                .trim_matches('"')
                .split('#')
                .next()
                .unwrap_or(path)
                .trim();
            if !path.is_empty() && !paths.iter().any(|existing| existing == path) {
                paths.push(path.to_owned());
            }
        }
    }
    paths
}

fn count_text_lines(value: Option<&serde_json::Value>) -> usize {
    value
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
        .map(|text| text.split('\n').count())
        .unwrap_or(0)
}

fn is_sloppy_dialect(input: &str) -> bool {
    let trimmed = input.trim_start_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'));
    if let Some(rest) = trimmed.strip_prefix("@@:open") {
        rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\n') || rest.starts_with('\r')
    } else if let Some(rest) = trimmed.strip_prefix("@@:begin") {
        rest.is_empty() || rest.starts_with('\n') || rest.starts_with('\r')
    } else {
        false
    }
}

fn count_sloppy_added_lines(input: &str) -> usize {
    let text = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    if !is_sloppy_dialect(text) {
        return 0;
    }
    let mut in_added = false;
    let mut count = 0;
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if matches!(line.trim_end(), "@@:end" | "*** End Patch") {
            break;
        }
        if line == "@@:rep"
            || line == "@@:repn"
            || line == "@@:before"
            || line == "@@:after"
        {
            in_added = true;
            continue;
        }
        if line.starts_with("@@:") || line.starts_with("@@​:") {
            in_added = false;
            continue;
        }
        if in_added {
            count += 1;
        }
    }
    count
}

fn added_lines(
    message: &TranscriptMessage,
    category: ToolCategory,
    status: ToolStatus,
) -> Option<usize> {
    if category != ToolCategory::Edit || status == ToolStatus::Error {
        return None;
    }
    let record = tool_args_object(message.tool_args.as_ref()?)?;
    let mut total = count_text_lines(record.get("new_string"))
        + count_text_lines(record.get("newText"))
        + count_text_lines(record.get("content"));
    if let Some(edits) = record.get("edits").and_then(serde_json::Value::as_array) {
        for edit in edits {
            if let Some(edit) = edit.as_object() {
                total += count_text_lines(edit.get("new_text"));
            }
        }
    }
    if total == 0 {
        if let Some(input) = record.get("input").and_then(serde_json::Value::as_str) {
            total = count_sloppy_added_lines(input);
        }
    }
    (total > 0).then_some(total)
}

struct AskPair {
    question: String,
    answer: String,
}

fn ask_pairs(message: &TranscriptMessage) -> Option<Vec<AskPair>> {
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

fn turn_summary_row(
    summary: &TurnSummary,
    background_jobs: u32,
    running: bool,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let duration = if summary.running {
        (now_ms() - summary.start_at).max(0)
    } else {
        summary.duration_ms
    };
    let color = if summary.running {
        p.warning_text
    } else {
        p.text_secondary
    };
    let border = if summary.running {
        p.warning
    } else {
        p.border_subtle
    };
    let chip = |icon: &'static str, text: String, color| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(p.bg_surface)
            .font_family("Consolas")
            .text_size(px(10.0))
            .text_color(color)
            .child(
                my_gpui_kit::MyIcon::new(icon)
                    .size(px(11.0))
                    .color(color),
            )
            .child(text)
    };
    let mut line = div()
        .id(SharedString::from(format!("turn-{}", summary.anchor_id)))
        .test_support()
        .w_full()
        .px_4()
        .pb_2()
        .flex()
        .items_center()
        .gap_2();
    if let Some(tokens) = summary.tokens {
        line = line.child(chip(
            "DataLine",
            format!("Tokens {}", format_token_count(tokens)),
            color,
        ));
    }
    line = line.child(chip(
        "Clock",
        format!("耗时 {}", format_duration_long(duration)),
        color,
    ));
    if background_jobs > 0 {
        let jobs_color = if running { p.warning_text } else { p.success_text };
        let tip = "回答已结束，但后台任务仍在运行；结果到达后会自动作为新一轮回复送达";
        line = line.child(
            my_gpui_kit::MyTooltip::new("turn-background-jobs-tip", tip.to_string()).child(
                div()
                    .id(SharedString::from(format!(
                        "turn-background-jobs-{}",
                        summary.anchor_id
                    )))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .border_1()
                    .border_color(if running { p.warning } else { p.success })
                    .bg(p.bg_surface)
                    .text_size(px(10.0))
                    .text_color(jobs_color)
                    .child(format!("{background_jobs} 个后台任务仍在运行")),
            ),
        );
    }
    line.into_any_element()
}

fn plan_card_row(
    card: &PlanCard,
    session: &str,
    workbench: &Entity<Workbench>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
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
    let note = workbench
        .read(cx)
        .session_ui
        .peek(session)
        .and_then(|state| state.plan_notes.get(&card.plan_id))
        .cloned()
        .filter(|note| !note.trim().is_empty());
    let wb_note = workbench.clone();
    let session_note = session.to_owned();
    let plan_id = card.plan_id.clone();
    let add_note = my_gpui_kit::MyButton::new(SharedString::from(format!(
        "plan-note-{}",
        card.plan_id
    )))
    .label("批注计划")
    .ghost()
    .small()
    .on_click(move |window, cx| {
        wb_note.update(cx, |wb, cx| {
            wb.focus_draft("请为计划添加批注：", window, cx);
        });
    });
    let mut annotations = div().flex().items_center().gap_2().px_4().pb_1().child(add_note);
    if let Some(note) = note {
        let clear_wb = workbench.clone();
        let clear_session = session_note;
        let clear_id = plan_id;
        annotations = annotations
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .whitespace_normal()
                    .child(format!("批注：{note}")),
            )
            .child(
                my_gpui_kit::MyButton::new("plan-note-clear")
                    .label("清除批注")
                    .ghost()
                    .small()
                    .on_click(move |_, cx| {
                        clear_wb.update(cx, |wb, cx| {
                            wb.session_ui.mutate(&clear_session, |state| {
                                state.plan_notes.remove(&clear_id);
                            });
                            cx.notify();
                        });
                    }),
            );
    }
    div()
        .id(SharedString::from(format!("plan-{}", card.plan_id)))
        .test_support()
        .w_full()
        .px_4()
        .py_1()
        .flex()
        .flex_col()
        .child(inner)
        .child(annotations)
        .into_any_element()
}

/// 用现有每秒刷新驱动四帧旋转，避免 MyIcon::spin 的连续动画不停重绘。
fn waiting_rotation(elapsed: Duration, motion: bool) -> u16 {
    if !motion {
        return 0;
    }
    ((elapsed.as_millis() / 1000) % 4) as u16 * 90
}

fn waiting_row(
    data: WaitingData,
    started: Option<Instant>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let color = if data.warning {
        p.warning_text
    } else {
        p.accent
    };
    let rotation = waiting_rotation(
        started.map_or(Duration::ZERO, |started| started.elapsed()),
        !data.warning && my_gpui_kit::motion_enabled(cx),
    );
    div()
        .id("transcript-waiting")
        .test_support()
        .w_full()
        .px_4()
        .py_2()
        .flex()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_0p5()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(if data.warning {
                    my_gpui_kit::MyIcon::new("Warning")
                        .size(px(14.0))
                        .color(color)
                        .into_any_element()
                } else {
                    my_gpui_kit::icons::resolve_icon("Loading", cx)
                        .size(px(14.0))
                        .text_color(color)
                        .rotate(gpui::radians((rotation as f32).to_radians()))
                        .into_any_element()
                })
                .child(data.label),
        )
        .into_any_element()
}

// ---------- 长正文折叠（对齐 Tauri MessageMarkdown：8000 字符 / 120 行阈值） ----------

const LONG_TEXT_CHARS: usize = 8000;
const LONG_TEXT_LINES: usize = 120;
const COLLAPSED_PREVIEW_SEGMENTS: usize = 2;

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|value| *value == ch).count();
    (count >= 3).then_some((ch, count))
}

fn strip_code_fences(text: &str) -> String {
    if !text.contains("```") && !text.contains("~~~") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<(char, usize)> = None;
    for line in text.split_inclusive('\n') {
        if let Some((ch, count)) = fence {
            if let Some((marker, marker_count)) = fence_marker(line) {
                if marker == ch && marker_count >= count {
                    fence = None;
                }
            }
            continue;
        }
        if let Some((ch, count)) = fence_marker(line) {
            fence = Some((ch, count));
            continue;
        }
        out.push_str(line);
    }
    out
}

fn prose_is_long(prose: &str) -> bool {
    if prose.chars().count() > LONG_TEXT_CHARS {
        return true;
    }
    let lines = prose.bytes().filter(|byte| *byte == b'\n').count() + 1;
    lines > LONG_TEXT_LINES
}

fn heading_level(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    ((rest.starts_with(' ') || rest.starts_with('\t')) && !rest.trim().is_empty())
        .then_some(hashes)
}

fn is_structured_list_line(trimmed: &str) -> bool {
    if trimmed.matches('|').count() >= 2 {
        return true;
    }
    let mut chars = trimmed.chars();
    match chars.next() {
        Some('-' | '*' | '+') => {
            let rest = trimmed.get(1..).unwrap_or_default();
            (rest.starts_with(' ') || rest.starts_with('\t')) && !rest.trim().is_empty()
        }
        Some(ch) if ch.is_ascii_digit() => {
            let digits = trimmed.chars().take_while(|ch| ch.is_ascii_digit()).count();
            let rest = trimmed.get(digits..).unwrap_or_default();
            (rest.starts_with('.') || rest.starts_with(')'))
                && rest
                    .get(1..)
                    .is_some_and(|tail| {
                        (tail.starts_with(' ') || tail.starts_with('\t')) && !tail.trim().is_empty()
                    })
        }
        _ => false,
    }
}

fn is_structured_doc(outside: &str) -> bool {
    let mut headings = 0usize;
    let mut has_list = false;
    for line in outside.lines() {
        if heading_level(line).is_some() {
            headings += 1;
        }
        if is_structured_list_line(line.trim_start()) {
            has_list = true;
        }
    }
    if headings == 0 {
        return false;
    }
    headings >= 2 || has_list
}

fn markdown_segments(text: &str) -> Vec<String> {
    let mut segments: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut fence: Option<(char, usize)> = None;
    let push_current = |current: &mut String, segments: &mut Vec<String>| {
        let trimmed = current.trim();
        if !trimmed.is_empty() {
            segments.push(trimmed.to_owned());
        }
        current.clear();
    };
    for line in text.split_inclusive('\n') {
        if let Some((ch, count)) = fence {
            current.push_str(line);
            if let Some((marker, marker_count)) = fence_marker(line) {
                if marker == ch && marker_count >= count {
                    fence = None;
                }
            }
            continue;
        }
        if let Some((ch, count)) = fence_marker(line) {
            push_current(&mut current, &mut segments);
            current.push_str(line);
            fence = Some((ch, count));
            continue;
        }
        if heading_level(line).is_some() {
            push_current(&mut current, &mut segments);
            segments.push(line.trim().to_owned());
            continue;
        }
        if line.trim().is_empty() {
            push_current(&mut current, &mut segments);
        } else {
            current.push_str(line);
        }
    }
    push_current(&mut current, &mut segments);
    if segments.is_empty() && !text.trim().is_empty() {
        segments.push(text.trim().to_owned());
    }
    segments
}

fn markdown_preview(text: &str) -> String {
    let segments = markdown_segments(text);
    segments
        .into_iter()
        .take(COLLAPSED_PREVIEW_SEGMENTS)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn thinking_summary(thinking: &str) -> String {
    let lines: Vec<&str> = thinking.lines().collect();
    let first = lines
        .iter()
        .find(|line| line.trim().chars().count() > 4)
        .or_else(|| lines.first())
        .copied()
        .unwrap_or_default();
    let clean = first
        .trim_start_matches(|ch: char| {
            matches!(ch, '#' | '>' | '*' | '-' | ' ' | '\t' | '\r')
        })
        .trim();
    if clean.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() > 48 {
        format!("{}…", chars[..48].iter().collect::<String>())
    } else {
        clean.to_owned()
    }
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
                        .size(px(crate::ui_metrics::icon::HERO))
                        .accessibility_label("关闭图片预览")
                        .tooltip("关闭图片预览")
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

    #[test]
    fn tool_categories_match_tauri_rules() {
        assert_eq!(tool_category_of("bash"), ToolCategory::Terminal);
        assert_eq!(tool_category_of("todo_write"), ToolCategory::Other);
        assert_eq!(tool_category_of("apply_patch"), ToolCategory::Edit);
        assert_eq!(tool_category_of("read_file"), ToolCategory::Read);
        assert_eq!(tool_category_of("web_search"), ToolCategory::Web);
        assert_eq!(tool_category_of("grep"), ToolCategory::Search);
        assert_eq!(tool_category_of("subagent"), ToolCategory::Agent);
        assert_eq!(tool_category_of("unknown_tool"), ToolCategory::Other);
    }

    #[test]
    fn tool_headline_and_added_lines_follow_tauri() {
        let mut message = TranscriptMessage {
            id: "t1".into(),
            role: "assistant".into(),
            tool_name: Some("edit".into()),
            tool_status: Some("success".into()),
            tool_args: Some(json!({"file_path": "src/a.rs", "new_string": "a\nb\nc"})),
            ..Default::default()
        };
        assert_eq!(tool_headline(&message, ToolCategory::Edit, None), "a.rs");
        assert_eq!(added_lines(&message, ToolCategory::Edit, ToolStatus::Success), Some(3));
        message.is_error = true;
        message.tool_result = "first line\nsecond".into();
        assert_eq!(tool_headline(&message, ToolCategory::Edit, None), "first line");
        assert_eq!(added_lines(&message, ToolCategory::Edit, ToolStatus::Error), None);
    }

    #[test]
    fn ask_pairs_parse_questions_and_answers() {
        let message = TranscriptMessage {
            id: "ask1".into(),
            role: "assistant".into(),
            tool_name: Some("ask".into()),
            tool_status: Some("success".into()),
            tool_args: Some(json!({
                "questions": [
                    {"id": "q1", "question": "方向？"},
                    {"id": "q2", "question": "功能？"}
                ]
            })),
            tool_result: json!({"answers": [
                {"id": "q1", "selectedOptions": ["左"]},
                {"id": "q2", "selectedOptions": [], "customInput": "自由文本"}
            ]})
            .to_string(),
            ..Default::default()
        };
        let pairs = ask_pairs(&message).unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].answer, "左");
        assert_eq!(pairs[1].answer, "自由文本");
    }

    #[test]
    fn ask_pairs_fall_back_when_output_is_not_answers() {
        let message = TranscriptMessage {
            id: "ask2".into(),
            role: "assistant".into(),
            tool_name: Some("ask".into()),
            tool_status: Some("error".into()),
            tool_args: Some(json!({"question": "继续？"})),
            tool_result: "plain error text".into(),
            ..Default::default()
        };
        assert!(ask_pairs(&message).is_none());
    }

    #[test]
    fn long_prose_folding_respects_thresholds_and_structure() {
        let short = "hello";
        assert!(!prose_is_long(short));
        let long = "x".repeat(8001);
        assert!(prose_is_long(&long));
        let many_lines = (0..121).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        assert!(prose_is_long(&many_lines));
        assert!(!is_structured_doc("## 标题\n\n正文"));
        assert!(is_structured_doc("## 标题\n\n- 列表项"));
        assert!(is_structured_doc("## 标题一\n\n## 标题二"));
        let doc = "## 标题\n\n正文\n\n```\ncode\n```";
        assert_eq!(markdown_segments(doc).len(), 3);
        assert_eq!(markdown_preview(doc), "## 标题\n\n正文");
        let fenced = "before\n```\na\n\nb\n```\nafter";
        assert_eq!(strip_code_fences(fenced).trim(), "before\nafter");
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
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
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

    #[test]
    fn 等待图标动画每秒最多切换四帧() {
        assert_eq!(waiting_rotation(Duration::ZERO, true), 0);
        assert_eq!(waiting_rotation(Duration::from_millis(999), true), 0);
        assert_eq!(waiting_rotation(Duration::from_secs(1), true), 90);
        assert_eq!(waiting_rotation(Duration::from_secs(3), true), 270);
        assert_eq!(waiting_rotation(Duration::from_millis(5750), true), 90);
        assert_eq!(waiting_rotation(Duration::from_secs(5), true), 90);
        assert_eq!(waiting_rotation(Duration::from_secs(5), false), 0);
    }

    #[test]
    fn 等待占位行覆盖重试倒计时重试中恢复与顾问追赶() {
        let mut transcript = Transcript::default();
        assert_eq!(waiting_data(&transcript).label, "思考中");
        transcript.retry_in_flight = true;
        assert_eq!(waiting_data(&transcript).label, "正在重试…");
        transcript.retry_in_flight = false;
        transcript.retry_deadline = Some(now_ms() + 4_000);
        let label = waiting_data(&transcript).label;
        assert!(label.ends_with("秒后重试"), "unexpected label: {label}");
        transcript.retry_deadline = None;
        transcript.retrying = true;
        transcript.retry_attempt = Some(1);
        transcript.retry_max = Some(3);
        assert_eq!(waiting_data(&transcript).label, "正在重试（第 1/3 次）");
        transcript.retrying = false;
        transcript.recovery_phase = Some("recovering".into());
        assert_eq!(waiting_data(&transcript).label, "正在恢复会话…");
        transcript.recovery_phase = Some("failed".into());
        assert!(waiting_data(&transcript).warning);
        transcript.recovery_phase = None;
        transcript.advisor_catchup = true;
        assert_eq!(waiting_data(&transcript).label, "顾问追赶中…");
    }

    #[test]
    fn 截断摘要包含省略行数字节与最小化过滤() {
        let truncation = ToolTruncation {
            truncated_by: Some("lines".into()),
            total_lines: Some(200),
            output_lines: Some(50),
            elided_lines: Some(150),
            elided_bytes: Some(2048),
            column_truncated_lines: Some(3),
            column_max: Some(120),
            minimized: Some(omp_core::session_transcript::ToolMinimized {
                filter: Some("git".into()),
                input_bytes: Some(120_400),
                output_bytes: Some(3_200),
            }),
            ..Default::default()
        };
        let summary = truncation_summary(&truncation);
        assert!(summary.contains("省略 150 行"));
        assert!(summary.contains("省略 2048 字节"));
        assert!(summary.contains("按行截断"));
        assert!(summary.contains("3 行超宽被裁"));
        assert!(summary.contains("最小化过滤（git）"));
        let empty = truncation_summary(&ToolTruncation::default());
        assert_eq!(empty, "输出已被截断");
    }

    #[test]
    fn 工具耗时优先使用开始与结束时刻() {
        let message = TranscriptMessage {
            tool_name: Some("bash".into()),
            tool_status: Some("success".into()),
            created_at: 100,
            started_at: Some(500),
            ended_at: Some(1500),
            ..Default::default()
        };
        assert_eq!(tool_elapsed(&message, false, 9999).as_deref(), Some("1.0s"));
        let running = TranscriptMessage {
            tool_status: Some("running".into()),
            created_at: 100,
            started_at: Some(1_000),
            ..Default::default()
        };
        assert_eq!(
            tool_elapsed(&running, true, 3_500).as_deref(),
            Some("2.5s")
        );
        let fallback = TranscriptMessage {
            tool_status: Some("running".into()),
            created_at: 2_000,
            ..Default::default()
        };
        assert_eq!(
            tool_elapsed(&fallback, true, 3_000).as_deref(),
            Some("1.0s")
        );
    }

    #[my_gpui_kit::test]
    fn 长输出展开全文点击后显示输出内容(cx: &mut my_gpui_kit::TestAppContext) {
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
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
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
        let long_output = (0..40)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "检查输出".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                text: "检查完成".into(),
                created_at: base + 100,
                completed_at: Some(base + 500),
                ..Default::default()
            },
            TranscriptMessage {
                id: "t1".into(),
                role: "tool".into(),
                tool_name: Some("shell".into()),
                tool_status: Some("success".into()),
                tool_args: Some(serde_json::json!({"command": "x"})),
                tool_result: long_output,
                created_at: base + 600,
                completed_at: Some(base + 900),
                duration_ms: Some(300),
                ..Default::default()
            },
        ];

        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "输出展开".into(),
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
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update_window(window, |_, window, cx| {
            assert!(
                window.try_find("tool-output-toggle-t1").is_some(),
                "缺少展开按钮"
            );
            assert!(
                window.try_find("tool-output-t1").is_none(),
                "长输出应默认折叠"
            );
            window.click("tool-output-toggle-t1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("tool-output-t1").is_some(),
                "点击展开后应显示输出"
            );
        })
        .unwrap();
    }
}
