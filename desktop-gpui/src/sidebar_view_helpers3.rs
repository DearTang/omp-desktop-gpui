use super::*;
use super::events::*;
use super::helpers::*;

pub(super) fn share(value: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        value as f32
    }
}

pub(super) fn share_percent(value: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (value as f64 / total as f64 * 100.0) as f32
    }
}

pub(super) fn format_percent(percent: f32) -> String {
    let text = format!("{percent:.1}");
    format!("{}%", text.trim_end_matches(".0"))
}

pub(super) fn model_short_name(model: &str) -> String {
    let trimmed = model.trim();
    match trimmed.rsplit_once('/') {
        Some((_, short)) if !short.is_empty() => short.to_string(),
        _ => trimmed.to_string(),
    }
}

/// 今日用量明细行：色点 + 名称（模型时跟渠道）+ 用量（+ 类型维度时的占比）。
pub(super) fn usage_row(
    index: usize,
    name: &str,
    provider: &str,
    value: u64,
    percent: f32,
    dim: UsageDim,
    p: my_gpui_kit::Palette,
) -> impl IntoElement {
    let dot = div()
        .flex_none()
        .w(px(6.0))
        .h(px(6.0))
        .rounded_full()
        .bg(chart_color(index));
    match dim {
        UsageDim::Kinds => div()
            .flex()
            .items_center()
            .gap_1()
            .min_h(px(16.0))
            .text_xs()
            .rounded(px(4.0))
            .child(dot)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.text_primary)
                    .child(name.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_color(p.text_tertiary)
                    .child(token_count(value)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(34.0))
                    .text_right()
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_color(p.text_secondary)
                    .child(format_percent(percent)),
            ),
        UsageDim::Models => div()
            .flex()
            .items_center()
            .gap_1()
            .min_h(px(16.0))
            .text_xs()
            .rounded(px(4.0))
            .child(dot)
            .child(
                div()
                    .max_w(px(110.0))
                    .truncate()
                    .font_weight(my_gpui_kit::FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(name.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.text_tertiary)
                    .child(provider.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_color(p.text_secondary)
                    .child(token_count(value)),
            ),
    }
}

pub(super) fn usage_dim_tab(
    id: &'static str,
    label: &'static str,
    active: bool,
    dim: UsageDim,
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    cx: &my_gpui_kit::App,
) -> impl IntoElement {
    let p = my_gpui_kit::palette(cx);
    let weak = weak.clone();
    div().id(id).test_support().h(px(18.0)).child(
        my_gpui_kit::component::button::Button::new(format!("{id}-action"))
            .size_full()
            .px_1()
            .flex()
            .items_center()
            .border_b_2()
            .border_color(if active {
                p.accent
            } else {
                my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
            })
            .text_xs()
            .text_color(if active {
                p.text_primary
            } else {
                p.text_tertiary
            })
            .accessibility_label(label)
            .on_click(move |_, _, cx| weak_emit(&weak, SidebarEvent::UsageDim(dim), cx))
            .child(label),
    )
}

pub(super) fn empty_list_text(text: &'static str, p: my_gpui_kit::Palette) -> my_gpui_kit::AnyElement {
    div()
        .p_4()
        .text_center()
        .text_sm()
        .text_color(p.text_tertiary)
        .child(text)
        .into_any_element()
}

/// 标签组展示名：未打标签的哨兵键换成可读文案，真实标签原样展示。
pub(super) fn tag_label(tag: &str) -> &str {
    if tag == omp_core::sidebar_order::UNTAGGED_KEY {
        "无标签"
    } else {
        tag
    }
}

/// 收起态预览：默认最新 6 条；存活且处于运行状态的会话超过 6 条时，改为展示全部这类会话。
pub(super) fn preview_tasks<'a>(
    tasks: &'a [omp_core::catalog::SessionMeta],
    active: &[bool],
    expanded: bool,
    batch: bool,
) -> Vec<&'a omp_core::catalog::SessionMeta> {
    if expanded || batch {
        return tasks.iter().collect();
    }
    let active_count = active.iter().filter(|value| **value).count();
    if active_count > 6 {
        tasks
            .iter()
            .zip(active)
            .filter(|(_, is_active)| **is_active)
            .map(|(task, _)| task)
            .collect()
    } else {
        tasks.iter().take(6).collect()
    }
}

pub(super) fn more_button(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    key: &str,
    total: usize,
    preview: usize,
    expanded: bool,
) -> my_gpui_kit::AnyElement {
    if total <= preview {
        return div().into_any_element();
    }
    let weak = weak.clone();
    let key = key.to_string();
    MyButton::new(format!("more-{key}"))
        .label(if expanded {
            "收起".into()
        } else {
            format!("显示更多（{total}）")
        })
        .small()
        .ghost()
        .on_click(move |_, cx| weak_emit(&weak, SidebarEvent::ToggleExpand(key.clone()), cx))
        .into_any_element()
}

