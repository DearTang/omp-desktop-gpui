//! 底部终端坞：按归属（会话 id 或 `welcome:<cwd>`）各一套终端标签，切换会话保活。
//!
//! PTY 字节流交给 `terminal_emulator::TerminalEmulator`（`alacritty_terminal` 的
//! VT 状态机）解析成屏幕网格；本模块用 GPUI canvas 逐格绘制背景/文字/光标/选区，
//! 并负责键盘翻译、回滚滚动、鼠标选区与剪贴板。

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions as _;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color, CursorShape, CursorStyle as TermCursorStyle, NamedColor, Rgb};
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AnyElement, App, AppContext as _, Bounds, Context,
    Entity, Font, FontFallbacks, FontStyle, FontWeight, Hsla, InputHandler,
    InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Render,
    ScrollEvent, ScrollDelta, SharedString, StatefulInteractiveElement as _, StrikethroughStyle,
    Styled as _, TestSupportExt as _, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

#[cfg(windows)]
use windows_sys::Win32::System::Diagnostics::Debug::{
    SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX,
};

use crate::settings::store::SettingsValues;
use crate::terminal_emulator::TerminalEmulator;
use crate::workbench::Workbench;

/// 终端画布内边距（像素）：对齐 xterm 容器留白。
const PAD_X: f32 = 8.0;
const PAD_Y: f32 = 6.0;
/// 终端行高的下限倍率（相对字号）：等宽字体的 ascent+descent 往往小于 1em，
/// 不兜底的话相邻两行字形会重叠。
const TERMINAL_MIN_LINE_RATIO: f32 = 1.2;
/// 光标闪烁半周期（毫秒）。
const BLINK_INTERVAL_MS: u128 = 530;

struct TerminalTab {
    /// 默认标题：`终端 <目录名>`。
    title: String,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Arc<Mutex<Box<dyn portable_pty::Child + Send + Sync>>>,
    emulator: Arc<Mutex<TerminalEmulator>>,
    revision: Arc<AtomicU64>,
    /// 整棵终端进程树的 Job；None 表示挂入失败，退回只杀 shell。
    job: Option<omp_core::session_process::SessionJob>,
    /// `Some(code)` 表示 shell 已退出；UI 只读这里，不在渲染路径里反复 try_wait。
    exit_code: Arc<Mutex<Option<u32>>>,
    /// 渲染时记录的画布几何，供鼠标选区映射与输入法候选框定位。
    view: Arc<Mutex<ViewGeometry>>,
    /// 已同步给终端网格与 PTY 的行列。
    applied_size: (u16, u16),
    /// 终端通过 OSC 0/2 上报的窗口标题；None 时退回默认标题。
    osc_title: Arc<Mutex<Option<String>>>,
    /// 必须和标签同寿命：drop master 会触发 `ClosePseudoConsole`，shell 还在初始化
    /// 控制台时伪终端就被关掉，会以 `0xC0000142` 退出。放在最后，保证进程树收完后才关闭。
    #[allow(dead_code)]
    master: Option<Box<dyn portable_pty::MasterPty + Send>>,
}

impl TerminalTab {
    fn display_title(&self) -> String {
        self.osc_title
            .lock()
            .ok()
            .and_then(|title| title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| self.title.clone())
    }
}

impl Drop for TerminalTab {
    fn drop(&mut self) {
        // portable-pty 不会在 drop 时杀进程：先收整棵树，再兜底结束本标签自己的 shell。
        if let Some(job) = &self.job {
            let _ = job.terminate();
        }
        let _ = self.child.lock().map(|mut child| child.kill());
    }
}

/// 一个归属（会话）名下的全部终端。
#[derive(Default)]
struct OwnerTerminals {
    tabs: Vec<TerminalTab>,
    active: usize,
    /// 后台启动中；防止重绘期间重复 spawn。
    starting: bool,
    /// 上次启动失败；只允许用户点“重试/重启”后再次尝试。
    error: Option<String>,
    /// 用户关掉最后一个标签后不再自动拉起。
    closed: bool,
}

/// 终端画布在窗口里的几何信息（由 canvas prepaint 每帧刷新）。
#[derive(Clone, Copy, Default)]
struct ViewGeometry {
    origin_x: f32,
    origin_y: f32,
    cell_w: f32,
    cell_h: f32,
    pad_x: f32,
    pad_y: f32,
    cols: u16,
    rows: u16,
}

impl ViewGeometry {
    /// 窗口坐标 → 视口内的 (列, 行)，超出画布时夹到边缘。
    fn cell_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        if self.cols < 2 || self.rows < 1 || self.cell_w <= 0.0 || self.cell_h <= 0.0 {
            return None;
        }
        let col = ((x - self.origin_x - self.pad_x) / self.cell_w).floor();
        let row = ((y - self.origin_y - self.pad_y) / self.cell_h).floor();
        let col = col.clamp(0.0, (self.cols - 1) as f32) as usize;
        let row = row.clamp(0.0, (self.rows - 1) as f32) as usize;
        Some((col, row))
    }

    fn cell_bounds(&self, col: usize, row: usize) -> Bounds<Pixels> {
        Bounds {
            origin: my_gpui_kit::point(
                px(self.origin_x + self.pad_x + self.cell_w * col as f32),
                px(self.origin_y + self.pad_y + self.cell_h * row as f32),
            ),
            size: my_gpui_kit::size(px(self.cell_w), px(self.cell_h)),
        }
    }
}

pub struct TerminalDock {
    workbench: Entity<Workbench>,
    owners: HashMap<String, OwnerTerminals>,
    /// 上次轮询时的活动标签输出 revision；变化才触发重绘。
    last_revision: HashMap<String, u64>,
    /// 上次轮询时活动标签是否已退出。
    last_exited: HashSet<String>,
    focus: my_gpui_kit::FocusHandle,
    /// 拖拽调高起点：(按下时的 y, 起始高度)。
    resize: Option<(f32, f32)>,
    /// 终端画布当前是否持有键盘焦点（渲染时更新）。
    focused: bool,
    /// 上一次光标闪烁相位，变化时触发重绘。
    last_blink_phase: u64,
    /// 光标闪烁计时起点。
    started_at: Instant,
    /// 用户是否正在拖选文本。
    selecting: bool,
    /// 上次轮询时终端坞是否可见；用于打开时把键盘焦点交给终端。
    dock_visible: bool,
    /// 下一帧渲染时请求把键盘焦点交给终端。
    focus_pending: bool,
    /// 上次渲染读到的终端偏好，供 150ms 轮询复用（避免每 150ms 读一次设置文件）。
    last_prefs: Option<SettingsValues>,
    /// 缓存终端偏好：设置页变更时经 observe 刷新，渲染路径不再读盘。
    prefs_cache: SettingsValues,
    /// 是否已挂上设置实体的 observe 订阅。
    settings_observed: bool,
    /// 未拿到设置实体时是否已读过一次磁盘兜底值。
    prefs_loaded: bool,
    /// 上次应用到已有终端仿真器的 (回滚行数, 默认光标样式)。
    applied_config: Option<(usize, TermCursorStyle)>,
}

