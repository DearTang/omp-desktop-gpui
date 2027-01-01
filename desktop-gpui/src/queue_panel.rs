//! 待提交队列面板（含 omp 原生队列只读行）与队列编辑 / 整合方案两个弹窗。
//! 渲染从 workbench.rs 迁入；状态与动作仍由 `Workbench` 持有，这里只读状态、回调动作。


use std::cell::RefCell;

use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::ext::Draggable;
use my_gpui_kit::{
    config, div, prelude::FluentBuilder as _, px, App, Context, DialogSize, Global,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MyIcon,
    ObjectFit, ParentElement as _, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, TestSupportExt as _, WeakEntity, Window,
};

use crate::workbench::{QueuedPrompt, Workbench};

pub(crate) type QueueWeak = WeakEntity<Workbench>;

/// 队列行拖动载荷：被拖动条目的 id。
#[derive(Clone)]
struct QueueDrag {
    id: u64,
}

/// 队列图片预览的来源：队列行里的图片，或「编辑待提交」草稿里的图片。
#[derive(Clone, Copy, PartialEq, Eq)]
enum QueueImageSource {
    QueueItem(u64),
    EditDraft,
}

/// 队列图片预览状态：来源、图片下标、缩放倍率、平移偏移与拖拽起点。
///
/// 用全局表而不是工作台字段：预览是临时 UI 状态，关掉就该消失。
#[derive(Clone, Copy)]
struct QueueImagePreview {
    owner: u64,
    source: QueueImageSource,
    index: usize,
    scale: f32,
    offset: (f32, f32),
    drag: Option<(f32, f32)>,
}

#[derive(Default)]
struct QueueImagePreviewState {
    open: RefCell<Option<QueueImagePreview>>,
}

impl Global for QueueImagePreviewState {}

/// 预览基准盒（scale=1 时整张图完整可见）与缩放范围，口径与转录灯箱一致。
const QUEUE_IMAGE_BASE: (f32, f32) = (680.0, 460.0);
const QUEUE_IMAGE_MIN_SCALE: f32 = 0.25;
const QUEUE_IMAGE_MAX_SCALE: f32 = 8.0;
const QUEUE_IMAGE_ZOOM_STEP: f32 = 1.25;

/// 打开队列行图片预览。
pub(crate) fn open_queue_image_preview(
    weak: &QueueWeak,
    item_id: u64,
    image_index: usize,
    cx: &mut App,
) {
    open_queue_image_preview_at(weak, QueueImageSource::QueueItem(item_id), image_index, cx);
}

/// 打开「编辑待提交」草稿图片预览。
fn open_queue_edit_image_preview(weak: &QueueWeak, image_index: usize, cx: &mut App) {
    open_queue_image_preview_at(weak, QueueImageSource::EditDraft, image_index, cx);
}

fn open_queue_image_preview_at(
    weak: &QueueWeak,
    source: QueueImageSource,
    image_index: usize,
    cx: &mut App,
) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let key = entity.entity_id().as_u64();
    cx.default_global::<QueueImagePreviewState>()
        .open
        .replace(Some(QueueImagePreview {
            owner: key,
            source,
            index: image_index,
            scale: 1.0,
            offset: (0.0, 0.0),
            drag: None,
        }));
    entity.update(cx, |_, cx| cx.notify());
}

/// 关闭队列图片预览。
pub(crate) fn close_queue_image_preview(weak: &QueueWeak, cx: &mut App) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let key = entity.entity_id().as_u64();
    if let Some(state) = cx.try_global::<QueueImagePreviewState>() {
        let mut open = state.open.borrow_mut();
        if open.as_ref().is_some_and(|preview| preview.owner == key) {
            *open = None;
        }
    }
    entity.update(cx, |_, cx| cx.notify());
}

/// 修改当前打开的预览状态；不是本工作台的预览则不动。
fn with_queue_image_preview(
    weak: &QueueWeak,
    cx: &mut App,
    update: impl FnOnce(&mut QueueImagePreview),
) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let key = entity.entity_id().as_u64();
    let mut changed = false;
    if let Some(state) = cx.try_global::<QueueImagePreviewState>() {
        let mut open = state.open.borrow_mut();
        if let Some(preview) = open.as_mut() {
            if preview.owner == key {
                update(preview);
                changed = true;
            }
        }
    }
    if changed {
        entity.update(cx, |_, cx| cx.notify());
    }
}

/// 缩放一步：倍率夹在上下限内，偏移以视口中心为锚点按倍率同步缩放。
fn zoomed_preview_view(scale: f32, offset: (f32, f32), factor: f32) -> (f32, (f32, f32)) {
    let next = (scale * factor).clamp(QUEUE_IMAGE_MIN_SCALE, QUEUE_IMAGE_MAX_SCALE);
    let ratio = next / scale;
    (next, (offset.0 * ratio, offset.1 * ratio))
}

