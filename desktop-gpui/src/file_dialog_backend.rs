//! 原生文件对话框后端：把 Windows 的同步模态对话框放到独立线程执行。
//!
//! 直接在 GPUI 输入事件回调里调 `IFileOpenDialog::Show` 会进入 Win32 模态消息循环，
//! 期间 GPUI 的前台任务（如终端坞 150ms 轮询）会在 App 仍处于可变借用时重入并 panic，
//! 把整个进程带走。这里在独立线程（自行初始化 COM STA）显示对话框，UI 线程只同步
//! 等待结果、不泵消息，所以不会发生嵌套借用。
//!
//! shortcut: 对话框线程拿不到 GPUI 窗口 HWND，对话框没有 owner 窗口（仍会抢焦点）；
//! 若要系统级 owner 模态，需改成库层 `ext::file_dialog` 异步 API 后再回传 HWND。

use std::path::PathBuf;
use std::rc::Rc;

use my_gpui_kit::ext::file_dialog::{
    FileDialogBackend, OpenFileOptions, PickFolderOptions, SaveFileOptions,
    set_file_dialog_backend,
};
use my_gpui_shell::WindowsFileDialogBackend;

struct ThreadedFileDialogBackend;

/// 在独立线程执行一次对话框调用；线程 panic 也转换成错误，不把界面线程带走。
fn run<T: Send + 'static>(
    task: impl FnOnce() -> Result<Option<T>, String> + Send + 'static,
) -> Result<Option<T>, String> {
    let handle = std::thread::Builder::new()
        .name("omp-file-dialog".into())
        .spawn(task)
        .map_err(|error| format!("启动文件对话框线程失败：{error}"))?;
    handle
        .join()
        .unwrap_or_else(|_| Err("文件对话框线程异常退出".into()))
}

impl FileDialogBackend for ThreadedFileDialogBackend {
    fn open(&self, options: &OpenFileOptions) -> Result<Option<Vec<PathBuf>>, String> {
        let options = options.clone();
        run(move || {
            WindowsFileDialogBackend::new()
                .open(&options)
                .map_err(|error| error.to_string())
        })
    }

    fn save(&self, options: &SaveFileOptions) -> Result<Option<PathBuf>, String> {
        let options = options.clone();
        run(move || {
            WindowsFileDialogBackend::new()
                .save(&options)
                .map_err(|error| error.to_string())
        })
    }

    fn supports_pick_folder(&self) -> bool {
        true
    }

    fn pick_folder(&self, options: &PickFolderOptions) -> Result<Option<PathBuf>, String> {
        let options = options.clone();
        run(move || {
            WindowsFileDialogBackend::new()
                .pick_folder(&options)
                .map_err(|error| error.to_string())
        })
    }
}

/// 注册线程化的 Windows 文件对话框后端（替代 `my_gpui_shell::install_file_dialogs`）。
pub fn install(cx: &mut my_gpui_kit::App) {
    set_file_dialog_backend(cx, Rc::new(ThreadedFileDialogBackend));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_returns_thread_result() {
        assert_eq!(run(|| Ok(Some(42u8))), Ok(Some(42)));
    }

    #[test]
    fn run_converts_thread_panic_to_error() {
        let result: Result<Option<u8>, String> = run(|| panic!("dialogue failed"));
        assert!(result.is_err());
    }
}
