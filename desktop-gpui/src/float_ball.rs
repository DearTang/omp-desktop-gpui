//! 桌面悬浮球：独立 64×64 透明置顶小窗（对齐 Tauri `views/float-ball`）。
//!
//! - 左键拖拽移动（后台移动线程 `SetWindowPos` 跟随系统光标），位置持久化到 `gpui-windows.json`；
//! - 悬停弹出配额面板；单击固定/取消固定（右上角小亮点）；双击唤起主窗口；
//! - 右键菜单：显示主界面 / 固定 / 隐藏悬浮球；
//! - 配额数据来自 `quota_store::QuotaStore`（30 秒后台轮询）：有占比档时球心画双环
//!   与百分比，无数据时球心显示脉冲点；悬停面板展示各启用源的主配额与补充指标。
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
    div, linear_color_stop, linear_gradient, point, px, size, tabular_digits, AnyWindowHandle, App,
    AppContext as _, Bounds, Context, DispatchPhase, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Point, Pixels, Render, Role, ScrollableElement as _, Size, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, TestSupportExt as _, WeakEntity, Window,
    WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions,
};
use my_gpui_shell::{
    WindowGeometry, WindowGeometryStore, close_floating_window, desktop_panel_bounds,
    visible_bounds_for,
};
use omp_core::quota::{QuotaMetric, QuotaSnapshot};
 
use crate::quota_store::QuotaStore;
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

/// 配额面板卡片尺寸：按当前源的主配额/补充指标行数估算，超出上限由内容区滚动。
fn panel_card_size(
    snapshot_count: usize,
    snapshot: Option<&QuotaSnapshot>,
    loading: bool,
) -> Size<Pixels> {
    // 上下内边距 24 + 头部 24 + 底部按钮 28 + 区块间距 16
    let mut height = 24.0 + 24.0 + 28.0 + 16.0;
    if snapshot_count > 1 {
        height += 28.0;
    }
    match snapshot {
        Some(snapshot) => {
            height += 20.0;
            if !snapshot.account_label.trim().is_empty() {
                height += 16.0;
            }
            let has_metrics =
                !snapshot.metrics.is_empty() || !snapshot.supplements.is_empty();
            if !has_metrics && !snapshot.error.trim().is_empty() {
                height += 44.0;
            } else {
                let metrics = sort_metrics(&snapshot.metrics);
                if metrics.is_empty() {
                    height += 18.0;
                } else {
                    height += metrics.len() as f32 * 42.0
                        + metrics.len().saturating_sub(1) as f32 * 8.0;
                }
                let supplements = sort_metrics(&snapshot.supplements);
                if !supplements.is_empty() {
                    height += 20.0
                        + supplements.len() as f32 * 26.0
                        + supplements.len().saturating_sub(1) as f32 * 4.0;
                }
                if !snapshot.error.trim().is_empty() {
                    height += 44.0;
                }
            }
        }
        None if loading => height += 18.0,
        None => height += 18.0,
    }
    size(px(280.0), px(height.clamp(150.0, 460.0)))
}

fn menu_card_size() -> Size<Pixels> {
    size(px(148.0), px(100.0))
}

/// 画一段圆弧（弧度制：0 在 3 点钟方向，顺时针增长）。
fn paint_arc(
    window: &mut Window,
    center: Point<Pixels>,
    radius: f32,
    stroke: f32,
    start: f32,
    share: f32,
    color: my_gpui_kit::Hsla,
) {
    if share <= 0.001 {
        return;
    }
    let end = start + std::f32::consts::TAU * share;
    let at = |angle: f32| {
        point(
            px(center.x.as_f32() + radius * angle.cos()),
            px(center.y.as_f32() + radius * angle.sin()),
        )
    };
    // 紧邻双环：进度弧圆头收尾。
    let mut path = my_gpui_kit::PathBuilder::stroke(px(stroke)).with_style(
        my_gpui_kit::PathStyle::Stroke(my_gpui_kit::StrokeOptions {
            line_width: stroke,
            line_cap: my_gpui_kit::LineCap::Round,
            ..Default::default()
        }),
    );
    path.move_to(at(start));
    path.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        share > 0.5,
        true,
        at(end),
    );
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// 画整圈进度环；整圈拆成两段半圆，避免大弧标志位在 100% 时的退化。
fn paint_ring(
    window: &mut Window,
    center: Point<Pixels>,
    radius: f32,
    stroke: f32,
    share: f32,
    color: my_gpui_kit::Hsla,
) {
    let share = share.clamp(0.0, 1.0);
    if share <= 0.0 {
        return;
    }
    if share >= 0.999 {
        paint_arc(
            window,
            center,
            radius,
            stroke,
            -std::f32::consts::FRAC_PI_2,
            0.5,
            color,
        );
        paint_arc(
            window,
            center,
            radius,
            stroke,
            std::f32::consts::FRAC_PI_2,
            0.5,
            color,
        );
    } else {
        paint_arc(
            window,
            center,
            radius,
            stroke,
            -std::f32::consts::FRAC_PI_2,
            share,
            color,
        );
    }
}