/// 缩放预览：以视口中心为锚点，偏移按倍率同步放大。
fn zoom_queue_image_preview(weak: &QueueWeak, factor: f32, cx: &mut App) {
    with_queue_image_preview(weak, cx, |preview| {
        let (scale, offset) = zoomed_preview_view(preview.scale, preview.offset, factor);
        preview.scale = scale;
        preview.offset = offset;
    });
}

fn reset_queue_image_preview(weak: &QueueWeak, cx: &mut App) {
    with_queue_image_preview(weak, cx, |preview| {
        preview.scale = 1.0;
        preview.offset = (0.0, 0.0);
        preview.drag = None;
    });
}

fn zoom_queue_image_preview_by_scroll(weak: &QueueWeak, delta: &ScrollDelta, cx: &mut App) {
    let steps = match delta {
        ScrollDelta::Lines(point) => point.y,
        ScrollDelta::Pixels(point) => point.y.as_f32() / 100.0,
    };
    if steps != 0.0 {
        zoom_queue_image_preview(weak, 1.1f32.powf(steps), cx);
    }
}

fn begin_queue_image_drag(weak: &QueueWeak, x: f32, y: f32, click_count: usize, cx: &mut App) {
    if click_count >= 2 {
        with_queue_image_preview(weak, cx, |preview| {
            preview.scale = if preview.scale > 1.0 { 1.0 } else { 2.0 };
            preview.offset = (0.0, 0.0);
            preview.drag = None;
        });
        return;
    }
    with_queue_image_preview(weak, cx, |preview| preview.drag = Some((x, y)));
}

fn drag_queue_image_preview(weak: &QueueWeak, x: f32, y: f32, pressed: bool, cx: &mut App) {
    with_queue_image_preview(weak, cx, |preview| {
        let Some((last_x, last_y)) = preview.drag else {
            return;
        };
        if !pressed {
            preview.drag = None;
            return;
        }
        preview.offset.0 += x - last_x;
        preview.offset.1 += y - last_y;
        preview.drag = Some((x, y));
    });
}

fn end_queue_image_drag(weak: &QueueWeak, cx: &mut App) {
    with_queue_image_preview(weak, cx, |preview| preview.drag = None);
}

/// omp 原生队列只读行的种类与可见文本。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeRowKind {
    Steering,
    FollowUp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NativeRow {
    pub kind: NativeRowKind,
    pub text: String,
    /// 已经插进本轮流里的插话：属于本轮、下一轮就不再出现。
    pub live: bool,
}

/// steering 排前、followUp 随后（与引擎出队顺序一致）；文本截 120 字。
pub(crate) fn native_rows(
    native: &omp_core::session_transcript::NativeQueue,
) -> Vec<NativeRow> {
    let clip = |text: &str| -> String {
        let mut chars = text.chars();
        let head: String = chars.by_ref().take(120).collect();
        if chars.next().is_some() {
            format!("{head}…")
        } else {
            head
        }
    };
    let steering = native
        .steering
        .iter()
        .enumerate()
        .map(|(index, text)| NativeRow {
            kind: NativeRowKind::Steering,
            text: clip(text),
            live: index < native.live_steered as usize,
        });
    let follow_up = native.follow_up.iter().map(|text| NativeRow {
        kind: NativeRowKind::FollowUp,
        text: clip(text),
        live: false,
    });
    steering.chain(follow_up).collect()
}

/// 队列行预览：正文首行截 60 字。
pub(crate) fn queue_preview(item: &QueuedPrompt) -> String {
    item.raw
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(60)
        .collect()
}

/// 行内按钮对应的 Workbench 动作。
#[derive(Clone, Copy, Debug)]
enum QueueRowAction {
    Edit,
    Run,
    Remove,
}

