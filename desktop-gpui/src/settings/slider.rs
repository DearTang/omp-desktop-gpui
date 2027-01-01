//! 设置面板统一滑块：轨道下方加 5 个刻度点（四等分）、当前值位置点和两端范围标注。

use my_gpui_kit::{
    div, px, AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _, Window,
};

/// 240px 轨道按 `(max - min) / step + 1` 档划分，要求每档至少 5px（最多 48 档）。
#[allow(clippy::too_many_arguments)]
pub(super) fn scale_slider(
    id: impl Into<SharedString>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    suffix: &'static str,
    disabled: bool,
    p: &my_gpui_kit::theme::Palette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let ratio = slider_ratio(value, min, max);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .w_full()
        .child(
            my_gpui_kit::MySlider::new(id)
                .min(min)
                .max(max)
                .step(step)
                .value(value)
                .suffix(suffix)
                .disabled(disabled)
                .on_change(on_change),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(6.0))
                .children((0..=4).map(|index| {
                    div()
                        .absolute()
                        .left(gpui::relative(index as f32 / 4.0))
                        .top(px(2.0))
                        .w(px(2.0))
                        .h(px(2.0))
                        .rounded_full()
                        .bg(p.border_strong)
                }))
                .child(
                    div()
                        .absolute()
                        .left(gpui::relative(ratio))
                        .top(px(0.0))
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(p.accent),
                ),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .w_full()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(format!("{min}{suffix}"))
                .child(format!("{max}{suffix}")),
        )
        .into_any_element()
}

fn slider_ratio(value: f32, min: f32, max: f32) -> f32 {
    if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::slider_ratio;

    #[test]
    fn 比例覆盖端点与越界值() {
        assert_eq!(slider_ratio(5.0, 5.0, 240.0), 0.0);
        assert_eq!(slider_ratio(240.0, 5.0, 240.0), 1.0);
        assert_eq!(slider_ratio(1440.0, 5.0, 240.0), 1.0);
        assert_eq!(slider_ratio(0.0, 5.0, 240.0), 0.0);
        assert_eq!(slider_ratio(1.0, 1.0, 1.0), 0.0);
    }
}
