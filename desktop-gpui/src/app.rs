use std::path::PathBuf;

use my_gpui_kit::{
    div, px, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use my_gpui_shell::{TrayBridge, TrayError, TrayEvent, TrayIcon, TrayOptions, WindowGeometryStore};
use omp_core::host;

use crate::workbench::UiEvent;
use crate::APP_VERSION;

struct SidebarResize;
struct SidebarResizeGhost;

fn open_path(path: &std::path::Path) -> Result<(), String> {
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

fn open_in_vs_code(cwd: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "code", cwd])
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("用 VS Code 打开目录失败：{error}"))
    }
    #[cfg(not(windows))]
    {
        let _ = cwd;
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

#[derive(Clone, Debug)]
pub struct StatusSnapshot {
    pub app_version: &'static str,
    pub omp_version: String,
    pub omp_executable: Option<String>,
    pub install_state: InstallState,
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
        Self {
            app_version,
            omp_version,
            omp_executable: executable,
            install_state,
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
}

pub struct OmpDesktopApp {
    window: my_gpui_kit::AnyWindowHandle,
    pub status: StatusSnapshot,
    pub geometry: WindowGeometryStore,
    _appearance: Option<my_gpui_kit::Subscription>,
    _geometry_observer: Option<my_gpui_kit::Subscription>,
    _tray: Option<TrayBridge>,
    workbench: Option<Entity<crate::workbench::Workbench>>,
    settings: Option<Entity<crate::settings::state::SettingsState>>,
    dialogs: Option<Entity<crate::dialogs::Dialogs>>,
    goal_dialog: Option<Entity<crate::goal_dialog::GoalDialog>>,
    git_dialog: Option<Entity<crate::git_dialog::GitDialog>>,
    _git_subscription: Option<Subscription>,
    pending_ai_branch: Option<String>,
    sidebar: Option<Entity<crate::sidebar_view::SidebarView>>,
    _ui_subscription: Option<Subscription>,
    _settings_subscription: Option<Subscription>,
    frame_scheduled: bool,
    sidebar_drawer: bool,
    sidebar_resize: Option<(f32, f32)>,
    pending_focus_search: bool,
    main_width: f32,
}

impl OmpDesktopApp {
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
        let settings = cx.new(|_| crate::settings::state::SettingsState::new(dirs, status.clone()));
        let values = settings.read(cx).values.clone();
        crate::settings::view::apply_kit(&values, cx);
        Self {
            window: window.window_handle(),
            status,
            geometry,
            _appearance: Some(appearance),
            _geometry_observer: geometry_observer,
            _tray: None,
            workbench: None,
            settings: Some(settings),
            dialogs: None,
            goal_dialog: None,
            git_dialog: None,
            _git_subscription: None,
            pending_ai_branch: None,
            sidebar: None,
            _ui_subscription: None,
            _settings_subscription: None,
            frame_scheduled: false,
            sidebar_drawer: false,
            sidebar_resize: None,
            pending_focus_search: false,
            main_width: 1020.0,
        }
    }

    pub fn observe_geometry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._geometry_observer = Some(cx.observe_window_bounds(window, |app, window, _| {
            let _ = app.geometry.persist_window("main", window);
        }));
    }

    pub fn install_tray(&mut self, main: my_gpui_kit::AnyWindowHandle, cx: &mut App) {
        self._tray = match TrayBridge::new(
            cx,
            TrayOptions {
                tooltip: format!("{} {}", crate::APP_TITLE, APP_VERSION),
                icon: Some(tray_icon()),
            },
            move |event, cx| match event {
                TrayEvent::LeftClick(anchor) => {
                    let _ = main.update(cx, |_, window, _| window.activate_window());
                    open_tray_menu(cx, main, anchor);
                }
                TrayEvent::RightClick(anchor) => {
                    open_tray_menu(cx, main, anchor);
                }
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
    let width = 32;
    let height = 32;
    let mut rgba = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            let inside = (dx * dx + dy * dy) < 13.0 * 13.0 && !(dx.abs() < 3.0 && dy.abs() < 10.0);
            if inside {
                let offset = (y * width + x) * 4;
                rgba[offset..offset + 4].copy_from_slice(&[54, 211, 153, 255]);
            }
        }
    }
    TrayIcon::from_rgba(width as u32, height as u32, rgba)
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
                        let _ = main.update(cx, |_, window, _| window.activate_window());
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
            let workbench: Entity<crate::workbench::Workbench> =
                window.use_keyed_state("omp-workbench", cx, |_, cx| {
                    crate::workbench::Workbench::new(host::host().dirs().clone(), status)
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
            self.sidebar = Some(sidebar);
            let dialogs = cx.new(|cx| {
                crate::dialogs::Dialogs::new(host::host().dirs().clone(), self.status.clone(), cx)
            });
            self.dialogs = Some(dialogs);
            if let Some(dialogs) = &self.dialogs {
                dialogs.update(cx, |dialogs, cx| {
                    dialogs.set_settings(
                        self.settings
                            .as_ref()
                            .expect("settings initialized")
                            .clone(),
                        cx,
                    )
                });
            }
            let goal_dialog =
                cx.new(|cx| crate::goal_dialog::GoalDialog::new(workbench.clone(), window, cx));
            self.goal_dialog = Some(goal_dialog);
            let git_dialog =
                cx.new(|cx| crate::git_dialog::GitDialog::new(workbench.clone(), window, cx));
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
                |_: &mut Self,
                 _: Entity<crate::settings::state::SettingsState>,
                 cx: &mut Context<Self>| {
                    cx.notify();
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
        if !self.frame_scheduled {
            self.frame_scheduled = true;
            self.schedule_frame(cx);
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
                    if let (Some(wb), Ok(())) = (
                        weak.upgrade(),
                        crate::project_ops::valid_branch(value.trim()),
                    ) {
                        wb.update(cx, |wb, cx| {
                            wb.select_new_branch(value.trim().to_string());
                            wb.worktree = true;
                            cx.notify();
                        });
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
            .children(self.goal_dialog.clone())
            .children(self.git_dialog.clone());
        div()
            .size_full()
            .flex()
            .id("omp-root")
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
    }
}

impl OmpDesktopApp {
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

    fn schedule_frame(&mut self, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |app, cx| {
                    if let Some(settings) = &app.settings {
                        settings.update(cx, |settings, cx| settings.poll_proxy(cx));
                    }
                    if let Some(sidebar) = &app.sidebar {
                        sidebar.update(cx, |sidebar, cx| sidebar.tick(cx));
                    }
                    app.schedule_frame(cx);
                });
            }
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
        if let E::TurnFinished(_) = &event {
            let enabled = self
                .settings
                .as_ref()
                .expect("settings initialized")
                .read(cx)
                .values
                .done_notice_enabled;
            crate::completion_notice::notify_if_needed(enabled, window.is_window_active(), window);
            return;
        }
        let dialog = match &event {
            E::OpenTerminal => Some(crate::dialogs::DialogKind::Terminal),
            E::OpenAgents => Some(crate::dialogs::DialogKind::Agents),
            E::OpenUsage | E::OpenStats => Some(crate::dialogs::DialogKind::Usage),
            E::Search | E::OpenRunning => Some(crate::dialogs::DialogKind::History),
            E::ManageModels => Some(crate::dialogs::DialogKind::Models),
            E::OpenSettings => Some(crate::dialogs::DialogKind::Settings),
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
            E::CloseDiagnostics => workbench.update(cx, |wb, _| wb.diagnostics = false),
            E::RefreshCatalog => workbench.update(cx, |wb, cx| wb.refresh(cx)),
            E::Stop => workbench.update(cx, |wb, cx| wb.stop(cx)),
            E::Send => workbench.update(cx, |wb, cx| wb.send(cx)),
            E::UsePrompt(text) => workbench.update(cx, |wb, cx| wb.set_draft(text, cx)),
            E::SetModel(value) => workbench.update(cx, |wb, cx| {
                wb.set_model(value);
                cx.notify();
            }),
            E::SetThinking(value) => workbench.update(cx, |wb, _| wb.thinking = value),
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
            E::SetFastMode(value) => workbench.update(cx, |wb, _| {
                if let Some(task_id) = wb.active_id.clone() {
                    wb.actor.send(crate::session_actor::Command::SetFastMode {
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
                        if let (Some(path), Some(wb)) = (path, weak.upgrade()) {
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
            E::ToggleWorktree => workbench.update(cx, |wb, cx| {
                wb.worktree = !wb.worktree;
                cx.notify();
            }),
            E::ToggleLean => workbench.update(cx, |wb, cx| {
                wb.lean = !wb.lean;
                if wb.lean {
                    wb.thinking = "中".into();
                }
                cx.notify();
            }),
            E::SelectPersona(id) => workbench.update(cx, |wb, cx| wb.select_persona(id, cx)),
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
                            let name = crate::project_ops::unique_branch_name(
                                &crate::project_ops::sanitize_branch_name(&raw),
                                &taken,
                            );
                            if let Err(error) = crate::project_ops::valid_branch(&name) {
                                my_gpui_kit::services::toast(
                                    cx,
                                    error,
                                    my_gpui_kit::services::ToastOptions {
                                        kind: Some(my_gpui_kit::services::FeedbackKind::Error),
                                        ..Default::default()
                                    },
                                );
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
                        Err(error) => my_gpui_kit::services::toast(
                            cx,
                            error,
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(my_gpui_kit::services::FeedbackKind::Error),
                                ..Default::default()
                            },
                        ),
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
                        if let Err(error) = crate::project_ops::valid_branch(value.trim()) {
                            my_gpui_kit::services::toast(
                                cx,
                                error,
                                my_gpui_kit::services::ToastOptions {
                                    kind: Some(my_gpui_kit::services::FeedbackKind::Error),
                                    ..Default::default()
                                },
                            );
                            return;
                        }
                        wb.update(cx, |wb, cx| {
                            wb.select_new_branch(value.trim().to_string());
                            wb.worktree = true;
                            cx.notify();
                        });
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
            E::EditMaxCost => {
                let initial = workbench
                    .read(cx)
                    .max_cost
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                let weak = weak.clone();
                my_gpui_kit::prompt_dialog(
                    window,
                    cx,
                    my_gpui_kit::PromptDialogOptions {
                        title: "会话费用上限".into(),
                        message: "输入大于 0 的美元金额，留空表示不限".into(),
                        default_value: initial,
                        confirm_button_text: None,
                        cancel_button_text: None,
                    },
                    move |value, _, cx| {
                        if let Some(wb) = weak.upgrade() {
                            wb.update(cx, |wb, cx| {
                                let value = value.trim();
                                wb.max_cost = if value.is_empty() {
                                    None
                                } else {
                                    match value.parse::<f64>() {
                                        Ok(v) if v.is_finite() && v > 0.0 => Some(v),
                                        _ => {
                                            wb.error = Some("费用上限必须是大于 0 的金额".into());
                                            None
                                        }
                                    }
                                };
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
            E::RemoveImage(index) => workbench.update(cx, |wb, _| {
                wb.images.remove(index);
            }),
            E::AcceptCompletion(index) => {
                workbench.update(cx, |wb, cx| wb.accept_completion(index, cx))
            }
            E::CloseCompletion => workbench.update(cx, |wb, _| wb.completion = Default::default()),
            E::OpenGit => {
                if let Some(dialog) = &self.git_dialog {
                    dialog.update(cx, |dialog, cx| dialog.show(cx));
                }
            }
            E::OpenSidePanel(panel) => {
                let panel = panel.clone();
                workbench.update(cx, |wb, cx| {
                    wb.side_panel = Some(panel);
                    cx.notify();
                });
            }
            E::CloseSidePanel => workbench.update(cx, |wb, cx| {
                wb.side_panel = None;
                cx.notify();
            }),
            E::ToggleTerminalDock => workbench.update(cx, |wb, cx| {
                wb.terminal_dock = !wb.terminal_dock;
                cx.notify();
            }),
            E::ToggleTaskHud => workbench.update(cx, |wb, cx| {
                wb.task_hud_collapsed = !wb.task_hud_collapsed;
                cx.notify();
            }),
            E::ToggleSessionDetails => workbench.update(cx, |wb, cx| {
                wb.info_expanded = true;
                wb.side_panel = Some(crate::workbench::SidePanel::Changes);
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
            E::OpenSessionStats => workbench.update(cx, |wb, cx| {
                wb.stats_open = true;
                cx.notify();
            }),
            E::OpenFeedback => {
                if let Some(dialogs) = &self.dialogs {
                    dialogs.update(cx, |dialogs, cx| {
                        dialogs.open(crate::dialogs::DialogKind::Feedback, cx)
                    });
                    cx.notify();
                }
            }
            E::OpenFileTree => workbench.update(cx, |wb, cx| {
                wb.side_panel = Some(crate::workbench::SidePanel::Files);
                cx.notify();
            }),
            E::LocateFile(path) => workbench.update(cx, |wb, cx| {
                wb.preview_file = Some((path.clone(), None));
                wb.side_panel = Some(crate::workbench::SidePanel::Preview);
                cx.notify();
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
            E::RpcResult { .. } | E::Frame { .. } => {}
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
            E::ToggleInfoBar => workbench.update(cx, |wb, _| wb.info_expanded = !wb.info_expanded),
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
            | E::OpenUsage
            | E::OpenStats
            | E::Search
            | E::OpenRunning => unreachable!(),
            E::OpenPrompts => {
                let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
                self.show_sidebar_panel(crate::sidebar_view::Panel::Prompt(cwd), cx);
            }
            E::Attach => {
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
                        let Some(paths) = paths else { return };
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
        crate::install_runtime(dirs.clone());
        cx.update(|app| my_gpui_kit::init(app));
        let geometry = WindowGeometryStore::new(temp.path().join("windows.json"));
        let status = StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: Some("omp.exe".into()),
            install_state: InstallState::Ready,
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
                    },
                    crate::session_actor::PendingApproval {
                        task_id: task_id.clone(),
                        request: serde_json::json!({"id": "a2", "method": "confirm"}),
                    },
                    crate::session_actor::PendingApproval {
                        task_id: "other-session".into(),
                        request: serde_json::json!({"id": "a3", "method": "confirm"}),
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
        assert_eq!(name, "feature/add-login");
        assert!(crate::project_ops::valid_branch(&name).is_ok());
    }

    #[test]
    fn tray_icon_has_the_required_rgba_shape() {
        let icon = tray_icon();
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
        assert_eq!(icon.width, 32);
        assert_eq!(icon.height, 32);
    }
}
