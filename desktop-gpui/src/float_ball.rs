//! 桌面悬浮球：独立 64×64 透明置顶小窗（对齐 Tauri `views/float-ball`）。
//!
//! - 左键拖拽移动（后台移动线程 `SetWindowPos` 跟随系统光标），位置持久化到 `gpui-windows.json`；
//! - 悬停弹出配额面板；单击固定/取消固定（右上角小亮点）；双击唤起主窗口；
//! - 右键菜单：显示主界面 / 固定 / 隐藏悬浮球；
//! - GPUI 端暂未接入配额查询适配器：无配额数据时球心显示脉冲点。
//!
//! 悬浮球窗口由 `app.rs` 按设置 `appearance.floating.ball` 打开/关闭；面板与菜单
//! 各自是独立的 PopUp 小窗（球窗只有 64×64，窗口内浮层会被边界裁掉）。
//!
//! 不用 `my_gpui_shell::begin_window_move`（`SC_MOVE` 模态循环）：它在 GPUI 的
//! 鼠标事件回调里同步泵消息，会让重入的定时器任务在外层窗口借用未释放时再借
//! `App`（`RefCell already borrowed` 直接 panic 崩溃），且会吞掉配对的 mouse-up。
//! 这里由独立移动线程调用 `SetWindowPos` 拖拽窗口；悬停判定用定时轮询系统光标位置
//! （`GetCursorPos`）而不是 GPUI 的 hover 事件，对拖拽/点击后的悬停同样可靠。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::{
    div, linear_color_stop, linear_gradient, point, px, size, AnyWindowHandle, App,
    AppContext as _, Bounds, Context, DispatchPhase, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Point, Pixels, Render, Role, Size, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, TestSupportExt as _, WeakEntity, Window, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions,
};
use my_gpui_shell::{
    WindowGeometry, WindowGeometryStore, close_floating_window, desktop_panel_bounds,
    visible_bounds_for,
};
use omp_core::host::AppDirs;

use crate::settings::state::{SettingsEvent, SettingsState};
use crate::workbench::{UiEvent, Workbench};

/// 悬浮球在 `gpui-windows.json` 中的几何键。
pub const WINDOW_KEY: &str = "float-ball";
/// 悬浮球窗口边长（球体 52 + 四周各 6 透明边）。
const WINDOW_SIDE: f32 = 64.0;
/// 球体直径。
const BALL_SIDE: f32 = 52.0;
/// 球体在窗口内的透明边距。
const BALL_INSET: f32 = (WINDOW_SIDE - BALL_SIDE) / 2.0;
/// 面板/菜单卡片与球体之间的间隙。
const PANEL_GAP: f32 = 8.0;
/// 面板窗口透明阴影边距（与 my-gpui-shell 的 PANEL_WINDOW_PAD 一致）。
const PANEL_PAD: f32 = 8.0;
/// 鼠标离开球与面板后延迟收起面板的时长。
const HIDE_DELAY_MS: u64 = 250;
/// 单击判定窗口：双击时取消挂起的固定动作。
const CLICK_DELAY_MS: u64 = 260;
/// 轮询节拍（脉冲 + 光标位置悬停判定）。
const TICK_MS: u64 = 50;
/// 脉冲周期。
const PULSE_PERIOD_MS: f32 = 1600.0;

/// 球窗与面板窗共享的悬停/固定状态（都在 UI 线程上访问）。
#[derive(Default)]
struct PanelState {
    handle: Option<AnyWindowHandle>,
    /// 面板窗口的逻辑边界（含透明阴影边距），用于光标悬停判定。
    panel_bounds: Option<Bounds<Pixels>>,
    opening: bool,
    ball_hovered: bool,
    panel_hovered: bool,
    pinned: bool,
    outside_since: Option<Instant>,
    panel_view: Option<WeakEntity<FloatBallPanelView>>,
    /// 拖拽开始后抑制悬停弹出面板，直到光标离开球体。
    suppressed: bool,
    /// 右键菜单打开期间不弹悬停面板。
    menu_open: bool,
}

/// 悬浮球窗口句柄：关闭时连同面板一起收起。
#[derive(Clone)]
pub struct FloatBallHandle {
    ball: AnyWindowHandle,
    state: Rc<RefCell<PanelState>>,
}

impl FloatBallHandle {
    /// 悬浮球窗口本身。
    pub fn window(&self) -> AnyWindowHandle {
        self.ball
    }

    /// 关闭面板（如果开着）与悬浮球窗口。
    pub fn close(&self, cx: &mut App) {
        let panel = {
            let mut state = self.state.borrow_mut();
            state.ball_hovered = false;
            state.panel_hovered = false;
            state.opening = false;
            state.panel_bounds = None;
            state.outside_since = None;
            state.panel_view = None;
            state.handle.take()
        };
        if let Some(panel) = panel {
            close_floating_window(panel, cx);
        }
        close_floating_window(self.ball, cx);
    }
}

