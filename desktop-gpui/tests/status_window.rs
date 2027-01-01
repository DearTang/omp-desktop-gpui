use std::path::PathBuf;
use std::sync::OnceLock;

use my_gpui_kit::{
    component::Root, px, size, test::TestQueryExt as _, test::TestWindowExt as _, AnyWindowHandle,
    AppContext as _, Entity, TestAppContext,
};

use desktop_gpui::{InstallState, OmpDesktopApp, StatusSnapshot};

static HOST: OnceLock<tempfile::TempDir> = OnceLock::new();
static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn status(executable: Option<&str>, probe: &str, data: &str, log: &str) -> StatusSnapshot {
    StatusSnapshot {
        app_version: "9.8.7-test",
        omp_version: probe.into(),
        omp_executable: executable.map(str::to_string),
        install_state: if executable.is_some() {
            InstallState::Ready
        } else {
            InstallState::Missing
        },
        omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
        omp_recommended_version: None,
        omp_minimum_version: None,
        data_dir: PathBuf::from(data),
        log_dir: PathBuf::from(log),
        architecture: "x86_64",
        runtime_arch: "x86_64",
        runtime_error: executable
            .is_none()
            .then(|| "omp 未安装或不在应用可见的 PATH / 已知安装目录中".into()),
    }
}

fn walk_jsonl(root: &std::path::Path) -> usize {
    let Ok(entries) = root.read_dir() else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                walk_jsonl(&path)
            } else {
                usize::from(
                    path.extension()
                        .is_some_and(|extension| extension == "jsonl"),
                )
            }
        })
        .sum()
}

fn host() -> &'static tempfile::TempDir {
    HOST.get_or_init(|| {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "gpui-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        desktop_gpui::install_runtime(dirs.clone());
        let _ = omp_core::telemetry::acknowledge_consent(&dirs, false);
        let _ = omp_core::sidebar_state::ProjectsState::default().save(&dirs);
        temp
    })
}

fn host_dirs(temp: &tempfile::TempDir) -> omp_core::host::AppDirs {
    omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    )
}

/// 每个测试开头重置共享宿主的持久化状态：会话文件、桌面会话白名单、AGENTS.md、
/// 设置与项目表，避免前一个测试的写入污染下一个测试。
fn fresh_host() -> &'static tempfile::TempDir {
    let temp = host();
    let dirs = host_dirs(temp);
    if let Ok(omp) = dirs.omp_dir() {
        let _ = std::fs::remove_dir_all(omp.join("sessions"));
        let _ = std::fs::remove_dir_all(omp.join(".ompdesktop"));
        let _ = std::fs::remove_file(omp.join("AGENTS.md"));
    }
    let _ = desktop_gpui::settings::store::save(
        &dirs,
        &desktop_gpui::settings::store::SettingsValues::default(),
    );
    let _ = omp_core::sidebar_state::ProjectsState::default().save(&dirs);
    temp
}

