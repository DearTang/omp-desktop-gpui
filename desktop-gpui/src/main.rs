use my_gpui_kit::{
    px, AppContext as _, TaskExt as _, WindowBackgroundAppearance, WindowDecorations,
};

struct WriterRelease(omp_core::host::AppDirs);

impl Drop for WriterRelease {
    fn drop(&mut self) {
        omp_core::app_state::release_writer(&self.0);
    }
}

fn main() {
    let dirs = omp_core::host::AppDirs::from_env(desktop_gpui::APP_IDENTIFIER);
    desktop_gpui::install_runtime(dirs.clone());
    let _writer_release = WriterRelease(dirs);

    my_gpui_kit::application().run(|cx| {
        my_gpui_kit::init(cx);
        my_gpui_shell::install_file_dialogs(cx);
        // Idle carets must not keep the native window painting twice a second.
        my_gpui_kit::base::Theme::global_mut(cx).cursor_blink =
            my_gpui_kit::base::input::CursorBlink::steady();
        let status = desktop_gpui::state::StatusSnapshot::probe();
        let geometry = my_gpui_shell::WindowGeometryStore::new(
            omp_core::host::host().dirs().data_file("gpui-windows.json"),
        );
        let fallback =
            my_gpui_kit::Bounds::centered(None, my_gpui_kit::size(px(1280.0), px(800.0)), cx);
        let options = my_gpui_kit::WindowOptions {
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_bounds: Some(geometry.restore_bounds(cx, "main", fallback, px(80.0))),
            window_background: WindowBackgroundAppearance::Opaque,
            window_min_size: Some(my_gpui_kit::size(px(680.0), px(480.0))),
            app_id: Some(desktop_gpui::APP_IDENTIFIER.to_string()),
            ..Default::default()
        };
        let window = my_gpui_kit::open_window(options, cx, |window, cx| {
            let view = cx.new(|cx| desktop_gpui::OmpDesktopApp::new(window, cx, status));
            let main = window.window_handle();
            view.update(cx, |app, cx| {
                app.observe_geometry(window, cx);
                app.install_tray(main.into(), cx);
            });
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                if let Err(error) = main.update(cx, |_, window, _cx| {
                    window.set_window_title(desktop_gpui::APP_TITLE);
                }) {
                    eprintln!("failed to set window title: {error}");
                }
            })
            .detach();
            view
        });
        window.detach_and_log_err(cx);
    });
}
