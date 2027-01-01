use std::path::PathBuf;

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use my_gpui_shell::{TrayBridge, TrayError, TrayEvent, TrayIcon, TrayOptions, WindowGeometryStore};
use omp_core::host;

use crate::workbench::UiEvent;
use crate::APP_VERSION;

struct SidebarResize;
struct SidebarResizeGhost;

pub(crate) fn open_path(path: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("打开目录失败：{error}"))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

#[cfg(windows)]
fn open_with_vs_code(target: &str, goto_line: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    // 路径经环境变量传给 cmd 且只展开一次：引号保护 `&`/`^`/`()`，
    // 展开后的值不再被 cmd 二次解析，避免仓库里 `a&calc.exe` 这类文件名执行命令。
    // `/S /C "..."` 整体加引号，保留参数里的双引号（cmd /S 会剥去最外层一对引号）。
    let args = if goto_line {
        "/S /C \"code -g \"%OMP_VSCODE_TARGET%\"\""
    } else {
        "/S /C \"code \"%OMP_VSCODE_TARGET%\"\""
    };
    std::process::Command::new("cmd")
        .env("OMP_VSCODE_TARGET", target)
        .raw_arg(args)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("用 VS Code 打开失败：{error}"))
}

fn open_in_vs_code(cwd: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        open_with_vs_code(cwd, false)
    }
    #[cfg(not(windows))]
    {
        let _ = cwd;
        Ok(())
    }
}

/// 用 VS Code 打开单个文件（`code -g <path>` 直接定位到该文件）。
pub(crate) fn open_in_vs_code_path(path: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        open_with_vs_code(path, true)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

fn open_terminal(cwd: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("wt.exe")
            .args(["-d", cwd])
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("打开终端失败：{error}"))
    }
    #[cfg(not(windows))]
    {
        let _ = cwd;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatusSnapshot {
    pub app_version: &'static str,
    pub omp_version: String,
    pub omp_executable: Option<String>,
    pub install_state: InstallState,
    /// 当前 omp 版本相对内嵌推荐/最低版本的判定。
    pub omp_support: omp_core::omp_env::OmpVersionSupport,
    pub omp_recommended_version: Option<String>,
    pub omp_minimum_version: Option<String>,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub architecture: &'static str,
    pub runtime_arch: &'static str,
    pub runtime_error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallState {
    Ready,
    Missing,
    ProbeFailed,
}

impl StatusSnapshot {
    pub fn probe() -> Self {
        #[cfg(windows)]
        let executable = omp_core::omp_bin::ensure_omp_visible();
        #[cfg(not(windows))]
        let executable = None;
        Self::from_probe(
            APP_VERSION,
            omp_core::omp_env::version_probe_cached(),
            executable,
            host::host().dirs().data_dir().to_path_buf(),
            host::host().dirs().log_dir().to_path_buf(),
            std::env::consts::ARCH,
        )
    }

    /// 冷启动快路径：版本号先读落盘缓存（过期也用旧值展示，只有完全没有缓存才同步探测
    /// `omp --version`），窗口不必等这个 ~1s 的子进程；窗口起来后由后台 `probe()` 刷新并回填。
    pub fn probe_fast() -> Self {
        let t = std::time::Instant::now();
        #[cfg(windows)]
        let executable = omp_core::omp_bin::ensure_omp_visible();
        #[cfg(not(windows))]
        let executable = None;
        log::info!("启动计时：probe_fast ensure_omp_visible {}ms", t.elapsed().as_millis());
        let dirs = host::host().dirs().clone();
        let t = std::time::Instant::now();
        let probe = omp_core::omp_env::version_probe_cached_fast(&dirs);
        log::info!("启动计时：probe_fast version_probe_cached_fast {}ms", t.elapsed().as_millis());
        Self::from_probe(
            APP_VERSION,
            probe,
            executable,
            dirs.data_dir().to_path_buf(),
            dirs.log_dir().to_path_buf(),
            std::env::consts::ARCH,
        )
    }

    fn from_probe(
        app_version: &'static str,
        probe: String,
        executable: Option<String>,
        data_dir: PathBuf,
        log_dir: PathBuf,
        architecture: &'static str,
    ) -> Self {
        let (install_state, omp_version, runtime_error) = if executable.is_none() {
            (
                InstallState::Missing,
                "未找到 omp 可执行文件".to_string(),
                Some("omp 未安装或不在应用可见的 PATH / 已知安装目录中".to_string()),
            )
        } else if probe.trim().is_empty() || probe.starts_with("探测失败") {
            (
                InstallState::ProbeFailed,
                probe.clone(),
                Some(if probe.trim().is_empty() {
                    "omp --version 返回了空结果".to_string()
                } else {
                    probe.clone()
                }),
            )
        } else {
            (InstallState::Ready, probe, None)
        };
        let omp_support = if install_state == InstallState::Ready {
            omp_core::omp_env::classify_version(&omp_version)
        } else {
            omp_core::omp_env::OmpVersionSupport::Unknown
        };
        Self {
            app_version,
            omp_version,
            omp_executable: executable,
            install_state,
            omp_support,
            omp_recommended_version: omp_core::omp_env::recommended_version(),
            omp_minimum_version: omp_core::omp_env::minimum_version(),
            data_dir,
            log_dir,
            architecture: std::env::consts::OS,
            runtime_arch: architecture,
            runtime_error,
        }
    }

    pub fn health_text(&self) -> &'static str {
        match self.install_state {
            InstallState::Ready => "运行环境就绪",
            InstallState::Missing => "omp 未安装",
            InstallState::ProbeFailed => "omp 版本探测失败",
        }
    }

    /// 版本支持级别的人话描述（状态页与诊断抽屉共用）。
    pub fn support_text(&self) -> String {
        if self.install_state != InstallState::Ready {
            return "—".into();
        }
        match self.omp_support {
            omp_core::omp_env::OmpVersionSupport::Current => "受支持（不低于推荐版本）".into(),
            omp_core::omp_env::OmpVersionSupport::UpdateAvailable => format!(
                "可更新（推荐 {}）",
                self.omp_recommended_version.as_deref().unwrap_or("未知")
            ),
            omp_core::omp_env::OmpVersionSupport::TooOld => format!(
                "版本过旧（最低要求 {}）",
                self.omp_minimum_version.as_deref().unwrap_or("未知")
            ),
            omp_core::omp_env::OmpVersionSupport::Unknown => "无法判定".into(),
        }
    }
}

pub(crate) const SCHEDULE_TICK_INTERVAL: std::time::Duration =
    std::time::Duration::from_secs(30);

/// 空闲轮询间隔（原 1s）。
const FRAME_IDLE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
/// 会话流式输出时的轮询间隔：决定增量帧落界面的频率。
const FRAME_BUSY_INTERVAL: std::time::Duration = std::time::Duration::from_millis(80);

pub struct OmpDesktopApp {
    window: my_gpui_kit::AnyWindowHandle,
    pub status: StatusSnapshot,
    pub geometry: WindowGeometryStore,
    _appearance: Option<my_gpui_kit::Subscription>,
    _geometry_observer: Option<my_gpui_kit::Subscription>,
    _activation_observer: Option<my_gpui_kit::Subscription>,
    _tray: Option<TrayBridge>,
    workbench: Option<Entity<crate::workbench::Workbench>>,
    settings: Option<Entity<crate::settings::state::SettingsState>>,
    dialogs: Option<Entity<crate::dialogs::Dialogs>>,
    home_dialogs: Option<Entity<crate::home_dialogs::HomeDialogs>>,
    goal_dialog: Option<Entity<crate::goal_dialog::GoalDialog>>,
    model_preset_dialog: Option<Entity<crate::model_preset_dialog::ModelPresetDialog>>,
    jobs_dialog: Option<Entity<crate::jobs_panel::JobsDialog>>,
    git_dialog: Option<Entity<crate::git_dialog::GitDialog>>,
    app_control_dialog: Option<Entity<crate::app_control_dialog::AppControlDialog>>,
    _git_subscription: Option<Subscription>,
    pending_ai_branch: Option<String>,
    sidebar: Option<Entity<crate::sidebar_view::SidebarView>>,
    _ui_subscription: Option<Subscription>,
    _settings_subscription: Option<Subscription>,
    _settings_event_subscription: Option<Subscription>,
    _keystroke_subscription: Option<Subscription>,
    /// CapsLock 采样：最近一次按键时正在输入的文本框（用于渲染时推导提示条）。
    capslock_input: Option<crate::capslock_hint::FocusedInput>,
    quota_store: Entity<crate::quota_store::QuotaStore>,
    float_ball: Option<crate::float_ball::FloatBallHandle>,
    float_ball_opening: bool,
    frame_scheduled: bool,
    schedule_tick_scheduled: bool,
    control_loop_scheduled: bool,
    control: Option<crate::control::ControlRuntime>,
    sidebar_drawer: bool,
    sidebar_resize: Option<(f32, f32)>,
    pending_focus_search: bool,
    main_width: f32,
    settings_page_open: bool,
}

impl OmpDesktopApp {
    fn handle_global_keystroke(
        &mut self,
        event: &gpui::KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 托盘菜单等非主窗口不触发主界面快捷键。
        if window.window_handle() != self.window {
            return;
        }
        // CapsLock 检测与快捷键无关，单独处理（要在早退之前）。
        self.sync_capslock_hint(window, cx);
        let Some(workbench) = self.workbench.clone() else {
            return;
        };
        let ctrl = event.keystroke.modifiers.control;
        let alt = event.keystroke.modifiers.alt;
        let shift = event.keystroke.modifiers.shift;
        let key = event.keystroke.key.as_str();
        let composing = workbench
            .read(cx)
            .composer
            .as_ref()
            .is_some_and(|input| input.read(cx).is_composing());
        // 快捷键录制：设置页等待下一次按键时，Esc 取消，其余组合写入绑定并消费事件。
        if let Some(settings) = self.settings.clone() {
            if let Some(recording_key) = settings.read(cx).shortcut_recording.clone() {
                if key == "escape" {
                    settings.update(cx, |state, cx| state.cancel_shortcut_recording(cx));
                } else if let Some(chord) =
                    crate::shortcut_keys::format_chord(ctrl, alt, shift, key)
                {
                    settings.update(cx, |state, cx| {
                        state.finish_shortcut_recording(&recording_key, chord, cx)
                    });
                }
                return;
            }
        }
        let shortcuts = self
            .settings
            .as_ref()
            .map(|settings| settings.read(cx).values.shortcuts.clone())
            .unwrap_or_default();
        if workbench.read(cx).palette_open {
            if crate::workbench::palette_close_shortcut(
                &shortcuts, ctrl, alt, shift, key, composing,
            ) {
                workbench.update(cx, |wb, cx| wb.close_command_palette(window, cx));
            }
            return;
        }
        // 快捷键来自设置（可录制）；作用域按鼠标最后落点分流（应用 / 终端 / 会话）。
        use crate::shortcut_keys::{shortcut_action, ShortcutAction};
        match shortcut_action(&shortcuts, ctrl, alt, shift, key, composing) {
            Some(ShortcutAction::FontIncrease) => {
                let target = workbench.read(cx).resolve_font_size_target();
                workbench.update(cx, |wb, cx| {
                    wb.adjust_font_size(
                        target,
                        crate::font_size::FONT_SIZE_STEP_PX,
                        false,
                        cx,
                    )
                });
                return;
            }
            Some(ShortcutAction::FontDecrease) => {
                let target = workbench.read(cx).resolve_font_size_target();
                workbench.update(cx, |wb, cx| {
                    wb.adjust_font_size(
                        target,
                        -crate::font_size::FONT_SIZE_STEP_PX,
                        false,
                        cx,
                    )
                });
                return;
            }
            Some(ShortcutAction::FontReset) => {
                let target = workbench.read(cx).resolve_font_size_target();
                workbench.update(cx, |wb, cx| wb.adjust_font_size(target, 0.0, true, cx));
                return;
            }
            _ => {}
        }
        if let Some(event) = crate::workbench::workbench_shortcut_event(
            &shortcuts, ctrl, alt, shift, key, composing,
        ) {
            workbench.update(cx, |_, cx| cx.emit(event));
        }
    }

    pub fn new(window: &mut Window, cx: &mut App, status: StatusSnapshot) -> Self {
        let geometry = WindowGeometryStore::new(host::host().dirs().data_file("gpui-windows.json"));
        Self::new_with_geometry(window, cx, status, geometry)
    }

    pub fn new_with_geometry(
        window: &mut Window,
        cx: &mut App,
        status: StatusSnapshot,
        geometry: WindowGeometryStore,
    ) -> Self {
        let appearance = my_gpui_kit::track_window_appearance(window, cx);
        let geometry_observer = None;
        let dirs = host::host().dirs().clone();
        let t = std::time::Instant::now();
        let settings = cx.new(|_| crate::settings::state::SettingsState::new(dirs.clone(), status.clone()));
        log::info!("启动计时：SettingsState::new {}ms", t.elapsed().as_millis());
        if !cfg!(test) {
            omp_core::autostart::bootstrap(crate::APP_TITLE);
        }
        let quota_store = cx.new(|_| crate::quota_store::QuotaStore::new(dirs.clone()));
        let values = settings.read(cx).values.clone();
        let t = std::time::Instant::now();
        crate::settings::view::apply_kit(&values, cx);
        log::info!("启动计时：apply_kit {}ms", t.elapsed().as_millis());
        Self {
            window: window.window_handle(),
            status,
            geometry,
            _appearance: Some(appearance),
            _geometry_observer: geometry_observer,
            _activation_observer: None,
            _tray: None,
            workbench: None,
            settings: Some(settings),
            dialogs: None,
            home_dialogs: None,
            goal_dialog: None,
            model_preset_dialog: None,
            jobs_dialog: None,
            git_dialog: None,
            app_control_dialog: None,
            _git_subscription: None,
            pending_ai_branch: None,
            sidebar: None,
            _ui_subscription: None,
            _settings_subscription: None,
            _settings_event_subscription: None,
            _keystroke_subscription: None,
            capslock_input: None,
            quota_store,
            float_ball: None,
            float_ball_opening: false,
            frame_scheduled: false,
            schedule_tick_scheduled: false,
            control_loop_scheduled: false,
            control: {
                let t = std::time::Instant::now();
                let control = crate::control::ControlRuntime::start(dirs.clone())
                    .map_err(|error| log::warn!("启动应用控制服务失败：{error}"))
                    .ok();
                log::info!("启动计时：ControlRuntime::start {}ms", t.elapsed().as_millis());
                control
            },
            sidebar_drawer: false,
            sidebar_resize: None,
            pending_focus_search: false,
            main_width: 1020.0,
            settings_page_open: false,
        }
    }

    pub fn observe_geometry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._geometry_observer = Some(cx.observe_window_bounds(window, |app, window, _| {
            let _ = app.geometry.persist_window("main", window);
        }));
        self._activation_observer = Some(cx.observe_window_activation(window, |app, window, cx| {
            if !window.is_window_active() {
                return;
            }
            if let Some(workbench) = &app.workbench {
                workbench.update(cx, |wb, cx| wb.refresh_shared_preferences(cx));
            }
            if let Some(settings) = &app.settings {
                if !settings.read(cx).has_unsaved_changes() {
                    settings.update(cx, |state, cx| state.reload_from_disk(cx));
                }
            }
        }));
    }

    /// 后台版本探测完成后回填状态；快照没变化就什么都不做，避免无谓重绘。
    pub fn apply_status(&mut self, status: StatusSnapshot, cx: &mut Context<Self>) {
        if self.status == status {
            return;
        }
        self.status = status.clone();
        if let Some(settings) = &self.settings {
            settings.update(cx, |settings, cx| {
                settings.status = status.clone();
                cx.notify();
            });
        }
        if let Some(workbench) = &self.workbench {
            workbench.update(cx, |workbench, cx| {
                workbench.status = status.clone();
                workbench.maybe_prewarm_new_session(cx);
                cx.notify();
            });
        }
        if let Some(home_dialogs) = &self.home_dialogs {
            home_dialogs.update(cx, |dialogs, cx| dialogs.set_status(status.clone(), cx));
        }
        cx.notify();
    }

    /// 按设置 `appearance.floating.ball` 打开或关闭桌面悬浮球窗口。
    pub fn sync_float_ball(&mut self, cx: &mut Context<Self>) {
        let want = self
            .settings
            .as_ref()
            .is_some_and(|settings| settings.read(cx).values.floating_ball);
        if !want {
            if let Some(handle) = self.float_ball.take() {
                handle.close(cx);
            }
            self.quota_store.update(cx, |store, _| store.stop());
            return;
        }
        if self.float_ball.is_some() || self.float_ball_opening {
            return;
        }
        let Some(settings) = self.settings.clone() else {
            return;
        };
        self.float_ball_opening = true;
        let quota_store = self.quota_store.clone();
        quota_store.update(cx, |store, cx| store.start(cx));
        let geometry = self.geometry.clone();
        let main = self.window;
        let workbench = self.workbench.as_ref().map(|wb| wb.downgrade());
        let weak = cx.weak_entity();
        cx.spawn(async move |_this, cx| {
            let task = cx.update(|cx| {
                crate::float_ball::open_float_ball(
                    cx,
                    main,
                    geometry,
                    settings,
                    workbench,
                    quota_store,
                )
            });
            let result = task.await;
            let _ = weak.update(cx, |app, cx| {
                app.float_ball_opening = false;
                match result {
                    Ok(handle) => {
                        let still_wanted = app
                            .settings
                            .as_ref()
                            .is_some_and(|settings| settings.read(cx).values.floating_ball);
                        if still_wanted {
                            app.float_ball = Some(handle);
                        } else {
                            handle.close(cx);
                        }
                    }
                    Err(error) => log::error!("{error}"),
                }
            });
        })
        .detach();
    }

    pub fn install_tray(&mut self, main: my_gpui_kit::AnyWindowHandle, cx: &mut App) {
        self._tray = match TrayBridge::new(
            cx,
            TrayOptions {
                tooltip: format!("{} {}", crate::APP_TITLE, APP_VERSION),
                icon: Some(tray_icon()),
                menu: Vec::new(),
            },
            move |event, cx| match event {
                TrayEvent::LeftClick(_anchor) => {
                    // 对齐 Tauri 版：左键点击托盘图标恢复并置前主窗口。
                    crate::window_host::show_main_window(main, cx);
                }
                TrayEvent::RightClick(anchor) => {
                    open_tray_menu(cx, main, anchor);
                }
                _ => {}
            },
        ) {
            Ok(bridge) => Some(bridge),
            Err(TrayError::Unsupported) => {
                log::info!("tray is not supported on this platform");
                None
            }
            Err(error) => {
                log::error!("failed to create tray: {error:?}");
                None
            }
        };
    }
}

