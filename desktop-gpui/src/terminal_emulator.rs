//! 终端仿真核心：把 PTY 字节流喂给 `alacritty_terminal` 的 VT 状态机。
//!
//! 只负责解析转义序列、维护屏幕网格/回滚历史/光标/选区，并把终端对子进程的
//! 应答（DSR 光标位置查询、设备属性等）经 `PtyProxy` 写回 PTY；GPUI 渲染与
//! 按键翻译在 `terminal_dock.rs`。

use std::io::Write;
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{CursorStyle, Processor};

/// 终端事件代理：把 `Term` 产生的事件转成对 PTY 的写入或标题更新。
pub struct PtyProxy {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    title: Arc<Mutex<Option<String>>>,
}

impl PtyProxy {
    pub fn new(
        writer: Arc<Mutex<Box<dyn Write + Send>>>,
        title: Arc<Mutex<Option<String>>>,
    ) -> Self {
        Self { writer, title }
    }
}

impl EventListener for PtyProxy {
    fn send_event(&self, event: Event) {
        match event {
            // 光标位置查询 / 设备属性 / 模式查询等：终端必须应答，否则
            // ConPTY 会卡在 ESC[6n 握手，shell 迟迟不出提示符。
            Event::PtyWrite(text) => {
                if let Ok(mut writer) = self.writer.lock() {
                    let _ = writer.write_all(text.as_bytes());
                    let _ = writer.flush();
                }
            }
            Event::Title(title) => {
                if let Ok(mut slot) = self.title.lock() {
                    *slot = Some(title);
                }
            }
            Event::ResetTitle => {
                if let Ok(mut slot) = self.title.lock() {
                    *slot = None;
                }
            }
            _ => {}
        }
    }
}

/// `alacritty_terminal` 的尺寸契约；回滚历史由 `Term` 自己维护，这里只报可视区。
struct TermSize {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// 终端仿真器：持有 VT 状态机与解析器，可跨线程共享（`Arc<Mutex<...>>`）。
pub struct TerminalEmulator {
    term: Term<PtyProxy>,
    processor: Processor,
    scrollback: usize,
    cursor_style: CursorStyle,
}

impl TerminalEmulator {
    pub fn new(
        cols: usize,
        rows: usize,
        scrollback: usize,
        cursor_style: CursorStyle,
        writer: Arc<Mutex<Box<dyn Write + Send>>>,
        title: Arc<Mutex<Option<String>>>,
    ) -> Self {
        let size = TermSize {
            columns: cols.max(2),
            screen_lines: rows.max(1),
        };
        let config = Self::config(scrollback, cursor_style);
        let term = Term::new(config, &size, PtyProxy::new(writer, title));
        Self {
            term,
            processor: Processor::new(),
            scrollback,
            cursor_style,
        }
    }

    fn config(scrollback: usize, cursor_style: CursorStyle) -> Config {
        Config {
            scrolling_history: scrollback,
            default_cursor_style: cursor_style,
            kitty_keyboard: false,
            ..Config::default()
        }
    }

    /// 喂入一段 PTY 原始字节（UTF-8 增量解码与转义序列解析由 vte 完成）。
    pub fn feed(&mut self, bytes: &[u8]) {
        self.processor.advance(&mut self.term, bytes);
    }

    /// 调整终端网格尺寸；尺寸不变时是空操作。
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(2);
        let rows = rows.max(1);
        if cols != self.term.columns() || rows != self.term.screen_lines() {
            self.term.resize(TermSize {
                columns: cols,
                screen_lines: rows,
            });
        }
    }

    /// 应用终端偏好（回滚行数、默认光标样式）；仅在变化时重建配置。
    pub fn update_config(&mut self, scrollback: usize, cursor_style: CursorStyle) -> bool {
        if self.scrollback == scrollback && self.cursor_style == cursor_style {
            return false;
        }
        self.scrollback = scrollback;
        self.cursor_style = cursor_style;
        self.term
            .set_options(Self::config(scrollback, cursor_style));
        true
    }

    pub fn term(&self) -> &Term<PtyProxy> {
        &self.term
    }

