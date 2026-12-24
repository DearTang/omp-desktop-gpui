//! 底部终端坞：按归属（会话 id 或 `welcome:<cwd>`）各一套终端标签，切换会话保活。
//!
//! PTY 输出按 UTF-8 增量解码后追加，滚动缓冲上限 200 KB；本模块只管终端坞本身，
//! 不再经由 `dialogs.rs` 的居中弹窗。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

use crate::workbench::Workbench;

struct TerminalTab {
    title: String,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Arc<Mutex<Box<dyn portable_pty::Child + Send + Sync>>>,
    output: Arc<Mutex<String>>,
    revision: Arc<AtomicU64>,
}

impl Drop for TerminalTab {
    fn drop(&mut self) {
        // portable-pty 不会在 drop 时杀进程：只结束本标签自己的 shell。
        let _ = self.child.lock().map(|mut child| child.kill());
    }
}

/// 一个归属（会话）名下的全部终端。
#[derive(Default)]
struct OwnerTerminals {
    tabs: Vec<TerminalTab>,
    active: usize,
}

pub struct TerminalDock {
    workbench: Entity<Workbench>,
    owners: HashMap<String, OwnerTerminals>,
    /// 上次渲染时该归属的输出长度，用于判断是否要跟随到底。
    last_len: usize,
    error: Option<String>,
    scroll: ScrollHandle,
    focus: my_gpui_kit::FocusHandle,
}

impl TerminalDock {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        Self {
            workbench,
            owners: HashMap::new(),
            last_len: 0,
            error: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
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

    fn ensure_terminal(&mut self, cx: &mut Context<Self>) {
        let key = Self::owner_key(cx, &self.workbench);
        if self
            .owners
            .get(&key)
            .is_some_and(|owner| !owner.tabs.is_empty())
        {
            return;
        }
        let Some(cwd) = self.cwd(cx) else {
            return;
        };
        match spawn_terminal(&cwd) {
            Ok(tab) => {
                let owner = self.owners.entry(key).or_default();
                owner.tabs.push(tab);
                owner.active = owner.tabs.len() - 1;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn active_tab(&self, cx: &App) -> Option<&TerminalTab> {
        let key = Self::owner_key(cx, &self.workbench);
        let owner = self.owners.get(&key)?;
        owner.tabs.get(owner.active)
    }

    fn new_tab(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd(cx) else {
            self.error = Some("请先选择项目".into());
            cx.notify();
            return;
        };
        match spawn_terminal(&cwd) {
            Ok(tab) => {
                let key = Self::owner_key(cx, &self.workbench);
                let owner = self.owners.entry(key).or_default();
                owner.tabs.push(tab);
                owner.active = owner.tabs.len() - 1;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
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
        cx.notify();
    }

    fn write(&self, text: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab(cx) else {
            return;
        };
        if let Ok(mut writer) = tab.writer.lock() {
            let _ = writer.write_all(text.as_bytes());
            let _ = writer.flush();
        }
    }

    /// 把一次按键翻译成写入 PTY 的字节。
    pub fn key_bytes(key: &str, ctrl: bool) -> Option<&'static str> {
        if ctrl {
            return match key {
                "c" => Some("\u{3}"),
                "d" => Some("\u{4}"),
                "l" => Some("\u{c}"),
                _ => None,
            };
        }
        match key {
            "enter" => Some("\r"),
            "tab" => Some("\t"),
            "backspace" => Some("\u{7f}"),
            "escape" => Some("\u{1b}"),
            "up" => Some("\u{1b}[A"),
            "down" => Some("\u{1b}[B"),
            "left" => Some("\u{1b}[D"),
            "right" => Some("\u{1b}[C"),
            "home" => Some("\u{1b}[H"),
            "end" => Some("\u{1b}[F"),
            _ => None,
        }
    }
}

impl Render for TerminalDock {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_terminal(cx);
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let key = Self::owner_key(cx, &self.workbench);
        let (titles, active, output, revision) = {
            let Some(owner) = self.owners.get(&key) else {
                return div().into_any_element();
            };
            let Some(tab) = owner.tabs.get(owner.active) else {
                return div().into_any_element();
            };
            (
                owner
                    .tabs
                    .iter()
                    .map(|tab| tab.title.clone())
                    .collect::<Vec<_>>(),
                owner.active,
                tab.output
                    .lock()
                    .map(|text| text.clone())
                    .unwrap_or_default(),
                tab.revision.load(Ordering::Acquire),
            )
        };
        // 输出变长时跟随到底；用户上滚后 ScrollHandle 保持自己的偏移。
        if output.len() != self.last_len {
            self.last_len = output.len();
            self.scroll.scroll_to_bottom();
        }
        let _ = revision;
        let error = self.error.clone();
        let weak = cx.entity();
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
                        let key = {
                            let this = entity.read(cx);
                            Self::owner_key(cx, &this.workbench)
                        };
                        entity.update(cx, |this, cx| {
                            if let Some(owner) = this.owners.get_mut(&key) {
                                owner.active = index;
                            }
                            cx.notify();
                        });
                    })
                    .child(
                        my_gpui_kit::MyIconButton::new(
                            SharedString::from(format!("terminal-tab-close-{index}")),
                            "Close",
                        )
                        .size(px(14.0))
                        .accessibility_label("关闭终端")
                        .on_click({
                            let entity = close_entity;
                            move |_, cx| {
                                entity.update(cx, |this, cx| this.close_tab(index, cx));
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
                    .h(px(4.0))
                    .flex_shrink_0()
                    .cursor(my_gpui_kit::CursorStyle::ResizeUpDown)
                    .bg(p.border_subtle),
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
                            .size(px(20.0))
                            .accessibility_label("新建终端")
                            .on_click({
                                let entity = weak.clone();
                                move |_, cx| {
                                    entity.update(cx, |this, cx| this.new_tab(cx));
                                }
                            }),
                    )
                    .child(
                        my_gpui_kit::MyIconButton::new("terminal-dock-close", "Close")
                            .size(px(20.0))
                            .accessibility_label("关闭终端坞")
                            .on_click({
                                let entity = weak.clone();
                                move |_, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.workbench.update(cx, |wb, cx| {
                                            wb.terminal_dock = false;
                                            cx.notify();
                                        });
                                    });
                                }
                            }),
                    ),
            )
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child(error),
                )
            })
            .child(
                div()
                    .id("terminal-dock-output")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px_2()
                    .py_1()
                    .text_xs()
                    .font_family("Consolas")
                    .whitespace_normal()
                    .child(output),
            )
            .child(
                div()
                    .id("terminal-dock-input")
                    .h(px(28.0))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .px_2()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("点击此处后直接输入；Ctrl+C 中断")
                    .on_key_down({
                        let entity = weak.clone();
                        move |event: &my_gpui_kit::KeyDownEvent, _, cx| {
                            let key = event.keystroke.key.as_str();
                            let ctrl = event.keystroke.modifiers.control;
                            let bytes =
                                Self::key_bytes(key, ctrl).map(str::to_owned).or_else(|| {
                                    let text = &event.keystroke.key_char;
                                    (text.is_some() && !ctrl)
                                        .then(|| text.clone().unwrap_or_default())
                                });
                            let Some(bytes) = bytes else { return };
                            entity.update(cx, |this, cx| this.write(&bytes, cx));
                            cx.stop_propagation();
                        }
                    })
                    .track_focus(&self.focus),
            )
            .into_any_element()
    }
}