fn tray_icon() -> TrayIcon {
    // 托盘图标复用打包进二进制的 32x32 应用图标（与 exe 图标同源）。
    // shortcut: my-gpui-shell v0.12.0 的 create_icon 会翻转行序，这里先翻转抵消，升级修复后删除。
    let decoded = image::load_from_memory(include_bytes!("../icons/32x32.png"))
        .expect("托盘图标解码失败")
        .to_rgba8();
    let (width, height) = decoded.dimensions();
    let mut rgba = decoded.into_raw();
    let stride = width as usize * 4;
    for y in 0..height as usize / 2 {
        let (top, bottom) = (y * stride, (height as usize - 1 - y) * stride);
        for i in 0..stride {
            rgba.swap(top + i, bottom + i);
        }
    }
    TrayIcon::from_rgba(width, height, rgba)
}

fn open_tray_menu(
    cx: &mut App,
    main: my_gpui_kit::AnyWindowHandle,
    anchor: my_gpui_shell::TrayAnchor,
) {
    let bounds = my_gpui_shell::tray_panel_bounds(
        cx,
        anchor,
        my_gpui_kit::size(px(220.0), px(120.0)),
        px(8.0),
    );
    let task = my_gpui_shell::open_floating_window(
        my_gpui_shell::FloatingWindowOptions::new(bounds).focus(true),
        cx,
        move |_, cx| cx.new(|_| TrayMenuView::new(main)),
    );
    task.detach();
}

struct TrayMenuView {
    main: my_gpui_kit::AnyWindowHandle,
}

impl TrayMenuView {
    fn new(main: my_gpui_kit::AnyWindowHandle) -> Self {
        Self { main }
    }
}