fn render(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update(|app| my_gpui_kit::init(app));
    cx.run_until_parked();
    // v0.13 Root 插件（WindowState/Overlay）经 defer 观察：多渲染一帧让插件与视图同步。
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

fn dismiss_startup_dialogs(cx: &mut TestAppContext, window: AnyWindowHandle) {
    // v0.13 启动对话框可能异步出现、关闭带 167ms 退出动画：多轮点击 + 推进时钟，
    // 直到没有残留对话框，避免其遮罩拦截后续点击。
    for _ in 0..3 {
        let clicked = cx
            .update_window(window, |_, window, cx| {
                let mut clicked = false;
                for id in [
                    "dialog-cancel-omp-install-guide",
                    "dialog-cancel-telemetry-consent",
                    "dialog-cancel-abnormal-sessions",
                ] {
                    if window.try_find(id).is_some() {
                        window.click(id, cx);
                        clicked = true;
                    }
                }
                clicked
            })
            .unwrap();
        render(cx, window);
        if !clicked {
            break;
        }
        cx.executor().advance_clock(std::time::Duration::from_millis(200));
        render(cx, window);
    }
}

fn open_window(
    cx: &mut TestAppContext,
    status: StatusSnapshot,
    geometry: my_gpui_shell::WindowGeometryStore,
) -> AnyWindowHandle {
    host();
    cx.update(|app| my_gpui_kit::init(app));
    let window: AnyWindowHandle = cx
        .open_window(size(px(1280.0), px(800.0)), |window, cx| {
            // v0.13 组件读取 gpui_component 的 WindowState：窗口根必须包 Root（与生产 open_window 一致）。
            let app = cx.new(|cx| OmpDesktopApp::new(window, cx, status));
            my_gpui_kit::component::Root::new(app, window, cx)
        })
        .into();
    render(cx, window);
    dismiss_startup_dialogs(cx, window);
    window
}

#[my_gpui_kit::test]
fn home_window_renders_sidebar_and_welcome_with_real_project(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let mut state = omp_core::sidebar_state::ProjectsState::default();
    state.projects.insert(
        "F:/demo".into(),
        omp_core::sidebar_state::ProjectMeta {
            path: "F:/demo".into(),
            name: Some("GPUI 验证项目".into()),
            ..Default::default()
        },
    );
    state.save(&dirs).unwrap();
    let geometry = my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows.json"));
    let window = open_window(
        cx,
        status(Some("omp.exe"), "1.2.3-test", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        let elements = window.elements();
        assert!(elements.len() > 10, "主页必须渲染真实控件");
        assert!(window.try_find("sidebar-new").is_some());
        assert!(window.try_find("sidebar-filters").is_some());
        assert!(window.try_find("welcome-composer").is_some());
        assert!(window.try_find("welcome-greeting").is_some());
        assert!(window.try_find("welcome-prompt-manage").is_some());
        assert!(window.try_find("footer-usage").is_some());
        assert!(window.try_find("live-sessions-trigger").is_some());
        assert!(window.try_find("topbar-terminal").is_some());
        assert!(window.try_find("sidebar-resizer").is_some());
        let sidebar = window.find("sidebar-shell").bounds();
        assert_eq!(sidebar.size.width, px(260.0));
        let greeting = window.find("welcome-greeting").bounds();
        let prompts = window.find("welcome-quick-prompts").bounds();
        let composer = window.find("welcome-composer").bounds();
        assert!(greeting.origin.y < prompts.origin.y);
        assert!(prompts.origin.y < composer.origin.y);
        assert_eq!(prompts.origin.x, composer.origin.x);
        assert_eq!(prompts.size.width, px(680.0));
        let input = window.find("welcome-input").bounds();
        assert!(input.size.height >= px(110.0));
        let send = window.find("welcome-send").bounds();
        assert_eq!(send.size.height, px(26.0));
        let running = window.find("live-sessions-trigger").bounds();
        assert_eq!(running.size.height, px(26.0));
        let terminal = window.find("topbar-terminal").bounds();
        assert_eq!(terminal.size.height, px(32.0));
        assert_eq!(
            window.find("welcome-prompt-manage").bounds().size.height,
            px(26.0)
        );
        let frame = window.find("workbench-content-frame").bounds();
        // Tauri 排版：欢迎态内容框铺满主区（会话态才收窄到 70%、最小 960）。
        let main = (window.viewport_size().width - sidebar.size.width).as_f32();
        let expected_width = px(main);
        assert_eq!(frame.size.width, expected_width);
        assert_eq!(
            frame.origin.x,
            sidebar.origin.x + sidebar.size.width
        );
        assert!(frame.origin.x >= sidebar.origin.x + sidebar.size.width);
        assert!(frame.origin.x + frame.size.width <= window.viewport_size().width);
        let min = window.find("main-window-min").bounds();
        let max = window.find("main-window-max").bounds();
        let close = window.find("main-window-close").bounds();
        assert_eq!((min.size.width, min.size.height), (px(46.0), px(44.0)));
        assert_eq!((max.size.width, max.size.height), (px(46.0), px(44.0)));
        assert_eq!((close.size.width, close.size.height), (px(46.0), px(44.0)));
        assert!(min.origin.x < max.origin.x && max.origin.x < close.origin.x);
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn footer_perf_readings_fit_default_sidebar_width(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let geometry = my_gpui_shell::WindowGeometryStore::new(temp.path().join("footer-perf.json"));
    let window = open_window(
        cx,
        status(Some("omp.exe"), "1.2.3-test", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        let sidebar = window.find("sidebar-shell").bounds();
        let right = sidebar.origin.x + sidebar.size.width;
        for id in [
            "footer-release",
            "footer-usage",
            "footer-remote",
            "sidebar-feedback",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.origin.x + bounds.size.width <= right,
                "{id} 溢出侧栏右缘"
            );
        }
        let perf = window.find("footer-perf").bounds();
        assert!(perf.origin.x + perf.size.width <= right);
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn window_controls_do_not_cover_the_titlebar_drag_area(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-controls.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        let min = window.find("main-window-min").bounds();
        let max = window.find("main-window-max").bounds();
        let close = window.find("main-window-close").bounds();
        assert!(min.origin.x + min.size.width <= max.origin.x);
        assert!(max.origin.x + max.size.width <= close.origin.x);
        assert!(close.origin.x + close.size.width <= window.viewport_size().width);
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn missing_omp_diagnostics_open_from_the_footer(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    omp_core::sidebar_state::ProjectsState::default()
        .save(&dirs)
        .unwrap();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-diagnostics.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| window.click("footer-about", cx))
        .unwrap();
    render(cx, window);
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(
            window.try_find("about-dialog").is_some(),
            "版本按钮必须打开关于对话框"
        );
        assert!(window
            .elements()
            .iter()
            .all(|element| element.bounds().size.width >= px(0.0)));
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn settings_state_renders_navigation_and_fields(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let status = status(None, "未找到 omp 可执行文件", "test-data", "test-logs");
    cx.update(|app| my_gpui_kit::init(app));
    let window: AnyWindowHandle = cx
        .open_window(size(px(1100.0), px(760.0)), |window, cx| {
            let settings =
                cx.new(|_| desktop_gpui::settings::state::SettingsState::new(dirs, status));
            Root::new(settings, window, cx)
        })
        .into();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        let labels: Vec<_> = window
            .elements()
            .into_iter()
            .map(|element| format!("{:?}", element.label()))
            .collect();
        assert!(
            window.try_find("settings-domain-general").is_some(),
            "设置导航未渲染：{labels:?}"
        );
        assert!(window.try_find("setting-appearance.theme.mode").is_some());
        assert!(window
            .try_find("setting-control-appearance.theme.mode")
            .is_some());
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn settings_controls_have_width_and_extension_rows_stay_inside_panel(
    cx: &mut TestAppContext,
) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    assert!(omp_core::app_state::initialize(&dirs));
    desktop_gpui::settings::store::save(
        &dirs,
        &desktop_gpui::settings::store::SettingsValues::default(),
    )
    .unwrap();
    let omp_dir = dirs.omp_dir().unwrap();
    std::fs::create_dir_all(&omp_dir).unwrap();
    std::fs::write(
        omp_dir.join("mcp.json"),
        r#"{
            "mcpServers": {
                "chrome-devtools": {
                    "type": "stdio",
                    "command": "chrome-devtools-mcp",
                    "args": [
                        "--executable-path",
                        "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe"
                    ]
                }
            }
        }"#,
    )
    .unwrap();
    cx.update(|app| my_gpui_kit::init(app));
    cx.update(|cx| {
        desktop_gpui::settings::view::apply_kit(
            &desktop_gpui::settings::store::SettingsValues::default(),
            cx,
        )
    });
    let settings = cx.update(|cx| {
        cx.new(|_| {
            desktop_gpui::settings::state::SettingsState::new(
                dirs.clone(),
                status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
            )
        })
    });
    let window: AnyWindowHandle = cx
        .open_window(size(px(720.0), px(760.0)), |window, cx| {
            Root::new(settings.clone(), window, cx)
        })
        .into();
    render(cx, window);
    settings.update(cx, |settings, cx| {
        settings.domain = "appearance".into();
        settings.page = "appearance.window".into();
        cx.notify();
    });
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        let control = window.find("setting-control-appearance.window.backgroundUrl");
        assert!(
            control.bounds().size.width >= px(200.0),
            "背景图字段控件区宽度塌陷：{:?}",
            control.bounds()
        );
        let slider = window.find("setting-control-appearance.window.backgroundIntensity");
        assert!(
            slider.bounds().size.width >= px(200.0),
            "滑杆字段控件区宽度塌陷：{:?}",
            slider.bounds()
        );
        window.click("setting-input-background-url", cx);
        window.input("https://example.com/bg.png", cx);
    })
    .unwrap();
    render(cx, window);
    let saved = desktop_gpui::settings::store::load(&dirs).unwrap();
    assert_eq!(saved.background_url, "https://example.com/bg.png");

    // 本地图片模式：不再显示 URL 输入框，改为文件选择按钮。
    settings.update(cx, |settings, cx| {
        settings.values.background_mode = "image".into();
        cx.notify();
    });
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        let pick = window.find("setting-background-url-pick");
        assert!(pick.bounds().size.width > px(0.0), "本地图片模式缺少选择按钮");
    })
    .unwrap();

    settings.update(cx, |settings, cx| {
        settings.domain = "extensions".into();
        settings.page = "extensions.mcp".into();
        cx.notify();
    });
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        let panel = window.find("settings-mcp-panel");
        let delete = window.find("mcp-delete-chrome-devtools");
        let panel_right = panel.bounds().origin.x + panel.bounds().size.width;
        let delete_right = delete.bounds().origin.x + delete.bounds().size.width;
        assert!(
            delete_right <= panel_right + px(1.0),
            "MCP 行操作按钮溢出面板：button_right={delete_right:?}, panel_right={panel_right:?}"
        );
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn global_shortcuts_work_without_focus_and_palette_closes_with_escape(
    cx: &mut TestAppContext,
) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-shortcuts.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.simulate_keystrokes(window, "ctrl-k");
    cx.run_until_parked();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("command-palette").is_some(), "无焦点时 Ctrl+K 应打开命令面板");
    })
    .unwrap();
    cx.simulate_keystrokes(window, "escape");
    cx.run_until_parked();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("command-palette").is_none(), "Esc 应关闭命令面板");
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn settings_center_opens_and_search_jumps_to_proxy_port(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-settings.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| window.click("sidebar-settings", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("settings-page").is_some());
        assert!(window.try_find("sidebar-panel").is_none());
        let page = window.find("settings-page").bounds();
        let viewport = window.viewport_size();
        assert_eq!(page.origin.x, px(0.0));
        assert_eq!(page.origin.y, px(0.0));
        assert_eq!(page.size.width, viewport.width);
        assert_eq!(page.size.height, viewport.height);
        assert!(window.try_find("settings-domain-general").is_some());
        assert!(window.try_find("setting-appearance.theme.mode").is_some());
        assert!(window
            .try_find("setting-control-appearance.theme.mode")
            .is_some());
        assert!(window.try_find("settings-search-input").is_some());
        window.click("settings-search-input", cx);
        window.input("代理端口", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window
            .try_find("settings-result-general.network.port")
            .is_some());
        window.click("settings-result-general.network.port", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("settings-page").is_some());
        assert!(window.try_find("setting-general.network.port").is_some());
        assert!(window.try_find("setting-proxy-save").is_some());
        window.click("setting-proxy-test", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("setting-proxy-test-status").is_some());
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.click("settings-page-close", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("settings-page").is_none());
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn settings_body_scrolls_without_moving_page_header(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-settings-scroll.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| window.click("sidebar-settings", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| window.click("settings-domain-model", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-page-model.reliability", cx)
    })
    .unwrap();
    render(cx, window);
    let (header_y, field_y) = cx
        .update_window(window, |_, window, _| {
            (
                window.find("settings-breadcrumb").bounds().origin.y,
                window
                    .find("setting-model.reliability.retryEnabled")
                    .bounds()
                    .origin
                    .y,
            )
        })
        .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.scroll(
            "setting-model.reliability.retryEnabled",
            my_gpui_kit::ScrollDelta::Pixels(my_gpui_kit::point(px(0.0), px(-240.0))),
            cx,
        );
    })
    .unwrap();
    for _ in 0..30 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    cx.update_window(window, |_, window, _| {
        let header_after = window.find("settings-breadcrumb").bounds().origin.y;
        let field_after = window
            .find("setting-model.reliability.retryEnabled")
            .bounds()
            .origin
            .y;
        assert_eq!(header_after, header_y, "页面头不应随正文滚动");
        assert!(
            field_after < field_y,
            "正文应已滚动：{field_y:?} -> {field_after:?}"
        );
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn welcome_manage_models_jumps_to_settings_providers_page(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-manage-models.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("welcome-model-menu-trigger", cx);
    })
    .unwrap();
    render(cx, window);
    // 菜单入场动画结束后内部项才可点击。
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    render(cx, window);
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("welcome-model-menu-manage").is_some());
        window.click("welcome-model-menu-manage", cx);
    })
    .unwrap();
    render(cx, window);
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("settings-page").is_some());
        assert!(window.try_find("settings-models-panel").is_some());
        assert!(window.try_find("dialog-models").is_none());
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn settings_page_fills_window_and_closes_with_button_and_escape(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    host();
    cx.update(|app| my_gpui_kit::init(app));
    let window: AnyWindowHandle = cx
        .open_window(size(px(1280.0), px(800.0)), |window, cx| {
            let app = cx.new(|cx| {
                OmpDesktopApp::new(
                    window,
                    cx,
                    status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
                )
            });
            Root::new(app, window, cx)
        })
        .into();
    render(cx, window);
    dismiss_startup_dialogs(cx, window);
    cx.update_window(window, |_, window, cx| window.click("sidebar-settings", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        let page = window.find("settings-page").bounds();
        let viewport = window.viewport_size();
        assert_eq!(page.origin.x, px(0.0));
        assert_eq!(page.origin.y, px(0.0));
        assert_eq!(page.size.width, viewport.width);
        assert_eq!(page.size.height, viewport.height);
        let back = window.find("settings-page-close").bounds();
        assert!(back.origin.x < px(224.0), "返回首页应位于左侧栏内");
        assert!(
            back.origin.y < window.find("settings-search-input").bounds().origin.y,
            "返回首页应排布在左侧栏顶部"
        );
        window.click("settings-page-close", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("settings-page").is_none());
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.click("sidebar-settings", cx))
    .unwrap();
    render(cx, window);
    cx.simulate_keystrokes(window, "escape");
    cx.run_until_parked();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("settings-page").is_none());
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn default_settings_render_and_persist(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    desktop_gpui::settings::store::save(
        &dirs,
        &desktop_gpui::settings::store::SettingsValues::default(),
    )
    .unwrap();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-defaults.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("sidebar-settings", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-domain-model", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-page-model.defaults", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("setting-model.defaults.chatMode").is_some());
        assert!(window
            .try_find("setting-model.defaults.smartPlan")
            .is_some());
        assert!(window.try_find("setting-model.defaults.fastMode").is_some());
        window.click("setting-smart-plan", cx);
        window.click("setting-fast-mode-feature", cx);
    })
    .unwrap();
    render(cx, window);
    let values = desktop_gpui::settings::store::load(&dirs).unwrap();
    assert_eq!(values.chat_mode, "edit");
    assert!(!values.smart_plan_enabled);
    assert!(values.fast_mode_feature_enabled);
}