/// 待提交队列面板：头部（标题 / 提示 / 整合 / 清空）+ 行内拖动重排、编辑、立即执行、删除
/// + OMP 侧队列计数与只读行。本地队列、原生队列、OMP 计数都为空时不占位。
pub fn render(wb: &Workbench, weak: &QueueWeak, cx: &Context<Workbench>) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    let queue: &[QueuedPrompt] = wb.active_queue();
    let native = wb.native_queue().map(native_rows).unwrap_or_default();
    let queued_count = wb.queued_count();
    if queue.is_empty() && native.is_empty() && queued_count == 0 {
        return div().into_any_element();
    }
    let merging = wb.queue_merge.is_some();
    let count = queue.len();
    let mut header = div()
        .id("queue-panel-head")
        .test_support()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .text_xs()
        .text_color(p.text_secondary)
        .child(
            div()
                .text_color(p.text_primary)
                .child(format!("待提交 {count} 条")),
        )
        .child(div().child("当前回合结束后按顺序自动发送"))
        .child(div().flex_1().min_w_0());
    if merging {
        let weak_cancel = weak.clone();
        header = header.child(
            my_gpui_kit::MyButton::new("queue-panel-merge")
                .label("取消分析")
                .loading(true)
                .on_click(move |_, cx| {
                    if let Some(wb) = weak_cancel.upgrade() {
                        wb.update(cx, |wb, cx| wb.cancel_queue_merge(cx));
                    }
                }),
        );
    } else if count > 1 {
        let weak_merge = weak.clone();
        header = header.child(
            my_gpui_kit::MyButton::new("queue-panel-merge")
                .label("整合待提交")
                .disabled(!wb.can_merge_queue())
                .on_click(move |_, cx| {
                    if let Some(wb) = weak_merge.upgrade() {
                        wb.update(cx, |wb, cx| wb.open_queue_merge(cx));
                    }
                }),
        );
    }
    if count > 0 {
        let weak_clear = weak.clone();
        header = header.child(
            my_gpui_kit::MyButton::new("queue-panel-clear")
                .label("清空")
                .on_click(move |_, cx| {
                    if let Some(wb) = weak_clear.upgrade() {
                        wb.update(cx, |wb, cx| wb.clear_queue(cx));
                    }
                }),
        );
    }
    let mut rows = Vec::new();
    for (index, item) in queue.iter().enumerate() {
        let id = item.id;
        let summary = crate::workbench::queue_item_summary(item);
        let action_button = |icon: &'static str,
                             label: &'static str,
                             suffix: &'static str,
                             action: QueueRowAction| {
            let weak = weak.clone();
            my_gpui_kit::MyIconButton::new(format!("queue-panel-{suffix}-{id}"), icon)
                .label(label)
                .size(px(crate::ui_metrics::icon::BUTTON))
                .hit_size(px(24.0))
                .on_click(move |_, cx| {
                    let Some(wb) = weak.upgrade() else {
                        return;
                    };
                    wb.update(cx, |wb, cx| match action {
                        QueueRowAction::Edit => wb.edit_queued(id, cx),
                        QueueRowAction::Run => wb.run_queued_now(id, cx),
                        QueueRowAction::Remove => wb.remove_queued(id, cx),
                    });
                })
        };
        let row = div()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .py_1()
            .text_xs()
            .child(
                div()
                    .w(px(18.0))
                    .text_color(p.text_tertiary)
                    .child(format!("{}", index + 1)),
            )
            .children(queue_image_thumbs(item, id, weak))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.text_primary)
                    .child(queue_preview(item)),
            )
            .when(!summary.is_empty(), |this| {
                this.child(
                    div()
                        .id(format!("queue-panel-summary-{id}"))
                        .test_support()
                        .text_color(p.text_tertiary)
                        .child(summary),
                )
            })
            .child(action_button("Edit", "编辑", "edit", QueueRowAction::Edit))
            .child(action_button("Play", "立即执行", "run", QueueRowAction::Run))
            .child(
                action_button("Delete", "删除", "remove", QueueRowAction::Remove)
                    .color(p.danger_text),
            );
        let weak_drop = weak.clone();
        rows.push(
            div()
                .id(format!("queue-panel-item-{id}"))
                .test_support()
                .drag_over::<QueueDrag>(move |style, _, _, _| style.bg(p.accent_subtle))
                .can_drop(|payload, _, _| payload.is::<QueueDrag>())
                .on_drop::<QueueDrag>(move |dragged: &QueueDrag, _, cx| {
                    if let Some(wb) = weak_drop.upgrade() {
                        wb.update(cx, |wb, cx| wb.move_queued_to(dragged.id, id, cx));
                    }
                })
                .child(
                    Draggable::new(QueueDrag { id }, row)
                        .id(format!("queue-drag-{id}"))
                        .label(queue_preview(item)),
                ),
        );
    }
    let mut list = div().flex().flex_col().children(rows);
    if queued_count > 0 {
        list = list.child(
            div()
                .id("queue-omp-count")
                .test_support()
                .px_3()
                .py_1()
                .text_xs()
                .text_color(p.text_secondary)
                .child(format!("OMP 侧队列 {queued_count} 条")),
        );
    }
    if !native.is_empty() {
        list = list.child(
            div()
                .id("queue-native")
                .test_support()
                .flex()
                .flex_col()
                .gap_1()
                .px_3()
                .py_1()
                .text_xs()
                .child(
                    div()
                        .text_color(p.text_secondary)
                        .child("OMP 侧队列（引擎排的；可移除或提前）"),
                )
                .children(native.iter().enumerate().map(|(index, row)| {
                    div()
                        .id(format!("queue-native-row-{index}"))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_color(p.text_tertiary)
                                .child(match row.kind {
                                    NativeRowKind::Steering => "插话",
                                    NativeRowKind::FollowUp => "追问",
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(p.text_primary)
                                .child(row.text.clone()),
                        )
                        .when(row.live, |this| {
                            this.child(
                                div()
                                    .id(format!("queue-native-live-{index}"))
                                    .test_support()
                                    .text_color(p.text_tertiary)
                                    .child("本轮已插入"),
                            )
                        })
                        .when(!row.live, |this| {
                            let weak_remove = weak.clone();
                            let weak_promote = weak.clone();
                            let kind = row.kind;
                            let text_remove = row.text.clone();
                            let text_promote = row.text.clone();
                            this.child(
                                my_gpui_kit::MyButton::new(format!(
                                    "queue-native-remove-{index}"
                                ))
                                .label("移除")
                                .small()
                                .ghost()
                                .on_click(move |_, cx| {
                                    if let Some(wb) = weak_remove.upgrade() {
                                        let text = text_remove.clone();
                                        wb.update(cx, |wb, cx| {
                                            wb.remove_native_queued(kind, &text, cx)
                                        });
                                    }
                                }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(format!(
                                    "queue-native-promote-{index}"
                                ))
                                .label("提前")
                                .small()
                                .ghost()
                                .on_click(move |_, cx| {
                                    if let Some(wb) = weak_promote.upgrade() {
                                        let text = text_promote.clone();
                                        wb.update(cx, |wb, cx| wb.promote_native_queued(&text, cx));
                                    }
                                }),
                            )
                        })
                })),
        );
    }
    div()
        .id("queue-panel")
        .test_support()
        .flex_shrink_0()
        .border_t_1()
        .border_color(p.border_subtle)
        .bg(p.bg_surface)
        .flex()
        .flex_col()
        .child(header)
        .child(
            div()
                .flex()
                .flex_col()
                .max_h(px(160.0))
                .overflow_y_scrollbar()
                .child(list),
        )
        .into_any_element()
}

/// 队列行里的图片缩略图：点击放大预览。
fn queue_image_thumbs(
    item: &QueuedPrompt,
    item_id: u64,
    weak: &QueueWeak,
) -> Vec<my_gpui_kit::AnyElement> {
    let mut thumbs = Vec::new();
    for (index, (name, data)) in item.images.iter().enumerate() {
        let thumb = match crate::welcome_view::decode_attachment_image(name, data) {
            Some(image) => my_gpui_kit::img(image)
                .object_fit(my_gpui_kit::ObjectFit::Cover)
                .size(px(28.0))
                .into_any_element(),
            None => div()
                .size(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .child(MyIcon::new("Picture").size(px(crate::ui_metrics::icon::INLINE)))
                .into_any_element(),
        };
        let weak = weak.clone();
        thumbs.push(
            div()
                .id(format!("queue-panel-image-{item_id}-{index}"))
                .test_support()
                .size(px(28.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .cursor_pointer()
                .child(
                    div()
                        .size_full()
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .child(thumb),
                )
                .on_click(move |_, _, cx| {
                    open_queue_image_preview(&weak, item_id, index, cx);
                })
                .into_any_element(),
        );
    }
    thumbs
}

/// 队列图片预览：打开时向 overlays 压入预览弹窗。
pub fn render_image_preview(
    wb: &Workbench,
    weak: &QueueWeak,
    cx: &Context<Workbench>,
    overlays: &mut Vec<my_gpui_kit::AnyElement>,
) {
    if let Some(preview) = queue_image_preview(wb, weak, cx) {
        overlays.push(preview);
    }
}

/// 队列图片预览弹窗：当前打开的那张图片放大显示，支持缩放与拖拽平移。
fn queue_image_preview(
    wb: &Workbench,
    weak: &QueueWeak,
    cx: &Context<Workbench>,
) -> Option<my_gpui_kit::AnyElement> {
    let preview = cx
        .try_global::<QueueImagePreviewState>()
        .and_then(|state| *state.open.borrow())?;
    let Some(entity) = weak.upgrade() else {
        return None;
    };
    if preview.owner != entity.entity_id().as_u64() {
        return None;
    }
    let (name, data) = match preview.source {
        QueueImageSource::QueueItem(item_id) => {
            let item = wb.active_queue().iter().find(|item| item.id == item_id)?;
            item.images.get(preview.index)?
        }
        QueueImageSource::EditDraft => wb.queue_edit_images.get(preview.index)?,
    };
    let close_weak = weak.clone();
    let body = match crate::welcome_view::decode_attachment_image(name, data) {
        Some(image) => queue_image_preview_stage(weak, image, preview, cx),
        None => div()
            .flex()
            .items_center()
            .justify_center()
            .py_8()
            .child("无法预览该图片")
            .into_any_element(),
    };
    Some(
        my_gpui_kit::MyDialog::new("queue-image-preview", format!("图片预览 · {name}"))
            .open(true)
            .size(DialogSize::Lg)
            .hide_footer(true)
            .on_close(move |_, cx| close_queue_image_preview(&close_weak, cx))
            .child(body)
            .into_any_element(),
    )
}

/// 可缩放预览舞台：滚轮缩放、拖拽平移、双击还原/放大，底部工具条显示倍率。
fn queue_image_preview_stage(
    weak: &QueueWeak,
    image: std::sync::Arc<my_gpui_kit::Image>,
    preview: QueueImagePreview,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    let (base_w, base_h) = QUEUE_IMAGE_BASE;
    let box_w = (base_w * preview.scale).max(1.0);
    let box_h = (base_h * preview.scale).max(1.0);
    let zoom_button = |id: &'static str, icon: &'static str, label: &'static str, factor: f32| {
        let weak = weak.clone();
        my_gpui_kit::MyIconButton::new(id, icon)
            .size(px(crate::ui_metrics::icon::HERO))
            .accessibility_label(label)
            .tooltip(label)
            .on_click(move |_, cx| zoom_queue_image_preview(&weak, factor, cx))
    };
    div()
        .id("queue-image-preview-stage")
        .test_support()
        .relative()
        .w(px(base_w))
        .h(px(base_h))
        .overflow_hidden()
        .rounded(px(8.0))
        .bg(p.bg_elevated)
        .flex()
        .items_center()
        .justify_center()
        .on_scroll({
            let weak = weak.clone();
            move |event: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                zoom_queue_image_preview_by_scroll(&weak, &event.delta, cx);
            }
        })
        .on_mouse_move({
            let weak = weak.clone();
            move |event: &MouseMoveEvent, _, cx| {
                drag_queue_image_preview(
                    &weak,
                    event.position.x.as_f32(),
                    event.position.y.as_f32(),
                    event.pressed_button.is_some(),
                    cx,
                );
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let weak = weak.clone();
            move |_, _, cx| {
                end_queue_image_drag(&weak, cx);
            }
        })
        .child(
            div()
                .id("queue-image-preview-image")
                .relative()
                .left(px(preview.offset.0))
                .top(px(preview.offset.1))
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, {
                    let weak = weak.clone();
                    move |event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        begin_queue_image_drag(
                            &weak,
                            event.position.x.as_f32(),
                            event.position.y.as_f32(),
                            event.click_count,
                            cx,
                        );
                    }
                })
                .child(
                    my_gpui_kit::img(image)
                        .object_fit(ObjectFit::Contain)
                        .w(px(box_w))
                        .h(px(box_h)),
                ),
        )
        .child(
            div()
                .id("queue-image-preview-toolbar")
                .test_support()
                .absolute()
                .bottom_2()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded(px(999.0))
                        .bg(p.bg_surface)
                        .border_1()
                        .border_color(p.border_subtle)
                        .child(zoom_button(
                            "queue-image-preview-zoom-out",
                            "ZoomOut",
                            "缩小",
                            1.0 / QUEUE_IMAGE_ZOOM_STEP,
                        ))
                        .child(
                            div()
                                .id("queue-image-preview-scale")
                                .test_support()
                                .aria_label(format!("{:.0}%", preview.scale * 100.0))
                                .min_w(px(44.0))
                                .text_center()
                                .text_xs()
                                .text_color(p.text_primary)
                                .child(format!("{:.0}%", preview.scale * 100.0)),
                        )
                        .child(zoom_button(
                            "queue-image-preview-zoom-in",
                            "ZoomIn",
                            "放大",
                            QUEUE_IMAGE_ZOOM_STEP,
                        ))
                        .child(
                            div()
                                .id("queue-image-preview-fit")
                                .test_support()
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .rounded(px(999.0))
                                .text_xs()
                                .text_color(p.text_primary)
                                .hover(|style| style.bg(p.bg_elevated))
                                .child("适应窗口")
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, _, cx| reset_queue_image_preview(&weak, cx)
                                }),
                        ),
                ),
        )
        .into_any_element()
}

