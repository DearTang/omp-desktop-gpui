//! 开机自启动：Windows 自管 `HKCU\...\Run` 项，标准命令 `"<exe>" --autostart`。
//! 启动时自愈：已开启但登记路径不是当前 exe 时重写；构建目录里的程序不写启动项。

use std::path::Path;

/// 自启动拉起时附加的标记参数（用于日志区分登录自启与手动打开）。
pub const AUTOSTART_FLAG: &str = "--autostart";

/// 标准自启动命令：`"<exe 完整路径>" --autostart`。
pub fn autostart_command(exe: &Path) -> String {
    format!("\"{}\" {}", exe.display(), AUTOSTART_FLAG)
}

/// 本次进程是否由登录自启动拉起。
pub fn launched_by_autostart() -> bool {
    std::env::args().any(|arg| arg == AUTOSTART_FLAG)
}

/// 是否运行在构建输出目录（target/debug、target/release、cargo_target/...）：
/// 这类构建不该改写用户的启动项（路径随时会被删掉）。
pub fn is_dev_build_path(exe: &Path) -> bool {
    let text = exe.to_string_lossy().to_lowercase().replace('/', "\\");
    [
        "\\target\\debug\\",
        "\\target\\release\\",
        "\\cargo_target\\debug\\",
        "\\cargo_target\\release\\",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{autostart_command, is_dev_build_path};
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn reg(args: &[&str]) -> Option<std::process::Output> {
        let mut command = Command::new("reg");
        command.args(args).creation_flags(CREATE_NO_WINDOW);
        command.output().ok()
    }

    pub fn stored_command(value_name: &str) -> Option<String> {
        let output = reg(&["query", RUN_KEY, "/v", value_name])?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        // 输出形如：    OMP Desktop    REG_SZ    "C:\...\desktop-gpui.exe" --autostart
        for line in text.lines() {
            let line = line.trim();
            if let Some(index) = line.find("REG_SZ") {
                let value = line[index + "REG_SZ".len()..].trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
        None
    }

    fn write(value_name: &str, command: &str) -> Result<(), String> {
        let output = reg(&[
            "add", RUN_KEY, "/v", value_name, "/t", "REG_SZ", "/d", command, "/f",
        ])
        .ok_or_else(|| "无法调用 reg.exe 写入启动项".to_string())?;
        if !output.status.success() {
            return Err(format!(
                "写入启动项失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    }

    fn remove(value_name: &str) -> Result<(), String> {
        let output = reg(&["delete", RUN_KEY, "/v", value_name, "/f"])
            .ok_or_else(|| "无法调用 reg.exe 删除启动项".to_string())?;
        if !output.status.success() && stored_command(value_name).is_some() {
            // reg.exe 的错误文案跟随系统语言，回查一次确认是否真的没删掉。
            return Err(format!(
                "删除启动项失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    }

    fn current_exe() -> Result<PathBuf, String> {
        std::env::current_exe().map_err(|error| format!("取当前程序路径失败：{error}"))
    }

    pub fn set_enabled(value_name: &str, enable: bool) -> Result<(), String> {
        if !enable {
            return remove(value_name);
        }
        let exe = current_exe()?;
        if !exe.is_file() {
            return Err(format!("程序路径不存在：{}", exe.display()));
        }
        if is_dev_build_path(&exe) {
            return Err(
                "当前运行的是构建目录里的程序（测试包/开发构建），不写入开机自启动；请安装正式包后设置"
                    .to_string(),
            );
        }
        write(value_name, &autostart_command(&exe))
    }

    /// 启动时自愈：已开启但命令不是「当前 exe + 标记参数」时重写。
    pub fn heal(value_name: &str) -> Option<String> {
        let stored = stored_command(value_name)?;
        let exe = current_exe().ok()?;
        if is_dev_build_path(&exe) {
            return None;
        }
        let expected = autostart_command(&exe);
        if stored == expected {
            return None;
        }
        match write(value_name, &expected) {
            Ok(()) => Some(expected),
            Err(error) => {
                log::warn!("自启动项自愈失败：{error}");
                None
            }
        }
    }

    pub fn bootstrap(value_name: &str) {
        if let Some(fixed) = heal(value_name) {
            log::info!("自启动项已修正为：{fixed}");
        }
        match stored_command(value_name) {
            Some(command) => log::info!(
                "自启动项：{command}（本次由{}拉起）",
                if super::launched_by_autostart() {
                    "登录自启动"
                } else {
                    "手动启动"
                }
            ),
            None => log::info!("自启动项：未开启"),
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    pub fn stored_command(_value_name: &str) -> Option<String> {
        None
    }
    pub fn set_enabled(_value_name: &str, _enable: bool) -> Result<(), String> {
        Err("当前平台暂不支持开机自启动".to_string())
    }
    pub fn heal(_value_name: &str) -> Option<String> {
        None
    }
    pub fn bootstrap(_value_name: &str) {}
}

/// 已登记的自启动命令（没有则 None）。
pub fn stored_command(value_name: &str) -> Option<String> {
    platform::stored_command(value_name)
}

/// 打开/关闭开机自启动；开启时写入标准命令。
pub fn set_enabled(value_name: &str, enable: bool) -> Result<(), String> {
    platform::set_enabled(value_name, enable)
}

/// 启动时自愈：登记命令与当前 exe 不一致时重写，返回新命令。
pub fn heal(value_name: &str) -> Option<String> {
    platform::heal(value_name)
}

/// 启动时调用：修正失效/不规范的启动项并记录状态。
pub fn bootstrap(value_name: &str) {
    platform::bootstrap(value_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_command_quotes_exe_and_appends_flag() {
        let command = autostart_command(Path::new(r"E:\Program Files\OMP Desktop\desktop-gpui.exe"));
        assert_eq!(
            command,
            "\"E:\\Program Files\\OMP Desktop\\desktop-gpui.exe\" --autostart"
        );
    }

    #[test]
    fn dev_build_paths_are_rejected_and_install_paths_allowed() {
        assert!(is_dev_build_path(Path::new(
            r"G:\Rust\cargo_target\debug\build\x\desktop_gpui.exe"
        )));
        assert!(is_dev_build_path(Path::new(
            r"F:\proj\target\release\desktop-gpui.exe"
        )));
        assert!(is_dev_build_path(Path::new(
            "F:/proj/target/debug/desktop-gpui.exe"
        )));
        assert!(!is_dev_build_path(Path::new(
            r"C:\Program Files\OMP Desktop\desktop-gpui.exe"
        )));
        assert!(!is_dev_build_path(Path::new(
            r"D:\tools\omp\desktop-gpui.exe"
        )));
    }
}