#[my_gpui_kit::test]
fn desktop_session_setting_opens_from_search_and_persists(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let mut projects = omp_core::sidebar_state::ProjectsState::default();
    projects.project_order.push("F:/desktop-filter".into());
    projects
        .projects
        .insert("F:/desktop-filter".into(), Default::default());
    projects.only_desktop_sessions = true;
    projects.save(&dirs).unwrap();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-desktop-filter.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| window.click("sidebar-settings", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-search-input", cx);
        window.input("只显示桌面端会话", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window
            .try_find("settings-result-general.runtime.desktopOnly")
            .is_some());
        window.click("settings-result-general.runtime.desktopOnly", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window
            .try_find("setting-general.runtime.desktopOnly")
            .is_some());
        window.scroll(
            "setting-general.runtime.askTimeout",
            my_gpui_kit::ScrollDelta::Pixels(my_gpui_kit::point(px(0.0), px(-600.0))),
            cx,
        );
    })
    .unwrap();
    for _ in 0..30 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    cx.update_window(window, |_, window, cx| {
        window.click("setting-desktop-sessions-only", cx);
    })
    .unwrap();
    render(cx, window);
    let saved = omp_core::sidebar_state::ProjectsState::load(&dirs).unwrap();
    assert!(!saved.only_desktop_sessions);
    assert_eq!(saved.project_order, ["F:/desktop-filter"]);
    assert!(saved.projects.contains_key("F:/desktop-filter"));
}