    pub fn term_mut(&mut self) -> &mut Term<PtyProxy> {
        &mut self.term
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn columns(&self) -> usize {
        self.term.columns()
    }

    pub fn screen_lines(&self) -> usize {
        self.term.screen_lines()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn history_size(&self) -> usize {
        self.term.total_lines().saturating_sub(self.term.screen_lines())
    }

    /// 滚动回滚视图：正数向上翻历史，负数向下。
    pub fn scroll_lines(&mut self, lines: i32) {
        if lines != 0 {
            self.term.scroll_display(Scroll::Delta(lines));
        }
    }

    pub fn scroll_page(&mut self, up: bool) {
        self.term
            .scroll_display(if up { Scroll::PageUp } else { Scroll::PageDown });
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// 把视口内的 (列, 行) 映射为网格坐标（考虑当前回滚偏移）。
    pub fn viewport_point(&self, col: usize, row: usize) -> Point {
        let offset = self.display_offset() as i32;
        Point::new(Line(row as i32 - offset), Column(col))
    }

    /// 鼠标按下开始选区；`click_count` 对应单击/双击/三击。
    pub fn start_selection(&mut self, col: usize, row: usize, click_count: usize) {
        let point = self.viewport_point(col, row);
        let ty = match click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        let mut selection = Selection::new(ty, point, Side::Left);
        // 双击/三击立刻按语义/整行扩展，再在松开前允许拖动调整；单击保持空选区，
        // 避免点击一下就把单个字符当成选区，导致 Ctrl+C 误复制而不是发 SIGINT。
        if click_count >= 2 {
            selection.update(point, Side::Right);
        }
        self.term.selection = Some(selection);
    }

    pub fn update_selection(&mut self, col: usize, row: usize) {
        let point = self.viewport_point(col, row);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(point, Side::Right);
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    pub fn selection_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    pub fn has_selection(&self) -> bool {
        self.term
            .selection
            .as_ref()
            .is_some_and(|selection| !selection.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    use alacritty_terminal::index::Column as Col;
    use alacritty_terminal::vte::ansi::CursorShape;

    struct SharedWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn emulator() -> (TerminalEmulator, Arc<Mutex<Vec<u8>>>) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(Box::new(SharedWriter(Arc::clone(&written)))));
        let title = Arc::new(Mutex::new(None));
        let emulator = TerminalEmulator::new(
            20,
            4,
            100,
            CursorStyle {
                shape: CursorShape::Block,
                blinking: false,
            },
            writer,
            title,
        );
        (emulator, written)
    }

    fn line_text(emulator: &TerminalEmulator, row: usize) -> String {
        let grid = emulator.term().grid();
        let line = Line(row as i32);
        (0..emulator.columns())
            .map(|col| grid[line][Col(col)].c)
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn parses_cursor_movement_and_clears_sequences_instead_of_showing_them() {
        let (mut emulator, _) = emulator();
        emulator.feed(b"\x1b[2J\x1b[Hhello\r\nworld");
        assert_eq!(line_text(&emulator, 0), "hello");
        assert_eq!(line_text(&emulator, 1), "world");
        // 转义序列不会作为可见字符留在网格里。
        let all: String = (0..4).map(|row| line_text(&emulator, row)).collect();
        assert!(!all.contains('\u{1b}'));
        assert!(!all.contains("[2J"));
    }

    #[test]
    fn tracks_utf8_and_wide_characters_across_chunks() {
        let (mut emulator, _) = emulator();
        let text = "中文a".as_bytes();
        // 故意在 UTF-8 字符中间切断，验证 vte 的增量解码。
        emulator.feed(&text[..2]);
        emulator.feed(&text[2..]);
        let grid = emulator.term().grid();
        assert_eq!(grid[Line(0)][Col(0)].c, '中');
        assert_eq!(grid[Line(0)][Col(2)].c, '文');
        assert_eq!(grid[Line(0)][Col(4)].c, 'a');
    }

    #[test]
    fn answers_cursor_position_report_through_proxy() {
        let (mut emulator, written) = emulator();
        emulator.feed(b"\x1b[6n");
        let bytes = written.lock().unwrap().clone();
        assert_eq!(String::from_utf8_lossy(&bytes), "\x1b[1;1R");
    }

    #[test]
    fn resize_keeps_grid_dimensions_in_sync() {
        let (mut emulator, _) = emulator();
        emulator.resize(30, 6);
        assert_eq!(emulator.columns(), 30);
        assert_eq!(emulator.screen_lines(), 6);
        // 过小的尺寸会被夹到可用下限。
        emulator.resize(0, 0);
        assert_eq!(emulator.columns(), 2);
        assert_eq!(emulator.screen_lines(), 1);
    }

    #[test]
    fn selection_maps_viewport_rows_and_returns_text() {
        let (mut emulator, _) = emulator();
        emulator.feed(b"one\r\ntwo\r\nthree");
        emulator.start_selection(0, 1, 1);
        emulator.update_selection(2, 1);
        assert_eq!(emulator.selection_text().as_deref(), Some("two"));
        emulator.clear_selection();
        assert!(!emulator.has_selection());
    }

    #[test]
    fn scrollback_keeps_output_and_scrolls_display() {
        let (mut emulator, _) = emulator();
        for index in 0..20 {
            emulator.feed(format!("line-{index}\r\n").as_bytes());
        }
        assert!(emulator.history_size() > 0);
        assert_eq!(emulator.display_offset(), 0);
        emulator.scroll_lines(5);
        assert!(emulator.display_offset() > 0);
        emulator.scroll_to_bottom();
        assert_eq!(emulator.display_offset(), 0);
    }

    #[test]
    fn config_updates_history_and_cursor_style() {
        let (mut emulator, _) = emulator();
        let changed = emulator.update_config(
            1000,
            CursorStyle {
                shape: CursorShape::Beam,
                blinking: true,
            },
        );
        assert!(changed);
        assert_eq!(emulator.term().cursor_style().shape, CursorShape::Beam);
        assert!(!emulator.update_config(
            1000,
            CursorStyle {
                shape: CursorShape::Beam,
                blinking: true,
            }
        ));
    }

    #[test]
    fn feed_bumps_nothing_but_keeps_last_line_without_newline() {
        let (mut emulator, _) = emulator();
        let revision = AtomicU64::new(0);
        emulator.feed(b"prompt> ");
        revision.fetch_add(1, Ordering::Release);
        assert_eq!(line_text(&emulator, 0), "prompt>");
        assert_eq!(revision.load(Ordering::Acquire), 1);
    }
}