fn queue_edit_chips(wb: &Workbench, weak: &QueueWeak, cx: &Context<Workbench>) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    let mut body = div().flex().flex_col().gap_2();
    if !wb.queue_edit_images.is_empty() {
        let weak_add = weak.clone();
        let mut grid = div().flex().flex_wrap().gap_1();
        for (index, (name, data)) in wb.queue_edit_images.iter().enumerate() {
            let weak_remove = weak_add.clone();
            let weak_preview = weak_add.clone();
            let thumb = match crate::welcome_view::decode_attachment_image(name, data) {
                Some(image) => my_gpui_kit::img(image)
                    .object_fit(my_gpui_kit::ObjectFit::Cover)
                    .size(px(36.0))
                    .into_any_element(),
                None => div()
                    .size(px(36.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(MyIcon::new("Picture").size(px(crate::ui_metrics::icon::INLINE)))
                    .into_any_element(),
            };
            grid = grid.child(
                div()
                    .id(format!("queue-edit-image-{index}"))
                    .test_support()
                    .h(px(38.0))
                    .px_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded(px(8.0))
                    .bg(p.bg_elevated)
                    .text_xs()
                    .child(
                        div()
                            .id(format!("queue-edit-image-thumb-{index}"))
                            .test_support()
                            .size(px(36.0))
                            .rounded(px(6.0))
                            .overflow_hidden()
                            .cursor_pointer()
                            .on_click(move |_, _, cx| {
                                open_queue_edit_image_preview(&weak_preview, index, cx)
                            })
                            .child(thumb),
                    )
                    .child(div().max_w(px(140.0)).truncate().child(name.clone()))
                    .child(
                        my_gpui_kit::MyButton::new(format!("queue-edit-image-remove-{index}"))
                            .label("移除图片")
                            .icon("Close")
                            .ghost()
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(wb) = weak_remove.upgrade() {
                                    wb.update(cx, |wb, cx| wb.remove_queue_edit_image(index, cx));
                                }
                            }),
                    ),
            );
        }
        body = body.child(
            div()
                .text_xs()
                .text_color(p.text_secondary)
                .child(format!("{} 张图片", wb.queue_edit_images.len())),
        ).child(grid);
    }
    if !wb.queue_edit_attachments.is_empty() {
        let mut list = div().flex().flex_col().gap_1();
        for (index, path) in wb.queue_edit_attachments.iter().enumerate() {
            let weak_remove = weak.clone();
            let name = std::path::Path::new(path)
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            list = list.child(
                div()
                    .id(format!("queue-edit-attachment-{index}"))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .child(MyIcon::new("Document").size(px(crate::ui_metrics::icon::INLINE)))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        my_gpui_kit::MyButton::new(format!("queue-edit-attachment-remove-{index}"))
                            .label("删除")
                            .icon("Close")
                            .ghost()
                            .small()
                            .on_click(move |_, cx| {
                                if let Some(wb) = weak_remove.upgrade() {
                                    wb.update(cx, |wb, cx| wb.remove_queue_edit_attachment(index, cx));
                                }
                            }),
                    ),
            );
        }
        body = body.child(
            div()
                .text_xs()
                .text_color(p.text_secondary)
                .child(format!("{} 个附件", wb.queue_edit_attachments.len())),
        ).child(list);
    }
    let weak_pick = weak.clone();
    body.child(
        my_gpui_kit::MyButton::new("queue-edit-attach")
            .label("添加附件")
            .icon("Plus")
            .small()
            .on_click(move |window, cx| {
                let Some(wb) = weak_pick.upgrade() else {
                    return;
                };
                let weak = weak_pick.clone();
                let cwd = wb.read(cx).active_cwd.clone().unwrap_or_default();
                my_gpui_kit::ext::file_dialog::open_file(
                    window,
                    cx,
                    my_gpui_kit::ext::OpenFileOptions::new()
                        .multiple(true)
                        .directory(cwd)
                        .prompt("添加附件"),
                    move |paths, _, cx| {
                        let my_gpui_kit::ext::FileDialogOutcome::Picked(paths) = paths else { return };
                        if let Some(wb) = weak.upgrade() {
                            wb.update(cx, |wb, cx| wb.add_queue_edit_attachment(paths, cx));
                        }
                    },
                );
            }),
    )
    .into_any_element()
}