fn show_settings_page(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    settings: &Entity<desktop_gpui::settings::state::SettingsState>,
    page: &str,
) {
    settings.update(cx, |settings, cx| {
        settings.domain = "model".into();
        settings.page = page.into();
        cx.notify();
    });
    render(cx, window);
}

#[my_gpui_kit::test]
fn remaining_settings_pages_render_and_persist(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    desktop_gpui::settings::store::save(
        &dirs,
        &desktop_gpui::settings::store::SettingsValues::default(),
    )
    .unwrap();
    let home = dirs.home_dir().unwrap().to_path_buf();
    let project = temp.path().join("project");
    std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(home.join(".omp/agent/AGENTS.md"), "测试上下文正文\n").unwrap();
    cx.update(|app| my_gpui_kit::init(app));
    cx.update(|cx| {
        desktop_gpui::settings::view::apply_kit(
            &desktop_gpui::settings::store::SettingsValues::default(),
            cx,
        )
    });
    let settings = cx.update(|cx| {
        cx.new(|_| {
            desktop_gpui::settings::state::SettingsState::new(
                dirs.clone(),
                status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
            )
        })
    });
    let window = cx
        .open_window(size(px(1280.0), px(1800.0)), |window, cx| {
            Root::new(settings.clone(), window, cx)
        })
        .into();
    render(cx, window);
    settings.update(cx, |settings, cx| {
        settings.domain = "model".into();
        settings.page = "model.reliability".into();
        cx.notify();
    });
    render(cx, window);

    show_settings_page(cx, window, &settings, "model.reliability");
    cx.update_window(window, |_, window, cx| {
        assert!(window
            .try_find("setting-model.reliability.retryEnabled")
            .is_some());
        assert!(window
            .try_find("setting-model.reliability.emptyTurn")
            .is_some());
        assert!(window
            .try_find("setting-model.reliability.fallbackEnabled")
            .is_some());
        let snapshot = window.find("setting-retryEnabled");
        assert_eq!(snapshot.checked(), Some(false), "初始开关状态错误");
    })
    .unwrap();
    render(cx, window);
    let (draft_enabled, snapshot) = cx
        .update_window(window, |_, window, cx| {
            (
                settings.read(cx).reliability_draft.retry_enabled,
                window.find("setting-retryEnabled"),
            )
        })
        .unwrap();
    assert!(!draft_enabled, "初始草稿状态错误：{snapshot:?}");
    settings.update(cx, |settings, cx| {
        settings.on_event(
            desktop_gpui::settings::state::SettingsEvent::ReliabilityToggle("retryEnabled", true),
            cx,
        );
        settings.on_event(
            desktop_gpui::settings::state::SettingsEvent::SaveReliability,
            cx,
        );
    });
    render(cx, window);
    let (saved_enabled, error, notice) = cx.update(|cx| {
        let values = desktop_gpui::settings::store::load(&dirs).unwrap();
        let settings = settings.read(cx);
        (
            values.reliability.retry_enabled,
            settings.error.clone(),
            settings.notice.clone(),
        )
    });
    assert!(
        saved_enabled,
        "保存后未开启重试：error={error:?}，notice={notice:?}"
    );

    show_settings_page(cx, window, &settings, "model.context");
    settings.update(cx, |settings, cx| {
        settings.set_workspace(project.to_string_lossy().into_owned(), cx)
    });
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("context-files-panel").is_some());
        assert!(window.try_find("context-kind-agents").is_some());
        assert!(window.try_find("context-save").is_some());
        assert!(window.try_find("setting-model.context.files").is_none());
    })
    .unwrap();

    show_settings_page(cx, window, &settings, "model.prompts");
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("prompts-panel").is_some());
        assert!(window.try_find("prompt-settings").is_some());
        assert!(window.try_find("prompt-add").is_some());
        assert!(window.try_find("setting-model.prompts.personas").is_none());
        window.click("prompt-add", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("prompt-save").is_some());
        window.click("prompt-settings-tabs-tab-1", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("persona-settings").is_some());
        assert!(window.try_find("persona-save").is_some());
        window.click("prompt-settings-tabs-tab-2", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("memory-settings").is_some());
        assert!(window.try_find("memory-save").is_some());
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn completion_notice_setting_opens_from_search_and_persists(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-done-notice.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| window.click("sidebar-settings", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-search-input", cx);
        window.input("完成提醒", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window
            .try_find("settings-result-general.notifications.done")
            .is_some());
        window.click("settings-result-general.notifications.done", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("setting-done-notice").is_some());
        window.click("setting-done-notice", cx);
    })
    .unwrap();
    render(cx, window);
    assert!(
        desktop_gpui::settings::store::load(&dirs)
            .unwrap()
            .done_notice_enabled
    );
}