/// 默认位置：主屏可见区域（不含任务栏）右下角，留 24px 边距。
pub fn default_float_ball_bounds(cx: &App) -> Bounds<Pixels> {
    let visible = cx
        .primary_display()
        .or_else(|| cx.displays().into_iter().next())
        .map(|display| display.visible_bounds());
    let side = size(px(WINDOW_SIDE), px(WINDOW_SIDE));
    match visible {
        Some(visible) => {
            let margin = px(24.0);
            let x = visible.origin.x + visible.size.width - side.width - margin;
            let y = visible.origin.y + visible.size.height - side.height - margin;
            Bounds::new(point(x, y), side)
        }
        None => Bounds::new(point(px(24.0), px(24.0)), side),
    }
}

/// 读取上次拖拽保存的位置并夹回可见区域；没有记录时回落右下角默认位。
fn restored_bounds(cx: &App, geometry: &WindowGeometryStore) -> Bounds<Pixels> {
    let fallback = default_float_ball_bounds(cx);
    let Some(saved) = geometry.load(WINDOW_KEY) else {
        return fallback;
    };
    let side = size(px(WINDOW_SIDE), px(WINDOW_SIDE));
    let saved = Bounds::new(saved.bounds.origin, side);
    let visible = visible_bounds_for(cx, saved);
    my_gpui_shell::correct_bounds(saved, visible, px(24.0))
}

fn ball_bounds_of(window_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(
            window_bounds.origin.x + px(BALL_INSET),
            window_bounds.origin.y + px(BALL_INSET),
        ),
        size(px(BALL_SIDE), px(BALL_SIDE)),
    )
}

/// 配额面板卡片尺寸：随启用配额源数量增长（最多展示 4 条）。
fn panel_card_size(source_count: usize) -> Size<Pixels> {
    let rows = source_count.min(4);
    let list_height = if rows == 0 {
        18.0
    } else {
        rows as f32 * 34.0 + rows.saturating_sub(1) as f32 * 8.0
    };
    // 上下内边距 24 + 标题 18 + 列表 + 说明 32 + 按钮 28 + 四个间距 32 + 余量 6
    let height = 24.0 + 18.0 + list_height + 32.0 + 28.0 + 32.0 + 6.0;
    size(px(260.0), px(height))
}

fn menu_card_size() -> Size<Pixels> {
    size(px(148.0), px(100.0))
}

/// 脉冲亮度 0..1（无配额数据时的球心小点）。
fn pulse_level(phase: f32) -> f32 {
    let wave = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
    0.5 + wave * 0.5
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct QuotaSourceRow {
    name: String,
    preset: String,
}

fn enabled_quota_sources(dirs: &AppDirs) -> Vec<QuotaSourceRow> {
    omp_core::quota::load_sources(dirs)
        .unwrap_or_default()
        .into_iter()
        .filter(|source| source.enabled)
        .map(|source| {
            let name = if source.provider_name.trim().is_empty() {
                source.provider_id.trim().to_string()
            } else {
                source.provider_name.trim().to_string()
            };
            QuotaSourceRow {
                name,
                preset: source.preset.trim().to_string(),
            }
        })
        .collect()
}

/// 系统光标位置（逻辑像素）；非 Windows 返回 None（不做轮询悬停判定）。
#[cfg(target_os = "windows")]
fn cursor_logical_position(scale: f32) -> Option<my_gpui_kit::Point<Pixels>> {
    let mut cursor = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    // SAFETY: `cursor` 是有效的 POINT 出参，GetCursorPos 只写入它。
    let ok = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor) };
    if ok == 0 {
        return None;
    }
    let scale = if scale > 0.0 { scale } else { 1.0 };
    Some(point(px(cursor.x as f32 / scale), px(cursor.y as f32 / scale)))
}

#[cfg(target_os = "windows")]
fn left_button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    // SAFETY: GetAsyncKeyState 只查询全局按键状态，无指针参数。
    let state = unsafe { GetAsyncKeyState(VK_LBUTTON as i32) };
    (state as u16 & 0x8000) != 0
}

#[cfg(not(target_os = "windows"))]
fn left_button_down() -> bool {
    true
}

#[cfg(not(target_os = "windows"))]
fn cursor_logical_position(_scale: f32) -> Option<my_gpui_kit::Point<Pixels>> {
    None
}

/// 去掉 Windows 给 PopUp 窗口自动补上的标题栏框架。
///
/// `gpui_platform_windows` 用 `dwstyle = 0` 创建 `WindowKind::PopUp`，Windows 会把顶层
/// 窗口补成 `WS_CAPTION` 并加上 `WS_EX_WINDOWEDGE`，DWM 于是在透明窗口四周画一圈暗色
/// 阴影/边框，窗口矩形也比客户区大 11px（悬浮球外面出现「透明框」）。这里换成
/// `WS_POPUP`、关掉非客户区渲染，再由 `shrink_popup_to_client` 把窗口矩形收回客户区。
#[cfg(target_os = "windows")]
fn strip_popup_frame(hwnd: isize) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, GWL_STYLE, WS_CAPTION,
        WS_EX_WINDOWEDGE, WS_POPUP, WS_THICKFRAME,
    };
    let hwnd = hwnd as *mut core::ffi::c_void;
    // SAFETY: hwnd 是当前窗口句柄；调用发生在窗口创建后、首次绘制前，同线程。
    // 只改样式与 DWM 属性，不发窗口消息，可以在 open_window 的构建回调里同步调用。
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let style = (style & !(WS_CAPTION as isize | WS_THICKFRAME as isize)) | WS_POPUP as isize;
        let ex_style = ex_style & !(WS_EX_WINDOWEDGE as isize);
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style);
        let disabled: i32 = DWMNCRP_DISABLED;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY as u32,
            &disabled as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// 把已去掉边框的窗口矩形收回原客户区的位置与大小。
