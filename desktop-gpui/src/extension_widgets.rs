//! 扩展状态卡：`setStatus` 的单行状态卡 + `setWidget` 的多行挂件卡。
//!
//! 内容由第三方扩展产出，一律按纯文本渲染：先剥掉 ANSI / OSC 控制序列，再按
//! 上界裁剪（对齐 Tauri `services/omp/transcript.ts` 的 EXT_WIDGET_* 常量）。

use gpui::SharedString;
use gpui_component::scroll::ScrollableElement as _;
use my_gpui_kit::TestSupportExt as _;
use my_gpui_kit::{
    div, px, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window,
};
use my_gpui_kit::prelude::FluentBuilder as _;
use serde_json::{json, Value};

/// 单行文本的字符上限，超出补「…」。
pub const EXT_WIDGET_LINE_MAX: usize = 500;
/// 每个挂件的行数上限，超出行数计入 more。
pub const EXT_WIDGET_LINES_MAX: usize = 50;
/// 每类（状态 / 挂件）的 key 数量上限，超出丢弃新项。
pub const EXT_WIDGET_KEYS_MAX: usize = 32;
/// key 的 UTF-8 字节上限，超长忽略该次上报。
pub const EXT_WIDGET_KEY_BYTES_MAX: usize = 200;

/// 剥掉 OSC / CSI / 两字符转义与其余 C0/C1 控制字符，只留可读文本（保留 \t \n \r）。
pub fn strip_extension_ansi(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\x1b' {
            i += 1;
            match chars.get(i) {
                // OSC：ESC ] … BEL 或 ESC \
                Some(']') => {
                    i += 1;
                    while i < chars.len() {
                        let end = chars[i] == '\x07'
                            || (chars[i] == '\x1b' && chars.get(i + 1) == Some(&'\\'));
                        i += 1;
                        if end {
                            if i < chars.len() && chars[i - 1] == '\x1b' {
                                i += 1;
                            }
                            break;
                        }
                    }
                }
                // CSI：ESC [ 参数字节* 中间字节* 终结字节
                Some('[') => {
                    i += 1;
                    while matches!(chars.get(i), Some('\x30'..='\x3f')) {
                        i += 1;
                    }
                    while matches!(chars.get(i), Some('\x20'..='\x2f')) {
                        i += 1;
                    }
                    if matches!(chars.get(i), Some('\x40'..='\x7e')) {
                        i += 1;
                    }
                }
                // 两字符转义：ESC 中间字节* 终结字节
                Some(_) => {
                    while matches!(chars.get(i), Some('\x20'..='\x2f')) {
                        i += 1;
                    }
                    if matches!(chars.get(i), Some('\x30'..='\x7e')) {
                        i += 1;
                    }
                }
                None => {}
            }
            continue;
        }
        if c == '\t' || c == '\n' || c == '\r' || !matches!(c, '\x00'..='\x1f' | '\x7f'..='\u{9f}') {
            out.push(c);
        }
        i += 1;
    }
    out.trim().to_string()
}