#[my_gpui_kit::test]
fn usage_settings_toggle_and_hide_details_persist(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    desktop_gpui::settings::store::save(
        &dirs,
        &desktop_gpui::settings::store::SettingsValues::default(),
    )
    .unwrap();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-usage-settings.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| window.click("sidebar-settings", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-domain-appearance", cx)
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-page-appearance.layout", cx)
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("setting-usage-visible").is_some());
        assert!(window.try_find("setting-usage-hide-details").is_some());
        window.click("setting-usage-visible", cx);
        window.click("setting-usage-hide-details", cx);
    })
    .unwrap();
    render(cx, window);
    let values = desktop_gpui::settings::store::load(&dirs).unwrap();
    assert!(values.usage_visible);
    assert!(values.usage_hide_details);
    desktop_gpui::settings::store::save(
        &dirs,
        &desktop_gpui::settings::store::SettingsValues::default(),
    )
    .unwrap();
}

#[my_gpui_kit::test]
fn clicking_proxy_test_sets_state_and_polls_the_result(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let status = status(None, "未找到 omp 可执行文件", "test-data", "test-logs");
    cx.update(|app| my_gpui_kit::init(app));
    let entity_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
    let entity_build = entity_cell.clone();
    let window: AnyWindowHandle = cx
        .open_window(size(px(1100.0), px(760.0)), |window, cx| {
            let entity =
                cx.new(|_| desktop_gpui::settings::state::SettingsState::new(dirs, status));
            *entity_build.borrow_mut() = Some(entity.clone());
            Root::new(entity, window, cx)
        })
        .into();
    let entity = entity_cell.borrow().clone().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    entity.update(cx, |state, _| {
        state.proxy = omp_core::proxy::ProxySettings {
            enabled: true,
            scheme: "http".into(),
            host: "127.0.0.1".into(),
            port,
            ..Default::default()
        };
    });
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-domain-general", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("settings-page-general.network", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("setting-proxy-test", cx)
    })
    .unwrap();
    let testing = cx.update(|cx| entity.read(cx).testing_proxy);
    assert!(testing, "点击测试连接后必须立即进入测试态");
    cx.run_until_parked();
    entity.update(cx, |state, cx| state.poll_proxy(cx));
    let result = cx.update(|cx| {
        let state = entity.read(cx);
        (state.testing_proxy, state.proxy_test.clone())
    });
    assert!(!result.0, "结果返回后必须退出测试态");
    assert!(
        result
            .1
            .as_deref()
            .is_some_and(|message| message.contains("经代理请求失败")),
        "本地拒绝端口必须显示明确的代理失败原因"
    );
}

