use super::*;

pub(super) fn status_dot(
    session_id: &str,
    color: my_gpui_kit::Hsla,
    ring: bool,
    pulse: bool,
) -> my_gpui_kit::AnyElement {
    use my_gpui_kit::{px, Animation, AnimationExt as _};

    let dot = move |wave: f32| {
        let base = if ring { 8.0 } else { 6.0 };
        let size = base * (1.0 - 0.18 * wave);
        let el = div()
            .flex_none()
            .w(px(size))
            .h(px(size))
            .rounded(px(999.0));
        if ring {
            el.border_1().border_color(color).into_any_element()
        } else {
            el.bg(color).into_any_element()
        }
    };
    if pulse {
        let id = format!("session-pulse-{session_id}");
        div()
            .flex()
            .items_center()
            .justify_center()
            .with_animation(
                id.clone(),
                Animation::new(Duration::from_millis(1600))
                    .repeat()
                    .with_easing(gpui::ease_in_out),
                move |this, delta| {
                    let wave = 1.0 - (2.0 * delta - 1.0).abs();
                    this.opacity(1.0 - 0.65 * wave).child(dot(wave))
                },
            )
            .into_any_element()
    } else {
        dot(0.0)
    }
}

pub(super) fn awaiting_marker(
    session_id: String,
    color: my_gpui_kit::Hsla,
    cx: &my_gpui_kit::App,
) -> my_gpui_kit::AnyElement {
    use my_gpui_kit::{px, Animation, AnimationExt as _, Styled as _};

    let badge_id = format!("awaiting-badge-{}", session_id);
    let icon_id = format!("awaiting-icon-{}", session_id);
    let pulse = Animation::new(Duration::from_millis(1600))
        .repeat()
        .with_easing(gpui::ease_in_out);
    let badge = div()
        .id(badge_id)
        .test_support()
        .flex_none()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(3.0))
        .px(px(5.0))
        .h(px(18.0))
        .rounded(px(999.0))
        .border_1()
        .border_color(my_gpui_kit::with_alpha(color, 0.45))
        .bg(my_gpui_kit::with_alpha(color, 0.16))
        .text_xs()
        .text_color(color)
        .whitespace_nowrap()
        .child(if my_gpui_kit::motion_enabled(cx) {
            div()
                .with_animation(icon_id, pulse, move |this, delta| {
                    let scale = 1.0 - 0.18 * delta;
                    this.opacity(1.0 - 0.65 * delta)
                        .child(MyIcon::new("Pointer").size(px(11.0 * scale)).color(color))
                })
                .into_any_element()
        } else {
            div()
                .flex_none()
                .child(MyIcon::new("Pointer").size(px(11.0)).color(color))
                .into_any_element()
        })
        .child("待确认");
    my_gpui_kit::MyTooltip::new(
        format!("awaiting-tip-{session_id}"),
        "等待你的确认：点进会话处理它，否则它会一直停在这里。",
    )
    .child(badge)
    .into_any_element()
}