fn spawn_terminal(cwd: &std::path::Path) -> Result<TerminalTab, String> {
    let system = native_pty_system();
    let pair = system
        .openpty(PtySize {
            rows: 32,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("创建 PTY 失败：{error}"))?;
    let shell = if cfg!(windows) {
        "powershell.exe"
    } else {
        "/bin/bash"
    };
    let mut command = CommandBuilder::new(shell);
    if cfg!(windows) {
        command.arg("-NoLogo");
    }
    command.cwd(cwd);
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("启动 shell 失败：{error}"))?;
    drop(pair.slave);
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("读取终端失败：{error}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| format!("写入终端失败：{error}"))?;
    let output = Arc::new(Mutex::new(String::new()));
    let reader_output = output.clone();
    let revision = Arc::new(AtomicU64::new(0));
    let wakeup = revision.clone();
    std::thread::spawn(move || {
        let mut bytes = [0u8; 8192];
        let mut pending = Vec::new();
        loop {
            match reader.read(&mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    wakeup.fetch_add(1, Ordering::Release);
                    pending.extend_from_slice(&bytes[..count]);
                    match String::from_utf8(std::mem::take(&mut pending)) {
                        Ok(text) => append_output(&reader_output, &text),
                        Err(error) => {
                            let valid = error.utf8_error().valid_up_to();
                            let bytes = error.into_bytes();
                            let text = String::from_utf8_lossy(&bytes[..valid]).into_owned();
                            append_output(&reader_output, &text);
                            pending = bytes[valid..].to_vec();
                        }
                    }
                }
            }
        }
    });
    Ok(TerminalTab {
        title: format!(
            "终端 {}",
            cwd.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("shell")
        ),
        writer: Arc::new(Mutex::new(writer)),
        child: Arc::new(Mutex::new(child)),
        output,
        revision,
    })
}

/// 追加输出并在 UTF-8 边界上把滚动缓冲裁到 200 KB。
pub fn append_output(output: &Mutex<String>, text: &str) {
    if let Ok(mut output) = output.lock() {
        output.push_str(text);
        const MAX_BYTES: usize = 200_000;
        if output.len() > MAX_BYTES {
            let mut trim = output.len() - MAX_BYTES;
            while !output.is_char_boundary(trim) {
                trim += 1;
            }
            output.drain(..trim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollback_is_capped_on_utf8_boundary() {
        let output = Mutex::new(String::new());
        append_output(&output, &"界".repeat(100_000));
        append_output(&output, "a");
        let text = output.lock().unwrap();
        assert!(text.len() <= 200_000);
        assert!(text.len() > 200_000 - "界a".len());
        assert!(text.ends_with('a'));
    }

    #[test]
    fn key_translation_covers_navigation_and_control() {
        assert_eq!(TerminalDock::key_bytes("enter", false), Some("\r"));
        assert_eq!(TerminalDock::key_bytes("up", false), Some("\u{1b}[A"));
        assert_eq!(TerminalDock::key_bytes("c", true), Some("\u{3}"));
        assert_eq!(TerminalDock::key_bytes("c", false), None);
        assert_eq!(TerminalDock::key_bytes("a", true), None);
    }
}