/// 脉冲亮度 0..1（无配额数据时的球心小点）。
fn pulse_level(phase: f32) -> f32 {
    let wave = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
    0.5 + wave * 0.5
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UsageTone {
    Idle,
    Ok,
    Warning,
    Danger,
}

/// 用量分档固定配色（绿 / 黄 / 红）：浅一档给外环与面板，深一档给内环。
fn tone_colors(tone: UsageTone) -> Option<(my_gpui_kit::Hsla, my_gpui_kit::Hsla)> {
    let (light, dark) = match tone {
        UsageTone::Idle => return None,
        UsageTone::Ok => (0x34d399, 0x10b981),
        UsageTone::Warning => (0xfbbf24, 0xf59e0b),
        UsageTone::Danger => (0xfb7185, 0xf43f5e),
    };
    Some((my_gpui_kit::rgb(light).into(), my_gpui_kit::rgb(dark).into()))
}

fn tone_color(tone: UsageTone, p: my_gpui_kit::Palette) -> my_gpui_kit::Hsla {
    match tone {
        UsageTone::Idle => p.text_tertiary,
        _ => tone_colors(tone)
            .map(|(light, _)| light)
            .unwrap_or(p.accent),
    }
}

/// 悬浮球环色：外环浅一档、内环深一档。
fn ring_tone_color(tone: UsageTone, inner: bool) -> my_gpui_kit::Hsla {
    match tone_colors(tone) {
        Some((_, dark)) if inner => dark,
        Some((light, _)) => light,
        None => my_gpui_kit::hsla(0.0, 0.0, 1.0, 0.55),
    }
}

fn metric_percent(metric: &QuotaMetric) -> Option<f64> {
    metric
        .used_percent
        .or_else(|| match (metric.used, metric.total) {
            (Some(used), Some(total)) if total > 0.0 => Some(used / total * 100.0),
            _ => None,
        })
        .map(|percent| percent.clamp(0.0, 100.0))
}

fn usage_tone(percent: Option<f64>, warn_at: f64, danger_at: f64) -> UsageTone {
    match percent {
        None => UsageTone::Idle,
        Some(percent) if percent >= danger_at => UsageTone::Danger,
        Some(percent) if percent >= warn_at => UsageTone::Warning,
        Some(_) => UsageTone::Ok,
    }
}

fn window_order(window: &str) -> u8 {
    match window {
        "fiveHour" => 0,
        "week" => 1,
        "month" => 2,
        _ => 3,
    }
}

fn kind_order(kind: &str) -> u8 {
    match kind {
        "percent" => 0,
        "count" => 1,
        "amount" => 2,
        "credits" => 3,
        _ => 4,
    }
}

fn sort_metrics(metrics: &[QuotaMetric]) -> Vec<&QuotaMetric> {
    let mut sorted: Vec<&QuotaMetric> = metrics.iter().collect();
    sorted.sort_by_key(|metric| {
        (
            window_order(metric.window.trim()),
            kind_order(metric.kind.trim()),
            metric_percent(metric).is_none(),
        )
    });
    sorted
}

/// 悬浮球双环：前两档「有占比」的 percent/credits 指标（余额/次数不上球）。
fn ring_metrics(metrics: &[QuotaMetric]) -> Vec<&QuotaMetric> {
    sort_metrics(metrics)
        .into_iter()
        .filter(|metric| {
            matches!(metric.kind.trim(), "percent" | "credits")
                && metric_percent(metric).is_some()
        })
        .take(2)
        .collect()
}

fn window_label(window: &str) -> &'static str {
    match window {
        "fiveHour" => "每5小时",
        "week" => "每周",
        "month" => "每月",
        _ => "额度",
    }
}

fn metric_label(metric: &QuotaMetric) -> String {
    let label = metric.label.trim();
    if !label.is_empty() {
        return label.to_string();
    }
    if metric.kind.trim() == "credits" {
        "积分".into()
    } else {
        window_label(metric.window.trim()).into()
    }
}

