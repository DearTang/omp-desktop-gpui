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

/// 用系统默认程序打开（html 用浏览器、图片用看图程序）。
fn open_with_default_app(path: &PathBuf, cx: &mut App) {
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(error) = result {
        toast_error(cx, format!("打开文件失败：{error}"));
    }
}

/// 预览面板只显示文本，html 与图片应交给系统默认程序。
fn opens_with_system_app(path: &str) -> bool {
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.split(['/', '\\', '?', '#']).next().unwrap_or(ext))
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "html" | "htm" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "avif"
    )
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
    // linkify_paths 把路径里的空格编码成 %20，避免 Markdown 链接目标在空格处截断。
    let url = url.replace("%20", " ");
    let path = resolve_path(&url, cwd.as_deref());
    let reveal = window.modifiers().secondary(cx);
    if reveal {
        reveal_in_explorer(&path, cx);
        return;
    }
    if opens_with_system_app(&url) {
        if !path.exists() {
            toast_error(cx, format!("文件不存在：{}", path.display()));
            return;
        }
        open_with_default_app(&path, cx);
        return;
    }
    workbench.update(cx, |wb, cx| {
        wb.open_preview_file(path.to_string_lossy().into_owned(), cx);
    });
}

fn fence_marker(trimmed: &str) -> Option<(char, usize)> {
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|c| *c == ch).count();
    (count >= 3).then_some((ch, count))
}

fn is_windows_abs(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn is_posix_abs(s: &str) -> bool {
    s.starts_with('/') && !s.starts_with("//") && s.len() > 2 && s[1..].contains('/')
}

fn is_path_stop(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '<'
                | '>'
                | '|'
                | '?'
                | '*'
                | '`'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '，'
                | '。'
                | '；'
                | '：'
                | '、'
                | '！'
                | '？'
                | '（'
                | '）'
                | '【'
                | '】'
                | '「'
                | '」'
                | '《'
                | '》'
        )
}

fn path_end(chars: &[(usize, char)], start: usize) -> usize {
    let mut j = start;
    while j < chars.len() && !is_path_stop(chars[j].1) {
        j += 1;
    }
    j
}

fn trim_trailing_path(s: &str) -> &str {
    s.trim_end_matches(|c: char| {
        matches!(
            c,
            '.' | ',' | ';' | '!' | '?' | ':' | '。' | '，' | '；' | '：' | '！' | '？'
        )
    })
}

/// 末尾 `:12` / `:12-34` 是行号：显示保留，链接目标只留路径。
fn split_line_suffix(s: &str) -> (&str, &str) {
    if let Some(pos) = s.rfind(':') {
        let tail = &s[pos + 1..];
        if !tail.is_empty()
            && tail.chars().all(|c| c.is_ascii_digit() || c == '-')
            && tail.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            return (&s[..pos], s);
        }
    }
    (s, s)
}

fn format_link(label: &str, dest: &str) -> String {
    let label = label
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    // 目标里的反斜杠与括号必须转义，否则 Markdown 会把 `\_` 当转义序列、
    // 或在 `)` 处提前结束链接，解析后的本地路径就丢了字符。
    let dest = dest
        .replace('\\', "\\\\")
        .replace(' ', "%20")
        .replace('(', "\\(")
        .replace(')', "\\)");
    format!("[{label}]({dest})")
}

/// `raw` 是完整本地路径时返回链接文本（连同尾部标点），否则 None。
fn try_linkify(raw: &str) -> Option<String> {
    let trimmed = trim_trailing_path(raw);
    if !(is_windows_abs(trimmed) || is_posix_abs(trimmed)) {
        return None;
    }
    let (path, label) = split_line_suffix(trimmed);
    let mut link = format_link(label, path);
    link.push_str(&raw[trimmed.len()..]);
    Some(link)
}

fn markdown_link_end(chars: &[(usize, char)], open: usize) -> Option<usize> {
    let mut j = open + 1;
    while j < chars.len() && chars[j].1 != ']' {
        j += 1;
    }
    if j >= chars.len() || chars.get(j + 1).map(|(_, c)| *c) != Some('(') {
        return None;
    }
    j += 2;
    while j < chars.len() && chars[j].1 != ')' {
        j += 1;
    }
    (j < chars.len()).then_some(j + 1)
}

fn find_backticks(chars: &[(usize, char)], from: usize, count: usize) -> Option<usize> {
    let mut j = from;
    while j < chars.len() {
        if chars[j].1 == '`' {
            let run = chars[j..].iter().take_while(|(_, c)| *c == '`').count();
            if run == count {
                return Some(j);
            }
            j += run;
        } else {
            j += 1;
        }
    }
    None
}

