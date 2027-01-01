//! 会话对话视图：基于 [`TranscriptStore`] 的行模型增量渲染，行数不变时只重测末行。
//!
//! 展示口径对齐 Tauri 版 `TranscriptPane` / `MessageRow` / `ToolCard` / `ToolGroupRow`：
//! 用户消息是左侧强调竖线 + `>` 引导的整宽块；助手消息无气泡，思考折叠 + Markdown
//! + 中断提示 + 内嵌工具卡；没有正文的思考与相邻工具调用收成「执行工具 N 次」步骤组；
//! 思考块与工具卡一律默认收起（点开看全文）；相邻读/搜类工具（≥2 且非失败）收成
//! 紧凑组行；超长正文按段落折叠；轮末显示 Tokens / 耗时胶囊。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use my_gpui_kit::AppContext as _;
use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AnyWindowHandle, App, Context, Entity, FontWeight,
    Image, ImageFormat,
    InteractiveElement as _, IntoElement, ListAlignment, ListOffset, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, Render, Role,
    ScrollDelta, ScrollEvent, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _,
    Subscription, TestSupportExt as _, Window, tabular_digits,
};
use omp_core::plan_detect::PlanCard;
use omp_core::session_transcript::{
    ToolFileOutput, ToolTruncation, Transcript, TranscriptMessage,
};
use omp_core::turn_stats::{
    average_tokens_per_second, format_duration_long, format_token_count,
    format_tokens_per_second, TurnSummary,
};

use crate::process_display::ProcessDisplay;
use crate::transcript_store::{
    FoldRole, RowFold, RowKind, TranscriptRow, TranscriptStore, TurnFold,
};
use crate::workbench::{strip_mode_directives, UiEvent, Workbench};

type ImageCache = Rc<RefCell<HashMap<String, Option<Arc<Image>>>>>;

/// 灯箱缩放倍率相对「适应窗口」基准，1.0 即整张图完整落在视口内。
const LIGHTBOX_MIN_SCALE: f32 = 0.25;
const LIGHTBOX_MAX_SCALE: f32 = 8.0;

/// 滚轮每行滚动的像素（gpui List 内置为 20px/行，3 行一格仅 60px）。
const WHEEL_PX_PER_LINE: f32 = 36.0;
/// 平滑滚动每 16ms 向目标逼近的比例。
const WHEEL_EASE: f32 = 0.35;
const LIGHTBOX_ZOOM_STEP: f32 = 1.25;

struct LightboxState {
    uri: String,
    scale: f32,
    offset: (f32, f32),
}

#[derive(Clone, Copy)]
struct ScrollAnchor {
    full_render: bool,
    follow_tail: bool,
    item_ix: usize,
}

pub struct TranscriptView {
    workbench: Entity<Workbench>,
    window: AnyWindowHandle,
    list: ListState,
    store: TranscriptStore,
    image_cache: ImageCache,
    lightbox: Option<LightboxState>,
    lightbox_drag: Option<(f32, f32)>,
    pulse: Option<(String, Instant)>,
    full_render: bool,
    full_scroll: ScrollHandle,
    pinned: bool,
    status_hide_level: u8,
    /// 尚未消化的滚轮位移（正数向下）；按位移滚动，不对抗列表重测后的像素坐标。
    scroll_remaining: f32,
    scroll_anim: bool,
    _sub: Subscription,
}

