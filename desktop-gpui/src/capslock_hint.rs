//! CapsLock 提示：大写锁定开启时，在文本输入框（含账号密码框）给出可见提示。
//!
//! 设计要点：
//! - **检测**：GPUI 的 `Window::capslock()` 在 Windows 后端读 `GetKeyState(VK_CAPITAL)`，
//!   由平台的 `ModifiersChanged` 事件驱动刷新，因此采样点选在按键 / 修饰键事件上。
//! - **判定「正在输入」**：焦点必须落在某个文本输入控件上
//!   （`WindowExt::focused_input` + `FocusHandle::is_focused`）。
//! - **可见性在渲染时推导**：只要「CapsLock 开着」且「焦点还停在那次采样到的输入框」，
//!   提示条就一直显示；关掉大写或焦点移走，提示条自动消失，不需要额外的事件去清理。

/// 提示条文案（普通文本输入框）。
pub const HINT_MESSAGE: &str = "Caps Lock 已开启，输入内容会是大写字母";
/// 提示条文案（密码 / 凭据类输入框）。
pub const SECRET_HINT_MESSAGE: &str = "Caps Lock 已开启，密码将以大写输入";
/// 提示条上的动作按钮文案。
pub const HINT_ACTION_LABEL: &str = "关闭 CapsLock";

/// 输入框类别，决定提示文案侧重。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    /// 普通文本输入（会话输入框、搜索框等）。
    Plain,
    /// 密码 / 凭据类输入（代理密码、账号密码、API Key）。
    Secret,
}

impl InputKind {
    /// 密码框的提示更需要强调「会变成大写」，普通输入框只需说明状态。
    pub fn hint_message(self) -> &'static str {
        match self {
            InputKind::Plain => HINT_MESSAGE,
            InputKind::Secret => SECRET_HINT_MESSAGE,
        }
    }
}

/// 采样到的一个「正在输入的文本框」。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusedInput {
    /// 输入框的稳定标识（由焦点句柄派生）。
    pub id: u64,
    /// 输入框类别。
    pub kind: InputKind,
}

/// 渲染时推导提示条是否可见。
///
/// - `capslock_on`：当前 CapsLock 是否开启。
/// - `sampled`：最近一次按键采样到的焦点输入框（`None` 表示采样时没有焦点输入）。
/// - `current_focus`：当前窗口焦点句柄的标识（`None` 表示窗口内没有焦点元素）。
///
/// 返回需要展示时的输入框类别；`None` 表示不展示。
///
/// 焦点一旦移走（`current_focus != sampled.id`）就返回 `None`，
/// 所以点击别处 / 切走窗口后提示条会自动消失。
pub fn banner_kind(
    capslock_on: bool,
    sampled: Option<FocusedInput>,
    current_focus: Option<u64>,
) -> Option<InputKind> {
    if !capslock_on {
        return None;
    }
    let sampled = sampled?;
    (current_focus == Some(sampled.id)).then_some(sampled.kind)
}

/// 读取当前窗口的 CapsLock 状态。
pub fn capslock_on(window: &my_gpui_kit::Window) -> bool {
    window.capslock().on
}

/// 判定当前焦点是否落在某个文本输入控件上，并返回它。
///
/// 返回 `None` 表示当前焦点不在文本输入控件上（或窗口内没有焦点）。
pub fn focused_input(
    window: &mut my_gpui_kit::Window,
    cx: &mut my_gpui_kit::App,
) -> Option<FocusedInput> {
    use my_gpui_kit::component::WindowExt as _;
    let state = window.focused_input(cx)?;
    let handle = state.focus_handle(cx);
    if !handle.is_focused(window) {
        return None;
    }
    let kind = match &state {
        my_gpui_kit::component::input::AnyInputState::Input(entity) => {
            if entity.read(cx).presentation().is_masked() {
                InputKind::Secret
            } else {
                InputKind::Plain
            }
        }
        // Textarea（会话输入框）/ Editor / OTP 都按普通文本处理。
        _ => InputKind::Plain,
    };
    Some(FocusedInput {
        id: fingerprint(&handle),
        kind,
    })
}

/// 读取窗口当前焦点句柄的标识（纯读，可在渲染期调用）。
pub fn current_focus_id(window: &my_gpui_kit::Window, cx: &my_gpui_kit::App) -> Option<u64> {
    window.focused(cx).map(|handle| fingerprint(&handle))
}

/// 由焦点句柄算出稳定的输入框标识。
///
/// `AnyInputState` 没有公开的实体 id，而 `FocusHandle` 的 `Debug` 输出包含
/// 全局唯一的 `FocusId`，取它的哈希即可稳定区分不同输入框。
fn fingerprint(handle: &my_gpui_kit::FocusHandle) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    format!("{handle:?}").hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampled(id: u64, kind: InputKind) -> Option<FocusedInput> {
        Some(FocusedInput { id, kind })
    }

    #[test]
    fn 大写关闭时不展示提示条() {
        assert_eq!(
            banner_kind(false, sampled(1, InputKind::Plain), Some(1)),
            None
        );
    }

    #[test]
    fn 没有采样到输入框时不展示提示条() {
        assert_eq!(banner_kind(true, None, Some(1)), None);
    }

    #[test]
    fn 大写开启且焦点仍在采样的输入框时展示提示条() {
        assert_eq!(
            banner_kind(true, sampled(1, InputKind::Plain), Some(1)),
            Some(InputKind::Plain)
        );
    }

    #[test]
    fn 焦点移走后提示条自动隐藏() {
        // 焦点移到别处（另一个元素 / 另一个输入框）。
        assert_eq!(banner_kind(true, sampled(1, InputKind::Plain), Some(2)), None);
        // 窗口内没有焦点。
        assert_eq!(banner_kind(true, sampled(1, InputKind::Plain), None), None);
    }

    #[test]
    fn 密码框展示更强调的文案() {
        assert_eq!(
            banner_kind(true, sampled(7, InputKind::Secret), Some(7)),
            Some(InputKind::Secret)
        );
        assert!(InputKind::Secret.hint_message().contains("密码"));
        assert!(InputKind::Plain.hint_message().contains("Caps Lock"));
    }
}