///
/// 不能放在 `open_window` 的构建回调里同步执行：`SetWindowPos` 会同步触发
/// `WM_SIZE`/`WM_MOVE`，GPUI 的 resize/move 回调此时再借 `App` 会报
/// `RefCell already borrowed`。挪到下一轮主线程任务里执行。
#[cfg(target_os = "windows")]
fn shrink_popup_to_client(hwnd: isize) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER,
    };
    let hwnd = hwnd as *mut core::ffi::c_void;
    // SAFETY: hwnd 仍是同一窗口（窗口已关闭时这些调用只会失败并被忽略）。
    unsafe {
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetClientRect(hwnd, &mut client) == 0 {
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(hwnd, &mut origin) == 0 {
            return;
        }
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            origin.x,
            origin.y,
            client.right - client.left,
            client.bottom - client.top,
            SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// 窗口原生 HWND（仅 Windows；用于 `SetWindowPos` 拖拽）。
#[cfg(target_os = "windows")]
fn window_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // 显式走 trait 方法：`Window::window_handle()` 固有方法返回的是 GPUI 的 AnyWindowHandle。
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(not(target_os = "windows"))]
fn window_hwnd(_window: &Window) -> Option<isize> {
    None
}

/// 打开透明无边框置顶小窗（`WindowKind::PopUp`）。
///
/// 不用 `my_gpui_shell::open_floating_window`：它沿用 `WindowOptions::default()`
/// 的 `titlebar: Some(..)`，Windows 会给 PopUp 窗口留一条不可见的标题栏偏移
/// （窗口矩形比内容高出一截，还带深色底）。这里显式 `titlebar: None`，窗口矩形
/// 与内容 1:1 贴合，透明死区最小。
fn open_popup<V: Render>(
    bounds: Bounds<Pixels>,
    focus: bool,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<Result<(AnyWindowHandle, Entity<V>), String>> {
    // GPUI 恢复窗口时只拿 primary display 校验 bounds 是否在屏内；悬浮球/面板在副屏
    // 时校验失败会退回主屏 default_bounds（1536×1095），必须显式指定所在显示器。
    let display_id = {
        let center = bounds.center();
        cx.displays()
            .into_iter()
            .find(|display| display.bounds().contains(&center))
            .map(|display| display.id())
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        focus,
        is_resizable: false,
        is_movable: true,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        titlebar: None,
        ..Default::default()
    };
    // 不走 my_gpui_kit::open_window：它用默认 Root，gpui-component 的 WindowStateHost
    // 插件会给根表面铺不透明主题底色，透明 PopUp 窗口因此出现圆角黑底（悬浮球大黑边）。
    // 这里自己包一层 Root 并把背景覆盖成全透明，保留窗口自身透明通道。
    let built = Rc::new(RefCell::new(None));
    let built_in_window = built.clone();
    let window = cx.open_window(options, move |window, cx| {
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = window_hwnd(window) {
            strip_popup_frame(hwnd);
            cx.spawn(async move |_cx| shrink_popup_to_client(hwnd)).detach();
        }
        let view = build(window, cx);
        *built_in_window.borrow_mut() = Some(view.clone());
        cx.new(|cx| {
            my_gpui_kit::Root::new(view, window, cx).bg(my_gpui_kit::transparent_black())
        })
    });
    cx.spawn(async move |_cx| match window.await {
        Ok(window) => {
            let view = built
                .borrow_mut()
                .take()
                .ok_or_else(|| "窗口内容未创建".to_string())?;
            Ok((window.into(), view))
        }
        Err(error) => Err(format!("{error}")),
    })
}

/// 打开悬浮球窗口（透明、无边框、置顶、不进任务栏）。
pub fn open_float_ball(
    cx: &mut App,
    main: AnyWindowHandle,
    dirs: AppDirs,
    geometry: WindowGeometryStore,
    settings: Entity<SettingsState>,
    workbench: Option<WeakEntity<Workbench>>,
) -> Task<Result<FloatBallHandle, String>> {
    let bounds = restored_bounds(cx, &geometry);
    let state = Rc::new(RefCell::new(PanelState::default()));
    let view_state = state.clone();
    let task = open_popup(bounds, false, cx, move |window, cx| {
        let state = view_state.clone();
        let dirs = dirs.clone();
        let geometry = geometry.clone();
        let settings = settings.clone();
        let workbench = workbench.clone();
        let hwnd = window_hwnd(window);
        cx.new(|cx| {
            FloatBallView::new(
                main, dirs, geometry, settings, workbench, state, hwnd, cx,
            )
        })
    });
    let handle_state = state;
    cx.spawn(async move |_cx| match task.await {
        Ok((ball, _view)) => Ok(FloatBallHandle {
            ball,
            state: handle_state,
        }),
        Err(error) => Err(format!("打开悬浮球窗口失败：{error}")),
    })
}

/// 悬浮球窗口移动器：拖拽时由后台线程按最新目标调用 `SetWindowPos`。
///
/// 不能在 GPUI 的鼠标事件回调里直接 `SetWindowPos`：它会同步触发 `WM_MOVE`，
/// GPUI 的窗口回调此时再借 `App` 会报 `RefCell already borrowed`（每次移动一条
/// 错误日志）。跨线程调用由系统异步投递消息，既跟手又不重入。
struct WindowMover {
    #[cfg(target_os = "windows")]
    tx: std::sync::mpsc::Sender<(isize, i32, i32)>,
}

impl WindowMover {
    fn spawn() -> Self {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
            };
            let (tx, rx) = std::sync::mpsc::channel::<(isize, i32, i32)>();
            if let Err(error) = std::thread::Builder::new()
                .name("omp-float-ball-mover".into())
                .spawn(move || {
                    while let Ok(mut latest) = rx.recv() {
                        // 只保留最新目标：拖动过程中积压的中间位置直接丢弃。
                        while let Ok(next) = rx.try_recv() {
                            latest = next;
                        }
                        let (hwnd, x, y) = latest;
                        // SAFETY: hwnd 是悬浮球窗口句柄（窗口关闭后调用会失败并被忽略）；
                        // 只移动位置，不改尺寸/层级/激活态。
                        unsafe {
                            SetWindowPos(
                                hwnd as *mut core::ffi::c_void,
                                std::ptr::null_mut(),
                                x,
                                y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                })
            {
                log::warn!("创建悬浮球移动线程失败：{error}");
            }
            Self { tx }
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self {}
        }
    }

    fn move_to(&self, hwnd: Option<isize>, x: i32, y: i32) {
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = hwnd {
            let _ = self.tx.send((hwnd, x, y));
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (hwnd, x, y);
    }
}

/// 窗口矩形原点相对客户区原点的偏移（物理像素，用于把目标客户区位置换算成
/// `SetWindowPos` 的窗口矩形位置）。
#[cfg(target_os = "windows")]
fn window_offset_of(hwnd: Option<isize>, client_origin: Point<Pixels>, scale: f32) -> (i32, i32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let Some(hwnd) = hwnd else {
        return (0, 0);
    };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: hwnd 是悬浮球窗口句柄；rect 是有效出参。
    let ok = unsafe { GetWindowRect(hwnd as *mut core::ffi::c_void, &mut rect) };
    if ok == 0 {
        return (0, 0);
    }
    let x = (client_origin.x.as_f32() * scale).round() as i32;
    let y = (client_origin.y.as_f32() * scale).round() as i32;
    (rect.left - x, rect.top - y)
}

#[cfg(not(target_os = "windows"))]
fn window_offset_of(_hwnd: Option<isize>, _client_origin: Point<Pixels>, _scale: f32) -> (i32, i32) {
    (0, 0)
}

struct BallDrag {
    start_cursor: Point<Pixels>,
    start_origin: Point<Pixels>,
    moved: bool,
    window_offset: (i32, i32),
}

struct FloatBallView {
    main: AnyWindowHandle,
    dirs: AppDirs,
    geometry: WindowGeometryStore,
    settings: Entity<SettingsState>,
    workbench: Option<WeakEntity<Workbench>>,
    state: Rc<RefCell<PanelState>>,
    pinned: bool,
    pulse_phase: f32,
    click_generation: u64,
    last_bounds: Bounds<Pixels>,
    scale: f32,
    hwnd: Option<isize>,
    mover: WindowMover,
    drag: Option<BallDrag>,
}

impl FloatBallView {
    #[allow(clippy::too_many_arguments)]
    fn new(
        main: AnyWindowHandle,
        dirs: AppDirs,
        geometry: WindowGeometryStore,
        settings: Entity<SettingsState>,
        workbench: Option<WeakEntity<Workbench>>,
        state: Rc<RefCell<PanelState>>,
        hwnd: Option<isize>,
        cx: &mut Context<Self>,
    ) -> Self {
        let last_bounds = default_float_ball_bounds(cx);
        let view = Self {
            main,
            dirs,
            geometry,
            settings,
            workbench,
            state,
            pinned: false,
            pulse_phase: 0.0,
            click_generation: 0,
            last_bounds,
            scale: 1.0,
            hwnd,
            mover: WindowMover::spawn(),
            drag: None,
        };
        view.start_tick(cx);
        view
    }

    /// 轮询节拍：推进脉冲相位 + 按系统光标位置判定悬停（球/面板/外部）。
    /// 窗口关闭后 `upgrade` 失败，循环自行退出。
    fn start_tick(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(TICK_MS))
                .await;
            let Some(view) = this.upgrade() else {
                break;
            };
            view.update(cx, |this, cx| this.on_tick(cx));
        })
        .detach();
    }

    fn on_tick(&mut self, cx: &mut Context<Self>) {
        let cursor = cursor_logical_position(self.scale);
        let (panel_open, pinned) = {
            let state = self.state.borrow();
            (state.handle.is_some() || state.opening, state.pinned)
        };
        let over_ball = cursor
            .as_ref()
            .is_some_and(|cursor| ball_bounds_of(self.last_bounds).contains(cursor));
        // 空闲时保留轻量光标轮询，但不再为不可见的脉冲持续重绘窗口。
        if my_gpui_kit::motion_enabled(cx)
            && should_animate_pulse(over_ball, panel_open, pinned, self.drag.is_some())
        {
            self.pulse_phase =
                (self.pulse_phase + TICK_MS as f32 / PULSE_PERIOD_MS).fract();
            cx.notify();
        }
        if self.drag.is_some() {
            // 拖拽期间按系统光标兜底同步：即使窗口事件因快速拖动被合并或漏发，
            // 50ms 轮询也能把窗口拉回光标位置；鼠标已松开（up 事件丢失）则收尾。
            if left_button_down() {
                self.sync_drag_to_cursor(cx);
            } else if let Some(drag) = self.drag.take() {
                if drag.moved {
                    if let Err(error) = self.geometry.save(
                        WINDOW_KEY,
                        WindowGeometry::new(self.last_bounds, false),
                    ) {
                        log::warn!("保存悬浮球位置失败：{error}");
                    }
                    cx.notify();
                }
            }
        }
        let Some(cursor) = cursor else {
            return;
        };
        let over_ball = ball_bounds_of(self.last_bounds).contains(&cursor);
        let (panel_open, over_panel, pinned) = {
            let state = self.state.borrow();
            let panel_open = state.handle.is_some() || state.opening;
            let over_panel = state
                .panel_bounds
                .is_some_and(|bounds| bounds.contains(&cursor));
            (panel_open, over_panel, state.pinned)
        };
        if self.pinned != pinned {
            self.pinned = pinned;
            cx.notify();
        }
        let mut open_panel = false;
        let mut close_panel = false;
        let dragging = self.drag.is_some();
        {
            let mut state = self.state.borrow_mut();
            if !over_ball && !dragging {
                // 光标离开球体后解除拖拽带来的悬停抑制。
                state.suppressed = false;
            }
            state.ball_hovered = over_ball;
            state.panel_hovered = over_panel;
            let hover_open = over_ball && !state.suppressed && !dragging && !state.menu_open;
            if hover_open || (pinned && !panel_open && !dragging && !state.menu_open) {
                open_panel = true;
            }
            let inside = over_ball || over_panel;
            if panel_open && !pinned && !inside {
                match state.outside_since {
                    Some(since) if since.elapsed() >= Duration::from_millis(HIDE_DELAY_MS) => {
                        close_panel = true;
                    }
                    Some(_) => {}
                    None => state.outside_since = Some(Instant::now()),
                }
            } else {
                state.outside_since = None;
            }
        }
        if open_panel {
            self.open_panel(cx);
        }
        if close_panel {
            self.close_panel(cx);
        }
    }

    fn open_panel(&mut self, cx: &mut Context<Self>) {
        {
            let state = self.state.borrow();
            if state.handle.is_some() || state.opening {
                return;
            }
        }
        let sources = enabled_quota_sources(&self.dirs);
        let card_size = panel_card_size(sources.len());
        let ball_bounds = ball_bounds_of(self.last_bounds);
        let visible = visible_bounds_for(cx, self.last_bounds);
        let bounds = desktop_panel_bounds(ball_bounds, card_size, px(PANEL_GAP), Some(visible));
        {
            let mut state = self.state.borrow_mut();
            state.opening = true;
            state.panel_bounds = Some(bounds);
            state.panel_hovered = false;
            state.outside_since = None;
        }
        let view_state = self.state.clone();
        let main = self.main;
        let settings = self.settings.clone();
        let workbench = self.workbench.clone();
        let task = open_popup(bounds, false, cx, move |_window, cx| {
            let view = cx.new(|cx| {
                FloatBallPanelView::new(
                    sources,
                    view_state.clone(),
                    main,
                    settings.clone(),
                    workbench.clone(),
                    cx,
                )
            });
            view_state.borrow_mut().panel_view = Some(view.downgrade());
            view
        });
        let slot = self.state.clone();
        cx.spawn(async move |_this, cx| {
            let result = task.await;
            let mut state = slot.borrow_mut();
            state.opening = false;
            match result {
                Ok((handle, _view)) => {
                    if (state.ball_hovered && !state.suppressed)
                        || state.panel_hovered
                        || state.pinned
                    {
                        state.handle = Some(handle);
                    } else {
                        state.panel_bounds = None;
                        state.panel_view = None;
                        drop(state);
                        cx.update(|cx| close_floating_window(handle, cx));
                    }
                }
                Err(error) => {
                    state.panel_bounds = None;
                    state.panel_view = None;
                    log::error!("打开悬浮球面板失败：{error}");
                }
            }
        })
        .detach();
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        let handle = {
            let mut state = self.state.borrow_mut();
            state.panel_bounds = None;
            state.panel_hovered = false;
            state.outside_since = None;
            state.panel_view = None;
            state.handle.take()
        };
        if let Some(handle) = handle {
            close_floating_window(handle, cx);
        }
    }

    fn on_left_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let start_cursor = cursor_logical_position(self.scale)
            .unwrap_or_else(|| self.last_bounds.origin + event.position);
        self.drag = Some(BallDrag {
            start_cursor,
            start_origin: self.last_bounds.origin,
            moved: false,
            window_offset: window_offset_of(self.hwnd, self.last_bounds.origin, self.scale),
        });
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            // 松开事件没送到（失焦等）：放弃这次拖拽，不当作单击。
            self.drag = None;
            return;
        }
        let cursor = cursor_logical_position(self.scale)
            .unwrap_or_else(|| self.last_bounds.origin + event.position);
        self.apply_drag_cursor(cursor, cx);
    }

    fn sync_drag_to_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(cursor) = cursor_logical_position(self.scale) else {
            return;
        };
        self.apply_drag_cursor(cursor, cx);
    }

    fn apply_drag_cursor(&mut self, cursor: Point<Pixels>, cx: &mut Context<Self>) {
        let (target, offset, started) = {
            let Some(drag) = self.drag.as_mut() else {
                return;
            };
            let delta = cursor - drag.start_cursor;
            let started = !drag.moved;
            if started {
                let distance = (delta.x.as_f32().powi(2) + delta.y.as_f32().powi(2)).sqrt();
                if distance < 3.0 {
                    return;
                }
                drag.moved = true;
            }
            (drag.start_origin + delta, drag.window_offset, started)
        };
        if started {
            // 拖拽开始：收起悬停面板，光标离开球体前不再自动弹出。
            self.state.borrow_mut().suppressed = true;
            self.close_panel(cx);
        }
        let step = target - self.last_bounds.origin;
        if step.x != px(0.0) || step.y != px(0.0) {
            self.last_bounds.origin = target;
            let x = (target.x.as_f32() * self.scale).round() as i32 + offset.0;
            let y = (target.y.as_f32() * self.scale).round() as i32 + offset.1;
            self.mover.move_to(self.hwnd, x, y);
        }
    }

    fn on_left_mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if drag.moved {
            if let Err(error) = self
                .geometry
                .save(WINDOW_KEY, WindowGeometry::new(self.last_bounds, false))
            {
                log::warn!("保存悬浮球位置失败：{error}");
            }
            cx.notify();
            return;
        }
        self.click_generation = self.click_generation.wrapping_add(1);
        if event.click_count >= 2 {
            self.show_main(cx);
            return;
        }
        let generation = self.click_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(CLICK_DELAY_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.click_generation == generation {
                    this.toggle_pin(cx);
                }
            });
        })
        .detach();
    }

    fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        let panel = {
            let mut state = self.state.borrow_mut();
            state.pinned = self.pinned;
            state.outside_since = None;
            state.panel_view.as_ref().and_then(|view| view.upgrade())
        };
        if let Some(panel) = panel {
            panel.update(cx, |_, cx| cx.notify());
        }
        if self.pinned {
            self.open_panel(cx);
        }
        cx.notify();
    }

    fn show_main(&mut self, cx: &mut Context<Self>) {
        let main = self.main;
        let _ = main.update(cx, |_, window, _| crate::window_host::show_and_activate(window));
    }

    fn open_menu(&mut self, cx: &mut Context<Self>) {
        // 右键菜单与悬停面板不同时出现：先收起面板，菜单关闭前不再弹出。
        self.state.borrow_mut().menu_open = true;
        self.close_panel(cx);
        let ball_bounds = ball_bounds_of(self.last_bounds);
        let visible = visible_bounds_for(cx, self.last_bounds);
        let bounds =
            desktop_panel_bounds(ball_bounds, menu_card_size(), px(PANEL_GAP), Some(visible));
        let main = self.main;
        let settings = self.settings.clone();
        let ball = cx.entity().downgrade();
        let state = self.state.clone();
        let pinned = self.pinned;
        let menu_state = self.state.clone();
        let task = open_popup(bounds, true, cx, move |window, cx| {
            cx.new(|cx| {
                FloatBallMenuView::new(
                    main,
                    settings.clone(),
                    ball.clone(),
                    pinned,
                    state.clone(),
                    window,
                    cx,
                )
            })
        });
        cx.spawn(async move |_this, _cx| {
            if let Err(error) = task.await {
                menu_state.borrow_mut().menu_open = false;
                log::error!("打开悬浮球菜单失败：{error}");
            }
        })
        .detach();
    }
}

