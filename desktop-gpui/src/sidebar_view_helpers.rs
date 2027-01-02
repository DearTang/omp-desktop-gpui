use super::*;
use super::events::*;
use super::schedule::*;

pub(super) fn label_dot_color(color: LabelColor) -> my_gpui_kit::Hsla {
    my_gpui_kit::rgb(match color {
        LabelColor::Red => 0xef4444,
        LabelColor::Orange => 0xf97316,
        LabelColor::Amber => 0xf59e0b,
        LabelColor::Green => 0x22c55e,
        LabelColor::Teal => 0x14b8a6,
        LabelColor::Blue => 0x3b82f6,
        LabelColor::Violet => 0x8b5cf6,
        LabelColor::Pink => 0xec4899,
    })
    .into()
}
pub(super) fn label_dot(color: LabelColor) -> &'static str {
    match color {
        LabelColor::Red => "#ef4444 红",
        LabelColor::Orange => "#f97316 橙",
        LabelColor::Amber => "#f59e0b 黄",
        LabelColor::Green => "#22c55e 绿",
        LabelColor::Teal => "#14b8a6 青",
        LabelColor::Blue => "#3b82f6 蓝",
        LabelColor::Violet => "#8b5cf6 紫",
        LabelColor::Pink => "#ec4899 粉",
    }
}
pub(super) fn label_name(label: Option<LabelColor>) -> &'static str {
    match label {
        None => "无",
        Some(LabelColor::Red) => "红",
        Some(LabelColor::Orange) => "橙",
        Some(LabelColor::Amber) => "黄",
        Some(LabelColor::Green) => "绿",
        Some(LabelColor::Teal) => "青",
        Some(LabelColor::Blue) => "蓝",
        Some(LabelColor::Violet) => "紫",
        Some(LabelColor::Pink) => "粉",
    }
}
pub(super) fn token_count(value: u64) -> String {
    omp_core::turn_stats::format_token_count(value as i64)
}

pub(crate) fn relative_time(modified: f64) -> String {
    if modified <= 0.0 {
        return "刚刚".into();
    }
    let elapsed = (now_ms() as f64 / 1000.0 - modified).max(0.0) as i64;
    match elapsed {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", elapsed / 60),
        3600..=86399 => format!("{} 小时前", elapsed / 3600),
        86400..=2591999 => format!("{} 天前", elapsed / 86400),
        _ => format!("{} 个月前", elapsed / 2592000),
    }
}

pub(super) fn sidebar_icon_button(
    id: impl Into<my_gpui_kit::SharedString>,
    icon: &'static str,
    label: &'static str,
    on_click: impl Fn(&mut my_gpui_kit::Window, &mut my_gpui_kit::App) + 'static,
) -> MyIconButton {
    MyIconButton::new(id, icon)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .accessibility_label(label)
        .tooltip(label)
        .on_click(on_click)
}

/// 组头无框 24px 图标按钮（对标 Tauri `.wb-group-tool` / `.wb-group-add`）。
/// 图标与项目栏右上角工具组同档 16px，24px 命中区与 Tauri 一致。
/// 颜色取 `p.text_tertiary`：Tauri 的 `--text-disabled` 是 oklch(0.6)，对应 GPUI 的
/// `text_tertiary`（0.61）；GPUI 的 `text_disabled` 只有 0.42，会暗得看不清。
pub(super) fn group_icon_button(
    id: impl Into<my_gpui_kit::SharedString>,
    icon: &str,
    label: &'static str,
    color: my_gpui_kit::Hsla,
    _cx: &my_gpui_kit::App,
    on_click: impl Fn(&mut my_gpui_kit::Window, &mut my_gpui_kit::App) + 'static,
) -> MyIconButton {
    MyIconButton::new(id, icon)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .hit_size(px(24.0))
        .color(color)
        .accessibility_label(label)
        .tooltip(label)
        .on_click(on_click)
}

