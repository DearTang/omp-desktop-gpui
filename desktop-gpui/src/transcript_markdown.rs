//! 对话正文 Markdown 增强：链接点击（本地路径 / 外链）、代码块自定义渲染
//! （语言标签、行数 / 大小、折叠、换行、复制、行号）与折叠状态持久化。
//!
//! 固定语言集合之外的语言回退到 kit 默认代码块；行号只在 ≤ 2000 行时显示。
//! 对齐 Tauri `MessageMarkdown.vue` / `MarkdownCodeBlock.vue` 的主要交互。

use std::path::PathBuf;

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Entity, InteractiveElement as _, IntoElement as _,
    MyButton, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};

use crate::transcript_view::TranscriptView;

/// 注册自定义代码块渲染的固定语言集合（大小写不敏感）。
pub const CODE_BLOCK_LANGUAGES: &[&str] = &[
    "rust", "rs", "python", "py", "javascript", "js", "typescript", "ts", "jsx", "tsx", "json",
    "bash", "sh", "shell", "zsh", "powershell", "ps1", "html", "css", "scss", "markdown", "md",
    "sql", "yaml", "yml", "toml", "go", "java", "kotlin", "c", "cpp", "c++", "csharp", "cs",
    "ruby", "php", "vue", "diff", "xml",
];

const MAX_LINE_NUMBERS: usize = 2000;
const COLLAPSED_LINES: usize = 8;

fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    hash
}

/// 代码内容哈希，用作折叠 / 换行状态的持久化键。
pub fn code_hash(code: &str) -> String {
    format!("{:016x}", fnv1a(code))
}

fn is_web_url(url: &str) -> bool {
    let lowered = url.to_ascii_lowercase();
    lowered.starts_with("http://")
        || lowered.starts_with("https://")
        || lowered.starts_with("mailto:")
}

/// 判断链接目标是否应视为本地文件路径。
pub fn is_local_path(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("data:")
        || is_web_url(trimmed)
    {
        return false;
    }
    let bytes = trimmed.as_bytes();
    let drive = bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    drive
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || (trimmed.contains('/') && !trimmed.contains("://"))
}

fn resolve_path(raw: &str, cwd: Option<&str>) -> PathBuf {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        return path;
    }
    cwd.map(|root| PathBuf::from(root).join(&path))
        .unwrap_or(path)
}

fn toast_error(cx: &mut App, message: String) {
    my_gpui_kit::services::toast(
        cx,
        message,
        my_gpui_kit::ToastOptions {
            kind: Some(my_gpui_kit::FeedbackKind::Error),
            ..Default::default()
        },
    );
}

fn open_external(url: &str, cx: &mut App) {
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(error) = result {
        toast_error(cx, format!("打开链接失败：{error}"));
    }
}

fn reveal_in_explorer(path: &PathBuf, cx: &mut App) {
    #[cfg(windows)]
    let result = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = if let Some(parent) = path.parent() {
        std::process::Command::new("xdg-open").arg(parent).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(path).spawn()
    };
    if let Err(error) = result {
        toast_error(cx, format!("打开资源管理器失败：{error}"));
    }
}

/// 链接点击处理：
/// - 外链：交给系统浏览器打开，失败 toast。
/// - 本地路径：按住 Ctrl / ⌘ 用资源管理器定位；否则打开文件预览面板。
///   远程会话不支持本地打开，只 toast 提示。
/// 注：Kit 的链接点击回调只有单击、拿不到双击计数，因此普通单击即预览文件；
/// 与 Tauri 的双击预览在交互上等价但触发更快。
pub fn handle_link(url: &str, view: &Entity<TranscriptView>, window: &mut Window, cx: &mut App) {
    let url = url.trim();
    if url.is_empty() || url.starts_with('#') {
        return;
    }
    if is_web_url(url) {
        open_external(url, cx);
        return;
    }
    if !is_local_path(url) {
        open_external(url, cx);
        return;
    }
    let workbench = view.read(cx).workbench_entity().clone();
    let remote = workbench.read(cx).is_remote_active();
    if remote {
        toast_error(cx, format!("远程会话不支持在本地打开：{url}"));
        return;
    }
    let cwd = workbench
        .read(cx)
        .active_cwd
        .clone()
        .or_else(|| workbench.read(cx).active_session().map(|s| s.cwd.clone()));
    let path = resolve_path(url, cwd.as_deref());
    let reveal = window.modifiers().secondary(cx);
    if reveal {
        reveal_in_explorer(&path, cx);
        return;
    }
    workbench.update(cx, |wb, cx| {
        wb.preview_file = Some((path.to_string_lossy().into_owned(), None));
        wb.open_side_panel(crate::workbench::SidePanel::Files);
        cx.notify();
    });
}

/// 给正文 Markdown 挂上链接点击与自定义代码块渲染。
pub fn configure(
    md: my_gpui_kit::ext::markdown::Markdown,
    view: Entity<TranscriptView>,
    session: &str,
) -> my_gpui_kit::ext::markdown::Markdown {
    let link_view = view.clone();
    let mut md = md
        .images(my_gpui_kit::ext::markdown::ImagePolicy::All)
        .on_link_click(move |url, window, cx| {
            handle_link(url, &link_view, window, cx);
        });
    for lang in CODE_BLOCK_LANGUAGES {
        let view = view.clone();
        let session = session.to_owned();
        md = md.code_block_renderer(*lang, move |code, _window, cx| {
            Some(code_block(*lang, code, &view, &session, cx))
        });
    }
    md
}