impl TranscriptView {
    pub fn new(
        workbench: Entity<Workbench>,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Self {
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
                // 跨会话跳转时先同步到目标会话的行模型，再定位并展开折叠轮次。
                this.sync(cx);
                if let Some(index) = this.row_of_message(id, cx) {
                    this.expand_fold_for_row(index);
                    this.pause_following_tail();
                    this.list.scroll_to_reveal_item(index);
                    this.pinned = false;
                }
                cx.notify();
            }
        });
        // 运行中 100ms 刷一次（显示精度 0.1s，步进才均匀）；空闲 1s 轮询。
        let ticking = |workbench: &Workbench| {
            let live = workbench.live_turn_active(now_ms());
            let timed = workbench
                .active_id
                .as_ref()
                .and_then(|id| workbench.transcripts.get(id))
                .is_some_and(|transcript| {
                    transcript_live(transcript)
                        || transcript.retry_in_flight
                        || transcript.retry_deadline.is_some()
                        || transcript.history_loading
                        || transcript.recovery_phase.is_some()
                });
            live || timed
        };
        let view_window = window;
        cx.spawn(async move |this, cx| loop {
            let ticking_now = cx
                .update_window(view_window, |_, _window, cx| {
                    this.upgrade().is_some_and(|view| {
                        view.read_with(cx, |view, cx| ticking(view.workbench.read(cx)))
                    })
                })
                .unwrap_or(false);
            let interval = if ticking_now {
                Duration::from_millis(100)
            } else {
                Duration::from_secs(1)
            };
            cx.background_executor().timer(interval).await;
            let alive = cx.update_window(view_window, |_, _window, cx| {
                let Some(view) = this.upgrade() else {
                    return false;
                };
                view.update(cx, |view, cx| {
                    if ticking(view.workbench.read(cx)) {
                        cx.notify();
                    }
                });
                true
            });
            if !matches!(alive, Ok(true)) {
                break;
            }
        })
        .detach();
        Self {
            workbench,
            window,
            list,
            store: TranscriptStore::new(),
            image_cache: Rc::new(RefCell::new(HashMap::new())),
            lightbox: None,
            lightbox_drag: None,
            pulse: None,
            full_render: false,
            full_scroll: ScrollHandle::new(),
            pinned: true,
            status_hide_level: 0,
            scroll_remaining: 0.0,
            scroll_anim: false,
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

    /// 跳转到已折叠轮次内的过程行前，先展开所属轮次，避免滚到 0 高行。
    fn expand_fold_for_row(&mut self, row_index: usize) {
        let Some(fold) = self.store.rows().get(row_index).and_then(|row| row.fold.clone())
        else {
            return;
        };
        let session = self.store.session().to_owned();
        self.store.set_collapse(&session, &fold.key, true);
        self.remeasure_fold(&fold.key);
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
        let old_top = self.list.logical_scroll_top();
        let old_top_key = self
            .store
            .rows()
            .get(old_top.item_ix)
            .map(|row| row.key.clone());
        let old_full_offset = self.full_scroll.offset().y;
        let old_full_max = self.full_scroll.max_offset().y;
        let old_full_following = old_full_max > px(0.0)
            && (-old_full_offset - old_full_max).abs() <= px(2.0);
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
        let force_override = workbench
            .session_ui
            .peek(&id)
            .and_then(|state| state.force_expanded);
        // 会话级「全部展开/收起」优先；没有时由各块按 ProcessDisplay 默认，
        // 设置里的「详情默认状态」只补充未明确指定的默认值，不能盖掉运行中展开。
        let mut force_changed = self.store.set_force_expanded(&id, force_override);
        force_changed |= self
            .store
            .set_details_default_expanded(!workbench.details_default_collapsed);
        force_changed |= self
            .store
            .set_force_fold_expanded(&id, force_override.map(|_| true));
        let was_following_tail = self.list.is_following_tail();
        let synced = self.store.sync_with_prose(&id, transcript, prose_only);
        let head_trimmed = synced.head_trimmed;
        if head_trimmed {
            self.store.prune_collapses(&id, &transcript.messages);
        }
        if synced.reset {
            self.cancel_scroll_animation();
            self.list.reset(self.store.rows().len());
            self.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
        } else if let Some(patch) = synced.patch {
            // 头部裁剪改变的是旧行索引，不能直接按新下标 splice；保留当前可见行，
            // 重测后把索引锚点换算成新位置，避免落到被裁区域。
            if head_trimmed {
                self.cancel_scroll_animation();
                let old_key = old_top_key;
                let new_top = old_top.item_ix.saturating_sub(patch.removed);
                let new_count = self.store.rows().len();
                let target = old_key
                    .as_ref()
                    .and_then(|key| {
                        self.store.rows().iter().position(|row| &row.key == key)
                    })
                    .unwrap_or(new_top)
                    .min(new_count.saturating_sub(1));
                self.list.splice(0..self.list.item_count(), new_count);
                self.remeasure_rows();
                if was_following_tail {
                    self.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
                    self.list.scroll_to_end();
                } else {
                    self.list.scroll_to(ListOffset {
                        item_ix: target,
                        offset_in_item: px(0.0),
                    });
                }
                self.pinned = was_following_tail;
                if self.full_render {
                    if old_full_following {
                        self.full_scroll.scroll_to_bottom();
                    } else {
                        self.full_scroll.scroll_to_top_of_item(target);
                    }
                }
            } else if patch.remeasure_count > 0 {
                self.list
                    .remeasure_items(patch.start..patch.start + patch.remeasure_count);
            } else if patch.removed != 0 || patch.inserted != 0 {
                self.list.splice(
                    patch.start..patch.start + patch.removed,
                    patch.inserted,
                );
            }
            if force_changed {
                self.remeasure_rows();
            }
        } else if force_changed {
            self.remeasure_rows();
        }
    }

    fn cancel_scroll_animation(&mut self) {
        self.scroll_remaining = 0.0;
        self.scroll_anim = false;
    }

    fn pause_following_tail(&mut self) {
        self.cancel_scroll_animation();
        self.list.pause_following_tail();
        self.pinned = false;
    }

    fn remeasure_rows(&self) {
        let count = self.store.rows().len();
        if count > 0 {
            self.list.remeasure_items(0..count);
        }
    }

    /// 轮次折叠键只重测该轮摘要行到最终回答行的区间，其余折叠块仍全量重测。
    fn remeasure_fold(&self, key: &str) {
        match self.store.fold_row_range(key) {
            Some((start, end)) => self.list.remeasure_items(start..end),
            None => self.remeasure_rows(),
        }
    }

    fn toggle(&mut self, session: &str, key: &str, default: bool, cx: &mut Context<Self>) {
        let anchor = self.capture_scroll_anchor();
        self.store.toggle_expanded_with_default(session, key, default);
        if key.starts_with("fold:") {
            self.remeasure_fold(key);
        } else {
            self.remeasure_rows();
        }
        self.restore_scroll_anchor(anchor);
        if !self.full_render {
            self.pinned = self.list.is_following_tail();
        }
        cx.notify();
    }

    /// 灯箱 overlay 挂在 Workbench 根节点：状态变化必须同时通知 Workbench 重绘。
    fn notify_lightbox(&self, cx: &mut Context<Self>) {
        cx.notify();
        self.workbench.update(cx, |_, cx| cx.notify());
    }

    fn open_image(&mut self, uri: &str, cx: &mut Context<Self>) {
        self.lightbox = Some(LightboxState {
            uri: uri.to_owned(),
            scale: 1.0,
            offset: (0.0, 0.0),
        });
        self.lightbox_drag = None;
        self.notify_lightbox(cx);
    }

    pub(crate) fn total_duration_ms(&self, now: i64) -> i64 {
        self.store.total_duration_ms(now)
    }

    pub(crate) fn total_tokens(&self) -> i64 {
        self.store.total_tokens()
    }

    pub(crate) fn total_output_tokens(&self) -> i64 {
        self.store.total_output_tokens()
    }

    pub(crate) fn total_output_duration_ms(&self) -> i64 {
        self.store.total_output_duration_ms()
    }

    pub fn lightbox_open(&self) -> bool {
        self.lightbox.is_some()
    }

    pub fn close_lightbox(&mut self, cx: &mut Context<Self>) {
        self.lightbox = None;
        self.lightbox_drag = None;
        self.notify_lightbox(cx);
    }

    pub(crate) fn lightbox_snapshot(&self) -> Option<(String, f32, (f32, f32))> {
        self.lightbox
            .as_ref()
            .map(|state| (state.uri.clone(), state.scale, state.offset))
    }

    fn zoom_lightbox(&mut self, factor: f32, cx: &mut Context<Self>) {
        let Some(state) = self.lightbox.as_mut() else {
            return;
        };
        let scale = (state.scale * factor).clamp(LIGHTBOX_MIN_SCALE, LIGHTBOX_MAX_SCALE);
        let ratio = scale / state.scale;
        state.scale = scale;
        // 以视口中心为缩放锚点：偏移按倍率同步放大，中心点不动。
        state.offset = (state.offset.0 * ratio, state.offset.1 * ratio);
        self.notify_lightbox(cx);
    }

    fn reset_lightbox_view(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.lightbox.as_mut() {
            state.scale = 1.0;
            state.offset = (0.0, 0.0);
        }
        self.notify_lightbox(cx);
    }

    fn zoom_lightbox_by_scroll(&mut self, delta: &ScrollDelta, cx: &mut Context<Self>) {
        let steps = match delta {
            ScrollDelta::Lines(point) => point.y,
            ScrollDelta::Pixels(point) => point.y.as_f32() / 100.0,
        };
        if steps != 0.0 {
            self.zoom_lightbox(1.1f32.powf(steps), cx);
        }
    }

    fn begin_lightbox_drag(&mut self, x: f32, y: f32, click_count: usize, cx: &mut Context<Self>) {
        if click_count >= 2 {
            if let Some(state) = self.lightbox.as_mut() {
                let zoomed = state.scale > 1.0;
                state.scale = if zoomed { 1.0 } else { 2.0 };
                state.offset = (0.0, 0.0);
            }
            self.lightbox_drag = None;
            self.notify_lightbox(cx);
            return;
        }
        self.lightbox_drag = Some((x, y));
    }

    fn drag_lightbox(&mut self, x: f32, y: f32, pressed: bool, cx: &mut Context<Self>) {
        let Some((last_x, last_y)) = self.lightbox_drag else {
            return;
        };
        if !pressed {
            self.lightbox_drag = None;
            return;
        }
        if let Some(state) = self.lightbox.as_mut() {
            state.offset.0 += x - last_x;
            state.offset.1 += y - last_y;
            self.lightbox_drag = Some((x, y));
            self.notify_lightbox(cx);
        }
    }

    fn end_lightbox_drag(&mut self, _cx: &mut Context<Self>) {
        self.lightbox_drag = None;
    }

    /// 滚轮：放大步长（默认 20px/行偏慢）并按剩余位移缓动，避免离散跳动。
    fn on_wheel(&mut self, delta: &ScrollDelta, cx: &mut Context<Self>) {
        let dy = match delta {
            ScrollDelta::Lines(p) => p.y * WHEEL_PX_PER_LINE,
            ScrollDelta::Pixels(p) => p.y.as_f32(),
        };
        if dy == 0.0 || self.list.max_offset_for_scrollbar().y <= px(0.0) {
            return;
        }
        if dy < 0.0 && self.list.is_following_tail() {
            return;
        }
        if dy > 0.0 && self.list.is_following_tail() {
            // 先冻结真实位置，避免流式布局在首个动画帧前把视图抢回底部。
            self.pause_following_tail();
        }
        self.scroll_remaining -= dy;
        if self.scroll_anim || self.scroll_remaining.abs() < 0.5 {
            return;
        }
        // 立刻离开尾锚点，后续布局才不会在首个 16ms 帧前重新进入贴底跟随。
        let first_step = self.scroll_remaining * WHEEL_EASE;
        self.scroll_remaining -= first_step;
        self.list.scroll_by(px(first_step));
        self.pinned = self.list.is_following_tail();
        self.scroll_anim = true;
        let window = self.window;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let keep = cx.update_window(window, |_, _window, cx| {
                let Some(view) = this.upgrade() else {
                    return false;
                };
                view.update(cx, |view, cx| {
                    if view.list.is_scrollbar_dragging() {
                        view.cancel_scroll_animation();
                        return false;
                    }
                    let max = view.list.max_offset_for_scrollbar().y.as_f32().max(0.0);
                    let current = (-view.list.scroll_px_offset_for_scrollbar().y.as_f32())
                        .clamp(0.0, max);
                    let mut step = view.scroll_remaining * WHEEL_EASE;
                    if step > 0.0 {
                        step = step.min((max - current).max(0.0));
                    } else if step < 0.0 {
                        step = step.max(-current);
                    }
                    if step.abs() < 0.5 {
                        view.cancel_scroll_animation();
                        if current + step >= max - 0.5 {
                            view.list
                                .set_follow_mode(my_gpui_kit::FollowMode::Tail);
                            view.list.scroll_to_end();
                        }
                        view.pinned = view.list.is_following_tail();
                        cx.notify();
                        return false;
                    }
                    view.scroll_remaining -= step;
                    view.list.scroll_by(px(step));
                    view.pinned = view.list.is_following_tail();
                    cx.notify();
                    true
                })
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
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

    pub fn toggle_full_render(&mut self, cx: &mut Context<Self>) {
        self.full_render = !self.full_render;
        cx.notify();
    }

    pub(crate) fn details_expanded(&self) -> bool {
        self.store.details_expanded()
    }

    pub(crate) fn toggle_details(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.workbench.read(cx).active_id.clone() else {
            return;
        };
        let target = !self.store.details_expanded();
        let anchor = self.capture_scroll_anchor();
        self.cancel_scroll_animation();
        self.workbench.update(cx, |wb, cx| {
            wb.session_ui
                .mutate(&id, |state| state.force_expanded = Some(target));
            cx.notify();
        });
        self.store.clear_detail_collapses(&id);
        self.sync(cx);
        self.restore_scroll_anchor(anchor);
        self.pinned = if self.full_render {
            anchor.follow_tail
        } else {
            self.list.is_following_tail()
        };
        cx.notify();
        self.workbench.update(cx, |_, cx| cx.notify());
    }

    fn capture_scroll_anchor(&self) -> ScrollAnchor {
        if self.full_render {
            let offset = self.full_scroll.offset().y;
            let max = self.full_scroll.max_offset().y;
            let follow_tail = max > px(0.0) && (-offset - max).abs() <= px(2.0);
            let (item_ix, _) = self.full_scroll.logical_scroll_top();
            ScrollAnchor {
                full_render: true,
                follow_tail,
                item_ix,
            }
        } else {
            ScrollAnchor {
                full_render: false,
                follow_tail: self.list.is_following_tail(),
                item_ix: self.list.logical_scroll_top().item_ix,
            }
        }
    }

    fn restore_scroll_anchor(&self, anchor: ScrollAnchor) {
        if anchor.full_render {
            if anchor.follow_tail {
                self.full_scroll.scroll_to_bottom();
            } else {
                self.full_scroll.scroll_to_top_of_item(anchor.item_ix);
            }
            return;
        }
        if anchor.follow_tail {
            self.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
            self.list.scroll_to_end();
            return;
        }
        let count = self.store.rows().len();
        if count == 0 {
            return;
        }
        self.list.scroll_to(ListOffset {
            item_ix: anchor.item_ix.min(count - 1),
            offset_in_item: px(0.0),
        });
    }

    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.cancel_scroll_animation();
        self.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
        self.list.scroll_to_end();
        self.pinned = true;
        cx.notify();
    }
}

impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(cx);
        // 滚轮 / 滚动条拖动都不经过 List 的 scroll_handler，这里统一回读跟随状态。
        self.pinned = self.list.is_following_tail();
        let p = my_gpui_kit::palette(cx);
        let session = self.store.session().to_owned();
        let row_count = self.store.rows().len();
        let pulse = self.pulse.clone();
        let list = self.list.clone();
        let view = cx.entity();
        let workbench = self.workbench.clone();
        let image_cache = self.image_cache.clone();

        let starting = {
            let wb = self.workbench.read(cx);
            let Some(transcript) = wb.transcripts.get(&session) else {
                return div().into_any_element();
            };
            wb.is_session_starting(&session)
                && transcript.messages.is_empty()
                && !transcript.busy
                && !transcript.awaiting_response
                && !transcript.compacting
                && !transcript.retrying
                && transcript.last_error.is_none()
        };

        let session_for_rows = session.clone();
        let view_for_list = view.clone();
        let image_cache_for_list = image_cache.clone();
        let pulse_for_list = pulse.clone();
        let list_el = my_gpui_kit::list(list, move |index, window, cx| {
            view_for_list.update(cx, |view, cx| {
                let Some(row) = view.store.rows().get(index).cloned() else {
                    return div().into_any_element();
                };
                // 只克隆当前行需要的消息，渲染期间不再持有转录的读借用（闭包里还要可变借用 App）。
                let (data, display) = {
                    let workbench = view.workbench.read(cx);
                    let Some(transcript) = workbench.transcripts.get(&session_for_rows) else {
                        return div().into_any_element();
                    };
                    let live = transcript_live(transcript);
                    (
                        build_row_data(&row, transcript, live),
                        workbench.process_display,
                    )
                };
                let Some(data) = data else {
                    return div().into_any_element();
                };
                let font_size = session_font_size(&view.workbench, cx);
                let view_entity = cx.entity();
                let (can_recall, is_latest_user) = {
                    let wb = view.workbench.read(cx);
                    recall_flags(&wb, &view.store, &session_for_rows, &row)
                };
                render_row(
                    &row,
                    data,
                    &session_for_rows,
                    &view_entity,
                    &view.workbench,
                    &view.store,
                    font_size,
                    &image_cache_for_list,
                    &pulse_for_list,
                    display,
                    can_recall,
                    is_latest_user,
                    window,
                    cx,
                )
            })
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
            let font_size_full = session_font_size(&workbench, cx);
            let full_scroll = self.full_scroll.clone();
            let mut column = div()
                .id("transcript-full-list")
                .test_support()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .track_scroll(&full_scroll)
                .overflow_y_scrollbar();
            for index in 0..row_count {
                let Some(row) = self.store.rows().get(index).cloned() else {
                    break;
                };
                let (data, display) = {
                    let wb = wb_full.read(cx);
                    let Some(transcript) = wb.transcripts.get(&session_full) else {
                        break;
                    };
                    let live = transcript_live(transcript);
                    (
                        build_row_data(&row, transcript, live),
                        wb.process_display,
                    )
                };
                let Some(data) = data else { continue };
                let (can_recall, is_latest_user) = recall_flags(wb_full.read(cx), &self.store, &session_full, &row);
                column = column.child(render_row(
                    &row,
                    data,
                    &session_full,
                    &view_full,
                    &wb_full,
                    &self.store,
                    font_size_full,
                    &cache_full,
                    &pulse_full,
                    display,
                    can_recall,
                    is_latest_user,
                    window,
                    cx,
                ));
            }
            column.into_any_element()
        } else {
            let view_wheel = view.clone();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(list_el.flex_1().min_h_0())
                // 后画的兄弟节点先收到冒泡滚轮事件，在这里接管并 stop_propagation，List 自带滚动不再触发。
                .child(
                    div()
                        .id("transcript-scroll-overlay")
                        .test_support()
                        .absolute()
                        .inset_0()
                        .on_scroll(move |event: &ScrollEvent, _window, cx| {
                            cx.stop_propagation();
                            view_wheel.update(cx, |view, cx| view.on_wheel(&event.delta, cx));
                        })
                        .child(
                            my_gpui_kit::ext::thin_scrollbar(&self.list)
                                .id("transcript-scrollbar")
                                .viewport_from_layout(),
                        ),
                )
                .into_any_element()
        };

        let info_bar_expanded = workbench.read(cx).info_bar_expanded(&session);
        // 收起时整条状态栏不渲染（对齐 Tauri 的 `v-show="infoBarExpanded"`）：
        // 顶栏会话名药丸上的箭头就是展开入口，不再占一行放“展开”按钮。
        let status_bar = if info_bar_expanded {
            let now = now_ms();
            let total_duration = self.total_duration_ms(now);
            let total_tokens = self.total_tokens();
            let total_output_tokens = self.total_output_tokens();
            let total_output_duration_ms = self.total_output_duration_ms();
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
                total_output_tokens,
                total_output_duration_ms,
                hide_level,
                self.store.details_expanded(),
                window,
                cx,
            ))
        } else {
            None
        };

        let root = div()
            .id("transcript-view")
            .test_support()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .when_some(status_bar, |this, bar| this.child(bar))
            .child(list);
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
    if transcript.compacting {
        return WaitingData {
            label: transcript
                .compaction_label
                .clone()
                .unwrap_or_else(|| "正在压缩上下文…".to_string()),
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
        plan_anchor: bool,
        plan_annotatable: bool,
        live: bool,
    },
    Tools {
        messages: Vec<TranscriptMessage>,
        live: bool,
    },
    Summary {
        summary: TurnSummary,
        activity: String,
    },
    Plan(PlanCard),
    Fold {
        fold: TurnFold,
        activity: String,
    },
    RunningStatus {
        label: String,
        warning: bool,
    },
}

/// 转录仍在推进（流式 / 等回包 / 重试 / 后台任务未交付），工具耗时按实时计算。
fn transcript_live(transcript: &Transcript) -> bool {
    transcript.busy
        || transcript.awaiting_response
        || transcript.retrying
        || transcript.background_jobs > 0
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
            plan_anchor,
            plan_annotatable,
            ..
        } => transcript.messages.get(*message).cloned().map(|message| {
            let tool_messages = tools
                .iter()
                .filter_map(|index| transcript.messages.get(*index).cloned())
                .collect();
            RowData::Assistant {
                message,
                tools: tool_messages,
                plan_anchor: *plan_anchor,
                plan_annotatable: *plan_annotatable,
                live,
            }
        }),
        RowKind::ToolGroup { indices, .. } => {
            let messages: Vec<TranscriptMessage> = indices
                .iter()
                .filter_map(|index| transcript.messages.get(*index).cloned())
                .collect();
            (!messages.is_empty()).then_some(RowData::Tools { messages, live })
        }
        RowKind::TurnSummary { summary } => Some(RowData::Summary {
            activity: if summary.running {
                running_activity(transcript, now_ms(), summary.start_at)
            } else {
                String::new()
            },
            summary: summary.clone(),
        }),
        RowKind::PlanCard { card } => Some(RowData::Plan(card.clone())),
        RowKind::TurnFold { fold } => Some(RowData::Fold {
            activity: if fold.running {
                running_activity(transcript, now_ms(), fold.start_at)
            } else {
                String::new()
            },
            fold: fold.clone(),
        }),
        RowKind::RunningStatus { start_at } => Some(RowData::RunningStatus {
            label: running_activity(transcript, now_ms(), *start_at),
            warning: waiting_data(transcript).warning,
        }),
    }
}