/// 只有脉冲实际可见时才需要推进动画与重绘。
fn should_animate_pulse(hovered: bool, panel_open: bool, pinned: bool, dragging: bool) -> bool {
    hovered || panel_open || pinned || dragging
}

impl Render for FloatBallView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        self.last_bounds = window.bounds();
        self.scale = window.scale_factor();
        // 拖拽监听挂在窗口级：光标拖出 64×64 球窗后，元素级 on_mouse_move 会因
        // 命中测试落空而不再触发，窗口级 Capture 监听不依赖命中测试，系统捕获期间
        // 仍持续收到 MouseMove / MouseUp，快速拖动才能跟手。
        {
            let view = cx.entity().downgrade();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if let Some(view) = view.upgrade() {
                    view.update(cx, |this, cx| {
                        if this.drag.is_some() {
                            this.on_mouse_move(event, cx);
                        }
                    });
                }
            });
        }
        {
            let view = cx.entity().downgrade();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                    return;
                }
                if let Some(view) = view.upgrade() {
                    view.update(cx, |this, cx| {
                        if this.drag.is_some() {
                            this.on_left_mouse_up(event, cx);
                        }
                    });
                }
            });
        }
        let level = if my_gpui_kit::motion_enabled(cx) {
            pulse_level(self.pulse_phase)
        } else {
            1.0
        };
        let pinned = self.pinned;
        let ball = div()
            .id("float-ball")
            .test_support()
            .role(Role::Button)
            .aria_label(if pinned {
                "悬浮球（已固定）"
            } else {
                "悬浮球"
            })
            .absolute()
            .left(px(BALL_INSET))
            .top(px(BALL_INSET))
            .size(px(BALL_SIDE))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(linear_gradient(
                145.0,
                linear_color_stop(my_gpui_kit::oklch(0.30, 0.04, 250.0, 1.0), 0.0),
                linear_color_stop(my_gpui_kit::oklch(0.18, 0.02, 265.0, 1.0), 1.0),
            ))
            .border_1()
            .border_color(my_gpui_kit::with_alpha(p.solid_fg, 0.28))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                    this.on_left_mouse_down(event, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _event: &MouseDownEvent, _window, cx| {
                    this.open_menu(cx);
                }),
            )
            .child(
                // 无配额数据：球心脉冲小点 + 光晕（对齐 Tauri float-ball 的 fb-dot）。
                div()
                    .size(px(18.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(my_gpui_kit::with_alpha(p.accent, 0.18 + level * 0.22))
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded_full()
                            .bg(p.accent)
                            .opacity(0.55 + level * 0.45),
                    ),
            );
        let pin_dot = pinned.then(|| {
            div()
                .id("float-ball-pin")
                .test_support()
                .absolute()
                .top(px(5.0))
                .right(px(5.0))
                .size(px(7.0))
                .rounded_full()
                .bg(p.accent)
                .into_any_element()
        });
        div()
            .size_full()
            .relative()
            .child(ball)
            .when_some(pin_dot, |root, dot| root.child(dot))
    }
}