impl TerminalDock {
    /// 终端坞高度下限，与设置校验一致。
    pub const MIN_HEIGHT: f32 = 160.0;
    /// 终端坞高度上限，与设置校验一致。
    pub const MAX_HEIGHT: f32 = 640.0;

    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let Some(entity) = weak.upgrade() else {
                break;
            };
            entity.update(cx, |this, cx| {
                if this.poll_updates(cx) {
                    cx.notify();
                }
            });
        })
        .detach();
        Self {
            workbench,
            owners: HashMap::new(),
            last_revision: HashMap::new(),
            last_exited: HashSet::new(),
            focus: cx.focus_handle(),
            resize: None,
            focused: false,
            last_blink_phase: 0,
            started_at: Instant::now(),
            selecting: false,
            dock_visible: false,
            focus_pending: false,
            last_prefs: None,
            prefs_cache: SettingsValues::default(),
            settings_observed: false,
            prefs_loaded: false,
            applied_config: None,
        }
    }

    /// 夹取终端坞高度到合理区间；非有限值回落到默认 240。
    pub fn clamp_height(height: f32) -> f32 {
        if height.is_finite() {
            height.clamp(Self::MIN_HEIGHT, Self::MAX_HEIGHT)
        } else {
            240.0
        }
    }

    /// 拖拽后的高度：终端坞在底部，纵坐标往上（变小）变高，再夹取到合理区间。
    pub fn resized_height(start_height: f32, start_y: f32, current_y: f32) -> f32 {
        Self::clamp_height(start_height - (current_y - start_y))
    }

    /// 开始拖拽：记录按下的纵坐标与夹取后的起始高度。
    pub fn begin_resize(&mut self, pointer_y: f32, cx: &App) -> f32 {
        let start_height = Self::clamp_height(self.workbench.read(cx).terminal_dock_height);
        self.resize = Some((pointer_y, start_height));
        start_height
    }

    /// 拖拽到给定纵坐标：更新并夹取高度，写回 `Workbench.terminal_dock_height`。
    pub fn drag_resize_to(&mut self, pointer_y: f32, cx: &mut Context<Self>) -> Option<f32> {
        let (start_y, start_height) = self.resize?;
        let height = Self::resized_height(start_height, start_y, pointer_y);
        self.workbench.update(cx, |wb, cx| {
            wb.terminal_dock_height = height;
            cx.notify();
        });
        cx.notify();
        Some(height)
    }

    /// 结束拖拽：把夹取后的高度写进设置并返回；不在拖拽中返回 `None`。
    pub fn finish_resize(&mut self, cx: &mut Context<Self>) -> Option<f32> {
        let height = Self::clamp_height(self.workbench.read(cx).terminal_dock_height);
        self.resize.take()?;
        let settings = self.workbench.read(cx).settings.clone();
        if let Some(settings) = settings {
            settings.update(cx, |settings, cx| {
                settings.on_event(
                    crate::settings::state::SettingsEvent::TerminalDockHeight(height),
                    cx,
                );
            });
        }
        Some(height)
    }

    /// 把当前归属的终端标签快照（标题 + 是否仍存活）同步到 `Workbench.my_terminal_tabs`，
    /// 供任务 HUD「我的终端」区展示。存活状态只读 watcher 写入的 `exit_code`。
    fn sync_my_terminal_tabs(&mut self, cx: &mut Context<Self>) {
        let key = Self::owner_key(cx, &self.workbench);
        let running: Vec<(String, bool)> = self
            .owners
            .get(&key)
            .map(|owner| {
                owner
                    .tabs
                    .iter()
                    .map(|tab| {
                        let alive = tab.exit_code.lock().map(|code| code.is_none()).unwrap_or(false);
                        (tab.display_title(), alive)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if self.workbench.read(cx).my_terminal_tabs != running {
            self.workbench.update(cx, |wb, cx| {
                wb.my_terminal_tabs = running;
                cx.notify();
            });
        }
    }

    /// 归属键：会话 id；没有会话时用 `welcome:<cwd>`。
    pub fn owner_key(cx: &App, workbench: &Entity<Workbench>) -> String {
        let workbench = workbench.read(cx);
        match &workbench.active_id {
            Some(id) => id.clone(),
            None => format!(
                "welcome:{}",
                workbench.active_cwd.clone().unwrap_or_default()
            ),
        }
    }

    fn prefs(&self, cx: &App) -> SettingsValues {
        let dirs = self.workbench.read(cx).dirs.clone();
        crate::settings::store::load(&dirs).unwrap_or_default()
    }

    fn cwd(&self, cx: &App) -> Option<std::path::PathBuf> {
        let workbench = self.workbench.read(cx);
        workbench
            .active_cwd
            .clone()
            .or_else(|| {
                workbench
                    .active_session()
                    .map(|session| session.cwd.clone())
            })
            .filter(|cwd| !cwd.is_empty())
            .map(std::path::PathBuf::from)
    }

    fn active_tab(&self, cx: &App) -> Option<&TerminalTab> {
        let key = Self::owner_key(cx, &self.workbench);
        let owner = self.owners.get(&key)?;
        owner.tabs.get(owner.active)
    }

    fn active_tab_arcs(
        &self,
        cx: &App,
    ) -> Option<(
        Arc<Mutex<TerminalEmulator>>,
        Arc<Mutex<Box<dyn Write + Send>>>,
    )> {
        let tab = self.active_tab(cx)?;
        Some((Arc::clone(&tab.emulator), Arc::clone(&tab.writer)))
    }

    fn active_tab_view(&self, cx: &App) -> Option<Arc<Mutex<ViewGeometry>>> {
        Some(Arc::clone(&self.active_tab(cx)?.view))
    }

    /// 把终端偏好（回滚行数、默认光标样式）应用到所有已打开的仿真器。
    fn apply_terminal_prefs(&mut self, prefs: &SettingsValues) -> bool {
        let scrollback = prefs.terminal_scrollback as usize;
        let cursor_style = terminal_cursor_style(prefs);
        if self.applied_config == Some((scrollback, cursor_style)) {
            return false;
        }
        self.applied_config = Some((scrollback, cursor_style));
        let mut changed = false;
        for owner in self.owners.values_mut() {
            for tab in &mut owner.tabs {
                if let Ok(mut emulator) = tab.emulator.lock() {
                    changed |= emulator.update_config(scrollback, cursor_style);
                }
            }
        }
        changed
    }

    /// 输出 revision、退出状态、待定尺寸或光标闪烁相位变化时返回 true；由 150ms 轮询驱动重绘。
    fn poll_updates(&mut self, cx: &mut Context<Self>) -> bool {
        let key = Self::owner_key(cx, &self.workbench);
        let dock_visible = self.workbench.read(cx).terminal_dock;
        if dock_visible && !self.dock_visible {
            self.focus_pending = true;
        }
        self.dock_visible = dock_visible;

        let mut dirty = false;
        let blink_enabled = self
            .last_prefs
            .as_ref()
            .map(|prefs| prefs.terminal_cursor_blink)
            .unwrap_or(true);

        if let Some(owner) = self.owners.get_mut(&key) {
            let active = owner.active;
            if let Some(tab) = owner.tabs.get_mut(active) {
                // 画布尺寸变化（窗口缩放/拖拽高度）后同步网格与 PTY。
                let desired = tab
                    .view
                    .lock()
                    .ok()
                    .map(|geometry| (geometry.cols, geometry.rows))
                    .unwrap_or((0, 0));
                if desired.0 >= 2 && desired.1 >= 1 && desired != tab.applied_size {
                    if let Ok(mut emulator) = tab.emulator.lock() {
                        emulator.resize(desired.0 as usize, desired.1 as usize);
                    }
                    if let Some(master) = &tab.master {
                        let _ = master.resize(PtySize {
                            rows: desired.1,
                            cols: desired.0,
                            pixel_width: 0,
                            pixel_height: 0,
                        });
                    }
                    tab.applied_size = desired;
                    dirty = true;
                }

                let revision = tab.revision.load(Ordering::Acquire);
                if self.last_revision.get(&key) != Some(&revision) {
                    self.last_revision.insert(key.clone(), revision);
                    dirty = true;
                }

                let exited = tab
                    .exit_code
                    .lock()
                    .map(|code| code.is_some())
                    .unwrap_or(false);
                if exited != self.last_exited.contains(&key) {
                    if exited {
                        self.last_exited.insert(key.clone());
                    } else {
                        self.last_exited.remove(&key);
                    }
                    self.sync_my_terminal_tabs(cx);
                    dirty = true;
                }

                // 聚焦且开启闪烁时按相位重绘光标。
                if self.focused && blink_enabled && !exited {
                    let phase = blink_phase(self.started_at);
                    if phase != self.last_blink_phase {
                        self.last_blink_phase = phase;
                        dirty = true;
                    }
                }
            }
        }
        dirty
    }

    /// 只在“没有标签、没有启动中、没有失败、用户没关过”时启动一次。
    /// 失败不会在渲染路径里自动重试，避免反复拉起同一个坏 shell。
    fn ensure_terminal(&mut self, cx: &mut Context<Self>) {
        let key = Self::owner_key(cx, &self.workbench);
        let should_start = self
            .owners
            .get(&key)
            .map(|owner| {
                owner.tabs.is_empty()
                    && !owner.starting
                    && owner.error.is_none()
                    && !owner.closed
            })
            .unwrap_or(true);
        if !should_start {
            return;
        }
        self.start_terminal(cx);
    }

    fn start_terminal(&mut self, cx: &mut Context<Self>) {
        let key = Self::owner_key(cx, &self.workbench);
        let Some(cwd) = self.cwd(cx) else {
            self.owners
                .entry(key)
                .or_default()
                .error = Some("请先选择项目".into());
            cx.notify();
            return;
        };
        let prefs = self.prefs(cx);
        let owner = self.owners.entry(key.clone()).or_default();
        if owner.starting {
            return;
        }
        owner.starting = true;
        owner.error = None;
        owner.closed = false;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { spawn_terminal(&cwd, &prefs) })
                .await;
            let Some(entity) = weak.upgrade() else {
                return;
            };
            entity.update(cx, |this, cx| this.finish_start(&key, result, cx));
        })
        .detach();
        cx.notify();
    }

    fn finish_start(
        &mut self,
        key: &str,
        result: Result<TerminalTab, String>,
        cx: &mut Context<Self>,
    ) {
        let owner = self.owners.entry(key.to_string()).or_default();
        owner.starting = false;
        match result {
            Ok(tab) => {
                owner.tabs.push(tab);
                owner.active = owner.tabs.len() - 1;
                owner.error = None;
                // 后台启动期间用户可能已切走会话：只有仍是当前归属才把焦点交给终端。
                if key == Self::owner_key(cx, &self.workbench) {
                    self.focus_pending = true;
                }
            }
            Err(error) => owner.error = Some(error),
        }
        self.sync_my_terminal_tabs(cx);
        cx.notify();
    }

    fn new_tab(&mut self, cx: &mut Context<Self>) {
        let key = Self::owner_key(cx, &self.workbench);
        if let Some(owner) = self.owners.get_mut(&key) {
            owner.error = None;
            owner.closed = false;
        }
        self.start_terminal(cx);
    }

    fn restart_active(&mut self, cx: &mut Context<Self>) {
        let key = Self::owner_key(cx, &self.workbench);
        if let Some(owner) = self.owners.get_mut(&key) {
            owner.tabs.clear();
            owner.active = 0;
            owner.error = None;
            owner.closed = false;
        }
        self.start_terminal(cx);
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let key = Self::owner_key(cx, &self.workbench);
        let Some(owner) = self.owners.get_mut(&key) else {
            return;
        };
        if index < owner.tabs.len() {
            owner.tabs.remove(index);
            owner.active = owner.active.min(owner.tabs.len().saturating_sub(1));
        }
        if owner.tabs.is_empty() {
            // 用户明确关掉最后一个标签：保留空坞，不在下一次渲染时自动再起一个。
            owner.closed = true;
            owner.error = None;
        }
        self.sync_my_terminal_tabs(cx);
        cx.notify();
    }

    /// 键盘事件：返回 true 表示已消费（不再交给平台文本输入与上层快捷键）。
    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((emulator, writer)) = self.active_tab_arcs(cx) else {
            return false;
        };
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let ctrl = keystroke.modifiers.control;
        let alt = keystroke.modifiers.alt;
        let shift = keystroke.modifiers.shift;
        let key_char = keystroke.key_char.as_deref();
        let mode = emulator
            .lock()
            .map(|emulator| emulator.mode())
            .unwrap_or_default();

        // 复制：Ctrl+Shift+C / Ctrl+Insert，或存在选区时的 Ctrl+C（有选区优先复制，不再发 SIGINT）。
        let insert_copy = ctrl && key == "insert";
        if insert_copy || (ctrl && key.eq_ignore_ascii_case("c")) {
            let selection = emulator.lock().ok().and_then(|emulator| emulator.selection_text());
            if insert_copy || shift || selection.is_some() {
                if let Some(text) = selection {
                    cx.write_to_clipboard(my_gpui_kit::ClipboardItem::new_string(text));
                }
                if !shift && !insert_copy {
                    if let Ok(mut emulator) = emulator.lock() {
                        emulator.clear_selection();
                    }
                }
                cx.notify();
                return true;
            }
        }
        // 粘贴：Ctrl+V / Ctrl+Shift+V / Shift+Insert。
        if (ctrl && key.eq_ignore_ascii_case("v")) || (shift && key == "insert") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let bytes = paste_bytes(&text, mode.contains(TermMode::BRACKETED_PASTE));
                write_pty(&writer, &bytes);
                if let Ok(mut emulator) = emulator.lock() {
                    emulator.scroll_to_bottom();
                }
                cx.notify();
            }
            return true;
        }
        // Shift+PageUp/PageDown 翻回滚历史，不发给 shell。
        if shift && (key == "pageup" || key == "pagedown") {
            if let Ok(mut emulator) = emulator.lock() {
                emulator.scroll_page(key == "pageup");
            }
            cx.notify();
            return true;
        }
        let Some(bytes) = translate_key(
            key,
            key_char,
            ctrl,
            alt,
            shift,
            event.prefer_character_input,
            mode,
        ) else {
            // 可打印字符 / 输入法按键：不消费，让平台经 WM_CHAR / IME 走文本输入路径。
            return false;
        };
        write_pty(&writer, &bytes);
        if let Ok(mut emulator) = emulator.lock() {
            emulator.scroll_to_bottom();
        }
        cx.notify();
        true
    }

    /// 平台文本输入路径（WM_CHAR、IME 提交、平台粘贴）写入 PTY。
    fn write_input_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some((emulator, writer)) = self.active_tab_arcs(cx) else {
            return;
        };
        let mode = emulator
            .lock()
            .map(|emulator| emulator.mode())
            .unwrap_or_default();
        let bytes = if text.contains(['\r', '\n']) {
            paste_bytes(text, mode.contains(TermMode::BRACKETED_PASTE))
        } else {
            text.as_bytes().to_vec()
        };
        write_pty(&writer, &bytes);
        if let Ok(mut emulator) = emulator.lock() {
            emulator.scroll_to_bottom();
        }
        cx.notify();
    }

    /// 输入法候选框定位到光标所在单元格。
    fn ime_cursor_bounds(&self, cx: &App) -> Option<Bounds<Pixels>> {
        let (emulator, _) = self.active_tab_arcs(cx)?;
        let geometry = *self.active_tab_view(cx)?.lock().ok()?;
        let emulator = emulator.lock().ok()?;
        let grid = emulator.term().grid();
        let point = grid.cursor.point;
        let row = point.line.0 + grid.display_offset() as i32;
        let col = point.column.0;
        if row < 0 || row as u16 >= geometry.rows || col as u16 >= geometry.cols {
            return None;
        }
        Some(geometry.cell_bounds(col, row as usize))
    }

    fn begin_selection(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.focused = true;
        let Some((emulator, _)) = self.active_tab_arcs(cx) else {
            return;
        };
        let Some(view) = self.active_tab_view(cx) else {
            return;
        };
        let geometry = view.lock().ok().map(|geometry| *geometry).unwrap_or_default();
        let Some((col, row)) = geometry.cell_at(event.position.x.as_f32(), event.position.y.as_f32()) else {
            return;
        };
        if let Ok(mut emulator) = emulator.lock() {
            emulator.start_selection(col, row, event.click_count);
        }
        self.selecting = true;
        cx.notify();
    }

    fn update_selection(&mut self, position: my_gpui_kit::Point<Pixels>, cx: &mut Context<Self>) {
        let Some((emulator, _)) = self.active_tab_arcs(cx) else {
            return;
        };
        let Some(view) = self.active_tab_view(cx) else {
            return;
        };
        let geometry = view.lock().ok().map(|geometry| *geometry).unwrap_or_default();
        let Some((col, row)) = geometry.cell_at(position.x.as_f32(), position.y.as_f32()) else {
            return;
        };
        if let Ok(mut emulator) = emulator.lock() {
            emulator.update_selection(col, row);
        }
        cx.notify();
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some((emulator, _)) = self.active_tab_arcs(cx) else {
            return;
        };
        let cell_h = self
            .active_tab_view(cx)
            .and_then(|view| view.lock().ok().map(|geometry| geometry.cell_h))
            .filter(|height| *height > 0.0)
            .unwrap_or(16.0);
        let lines = match event.delta {
            ScrollDelta::Lines(point) => point.y,
            ScrollDelta::Pixels(point) => point.y.as_f32() / cell_h,
        };
        let lines = lines.round() as i32;
        if lines == 0 {
            return;
        }
        // 滚轮向上为正：向回滚历史翻（与 alacritty Scroll::Delta 一致）。
        if let Ok(mut emulator) = emulator.lock() {
            emulator.scroll_lines(lines);
        }
        cx.notify();
    }

    fn render_placeholder(&self, cx: &mut Context<Self>, key: String) -> AnyElement {
        let p = my_gpui_kit::palette(cx);
        let (starting, error) = self
            .owners
            .get(&key)
            .map(|owner| (owner.starting, owner.error.clone()))
            .unwrap_or((false, None));
        let weak = cx.entity();
        let mut row = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .px_3()
            .text_xs()
            .text_color(if error.is_some() {
                p.danger_text
            } else {
                p.text_tertiary
            });
        if starting {
            row = row.child("正在启动终端…");
        } else if let Some(error) = error {
            row = row
                .child(error)
                .child(my_gpui_kit::MyButton::new("terminal-dock-placeholder-retry").label("重试").on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        weak.update(cx, |this, cx| this.restart_active(cx));
                    }
                }));
        } else {
            row = row
                .child("终端未启动")
                .child(my_gpui_kit::MyButton::new("terminal-dock-placeholder-new").label("新建终端").on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        weak.update(cx, |this, cx| this.new_tab(cx));
                    }
                }))
                .child(my_gpui_kit::MyButton::new("terminal-dock-placeholder-close").label("关闭").on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        weak.update(cx, |this, cx| {
                            this.workbench.update(cx, |wb, cx| {
                                wb.terminal_dock = false;
                                cx.notify();
                            });
                        });
                    }
                }));
        }
        row.into_any_element()
    }
}