/// 运行中状态行的真实活动文案：按重试/恢复、运行中工具、生成/思考、等待依次判断。
/// 思考与等待空白期附带每 5 秒轮换的随机状态语。
fn running_activity(transcript: &Transcript, now: i64, start_at: i64) -> String {
    let waiting = waiting_data(transcript);
    if waiting.warning
        || transcript.retry_in_flight
        || transcript.retrying
        || transcript.retry_deadline.is_some_and(|deadline| deadline > now)
        || transcript.recovery_phase.is_some()
        || transcript.advisor_catchup
        || transcript.compacting
    {
        return waiting.label;
    }
    let quip = crate::status_quips::quip_at(start_at, now);
    if let Some(message) = transcript
        .messages
        .iter()
        .rev()
        .find(|message| {
            message.role == "assistant" && message.streaming && message.tool_name.is_none()
        })
    {
        if !message.text.trim().is_empty() {
            return "正在生成回复".into();
        }
        if !message.thinking.trim().is_empty() {
            return format!("正在深度思考 · {quip}");
        }
        return format!("正在思考 · {quip}");
    }
    // 只看本轮（最后一条 user 之后）的运行中工具：上一轮遗留的后台任务不能抢本轮文案。
    let turn_start = transcript
        .messages
        .iter()
        .rposition(|message| message.role == "user")
        .map_or(0, |index| index + 1);
    if let Some(tool) = transcript.messages[turn_start..]
        .iter()
        .rev()
        .find(|message| message.tool_name.is_some() && tool_status_of(message) == ToolStatus::Running)
    {
        let name = short_tool_name(tool.tool_name.as_deref().unwrap_or_default());
        let (verb, _) = tool_category_of(name).verbs();
        let detail = tool_summary(name, tool.tool_args.as_ref());
        if detail.is_empty() || detail == name {
            return format!("{verb} {name}");
        }
        return format!("{verb} {name} · {detail}");
    }
    if transcript.busy || transcript.awaiting_response {
        format!("思考中 · {quip}")
    } else {
        "处理中".into()
    }
}