impl Render for TrayMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = self.main;
        div()
            .size_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .bg(cx
                .global::<my_gpui_kit::KitConfig>()
                .theme
                .palette
                .bg_surface)
            .child(
                my_gpui_kit::MyButton::new("tray-show")
                    .label("显示主窗口")
                    .variant(my_gpui_kit::MyButtonVariant::Primary)
                    .on_click(move |_, cx| {
                        crate::window_host::show_main_window(main, cx);
                    }),
            )
            .child(
                my_gpui_kit::MyButton::new("tray-quit")
                    .label(format!("退出 {}", crate::APP_TITLE))
                    .variant(my_gpui_kit::MyButtonVariant::Danger)
                    .on_click(|_, cx| {
                        host::quiesce_all();
                        cx.quit();
                    }),
            )
    }
}

impl Render for OmpDesktopApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.workbench.is_none() {
            let status = self.status.clone();
            let settings_for_workbench = self.settings.clone();
            let workbench: Entity<crate::workbench::Workbench> =
                window.use_keyed_state("omp-workbench", cx, move |_, cx| {
                    let mut workbench =
                        crate::workbench::Workbench::new(host::host().dirs().clone(), status);
                    // 侧栏宽度/终端坞高度的拖拽持久化都经 `Workbench.settings` 写回设置。
                    workbench.settings = settings_for_workbench;
                    workbench
                });
            let sidebar: Entity<crate::sidebar_view::SidebarView> =
                window.use_keyed_state("omp-sidebar", cx, |_, cx| {
                    crate::sidebar_view::SidebarView::new(
                        workbench.clone(),
                        self.settings
                            .as_ref()
                            .expect("settings initialized")
                            .clone(),
                        cx,
                    )
                });
            self.workbench = Some(workbench.clone());
            workbench.update(cx, |wb, cx| wb.maybe_prewarm_new_session(cx));
            self.sidebar = Some(sidebar);
            let dialogs = cx.new(|cx| {
                crate::dialogs::Dialogs::new(host::host().dirs().clone(), self.status.clone(), cx)
            });
            self.dialogs = Some(dialogs);
            let home_dialogs = cx.new(|cx| {
                crate::home_dialogs::HomeDialogs::new(
                    workbench.clone(),
                    self.status.clone(),
                    window,
                    cx,
                )
            });
            home_dialogs.update(cx, |dialogs, cx| dialogs.check_app_update(false, cx));
            home_dialogs.update(cx, |dialogs, cx| dialogs.maybe_auto_update_omp(cx));
            self.home_dialogs = Some(home_dialogs);
            let goal_dialog =
                cx.new(|cx| crate::goal_dialog::GoalDialog::new(workbench.clone(), window, cx));
            self.goal_dialog = Some(goal_dialog);
            let model_preset_dialog = cx.new(|cx| {
                crate::model_preset_dialog::ModelPresetDialog::new(workbench.clone(), window, cx)
            });
            self.model_preset_dialog = Some(model_preset_dialog);
            let jobs_dialog = cx.new(|_| crate::jobs_panel::JobsDialog::new(workbench.clone()));
            self.jobs_dialog = Some(jobs_dialog);
            let git_dialog =
                cx.new(|cx| crate::git_dialog::GitDialog::new(workbench.clone(), window, cx));
            let app_control_dialog = cx.new(|cx| {
                crate::app_control_dialog::AppControlDialog::new(
                    workbench.clone(),
                    self.settings
                        .as_ref()
                        .expect("settings initialized")
                        .clone(),
                    window,
                    cx,
                )
            });
            self.app_control_dialog = Some(app_control_dialog);
            let subscribed_git = git_dialog.clone();
            let subscription_entity = git_dialog.clone();
            self._git_subscription = Some(cx.subscribe(
                &subscribed_git,
                move |_: &mut Self,
                      _: Entity<crate::git_dialog::GitDialog>,
                      event: &crate::git_dialog::GitAction,
                      cx: &mut Context<Self>| {
                    let action = (*event).clone();
                    let entity = subscription_entity.clone();
                    cx.defer(move |cx| {
                        let _ = entity.update(cx, |dialog, cx| dialog.dispatch(action, cx));
                    });
                },
            ));
            self.git_dialog = Some(git_dialog);
            let settings = self
                .settings
                .as_ref()
                .expect("settings initialized")
                .clone();
            self._settings_subscription = Some(cx.observe(
                &settings,
                |app: &mut Self,
                 settings: Entity<crate::settings::state::SettingsState>,
                 cx: &mut Context<Self>| {
                    app.sync_float_ball(cx);
                    if let Some(workbench) = &app.workbench {
                        let values = settings.read(cx).values.clone();
                        workbench.update(cx, |wb, cx| wb.sync_panel_settings(&values, cx));
                    }
                    cx.notify();
                },
            ));
            self._settings_event_subscription = Some(cx.subscribe(
                &settings,
                |app: &mut OmpDesktopApp,
                 _: Entity<crate::settings::state::SettingsState>,
                 event: &crate::settings::state::SettingsEvent,
                 cx: &mut Context<OmpDesktopApp>| {
                    if matches!(event, crate::settings::state::SettingsEvent::Back) {
                        app.settings_page_open = false;
                        cx.notify();
                        return;
                    }
                    if matches!(
                        event,
                        crate::settings::state::SettingsEvent::ModelsChanged
                    ) {
                        if let Some(workbench) = &app.workbench {
                            workbench.update(cx, |wb, cx| wb.reload_model_providers(cx));
                        }
                        return;
                    }
                    if let crate::settings::state::SettingsEvent::RpcRequest {
                        command,
                        params,
                        tag,
                    } = event
                    {
                        if let Some(workbench) = &app.workbench {
                            let task_id = workbench.read(cx).active_id.clone().unwrap_or_default();
                            workbench.update(cx, |wb, _| {
                                wb.actor.send(crate::session_actor::Command::Rpc {
                                    task_id,
                                    command: command.clone(),
                                    params: params.clone(),
                                    tag: tag.clone(),
                                });
                            });
                        }
                    }
                },
            ));
            let weak = cx.weak_entity();
            let window_handle = self.window;
            self._ui_subscription = Some(cx.subscribe(
                &workbench.clone(),
                move |_: &mut OmpDesktopApp,
                      _: Entity<crate::workbench::Workbench>,
                      event: &crate::workbench::UiEvent,
                      cx: &mut Context<OmpDesktopApp>| {
                    let event = event.clone();
                    let weak = weak.clone();
                    let handle = window_handle;
                    cx.defer(move |cx| {
                        let Some(entity) = weak.upgrade() else {
                            return;
                        };
                        let _ = handle.update(cx, |_, window, cx| {
                            entity.update(cx, |app, cx| app.on_ui_event(event, window, cx));
                        });
                    });
                },
            ));
        }
        // 设置里开着「显示悬浮球」时，首次渲染后补开悬浮球窗口（幂等）。
        self.sync_float_ball(cx);
        if self._keystroke_subscription.is_none() {
            self._keystroke_subscription = Some(cx.observe_keystrokes(
                |app, event, window, cx| app.handle_global_keystroke(event, window, cx),
            ));
        }
        if !self.frame_scheduled {
            self.frame_scheduled = true;
            self.schedule_frame(window.window_handle(), cx);
        }
        if !self.schedule_tick_scheduled {
            self.schedule_tick_scheduled = true;
            self.schedule_tick_loop(window.window_handle(), cx);
        }
        if !self.control_loop_scheduled && self.control.is_some() {
            self.control_loop_scheduled = true;
            self.schedule_control_loop(window.window_handle(), cx);
        }
        if self.pending_focus_search {
            self.pending_focus_search = false;
            if let Some(search) = self
                .sidebar
                .as_ref()
                .and_then(|sidebar| sidebar.read(cx).search_input.clone())
            {
                window.focus(&search.read(cx).focus_handle(cx), cx);
            }
        }
        if let Some(branch) = self.pending_ai_branch.take() {
            let weak = self
                .workbench
                .as_ref()
                .expect("workbench initialized")
                .downgrade();
            my_gpui_kit::prompt_dialog(
                window,
                cx,
                my_gpui_kit::PromptDialogOptions {
                    title: "确认 AI 分支名".into(),
                    message: "可编辑后确认".into(),
                    default_value: branch,
                    confirm_button_text: None,
                    cancel_button_text: None,
                },
                move |value, _, cx| {
                    let Some(wb) = weak.upgrade() else {
                        return;
                    };
                    let branch = value.trim().to_string();
                    let result = wb.read(cx).validate_new_branch(&branch);
                    match result {
                        Ok(()) => wb.update(cx, |wb, cx| {
                            wb.select_new_branch(branch);
                            // 确认后直接发起问题：submit_message 按 New 模式建分支 worktree 并发送问题。
                            wb.send(cx);
                            cx.notify();
                        }),
                        Err(error) => my_gpui_kit::services::toast_error(cx, error),
                    }
                },
            );
        }
        self.sidebar_drawer = window.viewport_size().width.as_f32() < 820.0;
        let workbench = self
            .workbench
            .as_ref()
            .expect("workbench initialized")
            .clone();
        let sidebar = self.sidebar.as_ref().expect("sidebar initialized").clone();
        let settings = self
            .settings
            .as_ref()
            .expect("settings initialized")
            .clone();
        let sidebar_width = settings.read(cx).values.sidebar_width.clamp(220.0, 420.0);
        // 桌面宽度下收起侧栏 = 真的折叠（宽度归零），窄窗仍走抽屉。
        let sidebar_collapsed = !self.sidebar_drawer && settings.read(cx).values.sidebar_collapsed;
        let visible_sidebar = if sidebar_collapsed {
            0.0
        } else {
            sidebar_width
        };
        self.main_width = if self.sidebar_drawer {
            window.viewport_size().width.as_f32()
        } else {
            (window.viewport_size().width.as_f32() - visible_sidebar).max(0.0)
        };
        workbench.update(cx, |workbench, _| workbench.main_width = self.main_width);
        if let Some(dialogs) = &self.dialogs {
            let cwd = workbench.read(cx).active_cwd.clone();
            dialogs.update(cx, |dialogs, cx| dialogs.set_project(cwd, cx));
            if let Some(session) = dialogs.update(cx, |dialogs, _| dialogs.take_pending_session()) {
                workbench.update(cx, |workbench, cx| workbench.open_session(&session, cx));
            }
        }
        let main = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(workbench.clone())
            .children(self.dialogs.clone())
            .children(self.home_dialogs.clone())
            .children(self.goal_dialog.clone())
            .children(self.model_preset_dialog.clone())
            .children(self.jobs_dialog.clone())
            .children(self.git_dialog.clone())
            .children(self.app_control_dialog.clone());
        let settings_page = self.render_settings_page(cx);
        div()
            .size_full()
            .flex()
            .relative()
            .id("omp-root")
            // CapsLock 切换只会产生 `ModifiersChanged`，不会产生按键事件；
            // 监听修饰键变化才能在按下 CapsLock 的瞬间发现大写状态翻转。
            .on_modifiers_changed(cx.listener(|this, event, window, cx| {
                this.sync_capslock_hint_from_event(event, window, cx);
            }))
            .on_mouse_up(my_gpui_kit::MouseButton::Left, {
                let weak = cx.weak_entity();
                move |_, _, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |app, cx| {
                            if app.sidebar_resize.take().is_some() {
                                let width = app
                                    .settings
                                    .as_ref()
                                    .expect("settings initialized")
                                    .read(cx)
                                    .values
                                    .sidebar_width;
                                app.settings.as_ref().expect("settings initialized").update(
                                    cx,
                                    |settings, cx| {
                                        settings.on_event(
                                            crate::settings::state::SettingsEvent::SidebarWidth(
                                                width,
                                            ),
                                            cx,
                                        );
                                    },
                                );
                                cx.notify();
                            }
                        });
                    }
                }
            })
            .child(if self.sidebar_drawer {
                let weak = workbench.downgrade();
                // 窄窗抽屉必须带遮罩并做焦点陷阱：这是模态面板，不是常驻侧栏。
                my_gpui_kit::MyDrawer::new("sidebar-drawer", "工作台")
                    .open(workbench.read(cx).sidebar_open)
                    .width(px(sidebar_width))
                    .left()
                    .modal(true)
                    .on_close(move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |wb, cx| {
                                wb.sidebar_open = false;
                                cx.notify();
                            });
                        }
                    })
                    .child(sidebar.clone())
                    .into_any_element()
            } else if sidebar_collapsed {
                // 折叠态只留一条 0 宽占位，让「展开侧栏」按钮仍有落点。
                div()
                    .id("sidebar-collapsed")
                    .test_support()
                    .w(px(0.0))
                    .h_full()
                    .flex_shrink_0()
                    .into_any_element()
            } else {
                let resize_weak = cx.weak_entity();
                let resizing = self.sidebar_resize.is_some();
                div()
                    .w(px(sidebar_width))
                    .h_full()
                    .flex_shrink_0()
                    .relative()
                    .id("sidebar-shell")
                    .test_support()
                    .child(sidebar.clone())
                    .child(
                        div()
                            .id("sidebar-resizer")
                            .test_support()
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .w(px(5.0))
                            .cursor(my_gpui_kit::CursorStyle::ResizeLeftRight)
                            .bg(if resizing {
                                cx.global::<my_gpui_kit::KitConfig>()
                                    .theme
                                    .palette
                                    .accent_subtle
                            } else {
                                my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
                            })
                            .on_mouse_down(my_gpui_kit::MouseButton::Left, {
                                let resize_weak = resize_weak.clone();
                                move |event: &my_gpui_kit::MouseDownEvent, _, cx| {
                                    if let Some(entity) = resize_weak.upgrade() {
                                        let width = entity.update(cx, |app, cx| {
                                            let settings = app
                                                .settings
                                                .as_ref()
                                                .expect("settings initialized")
                                                .clone();
                                            let width = settings.read(cx).values.sidebar_width;
                                            app.sidebar_resize =
                                                Some((event.position.x.as_f32(), width));
                                            width
                                        });
                                        let _ = width;
                                    }
                                }
                            })
                            .on_drag(SidebarResize, |_, _, _, cx| cx.new(|_| SidebarResizeGhost))
                            .on_drag_move({
                                let resize_weak = resize_weak.clone();
                                move |event: &my_gpui_kit::DragMoveEvent<SidebarResize>, _, cx| {
                                    if let Some(entity) = resize_weak.upgrade() {
                                        entity.update(cx, |app, cx| {
                                            let Some((start_x, start_width)) = app.sidebar_resize
                                            else {
                                                return;
                                            };
                                            let width = (start_width
                                                + event.event.position.x.as_f32()
                                                - start_x)
                                                .clamp(220.0, 420.0);
                                            let settings = app
                                                .settings
                                                .as_ref()
                                                .expect("settings initialized")
                                                .clone();
                                            settings.update(cx, |settings, cx| {
                                                settings.values.sidebar_width = width;
                                                cx.notify();
                                            });
                                            cx.notify();
                                        });
                                    }
                                }
                            }),
                    )
                    .into_any_element()
            })
            .child(main)
            .when_some(self.capslock_banner(window, cx), |this, kind| {
                this.child(crate::capslock_banner::render_banner(cx, kind))
            })
            .children(settings_page)
    }
}