impl Render for TerminalDock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_terminal(cx);
        self.sync_my_terminal_tabs(cx);
        if !self.settings_observed {
            if let Some(settings) = self.workbench.read(cx).settings.clone() {
                self.settings_observed = true;
                self.prefs_loaded = true;
                self.prefs_cache = settings.read(cx).values.clone();
                cx.observe(&settings, |this, settings, cx| {
                    this.prefs_cache = settings.read(cx).values.clone();
                    cx.notify();
                })
                .detach();
            } else if !self.prefs_loaded {
                self.prefs_loaded = true;
                self.prefs_cache =
                    crate::settings::store::load(&self.workbench.read(cx).dirs).unwrap_or_default();
            }
        }
        let prefs = self.prefs_cache.clone();
        self.last_prefs = Some(prefs.clone());
        self.apply_terminal_prefs(&prefs);

        let dock_visible = self.workbench.read(cx).terminal_dock;
        if dock_visible && !self.dock_visible {
            self.focus_pending = true;
        }
        self.dock_visible = dock_visible;
        if self.focus_pending {
            window.focus(&self.focus, cx);
            self.focus_pending = false;
        }
        let focused = self.focus.is_focused(window);
        self.focused = focused;

        let theme = cx.global::<my_gpui_kit::KitConfig>().theme.clone();
        let p = theme.palette;
        let colors = TerminalColors::from_theme(&theme, prefs.terminal_bg_opacity);
        let key = Self::owner_key(cx, &self.workbench);
        let (titles, active, emulator, view, exit_code) = {
            let Some(owner) = self.owners.get(&key) else {
                return self.render_placeholder(cx, key).into_any_element();
            };
            let Some(tab) = owner.tabs.get(owner.active) else {
                return self.render_placeholder(cx, key).into_any_element();
            };
            (
                owner
                    .tabs
                    .iter()
                    .map(|tab| tab.display_title())
                    .collect::<Vec<_>>(),
                owner.active,
                Arc::clone(&tab.emulator),
                Arc::clone(&tab.view),
                tab.exit_code.lock().ok().and_then(|code| *code),
            )
        };

        let font_family = terminal_font_family(&prefs);
        let font_size = px(prefs.terminal_font_size);
        let text_system = cx.text_system();
        let font_id = text_system.resolve_font(&my_gpui_kit::font(font_family.clone()));
        let cell_w = (text_system.layout_width(font_id, font_size, 'M')
            + px(prefs.terminal_letter_spacing))
            .max(px(1.0));
        let ascent = text_system.ascent(font_id, font_size);
        let descent = text_system.descent(font_id, font_size);
        // 行高下限：字体自身的 ascent+descent 可能小于一个可读行高（等宽字体尤其明显），
        // 此时相邻两行的字形会相互重叠。下限抬到 1.2em，再按用户设的行高倍率放大。
        let min_cell_h = font_size * TERMINAL_MIN_LINE_RATIO;
        let cell_h = ((ascent + descent).max(min_cell_h) * prefs.terminal_line_height.max(1.0))
            .max(px(1.0));
        let blink_on = !prefs.terminal_cursor_blink
            || !focused
            || blink_phase(self.started_at) == 0;
        let entity = cx.entity();
        let weak = cx.weak_entity();
        let paint_focus = self.focus.clone();

        let canvas = my_gpui_kit::canvas(
            {
                let view = Arc::clone(&view);
                move |bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut App| {
                    let available_w = (bounds.size.width.as_f32() - PAD_X * 2.0).max(1.0);
                    let available_h = (bounds.size.height.as_f32() - PAD_Y * 2.0).max(1.0);
                    let cols = (available_w / cell_w.as_f32()).floor().clamp(2.0, u16::MAX as f32) as u16;
                    let rows = (available_h / cell_h.as_f32()).floor().clamp(1.0, u16::MAX as f32) as u16;
                    if let Ok(mut geometry) = view.lock() {
                        *geometry = ViewGeometry {
                            origin_x: bounds.origin.x.as_f32(),
                            origin_y: bounds.origin.y.as_f32(),
                            cell_w: cell_w.as_f32(),
                            cell_h: cell_h.as_f32(),
                            pad_x: PAD_X,
                            pad_y: PAD_Y,
                            cols,
                            rows,
                        };
                    }
                }
            },
            {
                let emulator = Arc::clone(&emulator);
                let font_family = font_family.clone();
                move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
                    // 输入法处理器必须在 paint 阶段注册；未聚焦时 handle_input 会自动忽略。
                    window.handle_input(
                        &paint_focus,
                        TerminalInputHandler {
                            entity: entity.clone(),
                            bounds,
                        },
                        cx,
                    );
                    paint_terminal(
                        bounds,
                        &emulator,
                        &colors,
                        &font_family,
                        font_size,
                        cell_w,
                        cell_h,
                        focused,
                        blink_on,
                        window,
                        cx,
                    );
                }
            },
        )
        .w_full()
        .h_full();

        let mut tabs = div().flex().items_center().gap_1().px_2();
        for (index, title) in titles.iter().enumerate() {
            let entity = weak.clone();
            let close_entity = weak.clone();
            let is_active = index == active;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("terminal-tab-{index}")))
                    .h(px(24.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_xs()
                    .bg(if is_active {
                        p.bg_elevated
                    } else {
                        p.bg_surface
                    })
                    .text_color(if is_active {
                        p.text_primary
                    } else {
                        p.text_secondary
                    })
                    .child(title.clone())
                    .on_click(move |_, _, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            let key = Self::owner_key(cx, &this.workbench);
                            if let Some(owner) = this.owners.get_mut(&key) {
                                // 关闭按钮的点击会冒泡到标签本身：标签已被移除时不能再改 active，
                                // 否则 active 越界导致整坞退回占位态。
                                if index < owner.tabs.len() {
                                    owner.active = index;
                                    this.focus_pending = true;
                                }
                            }
                            cx.notify();
                        });
                    })
                    .child(
                        my_gpui_kit::MyIconButton::new(
                            SharedString::from(format!("terminal-tab-close-{index}")),
                            "Close",
                        )
                        .size(px(crate::ui_metrics::icon::BUTTON))
                        .accessibility_label("关闭终端")
                        .tooltip("关闭终端")
                        .on_click({
                            let entity = close_entity;
                            move |_, cx| {
                                let _ = entity.update(cx, |this, cx| this.close_tab(index, cx));
                            }
                        }),
                    ),
            );
        }
        div()
            .id("terminal-dock")
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(10.0))
            .border_1()
            .border_color(p.border_base)
            .bg(p.bg_base)
            .overflow_hidden()
            .child(
                div()
                    .id("terminal-dock-resizer")
                    .h(px(6.0))
                    .flex_shrink_0()
                    .cursor(my_gpui_kit::CursorStyle::ResizeUpDown)
                    .bg(if self.resize.is_some() {
                        p.accent_subtle
                    } else {
                        p.border_subtle
                    })
                    .on_mouse_down(my_gpui_kit::MouseButton::Left, {
                        let entity = weak.clone();
                        move |event: &my_gpui_kit::MouseDownEvent, _, cx| {
                            let y = event.position.y.as_f32();
                            let _ = entity.update(cx, |this, cx| {
                                this.begin_resize(y, cx);
                                cx.notify();
                            });
                        }
                    })
                    .on_drag(TerminalDockResize, |_, _, _, cx| {
                        cx.new(|_| TerminalDockResizeGhost)
                    })
                    .on_drag_move({
                        let entity = weak.clone();
                        move |event: &my_gpui_kit::DragMoveEvent<TerminalDockResize>, _, cx| {
                            let y = event.event.position.y.as_f32();
                            let _ = entity.update(cx, |this, cx| {
                                this.drag_resize_to(y, cx);
                            });
                        }
                    })
                    .on_mouse_up(my_gpui_kit::MouseButton::Left, {
                        let entity = weak.clone();
                        move |_, _, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                if this.finish_resize(cx).is_some() {
                                    cx.notify();
                                }
                            });
                        }
                    }),
            )
            .child(
                div()
                    .h(px(30.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .child(tabs)
                    .child(div().flex_1())
                    .child(
                        my_gpui_kit::MyIconButton::new("terminal-dock-new", "Plus")
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .accessibility_label("新建终端")
                            .tooltip("新建终端")
                            .on_click({
                                let entity = weak.clone();
                                move |_, cx| {
                                    let _ = entity.update(cx, |this, cx| this.new_tab(cx));
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyIconButton::new("terminal-dock-close", "Close")
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .accessibility_label("关闭终端坞")
                            .tooltip("关闭终端坞")
                            .on_click({
                                let entity = weak.clone();
                                move |_, cx| {
                                    let _ = entity.update(cx, |this, cx| {
                                        this.workbench.update(cx, |wb, cx| {
                                            wb.terminal_dock = false;
                                            cx.notify();
                                        });
                                    });
                                }
                            }),
                    ),
            )
            .when_some(exit_code, |this, code| {
                let weak = weak.clone();
                this.child(
                    div()
                        .id("terminal-dock-exited")
                        .test_support()
                        .px_3()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child(terminal_exit_label(code))
                        .child(
                            my_gpui_kit::MyButton::new("terminal-dock-restart")
                                .label("重启")
                                .on_click(move |_, cx| {
                                    let _ = weak.update(cx, |this, cx| this.restart_active(cx));
                                }),
                        ),
                )
            })
            .child(
                div()
                    .id("terminal-dock-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .cursor(my_gpui_kit::CursorStyle::IBeam)
                    .track_focus(&self.focus)
                    .on_key_down({
                        let weak = weak.clone();
                        move |event: &KeyDownEvent, window, cx| {
                            let handled = weak
                                .update(cx, |this, cx| this.handle_key_down(event, window, cx))
                                .unwrap_or(false);
                            if handled {
                                cx.stop_propagation();
                            }
                        }
                    })
                    .on_mouse_down(my_gpui_kit::MouseButton::Left, {
                        let weak = weak.clone();
                        move |event: &MouseDownEvent, window, cx| {
                            let _ = weak.update(cx, |this, cx| this.begin_selection(event, window, cx));
                        }
                    })
                    .on_mouse_move({
                        let weak = weak.clone();
                        move |event: &MouseMoveEvent, _window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                if this.selecting {
                                    this.update_selection(event.position, cx);
                                }
                            });
                        }
                    })
                    .on_mouse_up(my_gpui_kit::MouseButton::Left, {
                        let weak = weak.clone();
                        move |_event: &MouseUpEvent, _window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.selecting = false;
                                let Some((emulator, _)) = this.active_tab_arcs(cx) else {
                                    return;
                                };
                                let has_selection = emulator
                                    .lock()
                                    .map(|emulator| emulator.has_selection())
                                    .unwrap_or(false);
                                if !has_selection {
                                    if let Ok(mut emulator) = emulator.lock() {
                                        emulator.clear_selection();
                                    }
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .on_scroll({
                        let weak = weak.clone();
                        move |event: &ScrollEvent, _window, cx| {
                            let _ = weak.update(cx, |this, cx| this.handle_scroll(event, cx));
                        }
                    })
                    .child(canvas),
            )
            .into_any_element()
    }
}

/// 平台文本输入（WM_CHAR / IME / 平台粘贴）到终端的桥接器。
///
/// 单独实现 `InputHandler` 而不是用 `ElementInputHandler`，是为了让
/// `prefers_ime_for_printable_keys` 保持 false：原始按键先到终端，由
/// `on_key_down` 翻译控制键，可打印字符再经平台文本输入落地。
struct TerminalInputHandler {
    entity: Entity<TerminalDock>,
    /// 画布整体区域：拿不到光标格时用它给输入法候选框兜底定位。
    bounds: Bounds<Pixels>,
}

impl InputHandler for TerminalInputHandler {
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _window: &mut Window, _cx: &mut App) -> Option<Range<usize>> {
        None
    }

    fn text_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<String> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        _replacement_range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut App,
    ) {
        if text.is_empty() {
            return;
        }
        let text = text.to_string();
        self.entity
            .update(cx, |this, cx| this.write_input_text(&text, cx));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        _new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut App,
    ) {
        // 输入法组合中的预编辑文本不写入 PTY；提交时平台会再调 replace_text_in_range。
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut App) {}

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        self.entity
            .update(cx, |this, cx| this.ime_cursor_bounds(cx))
            .or(Some(self.bounds))
    }

    fn character_index_for_point(
        &mut self,
        _point: my_gpui_kit::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<usize> {
        None
    }
}

fn write_pty(writer: &Arc<Mutex<Box<dyn Write + Send>>>, bytes: &[u8]) {
    if let Ok(mut writer) = writer.lock() {
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    }
}

fn blink_phase(started_at: Instant) -> u64 {
    (Instant::now().duration_since(started_at).as_millis() / BLINK_INTERVAL_MS) as u64 % 2
}

/// 把 GPUI 键事件翻译成写入 PTY 的字节；返回 `None` 表示这是可打印字符或输入法按键，
/// 交给平台文本输入路径（WM_CHAR / IME → `replace_input_text`）。
pub fn translate_key(
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    prefer_character_input: bool,
    mode: TermMode,
) -> Option<Vec<u8>> {
    // AltGr（Ctrl+Alt 产生字符）等场景：平台已给出字符，按文本输入处理。
    if prefer_character_input && key_char.is_some() {
        return None;
    }
    if let Some(bytes) = named_key_bytes(key, ctrl, alt, shift, mode) {
        return Some(bytes);
    }
    if ctrl && !alt {
        return control_byte(key).map(|byte| vec![byte]);
    }
    if alt && !ctrl {
        let text = key_char.filter(|text| !text.is_empty())?;
        let mut bytes = vec![0x1b];
        bytes.extend_from_slice(text.as_bytes());
        return Some(bytes);
    }
    None
}

fn named_key_bytes(
    key: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    mode: TermMode,
) -> Option<Vec<u8>> {
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let modifier = 1 + u8::from(shift) + u8::from(alt) * 2 + u8::from(ctrl) * 4;
    let cursor = |final_byte: char, app: &str| -> Vec<u8> {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{final_byte}").into_bytes()
        } else if app_cursor {
            app.as_bytes().to_vec()
        } else {
            format!("\x1b[{final_byte}").into_bytes()
        }
    };
    let tilde = |code: u8| -> Vec<u8> {
        if modifier > 1 {
            format!("\x1b[{code};{modifier}~").into_bytes()
        } else {
            format!("\x1b[{code}~").into_bytes()
        }
    };
    let function = |final_byte: char, ss3: &str| -> Vec<u8> {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{final_byte}").into_bytes()
        } else {
            ss3.as_bytes().to_vec()
        }
    };
    match key {
        "enter" => Some(
            if mode.contains(TermMode::LINE_FEED_NEW_LINE) {
                b"\n".to_vec()
            } else {
                b"\r".to_vec()
            },
        ),
        "tab" => Some(if shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() }),
        "backspace" => Some(if ctrl { b"\x08".to_vec() } else { b"\x7f".to_vec() }),
        "escape" => Some(b"\x1b".to_vec()),
        "up" => Some(cursor('A', "\x1bOA")),
        "down" => Some(cursor('B', "\x1bOB")),
        "right" => Some(cursor('C', "\x1bOC")),
        "left" => Some(cursor('D', "\x1bOD")),
        "home" => Some(cursor('H', "\x1bOH")),
        "end" => Some(cursor('F', "\x1bOF")),
        "insert" => Some(tilde(2)),
        "delete" => Some(tilde(3)),
        "pageup" => Some(tilde(5)),
        "pagedown" => Some(tilde(6)),
        "f1" => Some(function('P', "\x1bOP")),
        "f2" => Some(function('Q', "\x1bOQ")),
        "f3" => Some(function('R', "\x1bOR")),
        "f4" => Some(function('S', "\x1bOS")),
        "f5" => Some(tilde(15)),
        "f6" => Some(tilde(17)),
        "f7" => Some(tilde(18)),
        "f8" => Some(tilde(19)),
        "f9" => Some(tilde(20)),
        "f10" => Some(tilde(21)),
        "f11" => Some(tilde(23)),
        "f12" => Some(tilde(24)),
        _ => None,
    }
}