fn linkify_line(line: &str) -> String {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let byte = |idx: usize| chars.get(idx).map(|(b, _)| *b).unwrap_or(line.len());
    let mut out = String::with_capacity(line.len() + 32);
    let mut i = 0;
    while i < chars.len() {
        let start = byte(i);
        let ch = chars[i].1;
        if ch == '[' {
            if let Some(end) = markdown_link_end(&chars, i) {
                out.push_str(&line[start..byte(end)]);
                i = end;
                continue;
            }
        }
        if ch == 'h'
            && (line[start..].starts_with("http://") || line[start..].starts_with("https://"))
        {
            let mut j = i;
            while j < chars.len()
                && !chars[j].1.is_whitespace()
                && !matches!(chars[j].1, ')' | '>' | '，' | '。' | '）')
            {
                j += 1;
            }
            out.push_str(&line[start..byte(j)]);
            i = j;
            continue;
        }
        if ch == '`' {
            let ticks = chars[i..].iter().take_while(|(_, c)| *c == '`').count();
            if let Some(close) = find_backticks(&chars, i + ticks, ticks) {
                let inner = &line[byte(i + ticks)..byte(close)];
                let end = close + ticks;
                let candidate = inner.trim();
                if let Some(link) = try_linkify(candidate) {
                    let lead_len = inner.len() - inner.trim_start().len();
                    let trail_start = inner.trim_end().len();
                    out.push_str(&inner[..lead_len]);
                    out.push_str(&link);
                    out.push_str(&inner[trail_start..]);
                } else {
                    out.push_str(&line[start..byte(end)]);
                }
                i = end;
                continue;
            }
        }
        let prev = i.checked_sub(1).map(|p| chars[p].1);
        let boundary = prev.is_none_or(|p| !p.is_ascii_alphanumeric() && p != '/' && p != '\\');
        if ch.is_ascii_alphabetic()
            && boundary
            && chars.get(i + 1).map(|(_, c)| *c) == Some(':')
            && matches!(chars.get(i + 2).map(|(_, c)| *c), Some('/' | '\\'))
        {
            let end = path_end(&chars, i);
            if let Some(link) = try_linkify(&line[start..byte(end)]) {
                out.push_str(&link);
                i = end;
                continue;
            }
        }
        if ch == '/' && boundary {
            let end = path_end(&chars, i);
            if let Some(link) = try_linkify(&line[start..byte(end)]) {
                out.push_str(&link);
                i = end;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// 把正文里的完整本地路径（`F:/...`、`F:\...`、`/tmp/...` 及整段为路径的行内代码）
/// 转成可点击的 Markdown 链接；围栏代码块、已有链接与 URL 原样保留。
pub fn linkify_paths(text: &str) -> String {
    if !text.contains('/') && !text.contains('\\') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + 32);
    let mut fence: Option<(char, usize)> = None;
    for line in text.split_inclusive('\n') {
        let marker = fence_marker(line.trim_start());
        if let Some((kind, len)) = fence {
            out.push_str(line);
            if let Some((close_kind, close_len)) = marker {
                if close_kind == kind && close_len >= len {
                    fence = None;
                }
            }
            continue;
        }
        if let Some((kind, len)) = marker {
            fence = Some((kind, len));
            out.push_str(line);
            continue;
        }
        out.push_str(&linkify_line(line));
    }
    out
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
    let p = my_gpui_kit::palette(cx);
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
    fn 路径链接化只处理完整本地路径() {
        assert_eq!(
            linkify_paths("结果在 F:/work/out.html 里"),
            "结果在 [F:/work/out.html](F:/work/out.html) 里"
        );
        assert_eq!(
            linkify_paths("看 `F:/work/a b.png` 这张"),
            "看 [F:/work/a b.png](F:/work/a%20b.png) 这张"
        );
        assert_eq!(
            linkify_paths("见 F:\\work\\report.pdf:12-34。"),
            "见 [F:\\\\work\\\\report.pdf:12-34](F:\\\\work\\\\report.pdf)。"
        );
        assert_eq!(
            linkify_paths("访问 https://example.com/a/b 即可"),
            "访问 https://example.com/a/b 即可"
        );
        assert_eq!(
            linkify_paths("已有 [a](F:/a.html) 保持"),
            "已有 [a](F:/a.html) 保持"
        );
        assert_eq!(
            linkify_paths("```\nF:/keep/code.html\n```\n"),
            "```\nF:/keep/code.html\n```\n"
        );
        assert_eq!(
            linkify_paths("相对路径 src/main.rs 不处理"),
            "相对路径 src/main.rs 不处理"
        );
    }

    #[test]
    fn 路径链接化转义目标里的反斜杠与括号() {
        assert_eq!(
            linkify_paths("看 `F:\\work\\_tmp\\a (1).png` 这张"),
            "看 [F:\\\\work\\\\_tmp\\\\a (1).png](F:\\\\work\\\\_tmp\\\\a%20\\(1\\).png) 这张"
        );
    }

    #[test]
    fn html与图片交给系统默认程序打开() {
        assert!(opens_with_system_app("F:/out/a.html"));
        assert!(opens_with_system_app("F:/out/a.PNG"));
        assert!(!opens_with_system_app("F:/out/a.rs"));
        assert!(!opens_with_system_app("F:/out/readme"));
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