#[my_gpui_kit::test]
fn welcome_usage_toggle_opens_and_closes_the_sidebar_summary(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let mut state = omp_core::sidebar_state::ProjectsState::default();
    state.projects.insert(
        "F:/demo".into(),
        omp_core::sidebar_state::ProjectMeta {
            path: "F:/demo".into(),
            ..Default::default()
        },
    );
    state.project_order.push("F:/demo".into());
    state.save(&dirs).unwrap();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-home-actions.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("today-usage").is_none());
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.click("footer-usage", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("welcome-composer").is_some());
        assert!(window.try_find("today-usage").is_some());
        assert!(window.try_find("settings-page").is_none());
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.click("footer-usage", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("today-usage").is_none());
        assert!(window.try_find("welcome-composer").is_some());
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn new_session_returns_to_welcome_without_starting_a_process(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let mut state = omp_core::sidebar_state::ProjectsState::default();
    state.only_desktop_sessions = false;
    state.projects.insert(
        "F:/demo".into(),
        omp_core::sidebar_state::ProjectMeta {
            path: "F:/demo".into(),
            ..Default::default()
        },
    );
    state.project_order.push("F:/demo".into());
    state.save(&dirs).unwrap();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-home-new-session.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    let session_count_before = walk_jsonl(&dirs.omp_dir().unwrap().join("sessions"));
    cx.update_window(window, |_, window, cx| window.click("sidebar-new", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("welcome-composer").is_some());
        assert!(window.try_find("session-composer").is_none());
        assert!(window.try_find("welcome-input").is_some());
        assert!(window.try_find("live-sessions-trigger").is_some());
        assert!(window.try_find("topbar-terminal").is_some());
        assert!(window.try_find("dialog-history").is_none());
        assert!(window.try_find("dialog-terminal").is_none());
    })
    .unwrap();
    let session_count = walk_jsonl(&dirs.omp_dir().unwrap().join("sessions"));
    assert_eq!(
        session_count, session_count_before,
        "新建会话入口不得启动进程或创建会话文件"
    );
}