struct FloatBallPanelView {
    sources: Vec<QuotaSourceRow>,
    state: Rc<RefCell<PanelState>>,
    main: AnyWindowHandle,
    settings: Entity<SettingsState>,
    workbench: Option<WeakEntity<Workbench>>,
}

impl FloatBallPanelView {
    fn new(
        sources: Vec<QuotaSourceRow>,
        state: Rc<RefCell<PanelState>>,
        main: AnyWindowHandle,
        settings: Entity<SettingsState>,
        workbench: Option<WeakEntity<Workbench>>,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            sources,
            state,
            main,
            settings,
            workbench,
        }
    }

    fn open_quota_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let main = self.main;
        let _ = main.update(cx, |_, window, _| crate::window_host::show_and_activate(window));
        if let Some(workbench) = self.workbench.as_ref().and_then(|weak| weak.upgrade()) {
            workbench.update(cx, |_, cx| cx.emit(UiEvent::OpenSettings));
        }
        self.settings.update(cx, |settings, cx| {
            settings.on_event(SettingsEvent::Domain("model".into()), cx);
            settings.on_event(SettingsEvent::Page("model.providers".into()), cx);
        });
        let mut state = self.state.borrow_mut();
        state.handle = None;
        state.panel_bounds = None;
        state.panel_hovered = false;
        state.outside_since = None;
        state.panel_view = None;
        // 清除固定状态，避免 50ms 后的 tick 立即把面板重新弹出。
        state.pinned = false;
        drop(state);
        window.remove_window();
    }
}