/// 按字符截断，超出补省略号（不会切出半个代理对）。
pub fn clip_extension_text(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn clean(raw: &str) -> String {
    clip_extension_text(&strip_extension_ansi(raw), EXT_WIDGET_LINE_MAX)
}

fn key_of(value: &Value, first: &str) -> Option<String> {
    ["key", first, "statusKey", "widgetKey"]
        .iter()
        .filter_map(|name| value.get(*name).and_then(Value::as_str))
        .find(|key| !key.is_empty())
        .filter(|key| key.len() <= EXT_WIDGET_KEY_BYTES_MAX)
        .map(str::to_string)
}

/// 同 key 原位替换，不同 key 追加；满 EXT_WIDGET_KEYS_MAX 后丢弃新项。
fn upsert_ext_entry(list: &mut Vec<Value>, key: &str, entry: Value, key_field: &str) {
    match list
        .iter()
        .position(|item| item.get(key_field).and_then(Value::as_str) == Some(key))
    {
        Some(index) => list[index] = entry,
        None if list.len() < EXT_WIDGET_KEYS_MAX => list.push(entry),
        None => {}
    }
}

/// `setStatus` 请求 → 状态卡；清洗后文本为空则删除该 key。
pub fn apply_ext_status(list: &mut Vec<Value>, request: &Value) {
    let Some(key) = key_of(request, "statusKey") else {
        return;
    };
    let text = match request.get("statusText") {
        Some(Value::String(raw)) => clean(raw),
        _ => String::new(),
    };
    if text.is_empty() {
        list.retain(|item| item["statusKey"] != key);
        return;
    }
    upsert_ext_entry(
        list,
        &key,
        json!({ "statusKey": key, "statusText": text }),
        "statusKey",
    );
}

/// `setWidget` 请求 → 多行卡；`widgetLines` 非数组或无有效行则删除该 key。
pub fn apply_ext_widget(list: &mut Vec<Value>, request: &Value) {
    let Some(key) = key_of(request, "widgetKey") else {
        return;
    };
    let Some(raw_lines) = request
        .get("widgetLines")
        .or_else(|| request.get("lines"))
        .and_then(Value::as_array)
    else {
        list.retain(|item| item["widgetKey"] != key);
        return;
    };
    let mut lines = Vec::new();
    let mut more = 0;
    for line in raw_lines.iter().filter_map(Value::as_str) {
        let cleaned = clean(line);
        if cleaned.is_empty() {
            continue;
        }
        if lines.len() >= EXT_WIDGET_LINES_MAX {
            more += 1;
        } else {
            lines.push(cleaned);
        }
    }
    if lines.is_empty() {
        list.retain(|item| item["widgetKey"] != key);
        return;
    }
    upsert_ext_entry(
        list,
        &key,
        json!({ "widgetKey": key, "lines": lines, "more": more }),
        "widgetKey",
    );
}

/// `notify` 请求的提示文本：标题 + 正文，都缺时给通用文案。
pub fn notify_text(request: &Value) -> String {
    let title = request.get("title").and_then(Value::as_str).unwrap_or("");
    let message = request.get("message").and_then(Value::as_str).unwrap_or("");
    let text = [title.trim(), message.trim()]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("：");
    if text.is_empty() {
        "扩展通知".to_string()
    } else {
        text
    }
}

pub fn ext_more_text(more: usize) -> String {
    format!("另有 {more} 行")
}

/// 状态卡文本：兼容归一后的 `statusText` 与原始请求。
fn status_text(status: &Value) -> String {
    status
        .get("statusText")
        .or_else(|| status.get("text"))
        .and_then(Value::as_str)
        .map(|raw| clean(raw))
        .unwrap_or_default()
}

fn widget_more(widget: &Value) -> usize {
    widget.get("more").and_then(Value::as_u64).unwrap_or(0) as usize
}

/// 渲染状态卡 + 挂件卡；两者都没有时不占位。整叠最高 40vh、单卡文本 66px、
/// 挂件行 220px，均为内部滚动上限（对齐 ExtensionWidgetCards.vue）。
pub fn render_extension_cards(
    statuses: &[Value],
    widgets: &[Value],
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let viewport = window.viewport_size().height;
    // 观测 id 放在外层普通 div 上：Scrollable 包裹的元素本身不进测试注册表。
    let body = div()
        .id("ext-cards")
        .test_support()
        .child(
            div()
                .when(viewport > px(0.), |this| this.max_h(viewport * 0.4))
                .overflow_y_scrollbar()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .pt_1(),
        );
    if statuses.is_empty() && widgets.is_empty() {
        return body.into_any_element();
    }
    // 对齐 ExtensionWidgetCards.vue：左侧 2px 强调条 + 键名行 Box 图标。
    let card = |key: String,
                card_id: String,
                p: &my_gpui_kit::theme::Palette,
                body: AnyElement| {
        div()
            .id(SharedString::from(card_id))
            .flex()
            .flex_row()
            .rounded(px(4.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_elevated)
            .overflow_hidden()
            .child(div().w(px(2.0)).flex_shrink_0().bg(p.accent))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(
                                my_gpui_kit::MyIcon::new("Box")
                                    .size(px(crate::ui_metrics::icon::INLINE)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("ext-key-{key}")))
                                    .test_support()
                                    .child(key),
                            ),
                    )
                    .child(body),
            )
    };
    body.children(statuses.iter().map(|status| {
        let key = status["statusKey"].as_str().unwrap_or_default().to_string();
        let text = div()
            .id(SharedString::from(format!("ext-text-{key}")))
            .test_support()
            .text_xs()
            .text_color(p.text_primary)
            .child(
                div()
                    .max_h(px(66.))
                    .overflow_y_scrollbar()
                    .child(status_text(status)),
            )
            .into_any_element();
        card(key.clone(), format!("ext-card-status-{key}"), &p, text)
    }))
    .children(widgets.iter().map(|widget| {
        let key = crate::session_panels::widget_key(widget);
        let lines = crate::session_panels::widget_lines(widget);
        let more = widget_more(widget);
        let body = div()
            .id(SharedString::from(format!("ext-lines-{key}")))
            .max_h(px(220.))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap_0p5()
            .text_xs()
            .text_color(p.text_primary)
            .children(lines.into_iter().enumerate().map(|(index, line)| {
                div()
                    .id(SharedString::from(format!("ext-line-{index}")))
                    .test_support()
                    .child(line)
            }))
            .when(more > 0, |list| {
                list.child(
                    div()
                        .id("ext-line-more")
                        .test_support()
                        .text_color(p.text_secondary)
                        .child(ext_more_text(more)),
                )
            })
            .into_any_element();
        card(key.clone(), format!("ext-card-widget-{key}"), &p, body)
    }))
    .into_any_element()
}

#[cfg(test)]
mod window_tests {
    use super::*;
    use my_gpui_kit::{AppContext, Context, Entity, size, test::TestWindowExt as _, TestAppContext};
    use std::cell::RefCell;

    struct Harness(RefCell<(Vec<Value>, Vec<Value>)>);