fn group_thousands(digits: &str) -> String {
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn format_quota_number(value: f64) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let (sign, abs) = if value < 0.0 {
        ("-", -value)
    } else {
        ("", value)
    };
    if (abs - abs.round()).abs() < 1e-9 {
        format!("{sign}{}", group_thousands(&format!("{}", abs.round() as i64)))
    } else {
        let fixed = format!("{abs:.2}");
        let (integer, fraction) = fixed.split_once('.').unwrap_or((fixed.as_str(), "00"));
        format!("{sign}{}.{fraction}", group_thousands(integer))
    }
}

fn metric_value_text(metric: &QuotaMetric, mode: &str) -> String {
    let kind = metric.kind.trim();
    let percent = metric_percent(metric);
    let unit = metric.unit.trim();
    let with_unit = |number: String| {
        if unit.is_empty() {
            number
        } else {
            format!("{number} {unit}")
        }
    };
    if matches!(kind, "amount" | "credits") {
        if !metric.label.trim().is_empty() {
            if let Some(value) = metric.remaining.or(metric.used) {
                return with_unit(format_quota_number(value));
            }
        }
        if let Some(remaining) = metric.remaining {
            return format!("剩余 {}", with_unit(format_quota_number(remaining)));
        }
        if let Some(percent) = percent {
            return format!("剩余 {}%", (100.0 - percent).round() as i64);
        }
        if let Some(used) = metric.used {
            return format!("已用 {}", with_unit(format_quota_number(used)));
        }
        return "—".into();
    }
    if mode == "remaining" {
        if let Some(remaining) = metric.remaining {
            return format!("剩余 {}", with_unit(format_quota_number(remaining)));
        }
        if let Some(percent) = percent {
            let left = 100.0 - percent;
            if kind == "count" {
                if let (Some(used), Some(total)) = (metric.used, metric.total) {
                    if total > 0.0 {
                        return format!(
                            "剩余 {}%（{}/{} {}）",
                            left.round() as i64,
                            format_quota_number(total - used),
                            format_quota_number(total),
                            unit
                        )
                        .replace(" ）", "）");
                    }
                }
            }
            return format!("剩余 {}%", left.round() as i64);
        }
        return "—".into();
    }
    if let Some(percent) = percent {
        let head = format!("已用 {}%", percent.round() as i64);
        if kind == "count" {
            if let (Some(used), Some(total)) = (metric.used, metric.total) {
                if total > 0.0 {
                    return format!(
                        "{head}（{}/{} {}）",
                        format_quota_number(used),
                        format_quota_number(total),
                        unit
                    )
                    .replace(" ）", "）");
                }
            }
        }
        return head;
    }
    if let Some(remaining) = metric.remaining {
        return format!("剩余 {}", with_unit(format_quota_number(remaining)));
    }
    if let Some(used) = metric.used {
        return format!("已用 {}", with_unit(format_quota_number(used)));
    }
    "—".into()
}

/// 悬浮球/面板进度弧占比：按设置口径（remaining 显示剩余占比，其余显示已用占比）。
fn ring_share(metric: &QuotaMetric, mode: &str) -> f32 {
    let used = (metric_percent(metric).unwrap_or(0.0) / 100.0) as f32;
    match mode {
        "remaining" => 1.0 - used,
        _ => used,
    }
}

fn ring_display_percent(metric: &QuotaMetric, mode: &str) -> i64 {
    let used = metric_percent(metric).unwrap_or(0.0);
    let value = if mode == "remaining" {
        100.0 - used
    } else {
        used
    };
    value.round() as i64
}

fn format_reset(iso: &str) -> String {
    let trimmed = iso.trim();
    if trimmed.is_empty() {
        return "—".into();
    }
    let Ok(date) = chrono::DateTime::parse_from_rfc3339(trimmed) else {
        return trimmed.to_string();
    };
    let local = date.with_timezone(&chrono::Local);
    if local.date_naive() == chrono::Local::now().date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%m-%d %H:%M").to_string()
    }
}

fn reset_text(metric: &QuotaMetric) -> Option<String> {
    let iso = metric.resets_at.trim();
    if iso.is_empty() {
        return None;
    }
    let prefix = if metric.kind.trim() == "credits" {
        "到期"
    } else {
        "重置"
    };
    Some(format!("{prefix} {}", format_reset(iso)))
}

fn snapshot_provider_name(snapshot: &QuotaSnapshot) -> String {
    let name = snapshot.provider_name.trim();
    if name.is_empty() {
        snapshot.provider_id.trim().to_string()
    } else {
        name.to_string()
    }
}