/// 轮次折叠当前是否展开（`never` 模式恒展开）。
fn row_fold_expanded(
    fold: &RowFold,
    session: &str,
    store: &TranscriptStore,
    display: ProcessDisplay,
) -> bool {
    if display == ProcessDisplay::Never {
        return true;
    }
    store.is_expanded_with_default(session, &fold.key, display.fold_default_expanded(fold.running))
}

fn message_running(message: &TranscriptMessage) -> bool {
    message.streaming || message.tool_status.as_deref() == Some("running")
}

/// 判断当前行是否可撤回、是否为最新一条用户消息。
/// 撤回要求会话空闲；闲时/撤回按钮只收敛到最新一条用户消息。
fn recall_flags(
    workbench: &Workbench,
    store: &TranscriptStore,
    session: &str,
    row: &TranscriptRow,
) -> (bool, bool) {
    let busy = workbench.is_session_busy(session);
    let latest_user_id = store.rows().iter().rev().find_map(|candidate| match &candidate.kind {
        RowKind::Message { index } => workbench
            .transcripts
            .get(session)
            .and_then(|transcript| transcript.messages.get(*index))
            .filter(|message| message.role == "user")
            .map(|message| message.id.as_str()),
        _ => None,
    });
    let is_latest_user = matches!(&row.kind, RowKind::Message { index }
        if workbench
            .transcripts
            .get(session)
            .and_then(|transcript| transcript.messages.get(*index))
            .is_some_and(|message| message.role == "user" && Some(message.id.as_str()) == latest_user_id));
    (!busy, is_latest_user)
}