    impl my_gpui_kit::Render for Harness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (statuses, widgets) = self.0.borrow().clone();
            render_extension_cards(&statuses, &widgets, window, cx)
        }
    }

    struct HarnessRoot(Entity<Harness>);

    impl my_gpui_kit::Render for HarnessRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    #[test]
    fn 状态卡显示键与文本且挂件超出行数提示另有n行() {
        let mut cx = TestAppContext::single();
        cx.update(my_gpui_kit::init);
        let mut statuses = Vec::new();
        let mut widgets = Vec::new();
        apply_ext_status(&mut statuses, &json!({"statusKey": "build", "statusText": "编译中"}));
        let lines: Vec<String> = (0..60).map(|i| format!("行{i}")).collect();
        apply_ext_widget(&mut widgets, &json!({"widgetKey": "todo", "widgetLines": lines}));
        let window = cx.open_window(size(px(640.), px(480.)), |_, cx| {
            let harness = cx.new(|_| Harness(RefCell::new((statuses, widgets))));
            HarnessRoot(harness)
        }).into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find_all("ext-text-build").len() > 0);
            assert!(window.find_all("ext-line-49").len() > 0);
            assert!(window.find_all("ext-line-50").is_empty());
            assert!(window.find_all("ext-line-more").len() > 0);
        });
    }

    #[test]
    fn 没有扩展内容时不渲染卡片() {
        let mut cx = TestAppContext::single();
        cx.update(my_gpui_kit::init);
        let window = cx.open_window(size(px(640.), px(480.)), |_, cx| {
            let harness = cx.new(|_| Harness(RefCell::new((Vec::new(), Vec::new()))));
            HarnessRoot(harness)
        }).into();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find_all("ext-cards").len() > 0);
            assert!(window.find_all("ext-line-more").is_empty());
            assert!(window.find_all("ext-key-build").is_empty());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 剥掉_ansi_与控制序列并保留换行() {
        assert_eq!(
            strip_extension_ansi("\x1b]8;;https://a.b\x07标题\x1b]8;;\x1b\\\x1b[38;2;1;2;3m红色\x1b[39m\x1b(B"),
            "标题红色"
        );
        assert_eq!(strip_extension_ansi(" a\u{0}b\tc\nd\u{85} "), "ab\tc\nd");
    }

    #[test]
    fn 超长文本按字符截断加省略号() {
        let long: String = "字".repeat(EXT_WIDGET_LINE_MAX + 10);
        let clipped = clip_extension_text(&long, EXT_WIDGET_LINE_MAX);
        assert_eq!(clipped.chars().count(), EXT_WIDGET_LINE_MAX);
        assert!(clipped.ends_with('…'));
        assert_eq!(clip_extension_text("短", EXT_WIDGET_LINE_MAX), "短");
    }

    #[test]
    fn 状态卡同键原位替换且空文本删键() {
        let mut list = Vec::new();
        apply_ext_status(&mut list, &json!({"statusKey": "a", "statusText": "一"}));
        apply_ext_status(&mut list, &json!({"statusKey": "b", "statusText": "\x1b[31m二\x1b[0m"}));
        apply_ext_status(&mut list, &json!({"statusKey": "a", "statusText": "三"}));
        assert_eq!(
            list.iter().map(|i| i["statusKey"].as_str().unwrap()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(list[0]["statusText"], "三");
        assert_eq!(list[1]["statusText"], "二");
        apply_ext_status(&mut list, &json!({"statusKey": "a"}));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn 状态卡键数超限丢弃新项且超长键忽略() {
        let mut list = Vec::new();
        for index in 0..EXT_WIDGET_KEYS_MAX + 2 {
            apply_ext_status(&mut list, &json!({"statusKey": format!("k{index}"), "statusText": "x"}));
        }
        assert_eq!(list.len(), EXT_WIDGET_KEYS_MAX);
        let long_key = "k".repeat(EXT_WIDGET_KEY_BYTES_MAX + 1);
        apply_ext_status(&mut list, &json!({"statusKey": long_key, "statusText": "x"}));
        assert_eq!(list.len(), EXT_WIDGET_KEYS_MAX);
    }

    #[test]
    fn 挂件行数超限计入_more且非数组删键() {
        let mut list = Vec::new();
        let lines: Vec<String> = (0..EXT_WIDGET_LINES_MAX + 3).map(|i| format!("行{i}")).collect();
        apply_ext_widget(&mut list, &json!({"widgetKey": "w", "widgetLines": lines}));
        assert_eq!(list[0]["lines"].as_array().unwrap().len(), EXT_WIDGET_LINES_MAX);
        assert_eq!(list[0]["more"], 3);
        assert_eq!(ext_more_text(3), "另有 3 行");
        apply_ext_widget(&mut list, &json!({"widgetKey": "w", "widgetLines": "不是数组"}));
        assert!(list.is_empty());
    }

    #[test]
    fn notify_文本拼接标题与正文() {
        assert_eq!(notify_text(&json!({"title": "构建", "message": "完成"})), "构建：完成");
        assert_eq!(notify_text(&json!({"message": "完成"})), "完成");
        assert_eq!(notify_text(&json!({})), "扩展通知");
    }
}