#[my_gpui_kit::test]
fn existing_history_does_not_replace_the_welcome_layout(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let mut state = omp_core::sidebar_state::ProjectsState::default();
    state.only_desktop_sessions = false;
    state.projects.insert(
        "F:/demo".into(),
        omp_core::sidebar_state::ProjectMeta {
            path: "F:/demo".into(),
            ..Default::default()
        },
    );
    state.project_order.push("F:/demo".into());
    state.save(&dirs).unwrap();
    let session_file = dirs
        .omp_dir()
        .unwrap()
        .join("sessions/--f--demo--/2026-12-21T00-00-00-000Z_history-layout.jsonl");
    std::fs::create_dir_all(session_file.parent().unwrap()).unwrap();
    std::fs::write(
        &session_file,
        "{\"type\":\"title\",\"title\":\"历史布局会话\"}\n{\"type\":\"session\",\"id\":\"history-layout\",\"timestamp\":\"2026-12-21T00:00:00Z\",\"cwd\":\"F:/demo\"}\n",
    )
    .unwrap();
    omp_core::desktop_sessions::mark(&dirs, &[session_file.to_string_lossy().into()]).unwrap();
    let geometry = my_gpui_shell::WindowGeometryStore::new(
        temp.path().join("windows-home-existing-history.json"),
    );
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("welcome-composer").is_some());
        assert!(window.try_find("session-composer").is_none());
        assert!(window.try_find("dialog-history").is_none());
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn welcome_layout_fits_narrow_main_area_and_opens_prompts(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let mut state = omp_core::sidebar_state::ProjectsState::default();
    state.projects.insert(
        "F:/demo".into(),
        omp_core::sidebar_state::ProjectMeta {
            path: "F:/demo".into(),
            ..Default::default()
        },
    );
    state.project_order.push("F:/demo".into());
    state.save(&dirs).unwrap();
    let _geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-home-narrow.json"));
    host();
    cx.update(|app| my_gpui_kit::init(app));
    let window = cx
        .open_window(size(px(760.0), px(800.0)), |window, cx| {
            OmpDesktopApp::new(
                window,
                cx,
                status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
            )
        })
        .into();
    render(cx, window);
    dismiss_startup_dialogs(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("sidebar-shell").is_none());
        let frame = window.find("workbench-content-frame").bounds();
        assert!(frame.origin.x >= px(0.0));
        assert!(frame.origin.x + frame.size.width <= window.viewport_size().width);
        let prompts = window.find("welcome-quick-prompts").bounds();
        let composer = window.find("welcome-composer").bounds();
        assert_eq!(prompts.origin.x, composer.origin.x);
        assert_eq!(prompts.size.width, composer.size.width);
        assert!(composer.origin.x + composer.size.width <= window.viewport_size().width);
        assert!(window.try_find("welcome-mode-menu-trigger").is_some());
        assert!(window.try_find("welcome-model-menu-trigger").is_some());
        assert!(window.try_find("welcome-send").is_some());
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.click("welcome-prompt-manage", cx)
    })
    .unwrap();
    render(cx, window);
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(
            window.try_find("sidebar-prompt-dialog").is_some(),
            "提示词管理点击后侧栏设置面板未打开；元素={:?}",
            window.elements().len()
        );
        assert!(
            window.try_find("settings-domain-model").is_some(),
            "设置页未切到模型域"
        );
        assert!(window.try_find("settings-search-input").is_some());
        assert!(
            window.try_find("prompt-settings").is_some(),
            "设置页未展示提示词页面"
        );
        assert!(
            window.try_find("prompts-panel").is_some(),
            "提示词面板未渲染"
        );
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn empty_project_plus_opens_creation_dialog(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    omp_core::app_state::write_data(
        &dirs,
        "projects",
        serde_json::to_value(omp_core::sidebar_state::ProjectsState::default()).unwrap(),
    )
    .unwrap();
    let sessions_dir = dirs.omp_dir().unwrap().join("sessions");
    if sessions_dir.exists() {
        std::fs::remove_dir_all(&sessions_dir).unwrap();
    }
    let geometry = my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-2.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.click("sidebar-new", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.elements().len() > 10, "主页必须渲染真实控件");
        assert!(
            window.try_find("sidebar-input-dialog").is_some(),
            "新建入口必须打开输入对话框"
        );
        assert!(window.try_find("welcome-composer").is_some());
        assert!(window.try_find("session-composer").is_none());
        assert!(window.try_find("dialog-terminal").is_none());
        assert!(window.try_find("dialog-history").is_none());
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn recycle_bin_filters_by_query_and_restores_sessions(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let sessions = dirs.omp_dir().unwrap().join("sessions");
    let alpha_file = sessions.join("--f--alpha--/2026-12-21T00-00-00-000Z_alpha-1.jsonl");
    let beta_file = sessions.join("--f--beta--/2026-12-21T00-00-01-000Z_beta-2.jsonl");
    for (file, title, id, cwd) in [
        (&alpha_file, "修复登录 Bug", "alpha-1", "F:/alpha"),
        (&beta_file, "写文档", "beta-2", "F:/beta"),
    ] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            file,
            format!(
                "{{\"type\":\"title\",\"title\":\"{title}\"}}\n{{\"type\":\"session\",\"id\":\"{id}\",\"timestamp\":\"2026-12-21T00:00:00Z\",\"cwd\":\"{cwd}\"}}\n"
            ),
        )
        .unwrap();
    }
    omp_core::desktop_sessions::mark(
        &dirs,
        &[
            alpha_file.to_string_lossy().into(),
            beta_file.to_string_lossy().into(),
        ],
    )
    .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let mut state = omp_core::sidebar_state::ProjectsState::default();
    for (path, name, archived_at) in [
        ("F:/alpha", "Alpha", None),
        ("F:/beta", "Beta", None),
        ("F:/gamma", "Gamma", Some(now)),
    ] {
        state.projects.insert(
            path.into(),
            omp_core::sidebar_state::ProjectMeta {
                path: path.into(),
                name: Some(name.into()),
                archived_at,
                ..Default::default()
            },
        );
    }
    state.archived_sessions = vec![
        omp_core::sidebar_state::ArchivedSession {
            id: "alpha-1".into(),
            title: "修复登录 Bug".into(),
            cwd: "F:/alpha".into(),
            file: alpha_file.to_string_lossy().into(),
            archived_at: now,
        },
        omp_core::sidebar_state::ArchivedSession {
            id: "beta-2".into(),
            title: "写文档".into(),
            cwd: "F:/beta".into(),
            file: beta_file.to_string_lossy().into(),
            archived_at: now,
        },
    ];
    state.save(&dirs).unwrap();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-recycle-bin.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    render(cx, window);
    cx.update_window(window, |_, window, cx| window.click("sidebar-recycle", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("sidebar-recycle-dialog").is_some());
        assert!(window.try_find("recycle-search-input").is_some());
        assert!(window.try_find("recycle-project-trigger").is_some());
        assert!(window.try_find("expire-archived").is_some());
        assert!(window.try_find("restore-alpha-1").is_some());
        assert!(window.try_find("restore-beta-2").is_some());
        assert!(window.try_find("restore-project-F:/gamma").is_some());
        let panel = window.find("recycle-panel").bounds();
        assert!(
            panel.size.width >= px(600.0) && panel.size.width <= px(720.0),
            "回收站面板宽度应适配 Lg 对话框：{panel:?}"
        );
        assert!(
            panel.size.height <= px(520.0),
            "回收站面板高度应受控，不能撑满窗口：{panel:?}"
        );
        window.click("recycle-search-input", cx);
        window.input("登录", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("restore-alpha-1").is_some());
        assert!(window.try_find("restore-beta-2").is_none());
        assert!(window.try_find("restore-project-F:/gamma").is_some());
        window.click("restore-alpha-1", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("restore-alpha-1").is_none());
    })
    .unwrap();
    let saved = omp_core::sidebar_state::ProjectsState::load(&dirs).unwrap();
    assert_eq!(
        saved
            .archived_sessions
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        vec!["beta-2"]
    );
    let _ = std::fs::remove_file(&alpha_file);
    let _ = std::fs::remove_file(&beta_file);
    let _ = omp_core::sidebar_state::ProjectsState::default().save(&dirs);
}

#[my_gpui_kit::test]
fn dialog_close_button_closes_flow_library(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let geometry = my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-flow.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    cx.update_window(window, |_, window, cx| window.click("sidebar-flows", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("workflow-panel-dialog").is_some());
        window.click("dialog-close-workflow-panel-dialog", cx);
    })
    .unwrap();
    cx.run_until_parked();
    render(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(
            window.try_find("workflow-panel-dialog").is_none(),
            "点击右上角 X 应关闭流程库弹窗"
        );
    })
    .unwrap();
}

