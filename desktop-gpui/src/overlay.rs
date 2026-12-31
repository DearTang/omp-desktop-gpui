//! 浮层与滚动统一约定：限高计算 + 带常显细滚动条的滚动容器。
//!
//! 规则（docs/26-ui-overlay-scroll.md）：
//! - 任何可滚动区域都必须显示滚动条；弹层/菜单用 `thin_scrollbar(Always)`，
//!   页面主滚动区用自动隐藏细条。
//! - 弹层内容统一 `max_h(min(内容上限, viewport - 2*边距))`，再由滚动容器滚动。
//! - 禁止裸 `overflow_y_scroll()`。

use my_gpui_kit::base::ScrollbarMode;
use my_gpui_kit::*;

/// 弹层与窗口边缘保留的统一边距（与 gpui_base::Positioner 的 margin 8 一致）。
pub const OVERLAY_MARGIN: f32 = 8.0;

/// 弹层内容可用的最大高度（视口高度减去上下边距）。
pub fn overlay_max_height(window: &Window) -> f32 {
    (window.viewport_size().height.as_f32() - OVERLAY_MARGIN * 2.0).max(120.0)
}

/// 弹层内容限高：`min(cap, 视口可用高度)`。
pub fn overlay_content_height(window: &Window, cap: f32) -> f32 {
    overlay_max_height(window).min(cap)
}

/// 菜单/下拉的默认高度上限：视口一半，夹在 120..320，与 MySelect 默认一致。
pub fn default_popup_height(window: &Window) -> f32 {
    (window.viewport_size().height.as_f32() * 0.5).clamp(120.0, 320.0)
}

/// 带常显细滚动条的纵向滚动容器（使用调用方自己的 ScrollHandle）。
///
/// `id` 用于滚动层标识；外层容器相对定位，滚动条叠加在右侧 6px。
/// 外层同时就是弹层表面（圆角 / 实底 / 边框）：my-gpui-kit v0.13.4 起
/// `MyPopover` 的 Click/Controlled 走 `FlipPopup`，surface 不再画背景，
/// 内容不带底色会直接透出底下的会话正文。
pub fn scroll_area(
    id: impl Into<SharedString>,
    max_h: f32,
    handle: &ScrollHandle,
    child: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let id = id.into();
    let scroll = handle.clone();
    let bar_handle = handle.clone();
    let p = palette(cx);
    div()
        .id(format!("{id}-wrap"))
        .relative()
        .flex()
        .flex_col()
        .min_h(px(0.))
        .max_h(px(max_h))
        .rounded(px(config(cx).theme.radius_md))
        .bg(p.bg_overlay)
        .border_1()
        .border_color(p.border_base)
        .child(
            div()
                .id(format!("{id}-scroll"))
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .child(child),
        )
        .child(
            div()
                .id(format!("{id}-scrollbar"))
                .test_support()
                .absolute()
                .inset_0()
                .child(
                    my_gpui_kit::ext::thin_scrollbar(&bar_handle)
                        .mode(ScrollbarMode::Always)
                        .viewport_from_layout(),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use my_gpui_kit::{MyDropdown as Dropdown, MyDropdownItem as DropdownItem};
    use gpui::TestAppContext;
    use my_gpui_kit::test::TestWindowExt as _;
    use my_gpui_kit::{
        div, px, size, AnyWindowHandle, AppContext as _, Context, Entity, IntoElement,
        ParentElement as _, Render, Styled as _, Window,
    };

    struct Harness;

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut menu = Dropdown::new("flip-test", "弹出菜单");
            for index in 0..40 {
                menu = menu.item(
                    DropdownItem::new(format!("项 {index}")).value(format!("v{index}")),
                );
            }
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_end()
                .child(menu)
        }
    }

    #[test]
    fn dropdown_menu_stays_inside_window_with_scrollbar() {
        let mut cx = TestAppContext::single();
        cx.update(|cx| {
            my_gpui_kit::init(cx);
        });
        let window: AnyWindowHandle = cx
            .open_window(size(px(680.), px(480.)), |_, _| Harness)
            .into();
        cx.update_window(window, |_, window, cx| {
            window.click("flip-test-trigger", cx);
            window.render_frame(cx);
        });
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let bounds = window.find("flip-test-menu").bounds();
            assert!(bounds.top() >= px(0.), "menu top {} 超出窗口", bounds.top());
            assert!(
                bounds.bottom() <= px(480.),
                "menu bottom {} 超出窗口",
                bounds.bottom()
            );
        });
    }
}
