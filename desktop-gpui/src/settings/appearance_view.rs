//! 外观设置 5 页：主题与配色、字体与密度、布局与信息、窗口与背景、悬浮球。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AnyElement, Context, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::model::Catalog;
use super::state::{SettingsEvent, SettingsState};
use super::view;

/// 外观域 5 个子页（与 settings-fields.json 的 appearance 域一致）。
pub const APPEARANCE_PAGES: [&str; 5] = [
    "appearance.theme",
    "appearance.typography",
    "appearance.layout",
    "appearance.window",
    "appearance.floating",
];

/// 正文字体风格（Tauri ProseThemePanel 31 套内置主题的 GPUI 降级集合）。
pub const PROSE_STYLES: [(&str, &str); 4] = [
    ("default", "默认"),
    ("serif", "衬线"),
    ("sans", "无衬线"),
    ("mono", "等宽"),
];

/// 外观域页面统一渲染入口；非外观页返回 `None`。
pub fn render_page(
    state: &SettingsState,
    page: &str,
    window: &mut Window,
    cx: &mut Context<SettingsState>,
) -> Option<AnyElement> {
    if !APPEARANCE_PAGES.contains(&page) {
        return None;
    }
    let p = my_gpui_kit::palette(cx);
    let catalog = Catalog::get();
    let mut content = div()
        .flex()
        .flex_col()
        .gap_3()
        .id(format!("settings-appearance-page-{page}"))
        .test_support();
    for (_, fields) in catalog.groups_on(page) {
        let group = fields
            .first()
            .map(|field| field.group_label.clone())
            .unwrap_or_default();
        content = content.child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child(group),
        );
        for field in fields {
            content = content.child(view::render_field(state, &field.id, window, cx));
        }
    }
    match page {
        "appearance.theme" => {
            content = content.child(prose_theme_panel(state, p, cx));
        }
        "appearance.typography" => {
            content = content.child(note(
                "不透明度与弹窗不透明度只保存偏好；窗口透明/弹窗合成尚未接线（降级登记）。",
                p,
            ));
        }
        "appearance.window" => {
            content = content.child(note(
                "窗口材质（Mica/Acrylic/Vibrancy）与自定义背景依赖平台能力：GPUI 当前只持久化配置，Windows 下材质/背景绘制未接线（降级登记）。",
                p,
            ));
        }
        "appearance.floating" => {
            content = content.child(note(
                "悬浮球为独立 64×64 透明置顶小窗：拖拽移动（位置落盘）、悬停显示配额面板、单击固定/取消固定、双击唤起主界面、右键菜单可隐藏。配额每 30 秒自动刷新，球心等宽紧邻双环展示主配额源前两档占比（外环浅、内环深；正常绿 / 告警黄 / 严重红，阈值可配），面板可切换配额源并查看各档用量与补充指标。",
                p,
            ));
        }
        _ => {}
    }
    Some(content.into_any_element())
}

fn note(text: &str, p: my_gpui_kit::theme::Palette) -> AnyElement {
    div()
        .px_3()
        .py_2()
        .rounded(px(6.0))
        .text_xs()
        .text_color(p.text_tertiary)
        .child(text.to_string())
        .into_any_element()
}

/// 正文主题预览（AppearanceThemePanel + ProseThemePanel 复核后的 GPUI 落点）。
fn prose_theme_panel(
    state: &SettingsState,
    p: my_gpui_kit::theme::Palette,
    cx: &mut Context<SettingsState>,
) -> AnyElement {
    let entity = cx.weak_entity();
    let mut block = div()
        .id("settings-prose-theme-panel")
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_subtle)
        .child(
            div()
                .text_sm()
                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                .child("正文主题"),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(PROSE_STYLES.iter().map(|(value, label)| {
                    let value = value.to_string();
                    let active = state.values.prose_theme == value;
                    let entity = entity.clone();
                    my_gpui_kit::MyButton::new(format!("setting-prose-{value}"))
                        .label(*label)
                        .small()
                        .primary()
                        .disabled(false)
                        .when(active, |button| button.primary())
                        .on_click(move |_, cx| {
                            if let Some(entity) = entity.upgrade() {
                                entity.update(cx, |this, cx| {
                                    this.on_event(
                                        SettingsEvent::SetString(
                                            "appearance.theme.prose".into(),
                                            value.clone(),
                                        ),
                                        cx,
                                    )
                                });
                            }
                        })
                })),
        )
        .child(
            div()
                .id("settings-prose-preview")
                .test_support()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(p.border_subtle)
                .text_xs()
                .text_color(p.text_secondary)
                .child(prose_preview(&state.values.prose_theme)),
        )
        .child(note(
            "Tauri 内置 31 套正文主题；GPUI 收敛为 4 种正文字体风格并即时预览（降级登记）。",
            p,
        ));
    let _ = &mut block;
    block.into_any_element()
}

/// 正文预览文案：风格名 + 固定示例句。
pub fn prose_preview(style: &str) -> String {
    let label = PROSE_STYLES
        .iter()
        .find(|(value, _)| *value == style)
        .map(|(_, label)| *label)
        .unwrap_or("默认");
    format!("{label}：设置页与对话正文将按该风格呈现，示例文本 The quick brown fox 12345。")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_pages_match_catalog_domain() {
        let catalog = Catalog::get();
        let pages: Vec<&str> = catalog
            .domain_pages("appearance")
            .into_iter()
            .map(|page| page.id.as_str())
            .collect();
        assert_eq!(pages, APPEARANCE_PAGES.to_vec());
    }

    #[test]
    fn prose_preview_covers_all_styles() {
        for (value, label) in PROSE_STYLES {
            assert!(prose_preview(value).starts_with(label));
        }
        assert!(prose_preview("unknown").starts_with("默认"));
    }

    #[test]
    fn pet_fields_do_not_exist_in_catalog() {
        let catalog = Catalog::get();
        assert_eq!(catalog.fields.len(), 155);
        assert_eq!(catalog.pages.len(), 35);
        for field in &catalog.fields {
            let lower = field.id.to_ascii_lowercase();
            assert!(
                !lower.contains("pet") && !lower.contains("桌宠"),
                "桌宠字段残留：{}",
                field.id
            );
        }
    }

    #[test]
    fn floating_page_has_ball_quota_display_and_thresholds() {
        let catalog = Catalog::get();
        let ids: Vec<&str> = catalog
            .fields_on("appearance.floating")
            .into_iter()
            .map(|field| field.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec![
                "appearance.floating.ball",
                "appearance.floating.quotaDisplay",
                "appearance.floating.warnThreshold",
                "appearance.floating.dangerThreshold"
            ]
        );
    }
}
