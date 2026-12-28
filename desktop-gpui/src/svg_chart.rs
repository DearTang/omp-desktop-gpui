//! 正文 SVG 图表卡片：识别 ```svg / ```xml / ```html 中的 `<svg>` 代码块并渲染成图。
//!
//! 纯 GPUI 限制：没有可用的 SVG 光栅化导出管线，PNG 导出按降级处理（提示并引导导出 SVG）。
//! 解析失败或超过 512 KB 时回落为代码展示，与 Tauri 参考实现一致。

use std::path::Path;
use std::sync::Arc;

use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::{
    div, px, App, AnyElement, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, SharedString, Styled as _, StyledImage as _,
};
use my_gpui_kit::services::{copy_text, toast, FeedbackKind, ToastOptions};

pub const MAX_CHART_BYTES: usize = 512 * 1024;
const MAX_PREVIEW_CHARS: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SvgBlock {
    pub title: String,
    pub code: String,
    pub bytes: usize,
    pub error: Option<String>,
}

fn extract_title(code: &str) -> String {
    let lower = code.to_ascii_lowercase();
    let Some(start) = lower.find("<title>") else {
        return "SVG 图表".to_string();
    };
    let rest = &code[start + 7..];
    let Some(end) = rest.find("</title>") else {
        return "SVG 图表".to_string();
    };
    let title = rest[..end].trim();
    if title.is_empty() {
        "SVG 图表".to_string()
    } else {
        title.to_string()
    }
}

/// 校验 SVG 文本：体积、根元素与闭合标签。
pub fn analyze_svg(code: &str) -> SvgBlock {
    let trimmed = code.trim();
    let bytes = trimmed.len();
    let mut error = None;
    if bytes > MAX_CHART_BYTES {
        error = Some("SVG 超过 512 KB 上限，已回落为代码展示".to_string());
    } else if !trimmed.starts_with("<svg") {
        error = Some("SVG 解析失败：缺少 <svg> 根元素".to_string());
    } else if !trimmed.ends_with("</svg>") && !trimmed.ends_with("/>") {
        error = Some("SVG 解析失败：标签未闭合".to_string());
    }
    SvgBlock {
        title: extract_title(trimmed),
        code: trimmed.to_string(),
        bytes,
        error,
    }
}

fn fence_lang(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix("```")?;
    if rest.trim_start().starts_with('`') {
        return None;
    }
    Some(rest.trim().to_lowercase())
}

/// 把正文拆成普通 Markdown 与 SVG 代码块；非 SVG 的围栏代码块原样保留。
pub fn split_svg_blocks(text: &str) -> (String, Vec<SvgBlock>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut plain = String::new();
    let mut blocks = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let Some(lang) = fence_lang(line) else {
            plain.push_str(line);
            plain.push('\n');
            index += 1;
            continue;
        };
        let mut end = index + 1;
        while end < lines.len() && fence_lang(lines[end]).is_none() {
            end += 1;
        }
        let body = lines[index + 1..end].join("\n");
        let svg_lang = matches!(lang.as_str(), "svg" | "xml" | "html");
        let looks_svg = body.trim_start().starts_with("<svg");
        if svg_lang && looks_svg {
            blocks.push(analyze_svg(&body));
        } else {
            for line in &lines[index..=end.min(lines.len() - 1)] {
                plain.push_str(line);
                plain.push('\n');
            }
        }
        index = end + 1;
    }
    (plain, blocks)
}

fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn success_toast(cx: &mut App, text: impl Into<String>) {
    toast(
        cx,
        text,
        ToastOptions {
            kind: Some(FeedbackKind::Success),
            ..Default::default()
        },
    );
}

fn error_toast(cx: &mut App, text: impl Into<String>) {
    toast(
        cx,
        text,
        ToastOptions {
            kind: Some(FeedbackKind::Error),
            ..Default::default()
        },
    );
}

