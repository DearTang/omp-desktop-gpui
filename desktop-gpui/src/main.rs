#![cfg_attr(all(windows, not(feature = "console")), windows_subsystem = "windows")]

use my_gpui_kit::{
    px, AppContext as _, TaskExt as _, WindowBackgroundAppearance, WindowDecorations,
};

/// 主窗口初始尺寸（对齐 Tauri 版 `MAIN_WINDOW_WIDTH` / `MAIN_WINDOW_HEIGHT`）。
const MAIN_WINDOW_WIDTH: f32 = 1300.0;
const MAIN_WINDOW_HEIGHT: f32 = 800.0;

struct WriterRelease(omp_core::host::AppDirs);

impl Drop for WriterRelease {
    fn drop(&mut self) {
        omp_core::app_state::release_writer(&self.0);
    }
}

fn main() {
    // 单实例：已有实例在运行时唤起其主窗口后直接退出，避免第二个进程进入只读模式。
    let Some(_instance_guard) = desktop_gpui::single_instance::acquire() else {
        return;
    };
    let dirs = omp_core::host::AppDirs::from_env(desktop_gpui::APP_IDENTIFIER);
    desktop_gpui::install_runtime(dirs.clone());
    omp_core::engine_caps::prewarm();
    let _writer_release = WriterRelease(dirs);

    my_gpui_kit::application().run(|cx| {
        my_gpui_kit::init(cx);
        my_gpui_shell::install_file_dialogs(cx);
        // Idle carets must not keep the native window painting twice a second.
        my_gpui_kit::base::Theme::global_mut(cx).cursor_blink =
            my_gpui_kit::base::input::CursorBlink::steady();
        let status = desktop_gpui::state::StatusSnapshot::probe_fast();
        let geometry = my_gpui_shell::WindowGeometryStore::new(
            omp_core::host::host().dirs().data_file("gpui-windows.json"),
        );
        let fallback = my_gpui_kit::Bounds::centered(
            None,
            my_gpui_kit::size(px(MAIN_WINDOW_WIDTH), px(MAIN_WINDOW_HEIGHT)),
            cx,
        );
        let mut bounds = geometry.restore_bounds(cx, "main", fallback, px(80.0));
        // 对齐 Tauri 版：屏幕放不下初始尺寸时直接最大化铺满（已保存的最大化态保持不动）。
        let display_too_small = cx
            .primary_display()
            .or_else(|| cx.displays().into_iter().next())
            .is_some_and(|display| {
                let visible = display.visible_bounds();
                visible.size.width < px(MAIN_WINDOW_WIDTH)
                    || visible.size.height < px(MAIN_WINDOW_HEIGHT)
            });
        if display_too_small {
            if let my_gpui_kit::WindowBounds::Windowed(window_bounds) = bounds {
                bounds = my_gpui_kit::WindowBounds::Maximized(window_bounds);
            }
        }
        let options = my_gpui_kit::WindowOptions {
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_bounds: Some(bounds),
            window_background: WindowBackgroundAppearance::Opaque,
            window_min_size: Some(my_gpui_kit::size(px(680.0), px(480.0))),
            app_id: Some(desktop_gpui::APP_IDENTIFIER.to_string()),
            ..Default::default()
        };
        let window = my_gpui_kit::open_window(options, cx, |window, cx| {
            // 标题在首帧前就设置好：单实例唤起按标题查找主窗口时不必等定时器。
            window.set_window_title(desktop_gpui::APP_TITLE);
            // 对齐 Tauri 版主窗口关闭语义：关闭只隐藏到托盘，托盘「退出」才结束进程。
            window.on_window_should_close(cx, |window, _cx| {
                !desktop_gpui::window_host::hide_to_tray(window)
            });
            let view = cx.new(|cx| desktop_gpui::OmpDesktopApp::new(window, cx, status));
            let main = window.window_handle();
            view.update(cx, |app, cx| {
                app.observe_geometry(window, cx);
                app.install_tray(main.into(), cx);
            });
            // 窗口先出来，再在后台补一次完整版本探测（`omp --version` ~1s），
            // 结果变化时回填状态并写回落盘缓存，下次冷启动直接命中缓存。
            let refresh_view = view.clone();
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                let status = cx
                    .background_executor()
                    .spawn(async move { desktop_gpui::StatusSnapshot::probe() })
                    .await;
                let _ = refresh_view.update(cx, |app, cx| app.apply_status(status, cx));
            })
            .detach();
            view
        });
        window.detach_and_log_err(cx);
    });
}

