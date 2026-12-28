//! CapsLock 提示条：渲染在主窗口底部（输入区上方）的浮层提示。
//!
//! 选这个位置的原因：
//! - 输入区（会话输入框 / 设置里的账号密码框）通常在窗口下半部，
//!   提示条浮在底部时不会遮挡正在输入的内容。
//! - 不打断输入：提示条不抢焦点，用户可以直接继续打字或按 CapsLock 关掉。

use my_gpui_kit::{
    div, px, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    TestSupportExt as _,
};

use crate::capslock_hint::{self, InputKind};

/// 渲染 CapsLock 提示条。
pub fn render_banner(cx: &App, kind: InputKind) -> impl IntoElement {
    let p = my_gpui_kit::config(cx).theme.palette;
    let label = kind.hint_message();
    div()
        .id("capslock-hint-banner")
        .test_support()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .px_4()
        .pb_3()
        .flex()
        .justify_center()
        .child(
            div()
                .id("capslock-hint-card")
                .test_support()
                .max_w(px(520.0))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(px(10.0))
                .border_1()
                .border_color(p.warning)
                .bg(p.bg_elevated)
                .shadow_lg()
                .child(
                    my_gpui_kit::MyIcon::new("TriangleAlert")
                        .size(px(14.0))
                        .color(p.warning_text),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text_primary)
                        .child(label.to_string()),
                )
                .child(
                    my_gpui_kit::MyButton::new("capslock-hint-dismiss")
                        .label(capslock_hint::HINT_ACTION_LABEL)
                        .small()
                        .variant(my_gpui_kit::MyButtonVariant::GhostWarning)
                        .on_click(|_, _cx| {
                            crate::capslock_action::turn_off_capslock();
                        }),
                ),
        )
}

/// 供测试断言：提示条的元素 id。
pub const BANNER_ID: &str = "capslock-hint-banner";

/// 供测试断言：提示条里「关闭 CapsLock」按钮的元素 id。
pub const DISMISS_ID: &str = "capslock-hint-dismiss";

#[cfg(test)]
mod tests {
    use super::*;

    /// 提示条在给定输入框类别下渲染出对应的文案。
    #[test]
    fn 提示条文案随输入框类别变化() {
        assert!(InputKind::Plain.hint_message().contains("Caps Lock"));
        assert!(InputKind::Secret.hint_message().contains("密码"));
    }
}