impl Render for FloatBallPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let pinned = self.state.borrow().pinned;
        let mut list = div().flex().flex_col().gap_2();
        if self.sources.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("尚未启用配额源"),
            );
        } else {
            for source in &self.sources {
                list = list.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(source.name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(format!("暂无配额数据 · {}", source.preset)),
                        ),
                );
            }
        }
        div()
            .id("float-ball-panel")
            .test_support()
            .size_full()
            .p(px(PANEL_PAD))
            .child(
                div()
                    .size_full()
                    .rounded(px(12.0))
                    .bg(p.bg_overlay)
                    .border_1()
                    .border_color(p.border_strong)
                    .shadow_lg()
                    .overflow_hidden()
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child("配额"),
                            )
                            .when(pinned, |header| {
                                header.child(
                                    div()
                                        .px(px(6.0))
                                        .rounded(px(999.0))
                                        .border_1()
                                        .border_color(p.accent)
                                        .text_xs()
                                        .text_color(p.accent)
                                        .child("已固定"),
                                )
                            }),
                    )
                    .child(list)
                    .child(
                        div()
                            .text_xs()
                            .line_height(px(16.0))
                            .text_color(p.text_tertiary)
                            .child("GPUI 端暂未接入配额查询，实时配额暂不可用；可在设置中查看配额源配置。"),
                    )
                    .child({
                        let weak = cx.weak_entity();
                        my_gpui_kit::MyButton::new("float-panel-open-quota")
                            .label("打开配额设置")
                            .small()
                            .on_click(move |window, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.open_quota_settings(window, cx);
                                    });
                                }
                            })
                    }),
            )
    }
}