pub(super) fn filter_label(filter: Filter) -> &'static str {
    match filter {
        Filter::All => "全部",
        Filter::Busy => "忙碌",
        Filter::Idle => "空闲",
        Filter::Failed => "失败",
    }
}
pub(super) fn local_today() -> String {
    chrono::Local::now().date_naive().to_string()
}
pub(super) fn chrono_now_date() -> String {
    local_today()
}
pub(super) fn usage_chart_segments(rows: &[(String, u64)]) -> Vec<(String, u64, f32)> {
    let chart_total: u64 = rows.iter().map(|(_, value)| *value).sum();
    let nonzero: Vec<_> = rows.iter().filter(|(_, value)| *value > 0).collect();
    let mut items: Vec<(String, u64, f32)> = nonzero
        .iter()
        .take(5)
        .map(|(label, value)| {
            (
                (*label).clone(),
                *value,
                share_percent(*value, chart_total),
            )
        })
        .collect();
    let other: u64 = nonzero.iter().skip(5).map(|(_, value)| *value).sum();
    if other > 0 {
        items.push((
            "其他".into(),
            other,
            share_percent(other, chart_total),
        ));
    }
    items
}

pub(super) fn usage_ring(rows: &[(String, u64)], p: my_gpui_kit::Palette) -> impl IntoElement {
    let items = usage_chart_segments(rows);
    let chart_total: u64 = items.iter().map(|(_, value, _)| *value).sum();
    let shares: Vec<f32> = items
        .iter()
        .map(|(_, value, _)| *value as f32 / chart_total.max(1) as f32)
        .collect();
    let ring = div()
        .id("usage-ring")
        .test_support()
        .w(px(56.0))
        .h(px(56.0))
        .flex_none()
        .child(my_gpui_kit::canvas(
            move |_, _, _| (),
            move |bounds, (), window, _| {
                let center = my_gpui_kit::point(
                    px(bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0),
                    px(bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0),
                );
                let radius = 24.5;
                let at = |angle: f32| {
                    my_gpui_kit::point(
                        px(center.x.as_f32() + radius * angle.cos()),
                        px(center.y.as_f32() + radius * angle.sin()),
                    )
                };
                let mut paint_arc = |start: f32, share: f32, color| {
                    let mut path = my_gpui_kit::PathBuilder::stroke(px(7.0));
                    path.move_to(at(start));
                    path.arc_to(
                        my_gpui_kit::point(px(radius), px(radius)),
                        px(0.0),
                        share > 0.5,
                        true,
                        at(start + std::f32::consts::TAU * share),
                    );
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                };
                paint_arc(-std::f32::consts::FRAC_PI_2, 0.5, p.bg_elevated);
                paint_arc(std::f32::consts::FRAC_PI_2, 0.5, p.bg_elevated);
                let mut start = -std::f32::consts::FRAC_PI_2;
                for (index, share) in shares.iter().enumerate() {
                    if *share >= 0.999 {
                        paint_arc(-std::f32::consts::FRAC_PI_2, 0.5, chart_color(index));
                        paint_arc(std::f32::consts::FRAC_PI_2, 0.5, chart_color(index));
                    } else {
                        paint_arc(start, *share, chart_color(index));
                    }
                    start += std::f32::consts::TAU * share;
                }
            },
        ).size_full());
    let items = items.clone();
    let p = p.clone();
    my_gpui_kit::MyTooltip::new("usage-ring-tip", "")
        .content(move |_, _| {
            let empty = items.is_empty();
            div()
                .id("usage-ring-tip-panel")
                .test_support()
                .w(px(280.0))
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .when(empty, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("今日暂无用量"),
                    )
                })
                .children(items.iter().enumerate().map(|(index, (label, value, percent))| {
                    div()
                        .id(format!("usage-ring-tip-row-{index}"))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_none()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(chart_color(index)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(p.text_primary)
                                .child(label.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_family(crate::MONO_FONT_FAMILY)
                                .text_color(p.text_secondary)
                                .child(token_count(*value)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(40.0))
                                .text_right()
                                .font_family(crate::MONO_FONT_FAMILY)
                                .text_color(p.text_tertiary)
                                .child(format_percent(*percent)),
                        )
                }))
                .into_any_element()
        })
        .child(ring)
}

pub(super) fn chart_color(index: usize) -> my_gpui_kit::Hsla {
    [
        my_gpui_kit::rgb(0x3b82f6),
        my_gpui_kit::rgb(0x22c55e),
        my_gpui_kit::rgb(0xf59e0b),
        my_gpui_kit::rgb(0x8b5cf6),
        my_gpui_kit::rgb(0xef4444),
        my_gpui_kit::rgb(0x06b6d4),
    ][index % 6]
        .into()
}
