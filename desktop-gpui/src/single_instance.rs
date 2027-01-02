//! 单实例保护：同一应用标识只允许一个主进程。
//!
//! 对齐 Tauri 版 `tauri-plugin-single-instance` 的行为：第二个实例不再创建窗口，
//! 而是唤起已有实例的主窗口后直接退出。这样不会走到 `app_state` 的单写者只读模式，
//! 也不会出现两个实例共用 `~/.omp` 时的状态覆盖风险。
//!
//! 互斥量按 `APP_IDENTIFIER` 命名并放在 `Local\` 会话命名空间：同一用户会话内
//! 同标识只能有一个实例，正式包与测试包（标识不同）互不干扰。

#[cfg(windows)]
use std::time::Duration;

/// 等待已有实例创建主窗口的最长次数（启动瞬间连开两个时，第一个窗口可能还没出现）。
#[cfg(windows)]
const WINDOW_WAIT_ATTEMPTS: u32 = 60;
#[cfg(windows)]
const WINDOW_WAIT_INTERVAL: Duration = Duration::from_millis(50);

/// GPUI 0.3 在 Windows 上注册的顶层窗口类名（`gpui_platform_windows` 的 `WINDOW_CLASS_NAME`）。
#[cfg(windows)]
const GPUI_WINDOW_CLASS: &str = "Zed::Window";

/// 主实例持有的单实例守卫；进程退出（Drop）时关闭互斥量句柄。
pub struct InstanceGuard {
    #[cfg(windows)]
    mutex: windows_sys::Win32::Foundation::HANDLE,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            if !self.mutex.is_null() {
                // SAFETY: 句柄由本进程 CreateMutexW 创建，且只在这里关闭一次。
                unsafe {
                    windows_sys::Win32::Foundation::CloseHandle(self.mutex);
                }
            }
        }
    }
}

/// 尝试成为唯一实例。
///
/// - 返回 `Some(guard)`：当前进程是主实例，`guard` 必须存活到进程退出；
/// - 返回 `None`：已有实例在运行，已尽力唤起其主窗口，当前进程应直接退出。
pub fn acquire() -> Option<InstanceGuard> {
    if let Some(guard) = claim(crate::APP_IDENTIFIER) {
        return Some(guard);
    }
    #[cfg(windows)]
    activate_existing_window(crate::APP_TITLE);
    None
}

/// 单实例互斥量名：`Local\<identifier>.single-instance`。
fn mutex_name(identifier: &str) -> String {
    format!("Local\\{identifier}.single-instance")
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn claim(identifier: &str) -> Option<InstanceGuard> {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS,
    };
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let name = wide(&mutex_name(identifier));
    // SAFETY: `name` 是以 NUL 结尾的 UTF-16 字符串，生命周期覆盖本次调用；
    // 不要求初始所有权，只用对象是否存在判断单实例。
    let mutex = unsafe {
        SetLastError(0);
        CreateMutexW(std::ptr::null(), 0, name.as_ptr())
    };
    if mutex.is_null() {
        // 互斥量创建失败（例如权限异常）时不能把正常启动拦死：
        // 退回没有单实例保护的模式，后续仍有 app_state 的 writer.lock 兜底。
        log::warn!("创建单实例互斥量失败，按普通启动继续");
        return Some(InstanceGuard {
            mutex: std::ptr::null_mut(),
        });
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: 刚由 CreateMutexW 返回、尚未交给 InstanceGuard 的句柄。
        unsafe { CloseHandle(mutex) };
        return None;
    }
    Some(InstanceGuard { mutex })
}

#[cfg(not(windows))]
fn claim(_identifier: &str) -> Option<InstanceGuard> {
    // 本仓工具链固定 Windows MSVC；非 Windows 不做单实例限制，直接报错拒绝启动。
    log::error!("当前平台不支持：单实例互斥仅支持 Windows");
    None
}

#[cfg(windows)]
fn activate_existing_window(title_text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;

    let class = wide(GPUI_WINDOW_CLASS);
    let title = wide(title_text);
    for _ in 0..WINDOW_WAIT_ATTEMPTS {
        // 优先按 GPUI 窗口类 + 主窗口标题匹配；类名若随 GPUI 升级变化，
        // 再退回仅按标题匹配（本应用只有主窗口会设置 APP_TITLE）。
        // SAFETY: 两个指针都是 NUL 结尾的 UTF-16 字符串，生命周期覆盖调用。
        let mut hwnd = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
        if hwnd.is_null() {
            hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        }
        if !hwnd.is_null() {
            focus_window(hwnd);
            return;
        }
        std::thread::sleep(WINDOW_WAIT_INTERVAL);
    }
    log::warn!("已有实例在运行，但未找到其主窗口：{title_text}");
}

#[cfg(windows)]
fn focus_window(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, IsIconic, IsWindowVisible, SetForegroundWindow,
        SetWindowPos, ShowWindow, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW,
    };

    // SAFETY: `hwnd` 来自 FindWindowW，是当前会话内的有效顶层窗口句柄。
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else if IsWindowVisible(hwnd) == 0 {
            ShowWindow(hwnd, SW_SHOW);
        }
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        // 对齐 Tauri 版兜底：Windows 前台锁可能拒绝后台进程直接抢焦点，
        // 短暂置顶强制置前后再恢复常规层级。
        if GetForegroundWindow() != hwnd {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            SetForegroundWindow(hwnd);
            SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_name_is_scoped_to_identifier() {
        assert_eq!(
            mutex_name("com.argustang.ompdesktop"),
            "Local\\com.argustang.ompdesktop.single-instance"
        );
        assert_eq!(
            mutex_name("com.argustang.ompdesktop.test"),
            "Local\\com.argustang.ompdesktop.test.single-instance"
        );
    }

    #[cfg(windows)]
    #[test]
    fn second_claim_reports_existing_instance_until_guard_drops() {
        let identifier = format!("com.argustang.ompdesktop.test.{}", std::process::id());
        let first = claim(&identifier).expect("首次应成为主实例");
        assert!(
            claim(&identifier).is_none(),
            "已有实例时不应再次成为主实例"
        );
        drop(first);
        assert!(
            claim(&identifier).is_some(),
            "守卫释放后应可重新成为主实例"
        );
    }
}