/// 队列编辑弹窗：正文 + 图片 / 附件增删；正文与附件改动只在「保存」时写回队列。
pub fn render_edit_dialog(
    wb: &mut Workbench,
    weak: &QueueWeak,
    window: &mut Window,
    cx: &mut Context<Workbench>,
    overlays: &mut Vec<my_gpui_kit::AnyElement>,
) {
    let Some(id) = wb.queue_edit_id else {
        return;
    };
    let p = config(cx).theme.palette;
    let input = window.use_keyed_state("queue-edit-text", cx, |window, cx| {
        my_gpui_kit::TextareaState::new(window, cx)
    });
    if wb.queue_edit_loaded_id != Some(id) {
        let raw = wb
            .active_queue()
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.raw.clone())
            .unwrap_or_default();
        input.update(cx, |state, cx| state.set_value(raw, window, cx));
        wb.queue_edit_loaded_id = Some(id);
    }
    let empty = input.read(cx).value().trim().is_empty();
    let weak_save = weak.clone();
    let weak_cancel = weak.clone();
    let weak_input = input.clone();
    overlays.push(
        my_gpui_kit::MyDialog::new("queue-edit-dialog", "编辑待提交内容")
            .open(true)
            .size(DialogSize::Md)
            .confirm_text("保存")
            .cancel_text("取消")
            .confirm_disabled(empty)
            .on_confirm(move |_, cx| {
                let raw = weak_input.read(cx).value().to_string();
                if let Some(wb) = weak_save.upgrade() {
                    wb.update(cx, |wb, cx| wb.save_queue_edit(&raw, cx));
                }
            })
            .on_close(move |_, cx| {
                if let Some(wb) = weak_cancel.upgrade() {
                    wb.update(cx, |wb, cx| wb.close_queue_edit(cx));
                }
            })
            .child({
                let weak_drop = weak.clone();
                div()
                    .id("queue-edit-body")
                    .test_support()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .can_drop(|payload, _, _| payload.is::<my_gpui_kit::ExternalPaths>())
                    .on_drop::<my_gpui_kit::ExternalPaths>(move |paths, _, cx| {
                        let paths = paths.paths().to_vec();
                        if let Some(wb) = weak_drop.upgrade() {
                            wb.update(cx, |wb, cx| {
                                if wb.is_remote_active() {
                                    crate::welcome_view::toast(
                                        cx,
                                        crate::welcome_view::REMOTE_ATTACHMENTS_MESSAGE,
                                        my_gpui_kit::services::FeedbackKind::Info,
                                    );
                                    return;
                                }
                                wb.add_queue_edit_attachment(paths, cx);
                            });
                        }
                    })
                    .when_some(wb.queue_edit_error.clone(), |this, error| {
                        this.child(div().id("queue-edit-error").test_support().text_xs().text_color(p.danger_text).child(error))
                    })
                    .child(
                        my_gpui_kit::MyTextArea::new(&input)
                            .rows(9)
                            .placeholder("修改这条消息的正文；图片与附件可逐个删除，也可添加附件，或把文件拖到这里"),
                    )
                    .child(queue_edit_chips(wb, weak, cx))
                    .child(
                        div()
                            .id("queue-edit-drop-overlay")
                            .test_support()
                            .invisible()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .rounded(px(8.0))
                            .bg(my_gpui_kit::with_alpha(p.bg_overlay, 0.85))
                            .drag_over::<my_gpui_kit::ExternalPaths>(|style, _, _, _| style.visible())
                            .child(my_gpui_kit::MyIcon::new("Plus").size(px(crate::ui_metrics::icon::ROW)))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.text_primary)
                                    .child("松开以添加图片或附件"),
                            ),
                    )
            })
            .into_any_element(),
    );
}