pub(super) fn tool_button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    on_click: impl Fn(&mut my_gpui_kit::Window, &mut my_gpui_kit::App) + 'static,
) -> MyIconButton {
    MyIconButton::new(id, icon)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .hit_size(px(24.0))
        .accessibility_label(label)
        .tooltip(label)
        .on_click(on_click)
}

pub(super) fn sidebar_action(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    shortcut: &'static str,
    badges: &[(usize, my_gpui_kit::MyTone)],
    palette: my_gpui_kit::Palette,
    on_click: impl Fn(&my_gpui_kit::ClickEvent, &mut my_gpui_kit::Window, &mut my_gpui_kit::App)
        + 'static,
) -> impl IntoElement {
    let badges: Vec<(usize, my_gpui_kit::MyTone)> = badges
        .iter()
        .copied()
        .filter(|(count, _)| *count > 0)
        .collect();
    div().id(id).test_support().h(px(34.0)).child(
        my_gpui_kit::component::button::Button::new(format!("{id}-action"))
            .size_full()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(8.0))
            .text_sm()
            .text_color(palette.text_secondary)
            .accessibility_label(label)
            .on_click(on_click)
            .child(MyIcon::new(icon).size(px(crate::ui_metrics::icon::ROW)))
            .child(div().flex_1().child(label))
            .when(!badges.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(badges.into_iter().map(|(count, tone)| {
                            my_gpui_kit::MyBadge::new()
                                .label(count.to_string())
                                .tone(tone)
                        })),
                )
            })
            .when(!shortcut.is_empty(), |this| {
                this.child(
                    div()
                        .px_1()
                        .border_1()
                        .border_color(palette.border_subtle)
                        .rounded(px(6.0))
                        .text_xs()
                        .child(shortcut),
                )
            }),
    )
}

/// 组头读取区：小色点 + 数字（对标 Tauri `.wb-group-state`）。
pub(super) fn state_metric(value: String, color: my_gpui_kit::Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(3.0))
        .h(px(16.0))
        .px(px(6.0))
        .rounded_full()
        .bg(color.opacity(0.12))
        .font_family(crate::MONO_FONT_FAMILY)
        .text_xs()
        .text_color(color)
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(color.opacity(0.9)))
        .child(value)
}

/// 右键菜单「颜色标注」二级色板：8 色 + 已标注时的「清除标注」。
pub(super) fn label_submenu_item(prefix: &str, current: Option<LabelColor>) -> MyMenuItem {
    let mut item = MyMenuItem::new("label", "颜色标注");
    for (index, color) in crate::sidebar_actions::LABEL_COLORS.into_iter().enumerate() {
        item = item.child(MyMenuItem::new(
            format!("{prefix}:{index}"),
            label_dot(color),
        ));
    }
    if current.is_some() {
        item = item.child(MyMenuItem::new(format!("{prefix}:clear"), "清除标注"));
    }
    item
}

pub(super) fn grouped_menu_items(groups: Vec<Vec<MyMenuItem>>) -> Vec<MyMenuItem> {
    let mut items = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !items.is_empty() {
            items.push(MyMenuItem::new("separator", "").separator(true));
        }
        items.extend(group);
    }
    items
}

pub(super) fn menu_item(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    id: &str,
    label: &str,
    action: SidebarEvent,
) -> my_gpui_kit::MyDropdownItem {
    let weak = weak.clone();
    let id = id.to_string();
    my_gpui_kit::MyDropdownItem::new(label)
        .value(id)
        .on_click(move |_, cx| weak_emit(&weak, action.clone(), cx))
}

pub(super) fn menu_choice(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    id: &str,
    label: &str,
    make: fn(String) -> SidebarEvent,
) -> my_gpui_kit::MyDropdownItem {
    let weak = weak.clone();
    let key = id.to_string();
    let label = label.to_string();
    let choice = key.clone();
    my_gpui_kit::MyDropdownItem::new(label)
        .value(key)
        .on_click(move |_, cx| weak_emit(&weak, make(choice.clone()), cx))
}