impl OmpDesktopApp {
    /// 设置中心铺满整个应用窗口，不再用弹窗。
    fn render_settings_page(&self, cx: &mut Context<Self>) -> Option<my_gpui_kit::AnyElement> {
        if !self.settings_page_open {
            my_gpui_kit::services::clear_escape_handler(cx, "settings-page-escape");
            return None;
        }
        let settings = self.settings.as_ref()?.clone();
        let weak_escape = cx.weak_entity();
        my_gpui_kit::services::register_escape_handler(
            cx,
            "settings-page-escape",
            move |window, cx| {
                if let Some(entity) = weak_escape.upgrade() {
                    entity.update(cx, |app, cx| {
                        app.settings_page_open = false;
                        cx.notify();
                    });
                }
                window.refresh();
            },
        );
        let p = my_gpui_kit::palette(cx);
        Some(
            div()
                .id("settings-page")
                .test_support()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .bg(p.bg_base)
                .text_color(p.text_primary)
                .child(settings)
                .into_any_element(),
        )
    }
}

impl OmpDesktopApp {
    /// 采样 CapsLock 状态与当前焦点输入框。
    ///
    /// 采样点是按键 / 修饰键事件：Windows 后端只在这些事件后刷新 `window.capslock()`，
    /// 平时读到的可能是陈旧值。
    fn sync_capslock_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sampled = crate::capslock_hint::focused_input(window, cx);
        if self.capslock_input != sampled {
            self.capslock_input = sampled;
            cx.notify();
        }
    }

    /// 修饰键变化事件里直接读事件携带的 CapsLock 状态。
    ///
    /// 事件里的 `capslock` 是平台层刚读到的真实值，比 `window.capslock()` 更可靠；
    /// 这里先把它写回采样点，再采样焦点输入框。
    fn sync_capslock_hint_from_event(
        &mut self,
        event: &gpui::ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sampled = if event.capslock.on {
            crate::capslock_hint::focused_input(window, cx)
        } else {
            // 大写已关闭：提示条不需要再展示，清掉采样避免残留。
            None
        };
        if self.capslock_input != sampled {
            self.capslock_input = sampled;
            cx.notify();
        }
    }

    /// 渲染时推导当前是否展示 CapsLock 提示条。
    fn capslock_banner(&self, window: &Window, cx: &App) -> Option<crate::capslock_hint::InputKind> {
        let capslock_on = crate::capslock_hint::capslock_on(window);
        let current_focus = crate::capslock_hint::current_focus_id(window, cx);
        crate::capslock_hint::banner_kind(capslock_on, self.capslock_input, current_focus)
    }

    fn show_sidebar_panel(&mut self, panel: crate::sidebar_view::Panel, cx: &mut Context<Self>) {
        if self.sidebar_drawer {
            if let Some(workbench) = &self.workbench {
                workbench.update(cx, |workbench, _| workbench.sidebar_open = true);
            }
        }
        if let Some(sidebar) = &self.sidebar {
            sidebar.update(cx, |sidebar, cx| sidebar.open_panel(panel, cx));
        }
    }

    // 轮询任务统一用 `AsyncApp::update_window`：它走 try_borrow_mut，输入事件回调持有
    // App 可变借用期间被同步消息泵重入 poll 时跳过本轮，而不是 RefCell 冲突 panic。

    fn schedule_tick_loop(&mut self, window: my_gpui_kit::AnyWindowHandle, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(SCHEDULE_TICK_INTERVAL).await;
            if weak.upgrade().is_none() {
                break;
            }
            let _ = cx.update_window(window, |_, _window, cx| {
                let Some(entity) = weak.upgrade() else {
                    return;
                };
                entity.update(cx, |app, cx| {
                    if let Some(sidebar) = &app.sidebar {
                        sidebar.update(cx, |sidebar, cx| {
                            sidebar.schedule_tick(cx);
                        });
                    }
                });
            });
        })
        .detach();
    }

    fn schedule_control_loop(
        &mut self,
        window: my_gpui_kit::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(30))
                .await;
            if weak.upgrade().is_none() {
                break;
            }
            let _ = cx.update_window(window, |_, _window, cx| {
                let Some(entity) = weak.upgrade() else {
                    return;
                };
                let mut envelopes = Vec::new();
                entity.update(cx, |app, _| {
                    if let Some(control) = &app.control {
                        while let Some(envelope) = control.try_recv() {
                            envelopes.push(envelope);
                        }
                    }
                });
                for envelope in envelopes {
                    if let Some(dialog) =
                        entity.read_with(cx, |app, _| app.app_control_dialog.clone())
                    {
                        dialog.update(cx, |dialog, cx| dialog.submit(envelope, cx));
                    }
                }
                entity.update(cx, |app, cx| {
                    if let Some(dialog) = app.app_control_dialog.clone() {
                        dialog.update(cx, |dialog, cx| dialog.tick(cx));
                    }
                    if let (Some(workbench), Some(settings)) =
                        (app.workbench.clone(), app.settings.clone())
                    {
                        crate::control::advance_jobs(&workbench, &settings, cx);
                    }
                });
            });
        })
        .detach();
    }

    /// 空闲 1s 一轮；有会话流式输出时 80ms 一轮，否则增量帧要等 1s 才落界面。
    fn schedule_frame(&mut self, window: my_gpui_kit::AnyWindowHandle, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| loop {
            if weak.upgrade().is_none() {
                break;
            }
            let Ok(streaming) = cx.update_window(window, |_, _window, cx| {
                weak.upgrade().is_some_and(|entity| {
                    entity.read_with(cx, |app, cx| {
                        app.workbench.as_ref().is_some_and(|workbench| {
                            workbench.read(cx).streaming_active()
                        })
                    })
                })
            }) else {
                cx.background_executor().timer(FRAME_IDLE_INTERVAL).await;
                continue;
            };
            cx.background_executor()
                .timer(if streaming {
                    FRAME_BUSY_INTERVAL
                } else {
                    FRAME_IDLE_INTERVAL
                })
                .await;
            if weak.upgrade().is_none() {
                break;
            }
            let _ = cx.update_window(window, |_, _window, cx| {
                let Some(entity) = weak.upgrade() else {
                    return;
                };
                entity.update(cx, |app, cx| {
                    if let Some(settings) = &app.settings {
                        settings.update(cx, |settings, cx| settings.poll_proxy(cx));
                    }
                    if let Some(sidebar) = &app.sidebar {
                        sidebar.update(cx, |sidebar, cx| sidebar.tick(cx));
                    }
                });
            });
        })
        .detach();
    }

    fn on_ui_event(
        &mut self,
        event: crate::workbench::UiEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::workbench::UiEvent as E;
        if let E::TurnFinished(task_id) = &event {
            let enabled = self
                .settings
                .as_ref()
                .expect("settings initialized")
                .read(cx)
                .values
                .done_notice_enabled;
            let (failed, context) = self
                .workbench
                .as_ref()
                .map(|workbench| {
                    let workbench = workbench.read(cx);
                    let failed = workbench.turn_failed(task_id);
                    let context = workbench
                        .sessions
                        .iter()
                        .find(|session| session.id == *task_id)
                        .map(|session| {
                            let title = session.title.trim();
                            if title.is_empty() {
                                session.id.clone()
                            } else {
                                title.to_string()
                            }
                        })
                        .unwrap_or_default();
                    (failed, context)
                })
                .unwrap_or((false, String::new()));
            crate::notification_center::notify_turn_finished(
                enabled,
                window.is_window_active(),
                failed,
                &context,
                window,
            );
            return;
        }
        if let E::RpcDiagnostics {
            protocol_version,
            degraded,
        } = &event
        {
            if let Some(dialogs) = &self.dialogs {
                let protocol_version = *protocol_version;
                let degraded = degraded.clone();
                dialogs.update(cx, |dialogs, cx| {
                    dialogs.set_rpc_info(protocol_version, degraded, cx)
                });
            }
            return;
        }
        match &event {
            E::OpenAbout => {
                if let Some(home) = &self.home_dialogs {
                    home.update(cx, |home, cx| home.open_about(cx));
                }
                cx.notify();
                return;
            }
            E::OpenPerf => {
                if let Some(home) = &self.home_dialogs {
                    home.update(cx, |home, cx| home.open_perf(cx));
                }
                cx.notify();
                return;
            }
            E::ManageModelPresets => {
                if let Some(dialog) = &self.model_preset_dialog {
                    dialog.update(cx, |dialog, cx| dialog.show(window, cx));
                }
                cx.notify();
                return;
            }
            E::OpenJobs => {
                if let Some(dialog) = &self.jobs_dialog {
                    dialog.update(cx, |dialog, cx| dialog.show(cx));
                }
                cx.notify();
                return;
            }
            E::RestoreSession => {
                if let Some(workbench) = &self.workbench {
                    workbench.update(cx, |wb, cx| wb.restore_active_session(cx));
                }
                cx.notify();
                return;
            }
            E::ExportSessionHtml => {
                if let Some(workbench) = &self.workbench {
                    workbench.update(cx, |wb, cx| wb.export_active_session_html(cx));
                }
                cx.notify();
                return;
            }
            E::OpenRemoteProject => {
                if let Some(home) = &self.home_dialogs {
                    home.update(cx, |home, cx| home.open_remote(cx));
                }
                cx.notify();
                return;
            }
            E::ReloadSidebarProjects => {
                if let Some(sidebar) = &self.sidebar {
                    sidebar.update(cx, |sidebar, cx| sidebar.reload_projects(cx));
                }
                cx.notify();
                return;
            }
            E::SessionsChanged => {
                if let Some(sidebar) = &self.sidebar {
                    sidebar.update(cx, |sidebar, cx| sidebar.sync_sessions(cx));
                }
                cx.notify();
                return;
            }
            // omp desktop：用量入口刷新侧栏用量后跳到设置的用量页，不再开旧弹窗
            E::OpenUsage | E::OpenStats => {
                if let Some(sidebar) = &self.sidebar {
                    sidebar.update(cx, |sidebar, cx| sidebar.open_usage_page(cx));
                }
                cx.notify();
                return;
            }
            // omp desktop：模型菜单「管理模型」跳到设置的提供商与模型页，不再开旧弹窗
            E::ManageModels => {
                if let Some(settings) = &self.settings {
                    settings.update(cx, |settings, cx| {
                        settings.on_event(
                            crate::settings::state::SettingsEvent::Domain("model".into()),
                            cx,
                        );
                        settings.on_event(
                            crate::settings::state::SettingsEvent::Page(
                                "model.providers".into(),
                            ),
                            cx,
                        );
                    });
                }
                self.settings_page_open = true;
                cx.notify();
                return;
            }
            _ => {}
        }
        if matches!(event, E::OpenSettings) {
            self.settings_page_open = true;
            cx.notify();
            return;
        }
        let dialog = match &event {
            E::OpenTerminal => Some(crate::dialogs::DialogKind::Terminal),
            E::OpenAgents => Some(crate::dialogs::DialogKind::Agents),
            E::Search | E::OpenRunning => Some(crate::dialogs::DialogKind::History),
            E::OpenDiagnostics => Some(crate::dialogs::DialogKind::Diagnostics),
            _ => None,
        };
        if let (Some(kind), Some(dialogs)) = (dialog, &self.dialogs) {
            dialogs.update(cx, |dialogs, cx| dialogs.open(kind, cx));
            cx.notify();
            return;
        }
        let Some(workbench) = self.workbench.clone() else {
            return;
        };
        let weak = workbench.downgrade();
        match event {
            E::OpenSidebar => workbench.update(cx, |wb, _| wb.sidebar_open = true),
            E::OpenDiagnostics => unreachable!(),
            E::OpenAbout
            | E::OpenPerf
            | E::OpenRemoteProject
            | E::ReloadSidebarProjects
            | E::SessionsChanged
            | E::OpenUsage
            | E::OpenStats
            | E::ManageModelPresets
            | E::OpenJobs
            | E::RestoreSession
            | E::ExportSessionHtml => unreachable!(),
            E::CloseDiagnostics => workbench.update(cx, |wb, _| wb.diagnostics = false),
            E::RefreshCatalog => workbench.update(cx, |wb, cx| wb.refresh(cx)),
            E::Stop => workbench.update(cx, |wb, cx| wb.stop(cx)),
            E::Send => workbench.update(cx, |wb, cx| wb.send(cx)),
            E::SaveIdleTask => {
                workbench.update(cx, |wb, cx| wb.save_draft_as_idle_task(cx))
            }
            E::UsePrompt(text) => workbench.update(cx, |wb, cx| {
                if wb.auto_send_prompt {
                    wb.submit_text(&text, cx);
                } else {
                    wb.set_draft(text, cx);
                }
            }),
            E::ModelPreset(name) => {
                workbench.update(cx, |wb, cx| wb.apply_model_preset(&name, cx));
            }
            E::SetModel(value) => {
                workbench.update(cx, |wb, cx| {
                    wb.set_model(value);
                    cx.notify();
                });
                if let Some(settings) = &self.settings {
                    settings.update(cx, |state, cx| {
                        if !state.has_unsaved_changes() {
                            state.reload_from_disk(cx);
                        }
                    });
                }
            }
            E::SetThinking(value) => {
                let changed = workbench.update(cx, |wb, cx| wb.set_thinking(value.clone(), cx));
                if changed {
                    my_gpui_kit::services::toast_info(cx, crate::welcome_state::thinking_toast(&value));
                    if let Some(settings) = &self.settings {
                        settings.update(cx, |state, cx| {
                            if !state.has_unsaved_changes() {
                                state.reload_from_disk(cx);
                            }
                        });
                    }
                }
                workbench.update(cx, |_, cx| cx.notify());
            }
            E::SetMode(value) => {
                let welcome = workbench.read(cx).active_id.is_none();
                workbench.update(cx, |wb, cx| wb.set_mode(value.clone(), cx));
                if welcome {
                    let dirs = workbench.read(cx).dirs.clone();
                    if !omp_core::app_state::is_read_only(&dirs) {
                        if let Some(settings) = &self.settings {
                            let code = crate::workbench::mode_code(&value).to_string();
                            settings.update(cx, |settings, cx| {
                                settings.on_event(
                                    crate::settings::state::SettingsEvent::ChatMode(code),
                                    cx,
                                );
                            });
                        }
                    }
                }
            }
            E::RunAutoSwitch(id) => workbench.update(cx, |wb, _| {
                wb.actor
                    .send(crate::session_actor::Command::RunAutoSwitch(id))
            }),
            E::SetFastMode(value) => workbench.update(cx, |wb, cx| {
                wb.request_fast_mode(value);
                cx.notify();
            }),
            E::SetSlowMode(value) => workbench.update(cx, |wb, _| {
                if let Some(task_id) = wb.active_id.clone() {
                    wb.actor.send(crate::session_actor::Command::SetSlowMode {
                        task_id,
                        enabled: value,
                    });
                }
            }),
            E::TurnFinished(_) => unreachable!(),
            E::NewSession => {
                let cwd = workbench.read(cx).active_cwd.clone().or_else(|| {
                    self.sidebar.as_ref().and_then(|sidebar| {
                        sidebar
                            .read(cx)
                            .model
                            .groups()
                            .first()
                            .map(|group| group.cwd.clone())
                    })
                });
                workbench.update(cx, |wb, cx| match cwd {
                    Some(cwd) => wb.show_welcome(Some(cwd), cx),
                    None => {
                        wb.error = Some("请先在侧栏新建项目".into());
                        cx.notify();
                    }
                });
            }
            E::SelectProject(path) => workbench.update(cx, |wb, cx| wb.select_project(path, cx)),
            E::CreateProject => {
                let weak = weak.clone();
                my_gpui_kit::ext::file_dialog::pick_folder(
                    window,
                    cx,
                    my_gpui_kit::ext::PickFolderOptions {
                        prompt: Some("选择项目目录".into()),
                        ..Default::default()
                    },
                    move |path, _, cx| {
                        if let (my_gpui_kit::ext::FileDialogOutcome::Picked(path), Some(wb)) = (path, weak.upgrade()) {
                            let path = path.to_string_lossy().into_owned();
                            wb.update(cx, |wb, cx| wb.select_project(path, cx));
                        }
                    },
                );
            }
            E::SelectBranch(branch) => workbench.update(cx, |wb, cx| {
                wb.select_branch(branch);
                cx.notify();
            }),
            E::ToggleLean => workbench.update(cx, |wb, cx| {
                wb.lean = !wb.lean;
                if wb.lean {
                    wb.thinking = "medium".into();
                }
                wb.maybe_prewarm_new_session(cx);
                cx.notify();
            }),
            E::ToggleAutoSendPrompt => {
                workbench.update(cx, |wb, cx| wb.toggle_auto_send_prompt(cx))
            }
            E::CommitGoal => {
                if let Some(dialog) = &self.goal_dialog {
                    dialog.update(cx, |dialog, cx| dialog.commit(window, cx));
                    return;
                }
            }
            E::CancelOptimize => workbench.update(cx, |wb, cx| {
                wb.cancel_optimize();
                cx.notify();
            }),
            E::AiBranchName(instruction) => {
                let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
                let dirs = workbench.read(cx).dirs.clone();
                let model = workbench.read(cx).selected_model.clone();
                let weak_app = cx.weak_entity();
                let branch_workbench = workbench.clone();
                let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let prompt = format!(
                    "根据以下任务描述，只输出一行简短英文分支名建议，不要解释：{instruction}"
                );
                let async_cwd = cwd.clone();
                cx.spawn(async move |_weak, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            crate::oneshot::ask_cancellable(
                                &dirs, &async_cwd, &model, &prompt, cancel,
                            )
                        })
                        .await;
                    let Some(app) = weak_app.upgrade() else {
                        return;
                    };
                    let mut async_cx = cx.clone();
                    app.update(&mut async_cx, |app, cx| match result {
                        Ok(raw) => {
                            let taken = crate::project_ops::search_branches(&cwd, "")
                                .map(|items| {
                                    items
                                        .into_iter()
                                        .map(|branch| branch.name)
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            let mut taken = taken;
                            taken.extend(
                                branch_workbench
                                    .read(cx)
                                    .git
                                    .occupied_branches
                                    .iter()
                                    .cloned(),
                            );
                            let name = crate::project_ops::unique_branch_name(
                                &crate::project_ops::sanitize_branch_name(&raw),
                                &taken,
                            );
                            if let Err(error) = crate::project_ops::valid_branch(&name) {
                                my_gpui_kit::services::toast_error(cx, error);
                            } else {
                                app.pending_ai_branch = Some(name.clone());
                                if let Some(dialog) = &app.git_dialog {
                                    let suggestion = name.clone();
                                    dialog.update(cx, |dialog, cx| {
                                        dialog.ai_suggestion = Some(suggestion);
                                        cx.notify();
                                    });
                                }
                            }
                        }
                        Err(error) => my_gpui_kit::services::toast_error(cx, error),
                    });
                })
                .detach();
            }
            E::NewBranch => {
                let weak = weak.clone();
                my_gpui_kit::prompt_dialog(
                    window,
                    cx,
                    my_gpui_kit::PromptDialogOptions {
                        title: "新建分支".into(),
                        message: "输入新的 Git 分支名".into(),
                        default_value: String::new(),
                        confirm_button_text: None,
                        cancel_button_text: None,
                    },
                    move |value, _, cx| {
                        let Some(wb) = weak.upgrade() else {
                            return;
                        };
                        let branch = value.trim().to_string();
                        let result = wb.read(cx).validate_new_branch(&branch);
                        match result {
                            Ok(()) => wb.update(cx, |wb, cx| {
                                wb.select_new_branch(branch);
                                cx.notify();
                            }),
                            Err(error) => my_gpui_kit::services::toast_error(cx, error),
                        }
                    },
                );
            }
            E::EditGoal => {
                if let Some(dialog) = &self.goal_dialog {
                    dialog.update(cx, |dialog, cx| dialog.show(window, cx));
                    cx.notify();
                    return;
                }
                let initial = workbench.read(cx).draft_goal.clone().unwrap_or_default();
                let weak = weak.clone();
                my_gpui_kit::prompt_dialog(
                    window,
                    cx,
                    my_gpui_kit::PromptDialogOptions {
                        title: "编辑会话目标".into(),
                        message: "留空表示不设置目标".into(),
                        default_value: initial,
                        confirm_button_text: None,
                        cancel_button_text: None,
                    },
                    move |value, _, cx| {
                        if let Some(wb) = weak.upgrade() {
                            wb.update(cx, |wb, cx| {
                                let value = value.trim().to_owned();
                                wb.draft_goal = (!value.is_empty()).then_some(value);
                                cx.notify();
                            });
                        }
                    },
                );
            }
            E::OptimizeDraft => workbench.update(cx, |wb, cx| wb.optimize_draft(cx)),
            E::RestoreDraft => workbench.update(cx, |wb, cx| {
                if let Some(original) = wb.original_prompt.take() {
                    wb.set_draft(original, cx);
                }
            }),
            E::OpenMemories => {
                let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
                self.show_sidebar_panel(crate::sidebar_view::Panel::Prompt(cwd), cx);
            }
            E::ToggleMore => workbench.update(cx, |wb, _| wb.more_open = !wb.more_open),
            E::RemoveAttachment(index) => workbench.update(cx, |wb, _| {
                wb.attachments.remove(index);
            }),
            E::RemoveImage(index) => {
                workbench.update(cx, |wb, _| {
                    wb.images.remove(index);
                });
                crate::welcome_view::adjust_image_preview_after_remove(cx, &workbench, index);
            }
            E::AcceptCompletion(index) => {
                workbench.update(cx, |wb, cx| wb.accept_completion(index, cx))
            }
            E::CloseCompletion => workbench.update(cx, |wb, _| wb.completion = Default::default()),
            E::OpenGit => {
                let has_session = workbench.read(cx).active_id.is_some();
                if has_session {
                    workbench.update(cx, |wb, cx| {
                        wb.open_side_panel(crate::workbench::SidePanel::Git);
                        cx.notify();
                    });
                } else if let Some(dialog) = &self.git_dialog {
                    dialog.update(cx, |dialog, cx| dialog.show(cx));
                }
            }
            E::OpenSidePanel(panel) => {
                let panel = panel.clone();
                workbench.update(cx, |wb, cx| {
                    wb.open_side_panel(panel);
                    cx.notify();
                });
            }
            E::CloseSidePanel => workbench.update(cx, |wb, cx| {
                wb.close_side_panel_window();
                cx.notify();
            }),
            E::ToggleTerminalDock => workbench.update(cx, |wb, cx| {
                wb.terminal_dock = !wb.terminal_dock;
                cx.notify();
            }),
            E::ToggleTaskHud => workbench.update(cx, |wb, cx| {
                // HUD 折叠态按会话记在 `SessionUiRegistry`。
                let Some(id) = wb.active_id.clone() else {
                    return;
                };
                wb.session_ui.mutate(&id, |state| state.hud_collapsed = !state.hud_collapsed);
                cx.notify();
            }),
            E::ToggleSessionDetails => workbench.update(cx, |wb, cx| {
                if let Some(id) = wb.active_id.clone() {
                    wb.session_ui.mutate(&id, |state| state.info_open = !state.info_open);
                }
                cx.notify();
            }),
            E::OpenMemoriesPanel => workbench.update(cx, |wb, cx| {
                wb.memories_open = true;
                wb.memories_for_session = wb.active_id.is_some();
                cx.notify();
            }),
            E::OpenAgentConsole => workbench.update(cx, |wb, cx| {
                wb.agent_console_open = true;
                cx.notify();
            }),
            E::OpenBtw => workbench.update(cx, |wb, cx| {
                wb.btw_open = true;
                cx.notify();
            }),
            E::OpenQuestionHistory => workbench.update(cx, |wb, cx| {
                wb.history_open = true;
                cx.notify();
            }),
            E::OpenCommandPalette => workbench.update(cx, |wb, cx| {
                wb.palette_open = true;
                cx.notify();
            }),
            E::OpenLiveSessions => workbench.update(cx, |wb, cx| {
                wb.live_sessions_open = !wb.live_sessions_open;
                cx.notify();
            }),
            E::OpenSessionStats(project) => {
                workbench.update(cx, |wb, cx| wb.open_stats_for(project, cx))
            }
            E::OpenContextPanel => workbench.update(cx, |wb, cx| {
                wb.context_open = true;
                if let Some(id) = wb.active_id.clone() {
                    wb.session_ui.mutate(&id, |state| state.info_bar_expanded = Some(true));
                }
                wb.refresh_context_sources(cx);
                wb.refresh_session_stats(cx);
                wb.refresh_session_ledger(cx);
                cx.notify();
            }),
            E::OpenCapabilityPanel => workbench.update(cx, |wb, cx| {
                wb.capability_open = true;
                if let Some(id) = wb.active_id.clone() {
                    wb.session_ui.mutate(&id, |state| state.info_bar_expanded = Some(true));
                }
                cx.notify();
            }),
            E::OpenFlowPanel => workbench.update(cx, |wb, cx| {
                wb.flow_open = true;
                cx.notify();
            }),
            E::OpenQueueMerge => workbench.update(cx, |wb, cx| wb.open_queue_merge(cx)),
            E::OpenFeedback => {
                if let Some(dialogs) = &self.dialogs {
                    dialogs.update(cx, |dialogs, cx| {
                        dialogs.open(crate::dialogs::DialogKind::Feedback, cx)
                    });
                    cx.notify();
                }
            }
            E::OpenFileTree => workbench.update(cx, |wb, cx| {
                wb.open_side_panel(crate::workbench::SidePanel::Files);
                cx.notify();
            }),
            E::LocateFile(path) => workbench.update(cx, |wb, cx| {
                wb.open_preview_file(path.clone(), cx);
            }),
            E::PickProject => workbench.update(cx, |wb, cx| {
                wb.show_welcome(None, cx);
                wb.error = Some("在项目栏选择或新建一个项目".into());
                cx.notify();
            }),
            E::ToggleShortcuts => workbench.update(cx, |wb, cx| {
                wb.error = None;
                cx.notify();
            }),
            E::JumpToMessage(_) => {}
            E::FontSizeStep(delta) => workbench.update(cx, |wb, cx| {
                let target = wb.resolve_font_size_target();
                wb.adjust_font_size(target, delta, false, cx);
            }),
            E::FontSizeReset => workbench.update(cx, |wb, cx| {
                let target = wb.resolve_font_size_target();
                wb.adjust_font_size(target, 0.0, true, cx);
            }),
            E::RpcResult { tag, result, .. } if tag.starts_with("settings-") => {
                if let Some(settings) = &self.settings {
                    settings.update(cx, |settings, cx| {
                        settings.push_rpc_result(tag.clone(), result.clone(), cx)
                    });
                }
            }
            E::RpcResult { .. } | E::Frame { .. } | E::RpcDiagnostics { .. } => {}

            E::CrossSessionAwaitingUi {
                title,
                message,
                tab_id,
                ..
            } => {
                let workbench = workbench.clone();
                my_gpui_kit::services::toast(
                    cx,
                    format!("{title}：{message}"),
                    my_gpui_kit::services::ToastOptions {
                        kind: Some(my_gpui_kit::services::FeedbackKind::Warning),
                        dedupe_key: None,
                        duration_ms: Some(8000),
                        action: Some(my_gpui_kit::services::FeedbackAction {
                            label: "打开会话".into(),
                            handler: std::rc::Rc::new(move |_, cx| {
                                let tab_id = tab_id.clone();
                                workbench.update(cx, |wb, cx| {
                                    wb.open_cross_session(&tab_id, cx);
                                });
                            }),
                        }),
                        closable: Some(true),
                    },
                );
                // toast 服务只改全局 overlay 状态、不主动通知视图；不重绘会看不到卡片。
                cx.notify();
            }
            E::SessionAwaitingInput { task_id, title } => {
                let workbench = workbench.clone();
                let task_id = task_id.clone();
                let title = title.clone();
                let label = if title.trim().is_empty() {
                    "会话".to_string()
                } else {
                    format!("「{}」", title.trim())
                };
                my_gpui_kit::services::toast(
                    cx,
                    format!("{label}等待你的确认"),
                    my_gpui_kit::services::ToastOptions {
                        kind: Some(my_gpui_kit::services::FeedbackKind::Warning),
                        dedupe_key: Some(format!("session-awaiting-{task_id}").into()),
                        duration_ms: Some(10_000),
                        action: Some(my_gpui_kit::services::FeedbackAction {
                            label: "打开会话".into(),
                            handler: std::rc::Rc::new(move |_, cx| {
                                let task_id = task_id.clone();
                                workbench.update(cx, |wb, cx| wb.open_session_by_id(&task_id, cx));
                            }),
                        }),
                        closable: Some(true),
                    },
                );
                if let Some(settings) = &self.settings {
                    let enabled = settings.read(cx).values.done_notice_enabled;
                    crate::notification_center::notify_event(
                        crate::notification_center::NotificationKind::WaitingApproval,
                        enabled,
                        window.is_window_active(),
                        &title,
                        window,
                    );
                }
                cx.notify();
            }
            E::OpenFolder | E::OpenInVsCode => {
                let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
                let result = if matches!(event, UiEvent::OpenInVsCode) {
                    open_in_vs_code(&cwd)
                } else {
                    open_path(std::path::Path::new(&cwd))
                };
                if let Err(error) = result {
                    if let Some(workbench) = &self.workbench {
                        workbench.update(cx, |workbench, _| workbench.error = Some(error));
                    }
                }
            }
            E::OpenSettings => unreachable!(),
            E::ToggleTheme => {
                if let Some(settings) = &self.settings {
                    settings.update(cx, |settings, cx| {
                        let next = if settings.values.theme == "dark" {
                            "light"
                        } else {
                            "dark"
                        };
                        settings.on_event(
                            crate::settings::state::SettingsEvent::Theme(next.into()),
                            cx,
                        );
                    });
                }
            }
            E::ToggleInfoBar => workbench.update(cx, |wb, cx| wb.toggle_info_bar(cx)),
            E::OpenSessionDetails => {
                let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
                if let Some(sidebar) = &self.sidebar {
                    sidebar.update(cx, |sidebar, cx| {
                        sidebar.open_panel(crate::sidebar_view::Panel::Project(cwd), cx)
                    });
                }
            }
            E::ExportSession => workbench.update(cx, |wb, cx| wb.export_session(window, cx)),
            E::ShareSession => workbench.update(cx, |wb, cx| wb.share_session(window, cx)),
            E::ModelSearchChanged(value) => workbench.update(cx, |wb, _| wb.model_query = value),
            E::ManageModels
            | E::OpenTerminal
            | E::OpenAgents
            | E::Search
            | E::OpenRunning => unreachable!(),
            E::OpenPrompts => {
                let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
                self.show_sidebar_panel(crate::sidebar_view::Panel::Prompt(cwd), cx);
            }
            E::Attach => {
                if workbench.read(cx).is_remote_active() {
                    my_gpui_kit::services::toast_info(cx, "附件与图片只属于本机会话，不能发送到远端服务器。");
                    cx.notify();
                    return;
                }
                let weak = weak.clone();
                let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
                my_gpui_kit::ext::file_dialog::open_file(
                    window,
                    cx,
                    my_gpui_kit::ext::OpenFileOptions::new()
                        .multiple(true)
                        .directory(cwd)
                        .prompt("添加附件"),
                    move |paths, _, cx| {
                        let my_gpui_kit::ext::FileDialogOutcome::Picked(paths) = paths else { return };
                        if let Some(wb) = weak.upgrade() {
                            wb.update(cx, |wb, cx| wb.add_attachments(paths, cx));
                        }
                    },
                );
            }
        }
        cx.notify();
    }
}