struct FloatBallMenuView {
    main: AnyWindowHandle,
    settings: Entity<SettingsState>,
    ball: WeakEntity<FloatBallView>,
    pinned: bool,
    state: Rc<RefCell<PanelState>>,
    _activation: Subscription,
}

impl FloatBallMenuView {
    #[allow(clippy::too_many_arguments)]
    fn new(
        main: AnyWindowHandle,
        settings: Entity<SettingsState>,
        ball: WeakEntity<FloatBallView>,
        pinned: bool,
        state: Rc<RefCell<PanelState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let activation = cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.clear_menu_flag();
                window.remove_window();
            }
        });
        Self {
            main,
            settings,
            ball,
            pinned,
            state,
            _activation: activation,
        }
    }

    fn clear_menu_flag(&self) {
        self.state.borrow_mut().menu_open = false;
    }

    fn show_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_menu_flag();
        let main = self.main;
        let _ = main.update(cx, |_, window, _| crate::window_host::show_and_activate(window));
        window.remove_window();
    }

    fn toggle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_menu_flag();
        if let Some(ball) = self.ball.upgrade() {
            ball.update(cx, |ball, cx| ball.toggle_pin(cx));
        }
        window.remove_window();
    }

    fn hide_ball(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_menu_flag();
        self.settings.update(cx, |settings, cx| {
            settings.on_event(
                SettingsEvent::SetBool("appearance.floating.ball".into(), false),
                cx,
            );
        });
        window.remove_window();
    }
}