fn control_byte(key: &str) -> Option<u8> {
    if key.len() == 1 {
        let byte = key.as_bytes()[0];
        return match byte {
            b'a'..=b'z' => Some(byte - b'a' + 1),
            b'A'..=b'Z' => Some(byte - b'A' + 1),
            b'[' => Some(0x1b),
            b'\\' => Some(0x1c),
            b']' => Some(0x1d),
            b'^' => Some(0x1e),
            b'_' => Some(0x1f),
            b'@' => Some(0x00),
            b'?' => Some(0x7f),
            _ => None,
        };
    }
    (key == "space").then_some(0x00)
}

/// 粘贴文本：统一换行成 `\r`，终端开启 bracketed paste 时包上转义序列。
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        format!("\x1b[200~{normalized}\x1b[201~").into_bytes()
    } else {
        normalized.into_bytes()
    }
}

fn terminal_cursor_style(prefs: &SettingsValues) -> TermCursorStyle {
    TermCursorStyle {
        shape: match prefs.terminal_cursor_style.as_str() {
            "bar" => CursorShape::Beam,
            "underline" => CursorShape::Underline,
            _ => CursorShape::Block,
        },
        blinking: prefs.terminal_cursor_blink,
    }
}

/// 终端配色：应用主题前景/背景/强调色 + 16 色 ANSI 调色板（暗色取 xterm 默认，
/// 浅色取浅色预设，与 Tauri 版 auto 主题一致）。
#[derive(Clone, Copy)]
struct TerminalColors {
    fg: Hsla,
    bg: Hsla,
    cursor: Hsla,
    cursor_text: Hsla,
    selection: Hsla,
    ansi: [Hsla; 16],
}