#[allow(clippy::too_many_arguments)]
fn render_row(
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
fn active_process_row_line(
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
fn session_font_size(workbench: &Entity<Workbench>, cx: &App) -> f32 {
    let size = workbench.read(cx).session_font_size;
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
fn assistant_row(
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
    fn icon(self) -> &'static str {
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

    fn verbs(self) -> (&'static str, &'static str) {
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

    fn headline_keys(self) -> &'static [&'static str] {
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
fn tool_group_inner(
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
fn step_thinking_row(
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

fn group_preview_names(messages: &[&TranscriptMessage]) -> String {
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

fn status_spinner(color: my_gpui_kit::Hsla, cx: &App) -> my_gpui_kit::AnyElement {
    let motion = my_gpui_kit::motion_enabled(cx);
    my_gpui_kit::MyIcon::new("LoaderCircle")
        .size(px(14.0))
        .color(color)
        .spin(motion)
        .into_any_element()
}

fn status_check(color: my_gpui_kit::Hsla) -> my_gpui_kit::AnyElement {
    my_gpui_kit::MyIcon::new("CircleCheck")
        .size(px(14.0))
        .color(color)
        .into_any_element()
}

fn status_error(color: my_gpui_kit::Hsla) -> my_gpui_kit::AnyElement {
    my_gpui_kit::MyIcon::new("Warning")
        .size(px(14.0))
        .color(color)
        .into_any_element()
}

/// 每轮唯一的固定高度状态行：运行中显示实时活动，完成后原地变为单行摘要。
#[allow(clippy::too_many_arguments)]
fn turn_status_line(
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

fn turn_summary_row(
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

fn plan_card_row(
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
fn plan_annotate_panel(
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
fn plan_annotated_segments(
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

/// 一轮执行状态的固定高度单行：运行中显示实时活动，完成后原地变为摘要；点击展开/收起过程。
fn fold_header_row(
    fold: &TurnFold,
    activity: &str,
    session: &str,
    view: &Entity<TranscriptView>,
    store: &TranscriptStore,
    display: ProcessDisplay,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let default_expanded = display.fold_default_expanded(fold.running);
    let _ = store.is_expanded_with_default(session, &fold.key, default_expanded);
    let duration = if fold.running {
        (now_ms() - fold.start_at).max(0)
    } else {
        fold.duration_ms
    };
    let failed = fold.failed && !fold.running;
    let icon = if fold.running {
        status_spinner(p.warning_text, cx)
    } else if failed {
        status_error(p.danger_text)
    } else {
        status_check(p.text_tertiary)
    };
    let tone = if fold.running {
        p.warning_text
    } else if failed {
        p.danger_text
    } else {
        p.text_secondary
    };
    let mut text = if fold.running {
        format!("执行中 · {activity}")
    } else {
        let mut text = if failed {
            format!("异常 · 耗时 {}", format_duration_long(duration))
        } else {
            format!("已完成 · 耗时 {}", format_duration_long(duration))
        };
        if fold.thinking_count > 0 {
            text.push_str(&format!(" · 思考 {} 次", fold.thinking_count));
        }
        if fold.tool_count > 0 {
            text.push_str(&format!(" · 工具 {} 次", fold.tool_count));
        }
        if fold.background_jobs > 0 {
            text.push_str(&format!(
                " · {} 个后台任务运行中",
                fold.background_jobs
            ));
        }
        text
    };
    if fold.running {
        if fold.thinking_count > 0 {
            text.push_str(&format!(" · 思考 {} 次", fold.thinking_count));
        }
        if fold.tool_count > 0 {
            text.push_str(&format!(" · 工具 {} 次", fold.tool_count));
        }
    }
    let question_id = fold
        .key
        .strip_prefix("fold:")
        .unwrap_or(&fold.key);
    let id = SharedString::from(format!("turn-fold-{question_id}"));
    let click = (display != ProcessDisplay::Never).then(|| {
        let key = fold.key.clone();
        let session = session.to_owned();
        let view = view.clone();
        Rc::new(move |_: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                this.toggle(&session, &key, default_expanded, cx)
            });
        }) as Rc<dyn Fn(&mut Window, &mut App)>
    });
    turn_status_line(p, id, icon, text, tone, fold.tokens, click)
}

/// 独立运行状态行（尚无回复轮次时）：固定高度单行，与轮末状态行同高，显示活动 + 随机状态语。
fn running_status_row(label: &str, warning: bool, cx: &mut App) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let (icon, tone) = if warning {
        (status_error(p.warning_text), p.warning_text)
    } else {
        (status_spinner(p.accent, cx), p.text_secondary)
    };
    turn_status_line(
        p,
        SharedString::from("transcript-running-status"),
        icon,
        label.to_owned(),
        tone,
        None,
        None,
    )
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

fn image_strip(
    images: &[String],
    id_prefix: &str,
    cache: &ImageCache,
    view: &Entity<TranscriptView>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let blobs_dir = omp_blobs_dir();
    div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(images.iter().enumerate().map(|(index, uri)| {
            let key = format!("{id_prefix}-{index}");
            thumbnail(uri, &key, cache, blobs_dir.as_deref(), view, cx)
        }))
        .into_any_element()
}

/// omp 会话把用户图片落在 `~/.omp/agent/blobs/<sha256>`，转录里存的是 blob: 引用。
/// 不读 TranscriptView 实体：lightbox_overlay 在 render 的 update 租约内同步调用，自读会 panic。
fn omp_blobs_dir() -> Option<PathBuf> {
    omp_core::host::try_host()
        .and_then(|host| host.dirs().omp_dir().ok())
        .map(|dir| dir.join("blobs"))
}

fn thumbnail(
    uri: &str,
    key: &str,
    cache: &ImageCache,
    blobs_dir: Option<&Path>,
    view: &Entity<TranscriptView>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let content: my_gpui_kit::AnyElement = match cached_image(cache, uri, blobs_dir) {
        Some(image) => my_gpui_kit::img(image)
            .object_fit(ObjectFit::Contain)
            .max_w(px(240.0))
            .max_h(px(150.0))
            .into_any_element(),
        None if uri.starts_with("http") => my_gpui_kit::img(SharedString::from(uri.to_string()))
            .object_fit(ObjectFit::Contain)
            .max_w(px(240.0))
            .max_h(px(150.0))
            .into_any_element(),
        None => div()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(p.text_tertiary)
            .child("[图片无法加载]")
            .into_any_element(),
    };
    div()
        .id(SharedString::from(format!("thumb-{key}")))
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

/// 灯箱挂在 workbench 根节点的 overlays 上（全窗口覆盖）。状态由调用方先拍快照，
/// 渲染租约内不得再读 TranscriptView（否则 entity_map 双重租约 panic）。
pub(crate) fn render_image_lightbox(
    view: &Entity<TranscriptView>,
    overlays: &mut Vec<my_gpui_kit::AnyElement>,
    window: &Window,
    cx: &mut App,
) {
    let (snapshot, cache) = {
        let state = view.read(cx);
        (state.lightbox_snapshot(), state.image_cache.clone())
    };
    let Some((uri, scale, offset)) = snapshot else {
        return;
    };
    let viewport = window.viewport_size();
    // 基准盒（scale=1 时整张图完整可见）：扣掉右上关闭按钮与底部工具条的位置。
    let base = (
        (viewport.width.as_f32() - 96.0).max(200.0),
        (viewport.height.as_f32() - 150.0).max(150.0),
    );
    overlays.push(lightbox_overlay(
        &uri,
        scale,
        offset,
        base,
        view.clone(),
        &cache,
        cx,
    ));
}

fn lightbox_overlay(
    uri: &str,
    scale: f32,
    offset: (f32, f32),
    base: (f32, f32),
    view: Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let blobs_dir = omp_blobs_dir();
    // 显式盒尺寸 + ObjectFit::Contain：无需图片固有尺寸即可适配视口并等比缩放。
    let box_w = (base.0 * scale).max(1.0);
    let box_h = (base.1 * scale).max(1.0);
    let image: my_gpui_kit::AnyElement = match cached_image(cache, uri, blobs_dir.as_deref()) {
        Some(image) => my_gpui_kit::img(image)
            .object_fit(ObjectFit::Contain)
            .w(px(box_w))
            .h(px(box_h))
            .into_any_element(),
        None if uri.starts_with("http") => my_gpui_kit::img(SharedString::from(uri.to_string()))
            .object_fit(ObjectFit::Contain)
            .w(px(box_w))
            .h(px(box_h))
            .into_any_element(),
        None => div()
            .text_sm()
            .text_color(p.text_primary)
            .child("图片无法加载")
            .into_any_element(),
    };
    let zoom_button = |id: &'static str, icon: &'static str, label: &'static str, factor: f32| {
        let view = view.clone();
        my_gpui_kit::MyIconButton::new(id, icon)
            .size(px(crate::ui_metrics::icon::HERO))
            .accessibility_label(label)
            .tooltip(label)
            .on_click(move |_, cx| {
                view.update(cx, |this, cx| this.zoom_lightbox(factor, cx));
            })
    };
    div()
        .id("transcript-image-lightbox")
        .test_support()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .overflow_hidden()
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
        .on_scroll({
            let view = view.clone();
            move |event: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                view.update(cx, |this, cx| this.zoom_lightbox_by_scroll(&event.delta, cx));
            }
        })
        .on_mouse_move({
            let view = view.clone();
            move |event: &MouseMoveEvent, _, cx| {
                let x = event.position.x.as_f32();
                let y = event.position.y.as_f32();
                let pressed = event.pressed_button.is_some();
                view.update(cx, |this, cx| this.drag_lightbox(x, y, pressed, cx));
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.end_lightbox_drag(cx));
            }
        })
        .child(
            div()
                .id("transcript-lightbox-image")
                .relative()
                .left(px(offset.0))
                .top(px(offset.1))
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, {
                    let view = view.clone();
                    move |event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let x = event.position.x.as_f32();
                        let y = event.position.y.as_f32();
                        let click_count = event.click_count;
                        view.update(cx, |this, cx| {
                            this.begin_lightbox_drag(x, y, click_count, cx)
                        });
                    }
                })
                .child(image),
        )
        .child(
            div()
                .id("transcript-lightbox-close-wrap")
                .absolute()
                .top_2()
                .right_2()
                .on_click(|_, _, cx| cx.stop_propagation())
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
                .bottom_4()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("transcript-lightbox-toolbar")
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded(px(999.0))
                        .bg(my_gpui_kit::rgba(0x000000a0))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(zoom_button(
                            "transcript-lightbox-zoom-out",
                            "ZoomOut",
                            "缩小",
                            1.0 / LIGHTBOX_ZOOM_STEP,
                        ))
                        .child(
                            div()
                                .min_w(px(44.0))
                                .text_center()
                                .text_xs()
                                .text_color(p.text_primary)
                                .child(format!("{:.0}%", scale * 100.0)),
                        )
                        .child(zoom_button(
                            "transcript-lightbox-zoom-in",
                            "ZoomIn",
                            "放大",
                            LIGHTBOX_ZOOM_STEP,
                        ))
                        .child(
                            div()
                                .id("transcript-lightbox-fit")
                                .test_support()
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .rounded(px(999.0))
                                .text_xs()
                                .text_color(p.text_primary)
                                .hover(|style| style.bg(my_gpui_kit::rgba(0xffffff20)))
                                .child("适应窗口")
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        view.update(cx, |this, cx| this.reset_lightbox_view(cx));
                                    }
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child("滚轮缩放 · 拖拽平移 · Esc 关闭"),
                        ),
                ),
        )
        .into_any_element()
}

thread_local! {
    /// 缺失 blob 的重试记账：uri → (首次尝试时间, 次数)。短暂重试后写负缓存，避免每帧读盘。
    static BLOB_MISS: RefCell<HashMap<String, (Instant, u32)>> = RefCell::new(HashMap::new());
}

fn cached_image(cache: &ImageCache, uri: &str, blobs_dir: Option<&Path>) -> Option<Arc<Image>> {
    if let Some(found) = cache.borrow().get(uri) {
        return found.clone();
    }
    let parsed = decode_image(uri, blobs_dir);
    // blob 文件可能晚于首帧落盘：文件还不存在时保留有限重试；文件已存在但解码失败
    // 或重试次数/时限已过，则缓存失败结果，避免渲染热路径每次重绘都同步读盘。
    let blob_missing = parsed.is_none()
        && uri.strip_prefix("blob:sha256:").is_some_and(|hash| {
            !hash.is_empty()
                && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                && blobs_dir.is_some_and(|dir| !dir.join(hash).exists())
        });
    if parsed.is_some() {
        BLOB_MISS.with(|miss| {
            miss.borrow_mut().remove(uri);
        });
        cache.borrow_mut().insert(uri.to_owned(), parsed.clone());
    } else if blob_missing {
        let give_up = BLOB_MISS.with(|miss| {
            let mut miss = miss.borrow_mut();
            if miss.len() >= 256 && !miss.contains_key(uri) {
                miss.clear();
            }
            let entry = miss.entry(uri.to_owned()).or_insert((Instant::now(), 0));
            entry.1 += 1;
            entry.1 >= 3 || entry.0.elapsed() >= std::time::Duration::from_secs(2)
        });
        if give_up {
            cache.borrow_mut().insert(uri.to_owned(), None);
        }
    } else {
        cache.borrow_mut().insert(uri.to_owned(), parsed.clone());
    }
    parsed
}

fn decode_image(uri: &str, blobs_dir: Option<&Path>) -> Option<Arc<Image>> {
    if let Some(hash) = uri.strip_prefix("blob:sha256:") {
        // hash 只允许十六进制，防止引用越出 blobs 目录。
        if hash.is_empty() || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = std::fs::read(blobs_dir?.join(hash)).ok()?;
        let format = image_format_of_bytes(&bytes)?;
        return Some(Arc::new(Image::from_bytes(format, bytes)));
    }
    decode_data_image(uri)
}

fn image_format_of_bytes(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if bytes.starts_with(b"BM") {
        Some(ImageFormat::Bmp)
    } else {
        None
    }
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
    use my_gpui_kit::test::TestWindowExt as _;
    use my_gpui_kit::AppContext as _;
    use serde_json::json;

    #[my_gpui_kit::test]
    fn plan_blocks_accept_annotations(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::{size, AnyWindowHandle};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-plan-annotate-test",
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
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "帮我做个计划".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                text: "## 实施计划\n\n- 第一步\n- 第二步".into(),
                created_at: base + 1_000,
                completed_at: Some(base + 5_000),
                ..Default::default()
            },
        ];
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "计划批注".into(),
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
        cx.update_window(window, |_, window, _| {
            for id in [
                "plan-block-a1-1",
                "plan-block-a1-2",
                "plan-annotate-a1",
                "plan-annotate-send-a1",
                "plan-note-global-a1",
            ] {
                assert!(window.try_find(id).is_some(), "missing {id}");
            }
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("plan-block-a1-2", cx);
        })
        .unwrap();
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update(|cx| {
            let wb = workbench.read(cx);
            let draft = wb
                .session_ui
                .peek("s1")
                .and_then(|state| state.plan_notes.get("a1"))
                .cloned()
                .expect("点击块后应有批注草稿");
            assert!(draft.blocks.contains_key(&2));
            assert_eq!(draft.blocks.get(&2).unwrap().excerpt, "- 第一步 - 第二步");
        });
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("plan-note-a1-2").is_some(),
                "点击后应出现批注条目"
            );
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("plan-block-a1-1", cx);
        })
        .unwrap();
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update(|cx| {
            let wb = workbench.read(cx);
            let draft = wb
                .session_ui
                .peek("s1")
                .and_then(|state| state.plan_notes.get("a1"))
                .cloned()
                .unwrap();
            assert!(draft.blocks.contains_key(&1));
            assert!(draft.blocks.contains_key(&2));
        });
    }

    #[test]
    fn blob_image_uri_resolves_from_blobs_dir() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = dir.path().join("blobs");
        std::fs::create_dir_all(&blobs).unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
            .unwrap();
        std::fs::write(blobs.join("abc123"), &png).unwrap();
        assert!(decode_image("blob:sha256:abc123", Some(&blobs)).is_some());
        assert!(decode_image("blob:sha256:../secret", Some(&blobs)).is_none());
    }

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
    fn background_job_tool_stays_running_and_ticks() {
        let mut message = TranscriptMessage {
            id: "t-bg".into(),
            tool_name: Some("Bash".into()),
            tool_status: Some("success".into()),
            created_at: 1_000,
            completed_at: Some(61_000),
            duration_ms: Some(60_000),
            background_job: true,
            ..Default::default()
        };
        assert_eq!(tool_status_of(&message), ToolStatus::Running);
        assert_eq!(
            tool_elapsed(&message, true, 62_000).as_deref(),
            Some("1m01s")
        );

        message.background_job = false;
        assert_eq!(tool_status_of(&message), ToolStatus::Success);
        assert_eq!(
            tool_elapsed(&message, true, 62_000).as_deref(),
            Some("1m00s")
        );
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
        assert_eq!(tool_category_of("media.image.gen"), ToolCategory::Media);
        assert_eq!(tool_category_of("media.image.edit"), ToolCategory::Media);
        assert_eq!(tool_category_of("media.speech.speak"), ToolCategory::Media);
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
        cx.update_window(window, |_, window, cx| {
            for id in [
                "transcript-status-bar",
                "msg-u1",
                "msg-a1",
                "turn-fold-u1",
                "plan-a1",
                "plan-confirm-a1",
            ] {
                assert!(window.try_find(id).is_some(), "missing {id}");
            }
            assert!(
                window.try_find("tool-group-tools:t1").is_none(),
                "完成后过程默认折叠"
            );
            assert!(window.try_find("transcript-running-status").is_none());
            window.click("turn-fold-u1", cx);
        })
        .unwrap();
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("tool-group-tools:t1").is_some(),
                "点击摘要行后应展开过程"
            );
        })
        .unwrap();

        // 渲染租约内构建灯箱不得自读 TranscriptView（否则 entity_map 双重租约 panic）。
        let transcript_view = cx.new(|cx| TranscriptView::new(workbench.clone(), window, cx));
        transcript_view.update(cx, |view, cx| {
            let cache: ImageCache = Rc::new(RefCell::new(HashMap::new()));
            let _ = lightbox_overlay(
                "blob:sha256:abc",
                1.0,
                (0.0, 0.0),
                (960.0, 720.0),
                cx.entity(),
                &cache,
                cx,
            );
            // 灯箱缩放/平移状态：倍率夹取、中心锚点缩放、双击切换、拖拽累积。
            view.open_image("blob:sha256:abc", cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 1.0);
            view.zoom_lightbox(2.0, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 2.0);
            view.begin_lightbox_drag(10.0, 20.0, 1, cx);
            view.drag_lightbox(30.0, 45.0, true, cx);
            view.end_lightbox_drag(cx);
            assert_eq!(view.lightbox_snapshot().unwrap().2, (20.0, 25.0));
            view.zoom_lightbox(2.0, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().2, (40.0, 50.0));
            view.zoom_lightbox(100.0, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, LIGHTBOX_MAX_SCALE);
            view.reset_lightbox_view(cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 1.0);
            assert_eq!(view.lightbox_snapshot().unwrap().2, (0.0, 0.0));
            view.begin_lightbox_drag(0.0, 0.0, 2, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 2.0);
            view.begin_lightbox_drag(0.0, 0.0, 2, cx);
            assert_eq!(view.lightbox_snapshot().unwrap().1, 1.0);
            view.close_lightbox(cx);
            assert!(!view.lightbox_open());
        });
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
                window.try_find("tool-output-t1").is_none(),
                "工具卡默认收起"
            );
            window.click("tool-header-t1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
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

    #[my_gpui_kit::test]
    fn 复制按钮只在有正文的助手消息上渲染并写入剪贴板(cx: &mut my_gpui_kit::TestAppContext) {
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
        transcript.messages = vec![
            TranscriptMessage {
                id: "a-think".into(),
                role: "assistant".into(),
                thinking: "只有思考过程".into(),
                created_at: base,
                completed_at: Some(base + 500),
                ..Default::default()
            },
            TranscriptMessage {
                id: "a-text".into(),
                role: "assistant".into(),
                text: "可以复制的正文".into(),
                created_at: base + 600,
                completed_at: Some(base + 1_000),
                ..Default::default()
            },
        ];

        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "复制按钮".into(),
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
                window.try_find("tool-group-tools:a-think").is_some(),
                "缺少思考步骤组"
            );
            assert!(
                window.try_find("copy-a-think").is_none(),
                "无正文消息不应渲染复制按钮"
            );
            assert!(
                window.try_find("copy-a-text").is_some(),
                "有正文消息缺少复制按钮"
            );
            window.click("copy-a-text", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let copied = cx.update(|app| app.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some("可以复制的正文"));
    }

    #[my_gpui_kit::test]
    fn wheel_scroll_streaming_preserves_viewport(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{AnyWindowHandle, AppContext as _, size};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};
        use std::time::Duration;

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-scroll-stream-test",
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
        transcript.busy = true;
        let mut messages = Vec::new();
        for i in 0..30 {
            messages.push(TranscriptMessage {
                id: format!("u{i}"),
                role: "user".into(),
                text: format!("第 {i} 个问题：滚动测试"),
                created_at: base + i * 10_000,
                ..Default::default()
            });
            messages.push(TranscriptMessage {
                id: format!("a{i}"),
                role: "assistant".into(),
                text: format!(
                    "## 第 {i} 段回答\n\n正文段落 {i}。\n\n- 第一项\n- 第二项\n- 第三项\n\n收尾段落 {i}。"
                ),
                created_at: base + i * 10_000 + 1000,
                completed_at: Some(base + i * 10_000 + 5000),
                ..Default::default()
            });
            if i == 0 {
                messages.push(TranscriptMessage {
                    id: "t0".into(),
                    role: "tool".into(),
                    tool_name: Some("shell".into()),
                    tool_status: Some("success".into()),
                    tool_args: Some(serde_json::json!({"command": "seq 1 200"})),
                    tool_result: (1..=200)
                        .map(|line| format!("输出行 {line}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    created_at: base + 6000,
                    completed_at: Some(base + 6500),
                    ..Default::default()
                });
            }
        }
        messages.push(TranscriptMessage {
            id: "stream".into(),
            role: "assistant".into(),
            text: "流式正文 ".into(),
            streaming: true,
            created_at: base + 300_000,
            ..Default::default()
        });
        transcript.messages = messages;
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "流式滚动测试".into(),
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
        let render = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        };
        for _ in 0..3 {
            render(cx);
        }
        let anchor = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.update_window(window, |_, window, _| {
                ["msg-u29", "msg-a29", "msg-u28", "msg-a28", "msg-u27"]
                    .into_iter()
                    .find_map(|id| {
                        window
                            .try_find(id)
                            .map(|bounds| (id.to_string(), bounds.bounds().origin.y))
                    })
                    .expect("视口内应有消息")
            })
            .unwrap()
        };
        let wheel = |cx: &mut my_gpui_kit::TestAppContext, lines: f32| {
            cx.update_window(window, |_, window, cx| {
                window.dispatch_event(
                    my_gpui_kit::PlatformInput::Scroll(my_gpui_kit::ScrollEvent {
                        position: my_gpui_kit::point(px(640.0), px(430.0)),
                        delta: my_gpui_kit::ScrollDelta::Lines(my_gpui_kit::point(0.0, lines)),
                        modifiers: my_gpui_kit::Modifiers::default(),
                        touch_phase: my_gpui_kit::TouchPhase::Moved,
                        source: my_gpui_kit::ScrollSource::Pointer,
                    }),
                    cx,
                );
            })
            .unwrap();
        };

        wheel(cx, 5.0);
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(16));
            render(cx);
        }
        let before = anchor(cx);

        for i in 0..8 {
            workbench.update(cx, |wb, cx| {
                if let Some(transcript) = wb.transcripts.get_mut("s1") {
                    transcript.messages.last_mut().unwrap().text.push_str("新增流式正文。");
                    transcript.revision += 1;
                }
                cx.notify();
            });
            render(cx);
            let current = anchor(cx);
            assert_eq!(
                current.0, before.0,
                "流式新增行不得把视口拉回底部（第 {i} 次更新）"
            );
            assert!(
                (current.1 - before.1).abs() < px(1.0),
                "流式新增行不得移动当前视口锚点 {}: {:?} -> {:?}",
                before.0,
                before.1,
                current.1
            );
        }

        let before_toggle = anchor(cx);
        cx.update_window(window, |_, window, cx| {
            assert!(
                window.try_find("transcript-details-toggle").is_some(),
                "状态条应始终显示详情开关"
            );
            window.click("transcript-details-toggle", cx);
        })
        .unwrap();
        render(cx);
        assert_eq!(
            cx.update(|app| workbench.read(app).session_ui.peek("s1").and_then(|s| s.force_expanded)),
            Some(true)
        );
        let expanded = anchor(cx);
        assert_eq!(expanded.0, before_toggle.0, "展开详情不得丢失当前阅读行");
        assert!(
            (expanded.1 - before_toggle.1).abs() < px(200.0),
            "展开详情不得跳到底部或大幅移动视口: {:?} -> {:?}",
            before_toggle,
            expanded
        );
        cx.update_window(window, |_, window, cx| {
            window.click("transcript-details-toggle", cx);
        })
        .unwrap();
        render(cx);
        assert_eq!(
            cx.update(|app| workbench.read(app).session_ui.peek("s1").and_then(|s| s.force_expanded)),
            Some(false)
        );
        let collapsed = anchor(cx);
        assert_eq!(collapsed.0, before_toggle.0, "收起详情不得丢失当前阅读行");
        assert!(
            (collapsed.1 - before_toggle.1).abs() < px(200.0),
            "收起详情不得跳到底部或大幅移动视口: {:?} -> {:?}",
            before_toggle,
            collapsed
        );

        wheel(cx, -1000.0);
        for _ in 0..30 {
            cx.executor().advance_clock(Duration::from_millis(16));
            render(cx);
        }
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("transcript-back-to-bottom").is_none());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn head_trim_preserves_visible_row_and_follow_tail(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{AnyWindowHandle, AppContext as _, size};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-head-trim-test",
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
        let view_cell = Rc::new(RefCell::new(None));
        let view_build = view_cell.clone();
        let dirs_for_window = dirs.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(860.0)), |window, cx| {
                let wb = cx.new(|_| Workbench::new(dirs_for_window, status));
                *workbench_build.borrow_mut() = Some(wb.clone());
                let view = cx.new(|cx| {
                    TranscriptView::new(wb.clone(), window.window_handle(), cx)
                });
                *view_build.borrow_mut() = Some(view.clone());
                my_gpui_kit::component::Root::new(view, window, cx)
            })
            .into();
        let workbench = workbench_cell.borrow().clone().unwrap();
        let view = view_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.model = Some("test-model".into());
        transcript.busy = true;
        let mut messages = Vec::new();
        for i in 0..220 {
            messages.push(TranscriptMessage {
                id: format!("u{i}"),
                role: "user".into(),
                text: format!("问题 {i}"),
                created_at: base + i * 1000,
                ..Default::default()
            });
            messages.push(TranscriptMessage {
                id: format!("a{i}"),
                role: "assistant".into(),
                text: format!("回答 {i}"),
                created_at: base + i * 1000 + 100,
                completed_at: Some(base + i * 1000 + 200),
                ..Default::default()
            });
        }
        transcript.messages = messages;
        transcript.trim_history_window();
        assert_eq!(transcript.messages.len(), 400, "夹具裁剪后应有 400 条消息");
        workbench.update(cx, |wb, cx| {
            wb.transcripts.insert("s1".into(), transcript);
            wb.active_id = Some("s1".into());
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "窗口裁剪测试".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_cwd = Some(workspace);
            cx.notify();
        });
        let render = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        };
        for _ in 0..3 {
            render(cx);
        }
        assert_eq!(
            workbench.update(cx, |wb, _| wb.transcripts.get("s1").map(|t| t.messages.len())),
            Some(400),
            "窗口应保留 400 条消息"
        );
        let row_count = view.update(cx, |view, _| view.row_count());
        assert!(row_count > 40, "行模型应足够滚动，实际 {row_count}");
        assert_eq!(
            view.update(cx, |view, _| view.list.item_count()),
            row_count,
            "列表应同步行模型"
        );
        view.update(cx, |view, cx| {
            view.list.pause_following_tail();
            view.list.scroll_to(ListOffset {
                item_ix: 40,
                offset_in_item: px(0.0),
            });
            cx.notify();
        });
        render(cx);
        let before = view.update(cx, |view, _| view.list.logical_scroll_top().item_ix);
        assert!(before >= 20, "测试前置滚动锚点应至少为 20，实际 {before}");
        let before_key = view.update(cx, |view, _| {
            view.store.rows()[before].key.clone()
        });
        let mut transcript = workbench.update(cx, |wb, _| wb.transcripts["s1"].clone());
        for turn in 220..230 {
            transcript.messages.push(TranscriptMessage {
                id: format!("u{turn}"),
                role: "user".into(),
                text: format!("问题 {turn}"),
                created_at: base + turn * 1000,
                ..Default::default()
            });
            transcript.messages.push(TranscriptMessage {
                id: format!("a{turn}"),
                role: "assistant".into(),
                text: format!("回答 {turn}"),
                created_at: base + turn * 1000 + 100,
                completed_at: Some(base + turn * 1000 + 200),
                ..Default::default()
            });
        }
        transcript.trim_history_window();
        transcript.revision += 1;
        transcript.structure_epoch += 1;
        workbench.update(cx, |wb, cx| {
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        render(cx);
        let after = view.update(cx, |view, _| view.list.logical_scroll_top().item_ix);
        let expected_after = view.update(cx, |view, _| {
            view.store.rows().iter().position(|row| row.key == before_key).unwrap()
        });
        assert!(after < before, "头部裁剪后可见行索引应前移");
        assert_eq!(after, expected_after, "头部裁剪后可见行应保持稳定");
        assert!(!view.update(cx, |view, _| view.is_pinned()), "阅读历史时保持非贴底");
        view.update(cx, |view, cx| {
            view.list.set_follow_mode(my_gpui_kit::FollowMode::Tail);
            view.list.scroll_to_end();
            view.pinned = true;
            cx.notify();
        });
        render(cx);
        let mut transcript = workbench.update(cx, |wb, _| wb.transcripts["s1"].clone());
        for turn in 230..240 {
            transcript.messages.push(TranscriptMessage {
                id: format!("u{turn}"),
                role: "user".into(),
                text: format!("问题 {turn}"),
                created_at: base + turn * 1000,
                ..Default::default()
            });
            transcript.messages.push(TranscriptMessage {
                id: format!("a{turn}"),
                role: "assistant".into(),
                text: format!("回答 {turn}"),
                created_at: base + turn * 1000 + 100,
                completed_at: Some(base + turn * 1000 + 200),
                ..Default::default()
            });
        }
        transcript.trim_history_window();
        transcript.revision += 1;
        transcript.structure_epoch += 1;
        workbench.update(cx, |wb, cx| {
            wb.transcripts.insert("s1".into(), transcript);
            cx.notify();
        });
        render(cx);
        assert!(view.update(cx, |view, _| view.is_pinned()), "底部跟随不得因裁剪丢失");
        assert_eq!(
            view.update(cx, |view, _| view.list.item_count()),
            view.update(cx, |view, _| view.store.rows().len()),
            "裁剪后列表行数必须与行模型一致"
        );
    }

    #[my_gpui_kit::test]
    fn wheel_scroll_and_scrollbar(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::test::TestWindowExt as _;
        use my_gpui_kit::{AnyWindowHandle, AppContext as _, size};
        use omp_core::catalog::SessionMeta;
        use omp_core::session_transcript::{Transcript, TranscriptMessage};
        use std::time::Duration;

        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-scroll-test",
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
        let mut messages = Vec::new();
        for i in 0..30 {
            messages.push(TranscriptMessage {
                id: format!("u{i}"),
                role: "user".into(),
                text: format!("第 {i} 个问题：滚动测试"),
                created_at: base + i * 10_000,
                ..Default::default()
            });
            messages.push(TranscriptMessage {
                id: format!("a{i}"),
                role: "assistant".into(),
                text: format!(
                    "## 第 {i} 段回答\n\n正文段落 {i}。\n\n- 第一项\n- 第二项\n- 第三项\n\n收尾段落 {i}。"
                ),
                created_at: base + i * 10_000 + 1000,
                completed_at: Some(base + i * 10_000 + 5000),
                ..Default::default()
            });
        }
        transcript.messages = messages;
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "滚动测试".into(),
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
        let render = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.activate_window();
                window.render_frame(cx);
            })
            .unwrap();
        };
        for _ in 0..3 {
            render(cx);
        }

        let has_back_to_bottom = |cx: &mut my_gpui_kit::TestAppContext| {
            cx.update_window(window, |_, window, _| {
                window.try_find("transcript-back-to-bottom").is_some()
            })
            .unwrap()
        };
        let wheel = |cx: &mut my_gpui_kit::TestAppContext, lines: f32| {
            cx.update_window(window, |_, window, cx| {
                window.dispatch_event(
                    my_gpui_kit::PlatformInput::Scroll(my_gpui_kit::ScrollEvent {
                        position: my_gpui_kit::point(px(640.0), px(430.0)),
                        delta: my_gpui_kit::ScrollDelta::Lines(my_gpui_kit::point(0.0, lines)),
                        modifiers: my_gpui_kit::Modifiers::default(),
                        touch_phase: my_gpui_kit::TouchPhase::Moved,
                        source: my_gpui_kit::ScrollSource::Pointer,
                    }),
                    cx,
                );
            })
            .unwrap();
        };
        let tick = |cx: &mut my_gpui_kit::TestAppContext, ms: u64| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
        };

        cx.update_window(window, |_, window, _| {
            let bounds = window
                .try_find("transcript-scroll-overlay")
                .expect("会话滚动条覆盖层缺失")
                .bounds();
            assert!(
                bounds.size.width > px(200.0) && bounds.size.height > px(200.0),
                "滚动条覆盖层应铺满会话列表: {bounds:?}"
            );
        })
        .unwrap();

        // 初始贴底跟随：没有「回到底部」按钮。
        assert!(!has_back_to_bottom(cx));

        // 向上滚 3 行（正 delta 为向上）：事件本身不直接跳位置，等 16ms 缓动第一帧才离开底部。
        wheel(cx, 3.0);
        render(cx);
        assert!(has_back_to_bottom(cx), "滚轮事件应立即脱离贴底跟随");

        // 缓动收敛后仍停在中间，不回弹。
        for _ in 0..20 {
            tick(cx, 16);
        }
        render(cx);
        assert!(has_back_to_bottom(cx), "缓动收敛后应保持在中间位置");

        // 向下滚到底：目标被 clamp 到末端，恢复贴底跟随，按钮消失。
        wheel(cx, -1000.0);
        for _ in 0..20 {
            tick(cx, 16);
        }
        render(cx);
        assert!(!has_back_to_bottom(cx), "滚到底后应恢复贴底跟随");
    }

    fn open_transcript_window(
        cx: &mut my_gpui_kit::TestAppContext,
        transcript: Transcript,
        display: &str,
    ) -> (
        tempfile::TempDir,
        Entity<Workbench>,
        my_gpui_kit::AnyWindowHandle,
    ) {
        use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};
        use omp_core::catalog::SessionMeta;
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().to_string_lossy().into_owned();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-transcript-fold-test",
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
        workbench.update(cx, |wb, cx| {
            wb.sessions.push(SessionMeta {
                id: "s1".into(),
                title: "过程折叠".into(),
                cwd: workspace.clone(),
                modified: base as f64 / 1000.0,
                model: "test-model".into(),
                ..Default::default()
            });
            wb.active_id = Some("s1".into());
            wb.active_cwd = Some(workspace.clone());
            wb.process_display = ProcessDisplay::parse(display);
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
        (temp, workbench, window)
    }

    fn render_frames(cx: &mut my_gpui_kit::TestAppContext, window: my_gpui_kit::AnyWindowHandle) {
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }
    }

    #[my_gpui_kit::test]
    fn 运行中思考正文默认展开且正文出现后收起(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.busy = true;
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "问".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "think-1".into(),
                role: "assistant".into(),
                thinking: "先想清楚".into(),
                streaming: true,
                created_at: base + 100,
                ..Default::default()
            },
        ];
        let (_temp, workbench, window) = open_transcript_window(cx, transcript, "afterReply");
        let mut height_before = 0.0f32;
        let mut status_height_before = 0.0f32;
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("turn-fold-u1").is_some(), "运行中应有折叠摘要行");
            assert!(
                window.try_find("thinking-body-think-1").is_some(),
                "运行中思考正文应默认展开"
            );
            assert!(
                window.try_find("turn-fold-u1").is_some(),
                "运行中应只有轮末单行状态行"
            );
            assert!(window.try_find("transcript-running-status").is_none());
            status_height_before = f32::from(window.find("turn-fold-u1").bounds().size.height);
            height_before = f32::from(window.find("tool-group-tools:think-1").bounds().size.height);
        })
        .unwrap();
        // 正文开始流式：思考默认收成单行「深度思考」，状态行切到生成回复中。
        workbench.update(cx, |wb, cx| {
            if let Some(transcript) = wb.transcripts.get_mut("s1") {
                transcript.messages[1].streaming = false;
                transcript.messages.push(TranscriptMessage {
                    id: "a2".into(),
                    role: "assistant".into(),
                    text: "答案".into(),
                    streaming: true,
                    created_at: base + 500,
                    ..Default::default()
                });
                transcript.revision += 1;
            }
            cx.notify();
        });
        render_frames(cx, window);
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("thinking-body-think-1").is_none(),
                "正文流式后思考应默认收起"
            );
            assert!(window.try_find("thinking-think-1").is_some());
            assert!(window.try_find("msg-a2").is_some());
            assert!(window.try_find("turn-fold-u1").is_some());
            assert!(window.try_find("transcript-running-status").is_none());
            let status_height_after = f32::from(window.find("turn-fold-u1").bounds().size.height);
            assert_eq!(
                status_height_before, status_height_after,
                "状态行切换活动文案时高度必须保持不变"
            );
            let height_after = f32::from(window.find("tool-group-tools:think-1").bounds().size.height);
            assert!(
                height_after < height_before,
                "思考收起后过程行应重测变矮: {height_before} -> {height_after}"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn 过程折叠模式运行中只保留当前一条(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.busy = true;
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "问".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "think-1".into(),
                role: "assistant".into(),
                thinking: "先想清楚".into(),
                streaming: true,
                created_at: base + 100,
                ..Default::default()
            },
        ];
        let (_temp, _workbench, window) = open_transcript_window(cx, transcript, "process");
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("turn-fold-u1").is_some());
            assert!(
                window.try_find("tool-group-tools:think-1").is_some(),
                "当前进行中的过程行应保留单行标题"
            );
            assert!(
                window.try_find("thinking-body-think-1").is_none(),
                "过程折叠模式不展开细节"
            );
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn 完全不折叠模式不显示摘要行且过程平铺(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "问".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "think-1".into(),
                role: "assistant".into(),
                thinking: "先想清楚".into(),
                created_at: base + 100,
                completed_at: Some(base + 200),
                ..Default::default()
            },
            TranscriptMessage {
                // omp 实时工具消息的 role 就是 assistant，靠 tool_name 区分工具卡。
                id: "t1".into(),
                role: "assistant".into(),
                tool_name: Some("read_file".into()),
                tool_status: Some("success".into()),
                tool_args: Some(serde_json::json!({"path": "src/main.rs"})),
                created_at: base + 300,
                completed_at: Some(base + 400),
                ..Default::default()
            },
            TranscriptMessage {
                id: "a1".into(),
                role: "assistant".into(),
                text: "答案".into(),
                created_at: base + 500,
                completed_at: Some(base + 900),
                ..Default::default()
            },
        ];
        let (_temp, _workbench, window) = open_transcript_window(cx, transcript, "never");
        cx.update_window(window, |_, window, _| {
            assert!(
                window.try_find("turn-fold-u1").is_some(),
                "四种展示模式都保留单行状态行"
            );
            assert!(window.try_find("tool-group-tools:think-1").is_some());
            assert!(
                window.try_find("thinking-body-think-1").is_some(),
                "完全不折叠时思考正文展开"
            );
            assert!(window.try_find("tool-header-t1").is_some());
            assert!(window.try_find("msg-a1").is_some());
        })
        .unwrap();
    }

    #[test]
    fn running_tool_is_not_reported_as_thinking_or_generating() {
        let mut transcript = Transcript::default();
        transcript.busy = true;
        transcript.messages.push(TranscriptMessage {
            id: "t1".into(),
            role: "assistant".into(),
            tool_name: Some("bash".into()),
            tool_status: Some("running".into()),
            streaming: true,
            tool_args: Some(serde_json::json!({"command": "cargo test"})),
            ..Default::default()
        });
        let label = running_activity(&transcript, 0, 0);
        assert!(!label.contains("思考") && !label.contains("生成"), "{label}");
        assert!(label.contains("bash") || label.contains("运行"), "{label}");
    }

    #[my_gpui_kit::test]
    fn 简洁模式运行中过程保持单行(cx: &mut my_gpui_kit::TestAppContext) {
        use omp_core::session_transcript::TranscriptMessage;
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.session_id = "s1".into();
        transcript.busy = true;
        transcript.messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                text: "问".into(),
                created_at: base,
                ..Default::default()
            },
            TranscriptMessage {
                id: "think-1".into(),
                role: "assistant".into(),
                thinking: "先想清楚".into(),
                streaming: true,
                created_at: base + 100,
                ..Default::default()
            },
        ];
        let (_temp, _workbench, window) = open_transcript_window(cx, transcript, "compact");
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("turn-fold-u1").is_some());
            assert!(window.try_find("tool-group-tools:think-1").is_some());
            assert!(
                window.try_find("thinking-body-think-1").is_none(),
                "简洁模式不展开思考正文"
            );
        })
        .unwrap();
    }
}