fn snapshot_title(snapshot: &QuotaSnapshot) -> String {
    let name = snapshot_provider_name(snapshot);
    let plan = snapshot.plan_name.trim();
    if plan.is_empty() {
        name
    } else if name.is_empty() {
        plan.to_string()
    } else {
        format!("{name} · {plan}")
    }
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
/// 复用 `my_gpui_shell::open_floating_window` 的透明根与无标题栏能力：
/// 透明背景 + 组件 `Root` 避免主题底色铺出黑边，`titlebar: None` 让窗口矩形
/// 与内容 1:1 贴合，`display_id` 让副屏上的悬浮球/面板不被拉回主屏。
/// 打开后仍做 Windows 专属的去除边框与客户区裁剪。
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
    let window = my_gpui_shell::open_floating_window(
        my_gpui_shell::FloatingWindowOptions::new(bounds)
            .focus(focus)
            .transparent(true)
            .no_titlebar(true)
            .display_id(display_id),
        cx,
        move |window, cx| {
            #[cfg(target_os = "windows")]
            if let Some(hwnd) = window_hwnd(window) {
                strip_popup_frame(hwnd);
                cx.spawn(async move |_cx| shrink_popup_to_client(hwnd)).detach();
            }
            build(window, cx)
        },
    );
    cx.spawn(async move |_cx| match window.await {
        Ok((window, view)) => Ok((window.into(), view)),
        Err(error) => Err(format!("{error}")),
    })
}