impl TerminalColors {
    fn from_theme(theme: &my_gpui_kit::Theme, bg_opacity: f32) -> Self {
        let p = theme.palette;
        let dark = theme.mode != my_gpui_kit::ThemeMode::Light;
        let bg = Hsla {
            a: p.bg_base.a * bg_opacity.clamp(0.3, 1.0),
            ..p.bg_base
        };
        let ansi = if dark {
            [
                hsla(0x000000),
                hsla(0xcd3131),
                hsla(0x0dbc79),
                hsla(0xe5e510),
                hsla(0x2472c8),
                hsla(0xbc3fbc),
                hsla(0x11a8cd),
                hsla(0xe5e5e5),
                p.text_disabled,
                hsla(0xf14c4c),
                hsla(0x23d18b),
                hsla(0xf5f543),
                hsla(0x3b8eea),
                hsla(0xd670d6),
                hsla(0x29b8db),
                hsla(0xe5e5e5),
            ]
        } else {
            [
                hsla(0x3c3c3c),
                hsla(0xcd3131),
                hsla(0x00bc00),
                hsla(0x949800),
                hsla(0x0451a5),
                hsla(0xbc05bc),
                hsla(0x0598bc),
                hsla(0x555555),
                hsla(0x666666),
                hsla(0xcd3131),
                hsla(0x14ce14),
                hsla(0xb5ba00),
                hsla(0x0451a5),
                hsla(0xbc05bc),
                hsla(0x0598bc),
                hsla(0xa5a5a5),
            ]
        };
        Self {
            fg: p.text_primary,
            bg,
            cursor: p.accent,
            cursor_text: Hsla {
                a: 1.0,
                ..p.bg_base
            },
            selection: Hsla {
                a: p.accent.a * 0.28,
                ..p.accent
            },
            ansi,
        }
    }
}

fn hsla(hex: u32) -> Hsla {
    my_gpui_kit::rgb(hex).into()
}