/// 渲染单个 SVG 图表卡片。
pub fn render_svg_card(
    block: &SvgBlock,
    index: usize,
    message_id: &str,
    export_dir: &Path,
    cx: &App,
) -> AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let preview = if block.code.chars().count() > MAX_PREVIEW_CHARS {
        let mut cut: String = block.code.chars().take(MAX_PREVIEW_CHARS).collect();
        cut.push_str("\n…（已截断）");
        cut
    } else {
        block.code.clone()
    };
    let mut card = div()
        .id(SharedString::from(format!(
            "svg-chart-{message_id}-{index}"
        )))
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.bg_base)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_xs().child(block.title.clone()))
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("SVG 图表 · {} B", block.bytes)),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("svg-copy-{message_id}-{index}"))
                        .label("复制代码")
                        .ghost()
                        .small()
                        .on_click({
                            let code = block.code.clone();
                            move |_, cx| {
                                copy_text(cx, code.clone());
                                success_toast(cx, "已复制 SVG 代码");
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("svg-export-{message_id}-{index}"))
                        .label("导出 SVG")
                        .ghost()
                        .small()
                        .on_click({
                            let code = block.code.clone();
                            let export_dir = export_dir.to_path_buf();
                            let error = block.error.clone();
                            move |_, cx| {
                                if let Some(error) = &error {
                                    error_toast(cx, error.clone());
                                    return;
                                }
                                let dest = export_dir.join(format!("chart-{}.svg", fnv1a(&code)));
                                match std::fs::create_dir_all(&export_dir)
                                    .and_then(|_| std::fs::write(&dest, code.as_bytes()))
                                {
                                    Ok(()) => success_toast(
                                        cx,
                                        format!("已导出 SVG：{}", dest.display()),
                                    ),
                                    Err(err) => error_toast(cx, format!("导出失败：{err}")),
                                }
                            }
                        }),
                )
                .child(
                    my_gpui_kit::MyButton::new(format!("svg-export-png-{message_id}-{index}"))
                        .label("导出 PNG")
                        .ghost()
                        .small()
                        .on_click(move |_, cx| {
                            error_toast(
                                cx,
                                "纯 GPUI 暂不支持 SVG 光栅化为 PNG，请使用「导出 SVG」",
                            );
                        }),
                ),
        );
    match &block.error {
        Some(error) => {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error.clone()),
            );
        }
        None => {
            let image = Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                block.code.as_bytes().to_vec(),
            ));
            card = card.child(
                div().flex().justify_center().child(
                    my_gpui_kit::img(image)
                        .object_fit(ObjectFit::Contain)
                        .max_w(px(560.0))
                        .max_h(px(420.0)),
                ),
            );
        }
    }
    card.child(
        div()
            .id(SharedString::from(format!(
                "svg-code-{message_id}-{index}"
            )))
            .text_xs()
            .text_color(p.text_secondary)
            .child(preview),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_extracts_svg_fence_and_keeps_plain_text() {
        let text = "说明\n```svg\n<svg xmlns=\"http://www.w3.org/2000/svg\"><title>趋势</title><rect/></svg>\n```\n结尾";
        let (plain, blocks) = split_svg_blocks(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].title, "趋势");
        assert!(blocks[0].error.is_none());
        assert!(plain.contains("说明"));
        assert!(plain.contains("结尾"));
        assert!(!plain.contains("<svg"));
    }

    #[test]
    fn non_svg_fence_is_preserved_in_markdown() {
        let text = "```rust\nfn main() {}\n```";
        let (plain, blocks) = split_svg_blocks(text);
        assert!(blocks.is_empty());
        assert!(plain.contains("fn main()"));
    }

    #[test]
    fn broken_or_oversized_svg_reports_error() {
        let broken = analyze_svg("<svg><rect>");
        assert!(broken.error.unwrap().contains("解析失败"));
        let oversized = analyze_svg(&format!(
            "<svg>{}</svg>",
            "x".repeat(MAX_CHART_BYTES + 1)
        ));
        assert!(oversized.error.unwrap().contains("512 KB"));
    }

    #[test]
    fn unclosed_fence_still_collects_svg() {
        let (_, blocks) = split_svg_blocks("```svg\n<svg></svg>");
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].error.is_none());
    }
}