/// 整合方案确认弹窗：按组展示标题 / 理由 / 成员预览，可上移、下移、拆分、合并下一组。
pub fn render_merge_dialog(
    wb: &Workbench,
    weak: &QueueWeak,
    cx: &mut Context<Workbench>,
    overlays: &mut Vec<my_gpui_kit::AnyElement>,
) {
    if !wb.queue_merge_open {
        return;
    }
    let p = config(cx).theme.palette;
    let stale = wb.queue_revision != wb.queue_expected_revision;
    let groups = wb.queue_groups.clone();
    let weak_apply = weak.clone();
    let weak_cancel = weak.clone();
    let mut rows = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        let dependent = omp_core::queue_edit::group_is_dependent(&groups, &group.id);
        let weak_up = weak.clone();
        let weak_down = weak.clone();
        let weak_split = weak.clone();
        let weak_merge = weak.clone();
        let preview = omp_core::queue_edit::merge_preview(group);
        rows.push(
            div()
                .id(format!("queue-group-{index}"))
                .test_support()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(p.border_base)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().id(format!("queue-group-title-{index}")).test_support().text_xs().text_color(p.text_primary).child(group.title.clone()))
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(format!("{} 条", group.items.len())),
                        )
                        .when(!dependent, |this| {
                            this.child(
                                my_gpui_kit::MyButton::new(format!("queue-group-up-{index}"))
                                    .label("上移一组")
                                    .small()
                                    .ghost()
                                    .on_click(move |_, cx| {
                                        if let Some(wb) = weak_up.upgrade() {
                                            wb.update(cx, |wb, cx| wb.move_queue_group(index, -1, cx));
                                        }
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new(format!("queue-group-down-{index}"))
                                    .label("下移一组")
                                    .small()
                                    .ghost()
                                    .on_click(move |_, cx| {
                                        if let Some(wb) = weak_down.upgrade() {
                                            wb.update(cx, |wb, cx| wb.move_queue_group(index, 1, cx));
                                        }
                                    }),
                            )
                        })
                        .when(dependent, |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child("该组存在执行依赖，顺序由整合方案固定"),
                            )
                        })
                        .child(
                            my_gpui_kit::MyButton::new(format!("queue-group-split-{index}"))
                                .label("拆分为单独任务")
                                .small()
                                .ghost()
                                .on_click(move |_, cx| {
                                    if let Some(wb) = weak_split.upgrade() {
                                        wb.update(cx, |wb, cx| wb.split_queue_group(index, cx));
                                    }
                                }),
                        )
                        .when(!dependent && index + 1 < groups.len(), |this| {
                            this.child(
                                my_gpui_kit::MyButton::new(format!("queue-group-merge-{index}"))
                                    .label("合并下一组")
                                    .small()
                                    .ghost()
                                    .on_click(move |_, cx| {
                                        if let Some(wb) = weak_merge.upgrade() {
                                            wb.update(cx, |wb, cx| wb.merge_queue_adjacent(index, cx));
                                        }
                                    }),
                            )
                        }),
                )
                .child(
                    div()
                        .id(format!("queue-group-preview-{index}"))
                        .test_support()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(preview.replace('\n', " · ")),
                ),
        );
    }
    overlays.push(
        my_gpui_kit::MyDialog::new("queue-consolidation-dialog", "确认待提交整合方案")
            .open(true)
            .size(DialogSize::Lg)
            .confirm_text("确认整合")
            .cancel_text("取消")
            .on_confirm(move |_, cx| {
                if let Some(wb) = weak_apply.upgrade() {
                    wb.update(cx, |wb, cx| wb.apply_queue_merge(cx));
                }
            })
            .on_close(move |_, cx| {
                if let Some(wb) = weak_cancel.upgrade() {
                    wb.update(cx, |wb, cx| wb.close_queue_merge(cx));
                }
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .max_h(px(420.0))
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child("确认后按方案替换待提交列表；取消不会改变原队列。"),
                    )
                    .when(stale, |this| {
                        this.child(
                            div()
                                .id("queue-merge-stale")
                                .test_support()
                                .text_xs()
                                .text_color(p.danger_text)
                                .child("待提交列表已变化，请重新生成整合方案"),
                        )
                    })
                    .when_some(wb.queue_edit_error.clone(), |this, error| {
                        this.child(div().text_xs().text_color(p.danger_text).child(error))
                    })
                    .children(rows),
            )
            .into_any_element(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_rows_clip_steering_first_and_mark_live() {
        let native = omp_core::session_transcript::NativeQueue {
            steering: vec![
                "插话一".into(),
                format!("{}尾巴", "长".repeat(130)),
            ],
            follow_up: vec!["追问一".into()],
            live_steered: 1,
        };
        let rows = native_rows(&native);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].kind, NativeRowKind::Steering);
        assert!(rows[0].live);
        assert_eq!(rows[1].kind, NativeRowKind::Steering);
        assert!(!rows[1].live);
        assert_eq!(rows[1].text.chars().count(), 121);
        assert!(rows[1].text.ends_with('…'));
        assert_eq!(rows[2].kind, NativeRowKind::FollowUp);
        assert_eq!(rows[2].text, "追问一");
        assert!(!rows[2].live);
    }

    #[test]
    fn zoom_preview_clamps_scale_and_keeps_offset_ratio() {
        assert_eq!(zoomed_preview_view(1.0, (10.0, -20.0), 2.0), (2.0, (20.0, -40.0)));
        assert_eq!(
            zoomed_preview_view(QUEUE_IMAGE_MAX_SCALE, (0.0, 0.0), 2.0).0,
            QUEUE_IMAGE_MAX_SCALE
        );
        assert_eq!(
            zoomed_preview_view(QUEUE_IMAGE_MIN_SCALE, (0.0, 0.0), 0.5).0,
            QUEUE_IMAGE_MIN_SCALE
        );
    }

    #[test]
    fn preview_takes_first_line_and_clips_to_60_chars() {
        let item = QueuedPrompt {
            id: 1,
            raw: format!("{}\n第二行", "长".repeat(70)),
            message: String::new(),
            images: Vec::new(),
            attachments: Vec::new(),
            lean: false,
        };
        assert_eq!(queue_preview(&item).chars().count(), 60);
        assert!(!queue_preview(&item).contains("第二行"));
    }
}