fn resolve_color(color: Color, colors: &TerminalColors) -> Hsla {
    match color {
        Color::Named(named) => match named {
            NamedColor::Black => colors.ansi[0],
            NamedColor::Red => colors.ansi[1],
            NamedColor::Green => colors.ansi[2],
            NamedColor::Yellow => colors.ansi[3],
            NamedColor::Blue => colors.ansi[4],
            NamedColor::Magenta => colors.ansi[5],
            NamedColor::Cyan => colors.ansi[6],
            NamedColor::White => colors.ansi[7],
            NamedColor::BrightBlack => colors.ansi[8],
            NamedColor::BrightRed => colors.ansi[9],
            NamedColor::BrightGreen => colors.ansi[10],
            NamedColor::BrightYellow => colors.ansi[11],
            NamedColor::BrightBlue => colors.ansi[12],
            NamedColor::BrightMagenta => colors.ansi[13],
            NamedColor::BrightCyan => colors.ansi[14],
            NamedColor::BrightWhite => colors.ansi[15],
            NamedColor::Foreground | NamedColor::BrightForeground => colors.fg,
            NamedColor::Background => colors.bg,
            NamedColor::Cursor => colors.cursor,
            NamedColor::DimBlack => dim(colors.ansi[0]),
            NamedColor::DimRed => dim(colors.ansi[1]),
            NamedColor::DimGreen => dim(colors.ansi[2]),
            NamedColor::DimYellow => dim(colors.ansi[3]),
            NamedColor::DimBlue => dim(colors.ansi[4]),
            NamedColor::DimMagenta => dim(colors.ansi[5]),
            NamedColor::DimCyan => dim(colors.ansi[6]),
            NamedColor::DimWhite => dim(colors.ansi[7]),
            NamedColor::DimForeground => dim(colors.fg),
        },
        Color::Indexed(index) => indexed_color(index, colors),
        Color::Spec(Rgb { r, g, b }) => my_gpui_kit::Rgba {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
        .into(),
    }
}

fn dim(color: Hsla) -> Hsla {
    Hsla {
        a: color.a * 0.66,
        ..color
    }
}

fn indexed_color(index: u8, colors: &TerminalColors) -> Hsla {
    if index < 16 {
        return colors.ansi[index as usize];
    }
    let rgb_of = |r: u8, g: u8, b: u8| -> Hsla {
        my_gpui_kit::Rgba {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
        .into()
    };
    if index < 232 {
        let index = index - 16;
        let level = |value: u8| -> u8 {
            if value == 0 {
                0
            } else {
                55 + value * 40
            }
        };
        return rgb_of(level(index / 36), level((index % 36) / 6), level(index % 6));
    }
    let value = 8 + (index - 232) * 10;
    rgb_of(value, value, value)
}

#[derive(Clone, Copy, PartialEq)]
struct CellStyle {
    fg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    hidden: bool,
}

#[allow(clippy::too_many_arguments)]
fn paint_terminal(
    bounds: Bounds<Pixels>,
    emulator: &Arc<Mutex<TerminalEmulator>>,
    colors: &TerminalColors,
    font_family: &str,
    font_size: Pixels,
    cell_w: Pixels,
    cell_h: Pixels,
    focused: bool,
    cursor_on: bool,
    window: &mut Window,
    cx: &mut App,
) {
    window.paint_quad(my_gpui_kit::fill(bounds, colors.bg));
    let Ok(emulator) = emulator.lock() else {
        return;
    };
    let term = emulator.term();
    let grid = term.grid();
    let cols = term.columns();
    let rows = term.screen_lines();
    let display_offset = grid.display_offset();
    let history_size = term.total_lines().saturating_sub(rows);
    let selection = term
        .selection
        .as_ref()
        .and_then(|selection| selection.to_range(term));
    let cursor_shape = if term.mode().contains(TermMode::SHOW_CURSOR) {
        term.cursor_style().shape
    } else {
        CursorShape::Hidden
    };
    let mut cursor_point = grid.cursor.point;
    if grid[cursor_point].flags.contains(Flags::WIDE_CHAR_SPACER) && cursor_point.column.0 > 0 {
        cursor_point.column = Column(cursor_point.column.0 - 1);
    }
    let cursor_row = cursor_point.line.0 + display_offset as i32;
    let cursor_visible = cursor_on
        && cursor_shape != CursorShape::Hidden
        && cursor_row >= 0
        && cursor_row < rows as i32;
    let cursor_cell = (cursor_visible && cursor_shape == CursorShape::Block)
        .then_some((cursor_row as usize, cursor_point.column.0));

    let origin = bounds.origin;
    let cell_bounds = |col: usize, row: usize, span: usize| Bounds {
        origin: my_gpui_kit::point(
            origin.x + px(PAD_X) + cell_w * col as f32,
            origin.y + px(PAD_Y) + cell_h * row as f32,
        ),
        size: my_gpui_kit::size(cell_w * span as f32, cell_h),
    };

    for row in 0..rows {
        let line = Line(row as i32 - display_offset as i32);
        let row_cells = &grid[line];

        // 1) 单元格背景（非默认底色、反显）按连续同色合并成矩形。
        let mut bg_run: Option<(usize, Hsla)> = None;
        for col in 0..=cols {
            let next = if col < cols {
                let cell = &row_cells[Column(col)];
                let mut fg = resolve_color(cell.fg, colors);
                let mut bg = resolve_color(cell.bg, colors);
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                (bg != colors.bg).then_some(bg)
            } else {
                None
            };
            match (bg_run, next) {
                (Some((start, color)), Some(next)) if color == next => {
                    let _ = (start, color);
                }
                (Some((start, color)), next) => {
                    window.paint_quad(my_gpui_kit::fill(
                        cell_bounds(start, row, col - start),
                        color,
                    ));
                    bg_run = next.map(|color| (col, color));
                }
                (None, Some(next)) => bg_run = Some((col, next)),
                (None, None) => {}
            }
        }

        // 2) 选区高亮（半透明强调色盖在底色上）。
        if let Some(range) = selection {
            let mut sel_run: Option<usize> = None;
            for col in 0..=cols {
                let selected = col < cols && range.contains(Point::new(line, Column(col)));
                match (sel_run, selected) {
                    (Some(start), false) => {
                        window.paint_quad(my_gpui_kit::fill(
                            cell_bounds(start, row, col - start),
                            colors.selection,
                        ));
                        sel_run = None;
                    }
                    (Some(_), true) => {}
                    (None, true) => sel_run = Some(col),
                    (None, false) => {}
                }
            }
        }

        // 3) 光标。
        if cursor_visible && row as i32 == cursor_row {
            let col = cursor_point.column.0;
            match cursor_shape {
                CursorShape::Block => {
                    let cell = cell_bounds(col, row, 1);
                    if focused {
                        window.paint_quad(my_gpui_kit::fill(cell, colors.cursor));
                    } else {
                        // 失焦时画空心框，提示焦点在别处。
                        let thickness = px(1.0);
                        let horizontal = |y: Pixels| Bounds {
                            origin: my_gpui_kit::point(cell.origin.x, y),
                            size: my_gpui_kit::size(cell.size.width, thickness),
                        };
                        let vertical = |x: Pixels| Bounds {
                            origin: my_gpui_kit::point(x, cell.origin.y),
                            size: my_gpui_kit::size(thickness, cell.size.height),
                        };
                        window.paint_quad(my_gpui_kit::fill(
                            horizontal(cell.origin.y),
                            colors.cursor,
                        ));
                        window.paint_quad(my_gpui_kit::fill(
                            horizontal(cell.origin.y + cell.size.height - thickness),
                            colors.cursor,
                        ));
                        window.paint_quad(my_gpui_kit::fill(
                            vertical(cell.origin.x),
                            colors.cursor,
                        ));
                        window.paint_quad(my_gpui_kit::fill(
                            vertical(cell.origin.x + cell.size.width - thickness),
                            colors.cursor,
                        ));
                    }
                }
                CursorShape::Underline => {
                    let cell = cell_bounds(col, row, 1);
                    let thickness = px(2.0);
                    window.paint_quad(my_gpui_kit::fill(
                        Bounds {
                            origin: my_gpui_kit::point(
                                cell.origin.x,
                                cell.origin.y + cell.size.height - thickness,
                            ),
                            size: my_gpui_kit::size(cell.size.width, thickness),
                        },
                        colors.cursor,
                    ));
                }
                CursorShape::Beam => {
                    let cell = cell_bounds(col, row, 1);
                    let thickness = px(2.0);
                    window.paint_quad(my_gpui_kit::fill(
                        Bounds {
                            origin: cell.origin,
                            size: my_gpui_kit::size(thickness, cell.size.height),
                        },
                        colors.cursor,
                    ));
                }
                CursorShape::HollowBlock | CursorShape::Hidden => {}
            }
        }

        // 4) 文字：按样式分段 shaping，段起点按网格列定位，宽字符单独成段保证对齐。
        let mut run_text = String::new();
        let mut run_start = 0usize;
        let mut run_style: Option<CellStyle> = None;
        for col in 0..cols {
            let cell = &row_cells[Column(col)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let mut fg = resolve_color(cell.fg, colors);
            let mut bg = resolve_color(cell.bg, colors);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg.a *= 0.66;
            }
            if cursor_cell == Some((row, col)) {
                fg = colors.cursor_text;
            }
            let hidden = cell.flags.contains(Flags::HIDDEN);
            let style = CellStyle {
                fg,
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                strike: cell.flags.contains(Flags::STRIKEOUT),
                hidden,
            };
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let mut text = String::new();
            text.push(if cell.c.is_control() { ' ' } else { cell.c });
            if let Some(extra) = cell.zerowidth() {
                text.extend(extra.iter().copied().filter(|ch| !ch.is_control()));
            }
            if wide {
                if let Some(previous) = run_style.take() {
                    paint_text_run(
                        &run_text, run_start, row, origin, cell_w, cell_h, previous, font_family,
                        font_size, window, cx,
                    );
                    run_text.clear();
                }
                paint_text_run(
                    &text, col, row, origin, cell_w, cell_h, style, font_family, font_size, window,
                    cx,
                );
                continue;
            }
            match run_style {
                Some(previous) if previous == style => run_text.push_str(&text),
                Some(previous) => {
                    paint_text_run(
                        &run_text, run_start, row, origin, cell_w, cell_h, previous, font_family,
                        font_size, window, cx,
                    );
                    run_text.clear();
                    run_start = col;
                    run_style = Some(style);
                    run_text.push_str(&text);
                }
                None => {
                    run_start = col;
                    run_style = Some(style);
                    run_text.push_str(&text);
                }
            }
        }
        if let Some(style) = run_style.take() {
            paint_text_run(
                &run_text, run_start, row, origin, cell_w, cell_h, style, font_family, font_size,
                window, cx,
            );
        }
    }

    // 5) 回滚条：历史内容可滚动时在右侧画细滑块。
    if history_size > 0 {
        let track_height = bounds.size.height.as_f32();
        let total = (rows + history_size) as f32;
        let thumb_height = (rows as f32 / total * track_height).max(18.0);
        let progress = (display_offset as f32 / history_size as f32).clamp(0.0, 1.0);
        let thumb_y = bounds.origin.y.as_f32() + (1.0 - progress) * (track_height - thumb_height);
        let x = bounds.origin.x + bounds.size.width - px(4.0);
        window.paint_quad(my_gpui_kit::fill(
            Bounds {
                origin: my_gpui_kit::point(x, px(thumb_y)),
                size: my_gpui_kit::size(px(3.0), px(thumb_height)),
            },
            Hsla {
                a: colors.cursor.a * 0.35,
                ..colors.cursor
            },
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text_run(
    text: &str,
    start_col: usize,
    row: usize,
    origin: my_gpui_kit::Point<Pixels>,
    cell_w: Pixels,
    cell_h: Pixels,
    style: CellStyle,
    font_family: &str,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    if style.hidden {
        return;
    }
    let visible = text.trim_end();
    if visible.is_empty() {
        return;
    }
    let font = Font {
        family: SharedString::from(font_family.to_string()),
        weight: if style.bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        },
        style: if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        fallbacks: Some(terminal_font_fallbacks()),
        ..Font::default()
    };
    let run = TextRun {
        len: visible.len(),
        font,
        color: style.fg,
        background_color: None,
        underline: style.underline.then_some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(style.fg),
            wavy: false,
        }),
        strikethrough: style.strike.then_some(StrikethroughStyle {
            thickness: px(1.0),
            color: Some(style.fg),
        }),
    };
    let line = window.text_system().shape_line(
        SharedString::from(visible.to_string()),
        font_size,
        &[run],
        None,
    );
    let position = my_gpui_kit::point(
        origin.x + px(PAD_X) + cell_w * start_col as f32,
        origin.y + px(PAD_Y) + cell_h * row as f32,
    );
    let _ = line.paint(position, cell_h, TextAlign::Left, None, window, cx);
}

fn terminal_exit_label(code: u32) -> String {
    if code == 0 {
        "已退出（代码 0）".into()
    } else if code & 0x8000_0000 != 0 {
        format!("已退出（0x{code:08X}）")
    } else {
        format!("已退出（代码 {code}）")
    }
}

/// 终端字体回退：等宽字体普遍缺中文字形，缺字时逐级落到系统 CJK / 符号字体，
/// 避免出现豆腐块（对齐 Tauri 版「等宽首选 + CJK 回退」的字体栈）。
fn terminal_font_fallbacks() -> FontFallbacks {
    static FALLBACKS: LazyLock<FontFallbacks> = LazyLock::new(|| {
        FontFallbacks::from_fonts(
            ["Microsoft YaHei UI", "Microsoft YaHei", "SimSun", "Segoe UI Symbol"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        )
    });
    FALLBACKS.clone()
}

/// 终端首选字体：显式配置 > 自动探测的 Windows Terminal 字体 > 系统等宽 Consolas。
pub(crate) fn terminal_font_family(prefs: &SettingsValues) -> String {
    let configured = prefs.terminal_font_family.trim();
    if !configured.is_empty() {
        return configured.to_string();
    }
    if prefs.terminal_font_auto {
        if let Some(face) = detected_terminal_font() {
            return face.to_string();
        }
    }
    crate::MONO_FONT_FAMILY.to_string()
}

/// 系统终端（Windows Terminal）配置的字体名；进程内只读一次。
fn detected_terminal_font() -> Option<&'static str> {
    static DETECTED: LazyLock<Option<String>> = LazyLock::new(windows_terminal_font_face);
    DETECTED.as_deref()
}

fn windows_terminal_font_face() -> Option<String> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let base = std::path::PathBuf::from(local);
    let candidates = [
        base.join("Packages/Microsoft.WindowsTerminal_8wekyb3d8bbwe/LocalState/settings.json"),
        base.join("Microsoft/Windows Terminal/settings.json"),
    ];
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(face) = find_terminal_font_face(&value) {
            return Some(face);
        }
    }
    None
}

/// 从 Windows Terminal settings.json 取字体名：defaults → 默认 profile → 任意 profile。
fn find_terminal_font_face(value: &serde_json::Value) -> Option<String> {
    fn face_of(node: &serde_json::Value) -> Option<String> {
        node.get("font")?
            .get("face")?
            .as_str()
            .map(str::trim)
            .filter(|face| !face.is_empty())
            .map(str::to_string)
    }
    let profiles = value.get("profiles")?;
    if let Some(face) = profiles.get("defaults").and_then(face_of) {
        return Some(face);
    }
    let list = profiles.get("list")?.as_array()?;
    fn normalized_guid(node: &serde_json::Value, key: &str) -> Option<String> {
        node.get(key)
            .and_then(|id| id.as_str())
            .map(|id| id.trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase())
    }
    let default_profile = normalized_guid(value, "defaultProfile").and_then(|guid| {
        list.iter()
            .find(|profile| normalized_guid(profile, "guid").as_deref() == Some(guid.as_str()))
    });
    default_profile
        .and_then(face_of)
        .or_else(|| list.iter().find_map(face_of))
}

const STATUS_DLL_INIT_FAILED: u32 = 0xC000_0142;

/// Windows 会在子进程 DLL 初始化失败时弹系统错误框；终端启动期间临时关闭，
/// 让失败只体现在终端状态栏，不遮挡整个桌面。
#[cfg(windows)]
fn without_child_error_dialogs<T>(spawn: impl FnOnce() -> T) -> T {
    let previous = unsafe {
        SetErrorMode(
            SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX,
        )
    };
    let result = spawn();
    unsafe { SetErrorMode(previous) };
    result
}

fn spawn_terminal(
    cwd: &std::path::Path,
    prefs: &SettingsValues,
) -> Result<TerminalTab, String> {
    let tab = spawn_terminal_once(cwd, prefs, None, false)?;
    let default_powershell = cfg!(windows) && prefs.terminal_shell.trim().is_empty();
    if default_powershell
        && early_exit_code(&tab, Duration::from_millis(900)) == Some(STATUS_DLL_INIT_FAILED)
    {
        // 默认 PowerShell 在 DLL 初始化阶段失败：先试一次 -NoProfile，
        // 用来区分 profile 模块问题与系统/ConPTY 问题。
        drop(tab);
        let mut fallback = spawn_terminal_once(cwd, prefs, None, true)?;
        if early_exit_code(&fallback, Duration::from_millis(900)) == Some(STATUS_DLL_INIT_FAILED)
        {
            // 两种 PowerShell 都失败时兜底到 cmd，至少保证终端可用；
            // 标题里保留兜底来源，用户不会误以为仍是 PowerShell。
            drop(fallback);
            let mut cmd = spawn_terminal_once(cwd, prefs, Some("cmd.exe"), false)?;
            cmd.title.push_str(" (cmd 兜底)");
            return Ok(cmd);
        }
        fallback.title.push_str(" (NoProfile)");
        return Ok(fallback);
    }
    Ok(tab)
}

/// 启动后短暂观察 shell 是否立即以指定状态码退出；正常启动返回 None。
fn early_exit_code(tab: &TerminalTab, timeout: Duration) -> Option<u32> {
    let deadline = Instant::now() + timeout;
    loop {
        let code = tab
            .child
            .lock()
            .ok()
            .and_then(|mut child| child.try_wait().ok().flatten())
            .map(|status| status.exit_code());
        if code.is_some() {
            return code;
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn spawn_terminal_once(
    cwd: &std::path::Path,
    prefs: &SettingsValues,
    shell_override: Option<&str>,
    no_profile: bool,
) -> Result<TerminalTab, String> {
    let system = native_pty_system();
    let pair = system
        .openpty(PtySize {
            rows: 32,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("创建 PTY 失败：{error}"))?;
    let custom_shell = prefs.terminal_shell.trim();
    let default_shell = if cfg!(windows) {
        "powershell.exe"
    } else {
        "/bin/bash"
    };
    let shell = shell_override
        .map(str::to_string)
        .unwrap_or_else(|| {
            if custom_shell.is_empty() {
                default_shell.to_string()
            } else {
                custom_shell.to_string()
            }
        });
    let mut command = CommandBuilder::new(&shell);
    let shell_lower = shell.to_lowercase();
    let shell_is_powershell =
        cfg!(windows) && (shell_lower.contains("powershell") || shell_lower.contains("pwsh"));
    if shell_is_powershell {
        command.arg("-NoLogo");
        if no_profile {
            command.arg("-NoProfile");
        }
    }
    // 让 git/msys 等按 xterm-256color 输出彩色序列；ConPTY 自身不依赖 TERM。
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.cwd(cwd);
    #[cfg(windows)]
    let spawn_result = without_child_error_dialogs(|| pair.slave.spawn_command(command));
    #[cfg(not(windows))]
    let spawn_result = pair.slave.spawn_command(command);
    let mut child = spawn_result.map_err(|error| format!("启动 shell 失败：{error}"))?;
    drop(pair.slave);
    // 越早挂 Job 越好：shell 在 profile 里派生的后代也要一起纳入清理。
    let job = omp_core::pty::attach_terminal_job(child.as_ref());
    let mut reader = match pair.master.try_clone_reader() {
        Ok(reader) => reader,
        Err(error) => {
            let _ = child.kill();
            return Err(format!("读取终端失败：{error}"));
        }
    };
    let writer = match pair.master.take_writer() {
        Ok(writer) => writer,
        Err(error) => {
            let _ = child.kill();
            return Err(format!("写入终端失败：{error}"));
        }
    };
    let writer = Arc::new(Mutex::new(writer));
    let osc_title = Arc::new(Mutex::new(None));
    let emulator = Arc::new(Mutex::new(TerminalEmulator::new(
        120,
        32,
        prefs.terminal_scrollback as usize,
        terminal_cursor_style(prefs),
        Arc::clone(&writer),
        Arc::clone(&osc_title),
    )));
    let revision = Arc::new(AtomicU64::new(0));
    let reader_emulator = Arc::clone(&emulator);
    let wakeup = Arc::clone(&revision);
    std::thread::spawn(move || {
        let mut bytes = [0u8; 8192];
        loop {
            match reader.read(&mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if let Ok(mut emulator) = reader_emulator.lock() {
                        emulator.feed(&bytes[..count]);
                    }
                    wakeup.fetch_add(1, Ordering::Release);
                }
            }
        }
    });
    let child = Arc::new(Mutex::new(child));
    let exit_code = Arc::new(Mutex::new(None));
    let watcher_child = Arc::clone(&child);
    let watcher_exit = Arc::clone(&exit_code);
    std::thread::spawn(move || loop {
        let status = watcher_child
            .lock()
            .ok()
            .and_then(|mut child| child.try_wait().ok().flatten());
        if let Some(status) = status {
            if let Ok(mut code) = watcher_exit.lock() {
                *code = Some(status.exit_code());
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    });
    Ok(TerminalTab {
        title: format!(
            "终端 {}",
            cwd.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("shell")
        ),
        writer,
        child,
        emulator,
        revision,
        job,
        exit_code,
        view: Arc::new(Mutex::new(ViewGeometry::default())),
        applied_size: (120, 32),
        osc_title,
        master: Some(pair.master),
    })
}

struct TerminalDockResize;
struct TerminalDockResizeGhost;

impl Render for TerminalDockResizeGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(1.0)).h(px(4.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resized_height_clamps_to_range() {
        assert_eq!(TerminalDock::resized_height(240.0, 500.0, 400.0), 340.0);
        assert_eq!(TerminalDock::resized_height(240.0, 500.0, 600.0), 160.0);
        assert_eq!(TerminalDock::resized_height(600.0, 500.0, 0.0), 640.0);
        assert_eq!(TerminalDock::clamp_height(f32::NAN), 240.0);
    }

    #[my_gpui_kit::test]
    fn drag_resize_updates_and_persists_clamped_height(cx: &mut my_gpui_kit::TestAppContext) {
        let (workbench, dock) = cx.update(|cx| {
            my_gpui_kit::init(cx);
            let dirs = omp_core::host::AppDirs::new(
                "terminal-dock-test",
                std::env::temp_dir().join("omp-terminal-dock-test"),
                std::env::temp_dir().join("omp-terminal-dock-test-config"),
                std::env::temp_dir().join("omp-terminal-dock-test-local"),
                Some(std::env::temp_dir()),
            );
            let status = crate::app::StatusSnapshot {
                app_version: "test",
                omp_version: "test".into(),
                omp_executable: None,
                install_state: crate::InstallState::Missing,
                omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
                omp_recommended_version: None,
                omp_minimum_version: None,
                data_dir: std::path::PathBuf::from("data"),
                log_dir: std::path::PathBuf::from("logs"),
                architecture: "x86_64",
                runtime_arch: "x86_64",
                runtime_error: None,
            };
            let workbench = cx.new(|_| Workbench::new(dirs, status));
            let dock = cx.new(|cx| TerminalDock::new(workbench.clone(), cx));
            (workbench, dock)
        });
        dock.update(cx, |dock, cx| {
            dock.begin_resize(500.0, cx);
            assert_eq!(dock.drag_resize_to(400.0, cx), Some(340.0));
            assert_eq!(dock.drag_resize_to(100.0, cx), Some(640.0));
            assert_eq!(dock.drag_resize_to(900.0, cx), Some(160.0));
            assert_eq!(dock.finish_resize(cx), Some(160.0));
            assert_eq!(dock.finish_resize(cx), None);
        });
        assert_eq!(cx.update(|cx| workbench.read(cx).terminal_dock_height), 160.0);
    }

    #[test]
    fn terminal_font_face_prefers_defaults_then_default_profile() {
        let value = serde_json::json!({
            "defaultProfile": "{11111111-2222-3333-4444-555555555555}",
            "profiles": {
                "defaults": { "font": { "face": "Defaults Face" } },
                "list": [
                    { "guid": "{11111111-2222-3333-4444-555555555555}", "font": { "face": "Profile Face" } },
                    { "guid": "{99999999-8888-7777-6666-555555555555}", "font": { "face": "Other Face" } }
                ]
            }
        });
        assert_eq!(find_terminal_font_face(&value).as_deref(), Some("Defaults Face"));

        let mut no_defaults = value.clone();
        no_defaults["profiles"]["defaults"] = serde_json::json!({});
        assert_eq!(
            find_terminal_font_face(&no_defaults).as_deref(),
            Some("Profile Face")
        );

        let mut only_other = no_defaults.clone();
        only_other["profiles"]["list"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        assert_eq!(
            find_terminal_font_face(&only_other).as_deref(),
            Some("Other Face")
        );
        assert_eq!(find_terminal_font_face(&serde_json::json!({})), None);
    }

    #[test]
    fn terminal_font_family_prefers_configured_over_auto() {
        let mut prefs = SettingsValues::default();
        prefs.terminal_font_family = "JetBrains Mono".into();
        assert_eq!(terminal_font_family(&prefs), "JetBrains Mono");
        prefs.terminal_font_family.clear();
        prefs.terminal_font_auto = false;
        assert_eq!(terminal_font_family(&prefs), crate::MONO_FONT_FAMILY);
    }

    #[test]
    fn exit_label_keeps_windows_ntstatus_readable() {
        assert_eq!(terminal_exit_label(0), "已退出（代码 0）");
        assert_eq!(terminal_exit_label(7), "已退出（代码 7）");
        assert_eq!(
            terminal_exit_label(0xC000_0142),
            "已退出（0xC0000142）"
        );
    }

    #[test]
    fn key_translation_covers_navigation_and_control() {
        let mode = TermMode::default();
        assert_eq!(
            translate_key("enter", None, false, false, false, false, mode),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            translate_key("up", None, false, false, false, false, mode),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            translate_key("c", None, true, false, false, false, mode),
            Some(vec![0x03])
        );
        // 可打印字符交给平台文本输入（WM_CHAR / IME），不在这里吞掉。
        assert_eq!(
            translate_key("a", Some("a"), false, false, false, false, mode),
            None
        );
        // Alt+字母是 ESC 前缀的 meta 序列。
        assert_eq!(
            translate_key("a", Some("a"), false, true, false, false, mode),
            Some(b"\x1ba".to_vec())
        );
        // 应用光标模式走 SS3 方向键。
        assert_eq!(
            translate_key(
                "up",
                None,
                false,
                false,
                false,
                false,
                TermMode::APP_CURSOR
            ),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            translate_key("tab", None, false, false, true, false, mode),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            translate_key("pageup", None, false, false, false, false, mode),
            Some(b"\x1b[5~".to_vec())
        );
        assert_eq!(
            translate_key("f5", None, false, false, false, false, mode),
            Some(b"\x1b[15~".to_vec())
        );
        assert_eq!(
            translate_key("c", None, true, false, true, false, mode),
            Some(vec![0x03])
        );
        // Ctrl+空格是 NUL，Ctrl+[ 是 ESC。
        assert_eq!(
            translate_key("space", Some(" "), true, false, false, false, mode),
            Some(vec![0x00])
        );
        assert_eq!(
            translate_key("[", None, true, false, false, false, mode),
            Some(vec![0x1b])
        );
    }

    #[test]
    fn paste_normalizes_newlines_and_honors_bracketed_paste() {
        assert_eq!(paste_bytes("a\r\nb\nc", false), b"a\rb\rc".to_vec());
        assert_eq!(
            paste_bytes("a\nb", true),
            b"\x1b[200~a\rb\x1b[201~".to_vec()
        );
    }

    #[test]
    fn color_resolution_handles_indexed_and_truecolor() {
        let theme = my_gpui_kit::Theme::dark(180.0);
        let colors = TerminalColors::from_theme(&theme, 1.0);
        let red = resolve_color(Color::Named(NamedColor::Red), &colors);
        assert_eq!(red, colors.ansi[1]);
        let fg = resolve_color(Color::Named(NamedColor::Foreground), &colors);
        assert_eq!(fg, colors.fg);
        let indexed = resolve_color(Color::Indexed(196), &colors);
        assert_eq!(indexed, hsla(0xff0000));
        let gray = resolve_color(Color::Indexed(232), &colors);
        assert_eq!(gray, hsla(0x080808));
        let spec = resolve_color(
            Color::Spec(Rgb {
                r: 0x12,
                g: 0x34,
                b: 0x56,
            }),
            &colors,
        );
        assert_eq!(spec, hsla(0x123456));
    }

    /// 真实进程回归：shell 必须保持存活、回应 conhost 的 ESC[6n 光标握手，
    /// 并把提示符写进终端网格；转义序列不应作为可见字符留在网格里。
    #[cfg(windows)]
    #[test]
    fn spawned_shell_stays_alive_and_prints_prompt() {
        // 与 project_ops 的 git 子进程测试串行：并行全量测试下机器被 git 占满时，
        // PowerShell 冷启动可能超过 30 秒。
        let _env = crate::project_ops::tests::env_lock();
        let temp = tempfile::tempdir().expect("tempdir");
        let prefs = SettingsValues::default();
        let tab = spawn_terminal(temp.path(), &prefs).expect("启动终端");
        assert!(
            !tab.title.contains("兜底"),
            "PowerShell 不应被兜底到 cmd：{}",
            tab.title
        );
        // 并行全量测试时机器繁忙，PowerShell 冷启动可能超过 30 秒。
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let (has_text, has_escape) = {
                let emulator = tab.emulator.lock().unwrap();
                let grid = emulator.term().grid();
                let mut has_text = false;
                let mut has_escape = false;
                for row in 0..emulator.screen_lines() {
                    for col in 0..emulator.columns() {
                        let cell = &grid[Line(row as i32)][Column(col)];
                        if cell.c == '\u{1b}' || cell.c == '\u{7}' {
                            has_escape = true;
                        }
                        if cell.c != ' '
                            && !cell
                                .flags
                                .contains(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                        {
                            has_text = true;
                        }
                    }
                }
                (has_text, has_escape)
            };
            assert!(!has_escape, "转义序列不应渲染成可见字符");
            if has_text {
                break;
            }
            let exited = *tab.exit_code.lock().unwrap();
            assert_eq!(exited, None, "shell 提前退出");
            assert!(
                Instant::now() < deadline,
                "shell 60 秒内没有输出提示符"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