impl Render for SidebarResizeGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(1.0)).h(px(32.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_maps_missing_and_probe_failures_to_visible_errors() {
        let missing = StatusSnapshot::from_probe(
            "1.0.0",
            "探测失败：not found".to_string(),
            None,
            PathBuf::from("data"),
            PathBuf::from("logs"),
            "x86_64",
        );
        assert_eq!(missing.install_state, InstallState::Missing);
        assert!(missing.runtime_error.is_some());
        assert_eq!(missing.health_text(), "omp 未安装");

        let failed = StatusSnapshot::from_probe(
            "1.0.0",
            "探测失败：exit status".to_string(),
            Some("omp.exe".to_string()),
            PathBuf::from("data"),
            PathBuf::from("logs"),
            "x86_64",
        );
        assert_eq!(failed.install_state, InstallState::ProbeFailed);
        assert_eq!(
            failed.runtime_error.as_deref(),
            Some("探测失败：exit status")
        );

        let ready = StatusSnapshot::from_probe(
            "1.0.0",
            "omp 2.0.0（退出码 Some(0)）".to_string(),
            Some("omp.exe".to_string()),
            PathBuf::from("data"),
            PathBuf::from("logs"),
            "x86_64",
        );
        assert_eq!(ready.install_state, InstallState::Ready);
        assert!(ready.runtime_error.is_none());
        assert_eq!(ready.health_text(), "运行环境就绪");
    }

    #[my_gpui_kit::test]
    fn telemetry_consent_dialog_cannot_be_dismissed_without_choice(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::{size, test::TestWindowExt as _, AnyWindowHandle, AppContext as _};
        let temp = tempfile::tempdir().unwrap();
        let dirs = host::AppDirs::new(
            "gpui-telemetry-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        // host 只能安装一次，并发用例可能已占用全局 host；清掉当前 host 的同意记录确保弹窗出现。
        if let Some(host) = omp_core::host::try_host() {
            let _ = std::fs::remove_file(host.dirs().data_file("telemetry-consent.json"));
        }
        cx.update(|app| my_gpui_kit::init(app));
        let status = StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let app = cx.new(|cx| OmpDesktopApp::new(window, cx, status));
                my_gpui_kit::component::Root::new(app, window, cx)
            })
            .into();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window
                    .try_find("dialog-confirm-telemetry-consent")
                    .is_some(),
                "首次启动应展示遥测同意弹窗"
            );
            assert!(
                window
                    .try_find("dialog-close-telemetry-consent")
                    .is_none(),
                "遥测同意弹窗不应有右上角关闭入口"
            );
            window.click_at("sidebar-collapse", my_gpui_kit::point(px(1.0), px(1.0)), cx);
            window.render_frame(cx);
            assert!(
                window
                    .try_find("dialog-confirm-telemetry-consent")
                    .is_some(),
                "点击遮罩不应关闭遥测同意弹窗"
            );
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(
                window
                    .try_find("dialog-confirm-telemetry-consent")
                    .is_some(),
                "按 Esc 不应关闭遥测同意弹窗"
            );
            assert!(window.try_find("dialog-cancel-telemetry-consent").is_some());
        })
        .unwrap();
    }

    #[my_gpui_kit::test]
    fn click_send_without_agent_keeps_composer_draft(cx: &mut my_gpui_kit::TestAppContext) {
        use my_gpui_kit::{size, test::TestWindowExt as _, AnyWindowHandle, AppContext as _};
        let temp = tempfile::tempdir().unwrap();
        let dirs = host::AppDirs::new(
            "gpui-send-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let _ = omp_core::telemetry::acknowledge_consent(&dirs, false);
        crate::install_runtime(dirs.clone());
        cx.update(|app| my_gpui_kit::init(app));
        let geometry = WindowGeometryStore::new(temp.path().join("windows.json"));
        let status = StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let app_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let app_build = app_cell.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let app = cx.new(|cx| OmpDesktopApp::new(window, cx, status));
                *app_build.borrow_mut() = Some(app.clone());
                my_gpui_kit::component::Root::new(app, window, cx)
            })
            .into();
        let app = app_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        // 并发用例可能改写全局 host 目录，导致首次启动弹窗（遥测同意等）出现；先关掉再走后续点击。
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for id in [
                "dialog-cancel-telemetry-consent",
                "dialog-cancel-abnormal-sessions",
                "dialog-cancel-omp-install-guide",
            ] {
                if window.try_find(id).is_some() {
                    window.click(id, cx);
                }
            }
            window.render_frame(cx);
        })
        .unwrap();
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        app.update(cx, |app, cx| {
            let workbench = app.workbench.as_ref().unwrap().clone();
            workbench.update(cx, |workbench, cx| {
                workbench.new_session("F:/demo".into(), cx);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("session-composer").is_some());
        })
        .unwrap();
        app.update(cx, |app, cx| {
            let workbench = app.workbench.as_ref().unwrap().clone();
            workbench.update(cx, |workbench, cx| {
                workbench.set_draft("GPUI-SEND-TEST".into(), cx);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let app = app.clone();
            app.update(cx, |app, cx| {
                let workbench = app.workbench.as_ref().unwrap().clone();
                let input = workbench.read(cx).composer.clone().unwrap();
                input.update(cx, |input, cx| {
                    input.set_value("GPUI-SEND-TEST", window, cx);
                });
                assert_eq!(input.read(cx).value(), "GPUI-SEND-TEST");
            });
            window.render_frame(cx);
            assert!(window.try_find("welcome-send").is_some());
            window.click("welcome-send", cx);
        })
        .unwrap();
        cx.run_until_parked();
        for _ in 0..50 {
            app.update(cx, |app, cx| {
                if let Some(workbench) = &app.workbench {
                    workbench.update(cx, |workbench, cx| {
                        workbench.tick(cx);
                    });
                }
            });
            cx.run_until_parked();
            let restored = app.update(cx, |app, cx| {
                app.workbench
                    .as_ref()
                    .is_some_and(|workbench| workbench.read(cx).pending_draft.is_some())
            });
            if restored {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            app.update(cx, |app, cx| {
                let workbench = app.workbench.as_ref().unwrap().clone();
                let workbench = workbench.read(cx);
                let input = workbench.composer.as_ref().unwrap();
                assert_eq!(input.read(cx).value(), "GPUI-SEND-TEST");
                assert!(!workbench.pending_clear);
                assert!(workbench
                    .drafts
                    .values()
                    .any(|draft| draft == "GPUI-SEND-TEST"));
                assert!(workbench.running.values().all(|running| !*running));
            });
        })
        .unwrap();
        let task_id = app.update(cx, |app, cx| {
            app.workbench
                .as_ref()
                .unwrap()
                .read(cx)
                .active_id
                .clone()
                .unwrap()
        });
        app.update(cx, |app, cx| {
            let workbench = app.workbench.as_ref().unwrap().clone();
            workbench.update(cx, |workbench, _| {
                workbench.approvals = vec![
                    crate::session_actor::PendingApproval {
                        task_id: task_id.clone(),
                        request: serde_json::json!({"id": "a1", "method": "confirm"}),
                        received_at_ms: 0,
                    },
                    crate::session_actor::PendingApproval {
                        task_id: task_id.clone(),
                        request: serde_json::json!({"id": "a2", "method": "confirm"}),
                        received_at_ms: 0,
                    },
                    crate::session_actor::PendingApproval {
                        task_id: "other-session".into(),
                        request: serde_json::json!({"id": "a3", "method": "confirm"}),
                        received_at_ms: 0,
                    },
                ];
            });
        });
        app.update(cx, |app, cx| {
            let workbench = app.workbench.as_ref().unwrap().clone();
            workbench.update(cx, |workbench, _| {
                assert_eq!(workbench.approvals.len(), 3);
                assert_eq!(workbench.active_approval().unwrap().request["id"], "a1");
                workbench.active_id = None;
                assert_eq!(workbench.active_approval().unwrap().request["id"], "a1");
                workbench.active_id = Some("other-session".into());
                assert_eq!(workbench.active_approval().unwrap().request["id"], "a3");
                workbench.active_id = Some(task_id);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("dialog-cancel-approval-a1").is_some());
            window.click("dialog-cancel-approval-a1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        app.update(cx, |app, cx| {
            let workbench = app.workbench.as_ref().unwrap().clone();
            workbench.update(cx, |workbench, _| {
                assert!(workbench
                    .approvals
                    .iter()
                    .all(|approval| approval.request["id"] != "a1"));
            });
        });
    }

    #[test]
    fn branch_suggestion_is_cleaned() {
        let name = crate::project_ops::sanitize_branch_name("分支名：Feature/Add Login");
        assert_eq!(name, "feature/add");
        assert!(crate::project_ops::valid_branch(&name).is_ok());
    }

    #[test]
    fn tray_icon_has_the_required_rgba_shape() {
        let icon = tray_icon();
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
        assert_eq!(icon.width, 32);
        assert_eq!(icon.height, 32);
        // 嵌入的 PNG 必须真的被解码出不透明像素，而不是空白占位。
        assert!(icon.rgba.iter().skip(3).step_by(4).any(|alpha| *alpha > 0));
        // 行序需预翻转，抵消 my-gpui-shell create_icon 的行翻转。
        let source = image::load_from_memory(include_bytes!("../icons/32x32.png"))
            .unwrap()
            .to_rgba8();
        let stride = icon.width as usize * 4;
        assert_eq!(
            &icon.rgba[..stride],
            &source.as_raw()[source.as_raw().len() - stride..]
        );
    }

    /// 聚焦会话输入框并打开 CapsLock 后，底部出现提示条；
    /// 关掉 CapsLock 后提示条消失。
    #[my_gpui_kit::test]
    fn capslock_hint_banner_follows_focus_and_capslock_state(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::{size, test::TestWindowExt as _, AnyWindowHandle, AppContext as _};
        use my_gpui_kit::InputEvent as _;
        let temp = tempfile::tempdir().unwrap();
        let dirs = host::AppDirs::new(
            "gpui-capslock-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let _ = omp_core::telemetry::acknowledge_consent(&dirs, false);
        crate::install_runtime(dirs.clone());
        cx.update(|app| my_gpui_kit::init(app));
        let status = StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let app_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let app_build = app_cell.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let app = cx.new(|cx| OmpDesktopApp::new(window, cx, status));
                *app_build.borrow_mut() = Some(app.clone());
                my_gpui_kit::component::Root::new(app, window, cx)
            })
            .into();
        let app = app_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for id in [
                "dialog-cancel-telemetry-consent",
                "dialog-cancel-abnormal-sessions",
                "dialog-cancel-omp-install-guide",
            ] {
                if window.try_find(id).is_some() {
                    window.click(id, cx);
                }
            }
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();

        // 打开一个会话，让底部输入框存在。
        app.update(cx, |app, cx| {
            let workbench = app.workbench.as_ref().unwrap().clone();
            workbench.update(cx, |workbench, cx| {
                workbench.new_session("F:/demo".into(), cx);
            });
        });
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            assert!(window.try_find("session-composer").is_some());
        })
        .unwrap();

        // 把焦点交给会话输入框。
        cx.update_window(window, |_, window, cx| {
            let app = app.clone();
            app.update(cx, |app, cx| {
                let workbench = app.workbench.as_ref().unwrap().clone();
                let input = workbench.read(cx).composer.clone().unwrap();
                let focus = input.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();

        // 大写开启：应出现提示条。
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::ModifiersChanged(gpui::ModifiersChangedEvent {
                    modifiers: gpui::Modifiers::none(),
                    capslock: gpui::Capslock { on: true },
                }),
                cx,
            );
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find(crate::capslock_banner::BANNER_ID).is_some(),
                "聚焦输入框且 CapsLock 开启时应展示提示条"
            );
        })
        .unwrap();

        // 关掉大写：提示条应消失。
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::ModifiersChanged(gpui::ModifiersChangedEvent {
                    modifiers: gpui::Modifiers::none(),
                    capslock: gpui::Capslock { on: false },
                }),
                cx,
            );
            window.render_frame(cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find(crate::capslock_banner::BANNER_ID).is_none(),
                "关闭 CapsLock 后提示条应消失"
            );
        })
        .unwrap();
    }

    /// 确认 AI 生成的分支名后，应选中新分支并立即发起问题（新建会话 → AI 生成分支 →
    /// 用户确认 → 建分支并发送问题）。用非 git 临时目录观察发起链路：确认后会尝试
    /// 建 worktree 并报「工作树创建失败」，而未确认前 error 为空。
    #[my_gpui_kit::test]
    fn ai_branch_confirm_creates_branch_and_sends_question(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::{size, test::TestWindowExt as _, AnyWindowHandle, AppContext as _};
        let temp = tempfile::tempdir().unwrap();
        let dirs = host::AppDirs::new(
            "gpui-ai-branch-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let _ = omp_core::telemetry::acknowledge_consent(&dirs, false);
        crate::install_runtime(dirs.clone());
        cx.update(|app| my_gpui_kit::init(app));
        let status = StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: InstallState::Ready,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        let app_cell = std::rc::Rc::new(std::cell::RefCell::new(None));
        let app_build = app_cell.clone();
        let window: AnyWindowHandle = cx
            .open_window(size(px(1280.0), px(800.0)), |window, cx| {
                let app = cx.new(|cx| OmpDesktopApp::new(window, cx, status));
                *app_build.borrow_mut() = Some(app.clone());
                my_gpui_kit::component::Root::new(app, window, cx)
            })
            .into();
        let app = app_cell.borrow().clone().unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for id in [
                "dialog-cancel-telemetry-consent",
                "dialog-cancel-abnormal-sessions",
                "dialog-cancel-omp-install-guide",
            ] {
                if window.try_find(id).is_some() {
                    window.click(id, cx);
                }
            }
            window.render_frame(cx);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();

        // 欢迎页：问题在输入框里，AI 生成的分支名等待用户确认。
        let project = temp.path().to_string_lossy().into_owned();
        app.update(cx, |app, cx| {
            let workbench = app.workbench.as_ref().unwrap().clone();
            workbench.update(cx, |workbench, cx| {
                workbench.active_cwd = Some(project);
                workbench.set_draft("修复登录问题".into(), cx);
            });
            app.pending_ai_branch = Some("feat/login".into());
            cx.notify();
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx); // 应用 pending_draft 并弹出确认框
            window.render_frame(cx); // overlay host 画出确认框
            let dialog_id = my_gpui_kit::services::overlay_state(cx)
                .read(cx)
                .dialog
                .as_ref()
                .map(|dialog| dialog.id)
                .expect("确认 AI 分支名对话框应已入队");
            window.click(format!("overlay-confirm-{dialog_id}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        app.update(cx, |app, cx| {
            let workbench = app.workbench.as_ref().unwrap().clone();
            let workbench = workbench.read(cx);
            assert_eq!(workbench.selected_branch.as_deref(), Some("feat/login"));
            assert_eq!(
                workbench.selected_branch_mode,
                crate::project_ops::WorktreeMode::New
            );
            assert!(
                workbench
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("工作树创建失败")),
                "确认分支名后应直接发起问题（非 git 目录会报建 worktree 失败），实际 error={:?}",
                workbench.error
            );
        });
    }
}