#[my_gpui_kit::test]
fn workflow_graph_editor_connects_steps_and_compiles(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let geometry =
        my_gpui_shell::WindowGeometryStore::new(temp.path().join("windows-flow-graph.json"));
    let window = open_window(
        cx,
        status(None, "未找到 omp 可执行文件", "test-data", "test-logs"),
        geometry,
    );
    cx.update_window(window, |_, window, cx| window.click("sidebar-flows", cx))
        .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("workflow-panel-dialog").is_some());
        window.click("dialog-confirm-workflow-panel-dialog", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("flow-editor-dialog").is_some());
        assert!(window.try_find("flow-graph-canvas").is_some());
        assert!(window.try_find("flow-node-research").is_some());
        assert!(window.try_find("flow-inspector").is_some());
        window.click("flow-add-report", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("flow-node-step-1").is_some());
        window.click("flow-node-out-research", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("flow-connect-cancel").is_some());
        window.click("flow-node-step-1", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        let dep = window
            .try_find("flow-dep-step-1-research")
            .expect("连线后属性面板应出现依赖勾选框");
        assert_eq!(dep.checked(), Some(true), "画布连线应写入 dependsOn");
        window.click("flow-name-field", cx);
        window.input("gpui-dag-test-flow", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("flow-compile-preview", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("flow-compile-dialog").is_some());
        assert!(window.try_find("flow-compile-script").is_some());
        window.click("dialog-close-flow-compile-dialog", cx);
    })
    .unwrap();
    render(cx, window);
    cx.update_window(window, |_, window, cx| {
        window.click("dialog-confirm-flow-editor-dialog", cx);
    })
    .unwrap();
    render(cx, window);

    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    let dir = omp_core::flow_library::workflow_dir(
        &dirs,
        omp_core::flow_library::FlowScope::User,
        "",
    )
    .unwrap();
    let path = dir.join("gpui-dag-test-flow.json");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("保存后应写入流程文件"))
            .unwrap();
    let step = saved["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["id"] == "step-1")
        .expect("应保存新增步骤");
    assert_eq!(step["kind"], "report");
    assert_eq!(step["dependsOn"], serde_json::json!(["research"]));
    assert_eq!(saved["name"], "gpui-dag-test-flow");
    let _ = std::fs::remove_file(&path);
}

/// 侧问对话框：必须有可输入的多行输入框、附件入口、起草注入勾选与发送按钮。
///
/// 此前侧问只有一条只读输入 + 单行输入框，用户无法输入多行、无法插附件，
/// 也无法把回答整理回主会话（见 docs/gpui-feature-status.json 的 BtwPanel 登记）。
#[my_gpui_kit::test]
fn btw_dialog_renders_editable_composer_with_attach_and_inject_actions(
    cx: &mut TestAppContext,
) {
    use my_gpui_kit::test::TestWindowExt as _;
    use my_gpui_kit::{size, AnyWindowHandle, AppContext as _};

    let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let temp = fresh_host();
    let dirs = omp_core::host::AppDirs::new(
        "gpui-test",
        temp.path().join("data"),
        temp.path().join("config"),
        temp.path().join("local"),
        Some(temp.path().to_path_buf()),
    );
    desktop_gpui::install_runtime(dirs.clone());
    assert!(omp_core::app_state::initialize(&dirs));
    cx.update(|app| my_gpui_kit::init(app));
    let status = desktop_gpui::StatusSnapshot {
        app_version: "9.8.7-test",
        omp_version: "19.8.0-test".into(),
        omp_executable: Some("omp.exe".into()),
        install_state: desktop_gpui::InstallState::Ready,
        omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
        omp_recommended_version: None,
        omp_minimum_version: None,
        data_dir: dirs.data_dir().to_path_buf(),
        log_dir: dirs.log_dir().to_path_buf(),
        architecture: "x86_64".into(),
        runtime_arch: "x86_64".into(),
        runtime_error: None,
    };
    let workbench_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
    let workbench_build = workbench_cell.clone();
    let dirs_for_window = dirs.clone();
    let window: AnyWindowHandle = cx
        .open_window(size(px(1280.0), px(800.0)), |window, cx| {
            let wb = cx.new(|_| desktop_gpui::workbench::Workbench::new(dirs_for_window, status));
            *workbench_build.borrow_mut() = Some(wb.clone());
            my_gpui_kit::component::Root::new(wb, window, cx)
        })
        .into();
    let workbench = workbench_cell.borrow().clone().unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.activate_window();
        window.render_frame(cx);
    })
    .unwrap();
    // 打开侧问对话框。
    workbench.update(cx, |wb, cx| {
        wb.btw_open = true;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.activate_window();
        window.render_frame(cx);
        assert!(
            window.try_find("btw-dialog").is_some(),
            "侧问对话框应打开"
        );
        // 输入框：多行文本域容器。
        assert!(
            window.try_find("btw-input").is_some(),
            "侧问必须有可输入的输入框"
        );
        // 操作面：附件 / 起草注入 / 发送。
        assert!(
            window.try_find("btw-attach").is_some(),
            "侧问必须能添加附件（含图片，按路径交给 omp 读取）"
        );
        assert!(
            window.try_find("btw-inject-draft").is_some(),
            "侧问必须能勾选「起草可注入主会话的指令」"
        );
        assert!(
            window.try_find("btw-ask").is_some(),
            "侧问必须有发送按钮"
        );
    })
    .unwrap();
}