/// 打开悬浮球窗口（透明、无边框、置顶、不进任务栏）。
pub fn open_float_ball(
    cx: &mut App,
    main: AnyWindowHandle,
    geometry: WindowGeometryStore,
    settings: Entity<SettingsState>,
    workbench: Option<WeakEntity<Workbench>>,
    quota: Entity<QuotaStore>,
) -> Task<Result<FloatBallHandle, String>> {
    let bounds = restored_bounds(cx, &geometry);
    let state = Rc::new(RefCell::new(PanelState::default()));
    let view_state = state.clone();
    let task = open_popup(bounds, false, cx, move |window, cx| {
        let state = view_state.clone();
        let geometry = geometry.clone();
        let settings = settings.clone();
        let workbench = workbench.clone();
        let quota = quota.clone();
        let hwnd = window_hwnd(window);
        cx.new(|cx| {
            FloatBallView::new(
                main, geometry, settings, workbench, quota, state, hwnd, window, cx,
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
    window: AnyWindowHandle,
    geometry: WindowGeometryStore,
    settings: Entity<SettingsState>,
    workbench: Option<WeakEntity<Workbench>>,
    quota: Entity<QuotaStore>,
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
        geometry: WindowGeometryStore,
        settings: Entity<SettingsState>,
        workbench: Option<WeakEntity<Workbench>>,
        quota: Entity<QuotaStore>,
        state: Rc<RefCell<PanelState>>,
        hwnd: Option<isize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let last_bounds = default_float_ball_bounds(cx);
        cx.observe(&quota, |_, _, cx| cx.notify()).detach();
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        let view = Self {
            main,
            window: window.window_handle(),
            geometry,
            settings,
            workbench,
            quota,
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
        let window = self.window;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(TICK_MS))
                .await;
            if this.upgrade().is_none() {
                break;
            }
            // 输入事件回调持有 App 可变借用时，异步任务可能被同步消息泵重入 poll；
            // update_window 用 try_borrow_mut，占用时跳过本拍而不是 panic。
            let _ = cx.update_window(window, |_, _window, cx| {
                let _ = this.update(cx, |this, cx| this.on_tick(cx));
            });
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
        let default_model = self.settings.read(cx).values.default_model.clone();
        let (snapshot_count, snapshot) = {
            let store = self.quota.read(cx);
            let snapshots = store.ordered_snapshots(&default_model);
            (snapshots.len(), snapshots.first().map(|item| (*item).clone()))
        };
        let loading = self.quota.read(cx).loading();
        let card_size = panel_card_size(snapshot_count, snapshot.as_ref(), loading);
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
        let quota = self.quota.clone();
        self.quota.update(cx, |store, cx| store.refresh(cx));
        let task = open_popup(bounds, false, cx, move |_window, cx| {
            let view = cx.new(|cx| {
                FloatBallPanelView::new(
                    quota.clone(),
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
        let window = self.window;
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
                        if handle
                            .update(cx, |_, window, _| window.remove_window())
                            .is_err()
                        {
                            // App 被占用时关不掉：挂回状态，交给下一拍 close_panel。
                            slot.borrow_mut().handle = Some(handle);
                        }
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
        let window = self.window;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(CLICK_DELAY_MS))
                .await;
            let _ = cx.update_window(window, |_, _window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.click_generation == generation {
                        this.toggle_pin(cx);
                    }
                });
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

/// 球心百分比：外圈值在上、内圈值在下（单圈时只有一行）。
fn ball_center_label(outer: f32, inner: Option<f32>) -> impl IntoElement {
    div()
        .id("float-ball-center")
        .test_support()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(1.0))
        .font_family(crate::MONO_FONT_FAMILY)
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(my_gpui_kit::hsla(0.0, 0.0, 1.0, 0.95))
                        .child(format!("{}", outer.round() as i64)),
                )
                .child(
                    div()
                        .text_size(px(7.0))
                        .line_height(px(7.0))
                        .text_color(my_gpui_kit::hsla(0.0, 0.0, 1.0, 0.6))
                        .child("%"),
                ),
        )
        .when_some(inner, |column, inner| {
            column.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(1.0))
                    .opacity(0.82)
                    .child(
                        div()
                            .text_size(px(10.0))
                            .line_height(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(my_gpui_kit::hsla(0.0, 0.0, 1.0, 0.95))
                            .child(format!("{}", inner.round() as i64)),
                    )
                    .child(
                        div()
                            .text_size(px(6.0))
                            .line_height(px(6.0))
                            .text_color(my_gpui_kit::hsla(0.0, 0.0, 1.0, 0.5))
                            .child("%"),
                    ),
            )
        })
}

/// 只有脉冲实际可见时才需要推进动画与重绘。
fn should_animate_pulse(hovered: bool, panel_open: bool, pinned: bool, dragging: bool) -> bool {
    hovered || panel_open || pinned || dragging
}

impl Render for FloatBallView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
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
        let (default_model, display_mode, warn_at, danger_at) = {
            let values = &self.settings.read(cx).values;
            (
                values.default_model.clone(),
                values.floating_quota_display.clone(),
                values.floating_warn_threshold as f64,
                values.floating_danger_threshold as f64,
            )
        };
        let ring_items: Vec<(f32, f32, UsageTone)> = {
            let store = self.quota.read(cx);
            store
                .ordered_snapshots(&default_model)
                .first()
                .map(|snapshot| {
                    ring_metrics(&snapshot.metrics)
                        .into_iter()
                        .map(|metric| {
                            (
                                ring_share(metric, &display_mode),
                                ring_display_percent(metric, &display_mode) as f32,
                                usage_tone(metric_percent(metric), warn_at, danger_at),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let ball_child: my_gpui_kit::AnyElement = if ring_items.is_empty() {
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
                )
                .into_any_element()
        } else {
            let outer = ring_items[0];
            let inner = ring_items.get(1).copied();
            // 紧邻双环外扩至贴球沿：等宽 4px、间距 1.8px、底层光晕 6.4px。
            let outer_track = my_gpui_kit::hsla(0.0, 0.0, 1.0, 0.16);
            let inner_track = my_gpui_kit::hsla(0.0, 0.0, 1.0, 0.12);
            let outer_color = ring_tone_color(outer.2, false);
            let inner_glow = inner.map(|item| {
                let c = ring_tone_color(item.2, true);
                my_gpui_kit::with_alpha(c, 0.26)
            });
            let inner_color = inner.map(|item| ring_tone_color(item.2, true));
            let outer_glow = my_gpui_kit::with_alpha(outer_color, 0.28);
            div()
                .relative()
                .size_full()
                .child(my_gpui_kit::canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let center = point(
                            px(bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0),
                            px(bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0),
                        );
                        paint_ring(window, center, 23.2, 4.0, 1.0, outer_track);
                        paint_ring(window, center, 23.2, 6.4, outer.0, outer_glow);
                        paint_ring(window, center, 23.2, 4.0, outer.0, outer_color);
                        if let (Some(inner), Some(inner_glow), Some(inner_color)) =
                            (inner, inner_glow, inner_color)
                        {
                            paint_ring(window, center, 17.4, 4.0, 1.0, inner_track);
                            paint_ring(window, center, 17.4, 6.4, inner.0, inner_glow);
                            paint_ring(window, center, 17.4, 4.0, inner.0, inner_color);
                        }
                    },
                ).size_full())
                .child(ball_center_label(outer.1, inner.map(|item| item.1)))
                .into_any_element()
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
                180.0,
                linear_color_stop(my_gpui_kit::oklch(0.26, 0.04, 250.0, 1.0), 0.0),
                linear_color_stop(my_gpui_kit::oklch(0.22, 0.03, 258.0, 1.0), 1.0),
            ))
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
            .child(ball_child);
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
    quota: Entity<QuotaStore>,
    selected: Option<String>,
    state: Rc<RefCell<PanelState>>,
    main: AnyWindowHandle,
    settings: Entity<SettingsState>,
    workbench: Option<WeakEntity<Workbench>>,
}

impl FloatBallPanelView {
    fn new(
        quota: Entity<QuotaStore>,
        state: Rc<RefCell<PanelState>>,
        main: AnyWindowHandle,
        settings: Entity<SettingsState>,
        workbench: Option<WeakEntity<Workbench>>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&quota, |_, _, cx| cx.notify()).detach();
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        Self {
            quota,
            selected: None,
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
        let p = my_gpui_kit::palette(cx);
        let pinned = self.state.borrow().pinned;
        let (default_model, display_mode, warn_at, danger_at) = {
            let values = &self.settings.read(cx).values;
            (
                values.default_model.clone(),
                values.floating_quota_display.clone(),
                values.floating_warn_threshold as f64,
                values.floating_danger_threshold as f64,
            )
        };
        let loading = self.quota.read(cx).loading();
        let snapshots: Vec<QuotaSnapshot> = self
            .quota
            .read(cx)
            .ordered_snapshots(&default_model)
            .into_iter()
            .cloned()
            .collect();
        if self.selected.is_none() {
            self.selected = snapshots.first().map(|snapshot| snapshot.provider_id.clone());
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|id| snapshots.iter().find(|snapshot| &snapshot.provider_id == id))
            .or_else(|| snapshots.first());
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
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
            })
            .child({
                let weak = cx.weak_entity();
                my_gpui_kit::MyButton::new("float-panel-refresh")
                    .label("刷新")
                    .small()
                    .loading(loading)
                    .on_click(move |_, cx| {
                        if let Some(view) = weak.upgrade() {
                            view.update(cx, |this, cx| {
                                let quota = this.quota.clone();
                                quota.update(cx, |store, cx| store.refresh(cx));
                            });
                        }
                    })
            });
        let mut body = div()
            .id("float-ball-panel-body")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap_2();
        if snapshots.len() > 1 {
            let mut tabs = div().flex().flex_wrap().gap_1();
            for snapshot in &snapshots {
                let id = snapshot.provider_id.clone();
                let active = current.map(|item| item.provider_id == id).unwrap_or(false);
                let weak = cx.weak_entity();
                tabs = tabs.child(
                    div()
                        .id(format!("float-panel-tab-{id}"))
                        .test_support()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(999.0))
                        .border_1()
                        .border_color(if active { p.accent } else { p.border_subtle })
                        .bg(if active {
                            my_gpui_kit::with_alpha(p.accent, 0.16)
                        } else {
                            my_gpui_kit::transparent_black()
                        })
                        .text_xs()
                        .text_color(if active { p.accent } else { p.text_secondary })
                        .cursor_pointer()
                        .child(snapshot_provider_name(snapshot))
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.selected = Some(id.clone());
                                    cx.notify();
                                });
                            }
                        }),
                );
            }
            body = body.child(tabs);
        }
        match current {
            Some(snapshot) => {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(snapshot_title(snapshot)),
                        )
                        .when(!snapshot.account_label.trim().is_empty(), |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child(snapshot.account_label.trim().to_string()),
                            )
                        }),
                );
                let has_metrics =
                    !snapshot.metrics.is_empty() || !snapshot.supplements.is_empty();
                if !has_metrics && !snapshot.error.trim().is_empty() {
                    body = body.child(
                        div()
                            .text_xs()
                            .line_height(px(16.0))
                            .text_color(p.danger_text)
                            .child(snapshot.error.trim().to_string()),
                    );
                } else {
                    let metrics = sort_metrics(&snapshot.metrics);
                    if metrics.is_empty() && snapshot.supplements.is_empty() {
                        body = body.child(
                            div()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child("暂无数据"),
                        );
                    }
                    for metric in metrics {
                        let percent = metric_percent(metric);
                        let tone = usage_tone(percent, warn_at, danger_at);
                        let color = tone_color(tone, p);
                        let share = ring_share(metric, &display_mode);
                        let value_color = match tone {
                            UsageTone::Idle => p.text_secondary,
                            _ => color,
                        };
                        body = body.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .flex_shrink_0()
                                        .child(my_gpui_kit::canvas(
                                            move |_, _, _| (),
                                            move |bounds, (), window, _| {
                                                let center = point(
                                                    px(bounds.origin.x.as_f32()
                                                        + bounds.size.width.as_f32() / 2.0),
                                                    px(bounds.origin.y.as_f32()
                                                        + bounds.size.height.as_f32() / 2.0),
                                                );
                                                paint_ring(
                                                    window,
                                                    center,
                                                    12.0,
                                                    3.0,
                                                    1.0,
                                                    my_gpui_kit::with_alpha(p.solid_fg, 0.12),
                                                );
                                                paint_ring(window, center, 12.0, 3.0, share, color);
                                            },
                                        ).size_full()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_secondary)
                                                .child(metric_label(metric)),
                                        )
                                        .when_some(reset_text(metric), |col, text| {
                                            col.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.text_tertiary)
                                                    .child(text),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(value_color)
                                        .font_features(tabular_digits())
                                        .child(metric_value_text(metric, &display_mode)),
                                ),
                        );
                    }
                    if !snapshot.supplements.is_empty() {
                        body = body.child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_tertiary)
                                .child("补充指标"),
                        );
                        for metric in sort_metrics(&snapshot.supplements) {
                            let tone = usage_tone(metric_percent(metric), warn_at, danger_at);
                            let value_color = match tone {
                                UsageTone::Idle => p.text_secondary,
                                _ => tone_color(tone, p),
                            };
                            body = body.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(metric_label(metric)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(value_color)
                                        .font_features(tabular_digits())
                                        .child(metric_value_text(metric, &display_mode)),
                                ),
                            );
                        }
                    }
                    // 有指标但另一通道失败（如双通道部分成功）时，指标照常展示，
                    // 错误作为附注跟在下面，不能把已查到的额度整体盖掉。
                    if !snapshot.error.trim().is_empty() {
                        body = body.child(
                            div()
                                .text_xs()
                                .line_height(px(16.0))
                                .text_color(p.danger_text)
                                .child(snapshot.error.trim().to_string()),
                        );
                    }
                }
            }
            None => {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(if loading {
                            "正在查询配额…"
                        } else {
                            "未配置配额查询，暂无数据"
                        }),
                );
            }
        }
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .line_height(px(14.0))
                    .text_color(p.text_tertiary)
                    .child("每 30 秒自动刷新"),
            )
            .child({
                let weak = cx.weak_entity();
                my_gpui_kit::MyButton::new("float-panel-open-quota")
                    .label("配额设置")
                    .small()
                    .on_click(move |window, cx| {
                        if let Some(view) = weak.upgrade() {
                            view.update(cx, |this, cx| {
                                this.open_quota_settings(window, cx);
                            });
                        }
                    })
            });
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
                    .child(header)
                    .child(body)
                    .child(footer),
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
        let p = my_gpui_kit::palette(cx);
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

    fn metric(kind: &str, window: &str, used_percent: Option<f64>) -> QuotaMetric {
        QuotaMetric {
            key: "k".into(),
            kind: kind.into(),
            window: window.into(),
            used_percent,
            ..Default::default()
        }
    }

    #[test]
    fn panel_card_grows_with_sources_and_metrics() {
        let empty = panel_card_size(0, None, false);
        let no_metrics = panel_card_size(1, Some(&QuotaSnapshot::new("p1", "一")), false);
        let mut snapshot = QuotaSnapshot::new("p1", "一");
        snapshot.metrics = vec![
            metric("percent", "fiveHour", Some(20.0)),
            metric("percent", "week", Some(40.0)),
        ];
        let two_metrics = panel_card_size(1, Some(&snapshot), false);
        let capped = panel_card_size(9, Some(&snapshot), false);
        assert_eq!(empty.height, px(150.0));
        assert_eq!(no_metrics.height, px(150.0));
        assert!(two_metrics.height > no_metrics.height);
        assert_eq!(capped.height, px(232.0));
        assert_eq!(empty.width, px(280.0));
    }

    #[test]
    fn ring_metrics_pick_top_two_share_metrics_sorted() {
        let metrics = vec![
            metric("count", "fiveHour", Some(10.0)),
            metric("percent", "week", Some(30.0)),
            metric("percent", "fiveHour", Some(50.0)),
            metric("percent", "month", None),
        ];
        let rings = ring_metrics(&metrics);
        assert_eq!(rings.len(), 2);
        assert_eq!(rings[0].window, "fiveHour");
        assert_eq!(rings[1].window, "week");
    }

    #[test]
    fn usage_tone_thresholds_follow_configured_boundaries() {
        assert_eq!(usage_tone(None, 70.0, 90.0), UsageTone::Idle);
        assert_eq!(usage_tone(Some(69.9), 70.0, 90.0), UsageTone::Ok);
        assert_eq!(usage_tone(Some(70.0), 70.0, 90.0), UsageTone::Warning);
        assert_eq!(usage_tone(Some(90.0), 70.0, 90.0), UsageTone::Danger);
        assert_eq!(usage_tone(Some(59.9), 60.0, 85.0), UsageTone::Ok);
        assert_eq!(usage_tone(Some(64.0), 60.0, 85.0), UsageTone::Warning);
        assert_eq!(usage_tone(Some(88.0), 60.0, 85.0), UsageTone::Danger);
    }

    #[test]
    fn tone_colors_map_green_yellow_red_with_darker_inner_ring() {
        for tone in [UsageTone::Ok, UsageTone::Warning, UsageTone::Danger] {
            let (light, dark) = tone_colors(tone).expect("有数据的档位必须有配色");
            assert_ne!(light, dark);
            assert_eq!(ring_tone_color(tone, false), light);
            assert_eq!(ring_tone_color(tone, true), dark);
        }
        assert!(tone_colors(UsageTone::Idle).is_none());
    }

    #[test]
    fn ring_share_and_display_follow_display_mode() {
        let m = metric("percent", "fiveHour", Some(35.0));
        assert!((ring_share(&m, "used") - 0.35).abs() < 1e-4);
        assert!((ring_share(&m, "remaining") - 0.65).abs() < 1e-4);
        assert_eq!(ring_display_percent(&m, "used"), 35);
        assert_eq!(ring_display_percent(&m, "remaining"), 65);
        assert_eq!(ring_display_percent(&m, "percent"), 35);
    }

    #[test]
    fn metric_value_text_matches_tauri_modes() {
        let mut percent = metric("percent", "fiveHour", Some(35.0));
        assert_eq!(metric_value_text(&percent, "percent"), "已用 35%");
        assert_eq!(metric_value_text(&percent, "used"), "已用 35%");
        assert_eq!(metric_value_text(&percent, "remaining"), "剩余 65%");
        percent.used = Some(35.0);
        percent.total = Some(100.0);
        assert_eq!(metric_value_text(&percent, "remaining"), "剩余 65%");
        let mut count = metric("count", "fiveHour", Some(35.0));
        count.used = Some(35.0);
        count.total = Some(100.0);
        count.unit = "次".into();
        assert_eq!(
            metric_value_text(&count, "used"),
            "已用 35%（35/100 次）"
        );
        assert_eq!(
            metric_value_text(&count, "remaining"),
            "剩余 65%（65/100 次）"
        );
        let mut credits = metric("credits", "month", None);
        credits.remaining = Some(1234.5);
        credits.unit = "积分".into();
        assert_eq!(metric_value_text(&credits, "used"), "剩余 1,234.50 积分");
        assert_eq!(format_quota_number(f64::NAN), "—");
        assert_eq!(format_quota_number(1234567.0), "1,234,567");
    }

    #[test]
    fn snapshot_title_joins_provider_and_plan() {
        let mut snapshot = QuotaSnapshot::new("p1", "智谱");
        snapshot.plan_name = "Pro".into();
        assert_eq!(snapshot_title(&snapshot), "智谱 · Pro");
        snapshot.provider_name = " ".into();
        snapshot.plan_name = String::new();
        assert_eq!(snapshot_title(&snapshot), "p1");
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
    fn ball_bounds_sit_inside_the_window_with_transparent_inset() {
        let window = Bounds::new(point(px(100.0), px(200.0)), size(px(64.0), px(64.0)));
        let ball = ball_bounds_of(window);
        assert_eq!(ball.origin, point(px(106.0), px(206.0)));
        assert_eq!(ball.size, size(px(52.0), px(52.0)));
    }

    struct CenterLabelHarness {
        outer: f32,
        inner: Option<f32>,
    }

    impl Render for CenterLabelHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .relative()
                .size_full()
                .child(ball_center_label(self.outer, self.inner))
        }
    }

    #[my_gpui_kit::test]
    fn center_label_covers_the_ball_instead_of_flowing_below_it(
        cx: &mut my_gpui_kit::TestAppContext,
    ) {
        use my_gpui_kit::{
            AnyWindowHandle, test::TestQueryExt as _, test::TestWindowExt as _,
        };
        let window: AnyWindowHandle = cx
            .open_window(size(px(52.0), px(52.0)), |_, _| CenterLabelHarness {
                outer: 17.0,
                inner: Some(4.0),
            })
            .into();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let bounds = window.find("float-ball-center").bounds();
            assert_eq!(bounds.origin, point(px(0.0), px(0.0)));
            assert_eq!(bounds.size, size(px(52.0), px(52.0)));
        })
        .unwrap();
    }
}