fn menu_row(
    id: &'static str,
    label: &'static str,
    danger: bool,
    p: my_gpui_kit::Palette,
    on_click: impl Fn(&my_gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::MenuItem)
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .text_sm()
        .text_color(if danger { p.danger_text } else { p.text_primary })
        .cursor_pointer()
        .hover(move |style| style.bg(p.surface_translucent_hover))
        .on_click(on_click)
        .child(label)
}

impl Render for FloatBallMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let pin_label = if self.pinned { "取消固定" } else { "固定面板" };
        div()
            .id("float-ball-menu")
            .test_support()
            .size_full()
            .p(px(PANEL_PAD))
            .child(
                div()
                    .size_full()
                    .rounded(px(10.0))
                    .bg(p.bg_elevated)
                    .border_1()
                    .border_color(p.border_strong)
                    .shadow_lg()
                    .p_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(menu_row("float-menu-show-main", "显示主界面", false, p, cx.listener(
                        |this, _event: &my_gpui_kit::ClickEvent, window, cx| {
                            this.show_main(window, cx);
                        },
                    )))
                    .child(menu_row("float-menu-pin", pin_label, false, p, cx.listener(
                        |this, _event: &my_gpui_kit::ClickEvent, window, cx| {
                            this.toggle_pin(window, cx);
                        },
                    )))
                    .child(menu_row("float-menu-hide", "隐藏悬浮球", true, p, cx.listener(
                        |this, _event: &my_gpui_kit::ClickEvent, window, cx| {
                            this.hide_ball(window, cx);
                        },
                    ))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_card_grows_with_enabled_sources() {
        let empty = panel_card_size(0);
        let one = panel_card_size(1);
        let two = panel_card_size(2);
        let capped = panel_card_size(9);
        assert!(one.height > empty.height);
        assert!(two.height > one.height);
        assert_eq!(capped, panel_card_size(4));
        assert_eq!(empty.width, px(260.0));
    }

    #[test]
    fn pulse_only_repaints_while_the_ball_is_interactive() {
        assert!(!should_animate_pulse(false, false, false, false));
        assert!(should_animate_pulse(true, false, false, false));
        assert!(should_animate_pulse(false, true, false, false));
        assert!(should_animate_pulse(false, false, true, false));
        assert!(should_animate_pulse(false, false, false, true));
    }

    #[test]
    fn pulse_level_oscillates_between_half_and_one() {
        assert!((pulse_level(0.0) - 0.5).abs() < 1e-4);
        assert!((pulse_level(0.5) - 1.0).abs() < 1e-4);
        assert!((pulse_level(1.0) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn enabled_quota_sources_filters_disabled_and_uses_provider_name() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        let dirs = AppDirs::new(
            "float-ball-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(home),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let mut enabled = omp_core::quota::QuotaSource {
            provider_id: "p1".into(),
            provider_name: "供应商一".into(),
            enabled: true,
            preset: "generic-http".into(),
            ..Default::default()
        };
        let disabled = omp_core::quota::QuotaSource {
            provider_id: "p2".into(),
            enabled: false,
            ..Default::default()
        };
        let mut unnamed = omp_core::quota::QuotaSource {
            provider_id: "p3".into(),
            enabled: true,
            preset: "newapi-balance".into(),
            ..Default::default()
        };
        omp_core::quota::save_sources(&dirs, &[enabled.clone(), disabled, unnamed.clone()])
            .unwrap();
        let rows = enabled_quota_sources(&dirs);
        assert_eq!(
            rows,
            vec![
                QuotaSourceRow {
                    name: "供应商一".into(),
                    preset: "generic-http".into()
                },
                QuotaSourceRow {
                    name: "p3".into(),
                    preset: "newapi-balance".into()
                },
            ]
        );
        enabled.enabled = false;
        unnamed.enabled = false;
        omp_core::quota::save_sources(&dirs, &[enabled, unnamed]).unwrap();
        assert!(enabled_quota_sources(&dirs).is_empty());
    }

    #[test]
    fn ball_bounds_sit_inside_the_window_with_transparent_inset() {
        let window = Bounds::new(point(px(100.0), px(200.0)), size(px(64.0), px(64.0)));
        let ball = ball_bounds_of(window);
        assert_eq!(ball.origin, point(px(106.0), px(206.0)));
        assert_eq!(ball.size, size(px(52.0), px(52.0)));
    }
}
