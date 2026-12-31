//! 主窗口宿主行为：关闭隐藏到托盘、从托盘/悬浮球恢复显示、窗口句柄访问。
//!
//! 对齐 Tauri 版主窗口语义（`lib.rs` 的 `CloseRequested` 隐藏 + `focus_main_window`）：
//! - 关闭按钮 / 系统关闭（Alt+F4）只隐藏窗口，进程继续驻留托盘；
//! - 托盘点击、托盘菜单「显示主窗口」、悬浮球「显示主界面」走统一的显示并激活；
//! - 托盘「退出」才真正清理并退出进程。

use my_gpui_kit::{AnyWindowHandle, App, Window};

/// 窗口原生 HWND（仅 Windows；用于 `ShowWindowAsync` 隐藏/恢复）。
#[cfg(target_os = "windows")]
pub fn window_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // 显式走 trait 方法：`Window::window_handle()` 固有方法返回的是 GPUI 的 AnyWindowHandle。
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(target_os = "windows"))]
pub fn window_hwnd(_window: &Window) -> Option<isize> {
    None
}

/// 把主窗口隐藏到托盘（保留窗口对象与进程）。
///
/// 返回 `true` 表示已隐藏；非 Windows 没有托盘宿主，返回 `false`，调用方按关闭处理。
pub fn hide_to_tray(window: &Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindowAsync, SW_HIDE};
        if let Some(hwnd) = window_hwnd(window) {
            // SAFETY: hwnd 来自当前窗口的 raw-window-handle，窗口仍存活；
            // 使用异步版本避免在 WM_CLOSE 回调里同步重入 GPUI 的窗口过程。
            unsafe {
                ShowWindowAsync(hwnd as *mut core::ffi::c_void, SW_HIDE);
            }
            return true;
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        false
    }
}

/// 显示并激活窗口：最小化时恢复、隐藏时显示，再交给 GPUI 置前。
pub fn show_and_activate(window: &Window) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsIconic, ShowWindowAsync, SW_RESTORE, SW_SHOW,
        };
        if let Some(hwnd) = window_hwnd(window) {
            let command = unsafe {
                if IsIconic(hwnd as *mut core::ffi::c_void) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                }
            };
            // SAFETY: hwnd 来自当前窗口。必须异步：show_and_activate 会在输入事件回调里调用，
            // 同步 ShowWindow 会在持有 App 借用时泵消息，重入派发的前台任务（如悬浮球 tick）会
            // panic（RefCell already borrowed）。异步消息先于 activate_window 的前台任务入队。
            unsafe {
                ShowWindowAsync(hwnd as *mut core::ffi::c_void, command);
            }
        }
    }
    window.activate_window();
}

/// 从任意窗口句柄恢复主窗口（托盘、悬浮球、单实例唤起共用）。
pub fn show_main_window(main: AnyWindowHandle, cx: &mut App) {
    let _ = main.update(cx, |_, window, _| show_and_activate(window));
}
