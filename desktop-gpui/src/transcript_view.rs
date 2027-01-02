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
    MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement as _, Render, Role,
    ScrollDelta, ScrollEvent, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _,
    Subscription, TestSupportExt as _, Window, tabular_digits,
};
use omp_core::plan_detect::PlanCard;
use omp_core::session_transcript::{
    ToolFileOutput, ToolTruncation, Transcript, TranscriptMessage,
};
use omp_core::turn_stats::{format_duration_long, format_token_count, TurnSummary};

use crate::process_display::ProcessDisplay;
use crate::transcript_store::{
    FoldRole, RowFold, RowKind, TranscriptRow, TranscriptStore, TurnFold,
};
use crate::workbench::{strip_mode_directives, UiEvent, Workbench};

#[path = "transcript_view_messages.rs"]
mod messages;
#[path = "transcript_view_tools.rs"]
mod tools;
#[path = "transcript_view_tool_args.rs"]
mod tool_args;
#[path = "transcript_view_turn_plan.rs"]
mod turn_plan;
#[path = "transcript_view_markdown.rs"]
mod markdown;
#[cfg(test)]
#[path = "transcript_view_tests.rs"]
mod tests;
use messages::*;
use tools::*;
use markdown::*;
pub(crate) use markdown::render_image_lightbox;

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