fn code_block(
    lang: &str,
    code: &str,
    view: &Entity<TranscriptView>,
    session: &str,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let hash = code_hash(code);
    let toggle_key = format!("code:{hash}");
    let wrap_key = format!("wrap:{hash}");
    let (expanded, wrap) = {
        let view = view.read(cx);
        (
            view.collapse_state(session, &toggle_key, true),
            view.collapse_state(session, &wrap_key, false),
        )
    };
    let lines: Vec<&str> = code.lines().collect();
    let line_count = lines.len().max(1);
    let bytes = code.len();
    let show_numbers = line_count <= MAX_LINE_NUMBERS;
    let visible_lines = if expanded {
        line_count
    } else {
        line_count.min(COLLAPSED_LINES)
    };
    let meta = if bytes >= 1024 {
        format!("{line_count} 行 · {:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{line_count} 行 · {bytes} B")
    };

    let toggle_view = view.clone();
    let toggle_session = session.to_owned();
    let toggle_key_click = toggle_key.clone();
    let wrap_view = view.clone();
    let wrap_session = session.to_owned();
    let wrap_key_click = wrap_key.clone();
    let copy_code = code.to_owned();

    let header = div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(p.border_subtle)
        .child(
            div()
                .text_xs()
                .font_weight(my_gpui_kit::FontWeight::MEDIUM)
                .text_color(p.text_secondary)
                .child(lang.to_ascii_lowercase()),
        )
        .child(
            div()
                .text_xs()
                .text_color(p.text_disabled)
                .child(meta),
        )
        .child(div().flex_1())
        .child(
            MyButton::new(SharedString::from(format!("code-toggle-{hash}")))
                .label(if expanded { "折叠" } else { "展开" })
                .ghost()
                .small()
                .on_click(move |_, cx| {
                    let next = !toggle_view.read(cx).collapse_state(
                        &toggle_session,
                        &toggle_key_click,
                        true,
                    );
                    toggle_view.update(cx, |view, cx| {
                        view.set_collapse(&toggle_session, &toggle_key_click, next);
                        cx.notify();
                    });
                }),
        )
        .child(
            MyButton::new(SharedString::from(format!("code-wrap-{hash}")))
                .label(if wrap { "不换行" } else { "换行" })
                .ghost()
                .small()
                .on_click(move |_, cx| {
                    let next = !wrap_view.read(cx).collapse_state(
                        &wrap_session,
                        &wrap_key_click,
                        false,
                    );
                    wrap_view.update(cx, |view, cx| {
                        view.set_collapse(&wrap_session, &wrap_key_click, next);
                        cx.notify();
                    });
                }),
        )
        .child(
            MyButton::new(SharedString::from(format!("code-copy-{hash}")))
                .label("复制")
                .ghost()
                .small()
                .on_click(move |_, cx| {
                    my_gpui_kit::services::copy_text(cx, copy_code.clone());
                    my_gpui_kit::services::toast(
                        cx,
                        "已复制代码",
                        my_gpui_kit::ToastOptions {
                            kind: Some(my_gpui_kit::FeedbackKind::Success),
                            ..Default::default()
                        },
                    );
                }),
        );

    let mut body = div()
        .w_full()
        .px_2()
        .py_1p5()
        .font_family(crate::MONO_FONT_FAMILY)
        .text_xs()
        .line_height(px(18.0))
        .text_color(p.text_primary)
        .when(wrap, |this| this.whitespace_normal())
        .when(!wrap, |this| this.whitespace_nowrap());
    for (index, line) in lines.iter().take(visible_lines).enumerate() {
        let row = if show_numbers {
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .w(px(34.0))
                        .flex_shrink_0()
                        .text_right()
                        .text_color(p.text_disabled)
                        .child(format!("{}", index + 1)),
                )
                .child(div().min_w_0().child((*line).to_owned()))
        } else {
            div().child((*line).to_owned())
        };
        body = body.child(row);
    }
    if line_count == 1 && lines.first().is_none_or(|line| line.is_empty()) {
        body = body.child(div().child(""));
    }

    let mut card = div()
        .w_full()
        .my_1()
        .rounded(px(6.0))
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.bg_elevated)
        .overflow_hidden()
        .child(header)
        .child(body);
    if !expanded && line_count > COLLAPSED_LINES {
        card = card.child(
            div()
                .px_2()
                .py_1()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(format!("已折叠，还有 {} 行", line_count - COLLAPSED_LINES)),
        );
    }
    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 本地路径判断覆盖绝对相对与网络链接() {
        assert!(is_local_path("C:\\work\\a.rs"));
        assert!(is_local_path("src/main.rs"));
        assert!(is_local_path("/tmp/a.txt"));
        assert!(!is_local_path("https://example.com/a"));
        assert!(!is_local_path("mailto:a@b.c"));
        assert!(!is_local_path("#section"));
        assert!(!is_local_path("data:image/png;base64,abc"));
    }

    #[test]
    fn 代码块哈希稳定且区分内容() {
        assert_eq!(code_hash("fn main() {}"), code_hash("fn main() {}"));
        assert_ne!(code_hash("a"), code_hash("b"));
    }

    #[test]
    fn 固定语言集合包含常见语言并忽略大小写() {
        assert!(CODE_BLOCK_LANGUAGES.contains(&"rust"));
        assert!(CODE_BLOCK_LANGUAGES.contains(&"typescript"));
        assert!(CODE_BLOCK_LANGUAGES
            .iter()
            .any(|lang| lang.eq_ignore_ascii_case("RUST")));
        assert!(!CODE_BLOCK_LANGUAGES.contains(&"brainfuck"));
    }
}
