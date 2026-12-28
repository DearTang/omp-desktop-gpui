//! Windows 端「关闭 CapsLock」：模拟一次 CapsLock 按键。
//!
//! 只在 Windows 上实现；其它平台返回 `false`，调用方据此隐藏动作按钮。

/// 尝试关闭 CapsLock。
///
/// 返回 `true` 表示已发送切换按键。
#[cfg(target_os = "windows")]
pub fn turn_off_capslock() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        keybd_event, KEYEVENTF_KEYUP, VK_CAPITAL,
    };
    // SAFETY: `keybd_event` 只是向系统投递一次按键事件，不触碰内存，
    // `VK_CAPITAL` 是常量虚拟键码。
    unsafe {
        keybd_event(VK_CAPITAL as u8, 0, 0, 0);
        keybd_event(VK_CAPITAL as u8, 0, KEYEVENTF_KEYUP, 0);
    }
    true
}

/// 非 Windows 平台不支持自动关闭 CapsLock。
#[cfg(not(target_os = "windows"))]
pub fn turn_off_capslock() -> bool {
    false
}
