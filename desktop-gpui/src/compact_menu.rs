//! 紧凑右键菜单：固定 188px 宽、28px 行高、分组分隔线、二级色板与键盘导航。
//! 取代上游 PopupMenu 在侧栏里偏宽偏高的默认形态，数据模型沿用 [`MyMenuItem`]。

use std::cell::Cell;
use std::rc::Rc;

use my_gpui_kit::base::ElementExt as _;
use my_gpui_kit::prelude::FluentBuilder as _;
use my_gpui_kit::services::{clear_escape_handler, register_escape_handler};
use my_gpui_kit::{
    anchored, deferred, div, point, px, AnyElement, App, Bounds, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseDownEvent, MyIcon,
    MyMenuItem, ParentElement as _, Pixels, RenderOnce, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

const DEFAULT_WIDTH: f32 = 188.0;
const SUBMENU_WIDTH: f32 = 148.0;
const ROW_HEIGHT: f32 = 28.0;
const SUBMENU_CHIP_HEIGHT: f32 = 26.0;
const ROW_GAP: f32 = 2.0;
const PANEL_PADDING: f32 = 4.0;
const PANEL_RADIUS: f32 = 8.0;
const ROW_RADIUS: f32 = 6.0;

type SelectHandler = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

struct MenuState {
    focus: FocusHandle,
    opened: bool,
    dismissed: bool,
    restore: Option<FocusHandle>,
    active: Option<usize>,
    submenu: Option<usize>,
    sub_active: Option<usize>,
    items: Vec<MyMenuItem>,
    on_select: Option<SelectHandler>,
    on_close: Option<CloseHandler>,
}

fn enabled_indices(items: &[MyMenuItem]) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.separator && !item.disabled)
        .map(|(index, _)| index)
        .collect()
}

fn step(rows: &[usize], current: Option<usize>, delta: i32) -> Option<usize> {
    if rows.is_empty() {
        return None;
    }
    match current.and_then(|index| rows.iter().position(|row| *row == index)) {
        Some(position) => {
            let next = (position as i32 + delta).clamp(0, rows.len() as i32 - 1) as usize;
            Some(rows[next])
        }
        None => Some(if delta > 0 { rows[0] } else { rows[rows.len() - 1] }),
    }
}

fn close_menu(state: &Entity<MenuState>, escape_id: &str, window: &mut Window, cx: &mut App) {
    if state.read(cx).dismissed {
        return;
    }
    let (focus, restore, on_close) = {
        let state = state.read(cx);
        (state.focus.clone(), state.restore.clone(), state.on_close.clone())
    };
    let still_inside = window.focused(cx).is_none_or(|focused| focused == focus);
    clear_escape_handler(cx, escape_id);
    state.update(cx, |state, _| {
        state.dismissed = true;
        state.submenu = None;
        state.sub_active = None;
    });
    if still_inside {
        if let Some(handle) = restore {
            handle.focus(window, cx);
        }
    }
    if let Some(on_close) = on_close {
        on_close(window, cx);
    }
    window.refresh();
}

fn open_submenu(state: &Entity<MenuState>, index: usize, cx: &mut App) {
    let first = {
        let state = state.read(cx);
        state
            .items
            .get(index)
            .map(|item| enabled_indices(&item.children).into_iter().next())
            .unwrap_or(None)
    };
    state.update(cx, |state, cx| {
        state.active = Some(index);
        state.submenu = Some(index);
        state.sub_active = first;
        cx.notify();
    });
}

fn activate_item(
    state: &Entity<MenuState>,
    escape_id: &str,
    index: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let info = {
        let state = state.read(cx);
        let Some(item) = state.items.get(index) else {
            return;
        };
        if item.separator || item.disabled {
            return;
        }
        let has_children = item.children.iter().any(|child| !child.separator);
        (has_children, item.id.clone(), state.on_select.clone())
    };
    if info.0 {
        open_submenu(state, index, cx);
        return;
    }
    close_menu(state, escape_id, window, cx);
    if let Some(on_select) = info.2 {
        on_select(info.1, window, cx);
    }
}

fn activate_child(
    state: &Entity<MenuState>,
    escape_id: &str,
    parent: usize,
    child: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let info = {
        let state = state.read(cx);
        let Some(item) = state
            .items
            .get(parent)
            .and_then(|item| item.children.get(child))
        else {
            return;
        };
        if item.separator || item.disabled {
            return;
        }
        (item.id.clone(), state.on_select.clone())
    };
    close_menu(state, escape_id, window, cx);
    if let Some(on_select) = info.1 {
        on_select(info.0, window, cx);
    }
}

fn handle_key(
    state: &Entity<MenuState>,
    escape_id: &str,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let key = event.keystroke.key.as_str();
    match key {
        // Escape 由全局 overlay escape handler 统一消费，这里不重复处理。
        "escape" => return,
        "down" | "up" => {
            let delta = if key == "down" { 1 } else { -1 };
            let (submenu, sub_active, active, rows, children) = {
                let state = state.read(cx);
                let children = state
                    .submenu
                    .and_then(|parent| state.items.get(parent))
                    .map(|item| enabled_indices(&item.children))
                    .unwrap_or_default();
                (
                    state.submenu,
                    state.sub_active,
                    state.active,
                    enabled_indices(&state.items),
                    children,
                )
            };
            if let Some(parent) = submenu {
                let next = step(&children, sub_active, delta);
                state.update(cx, |state, cx| {
                    state.submenu = Some(parent);
                    state.sub_active = next;
                    cx.notify();
                });
            } else {
                let next = step(&rows, active, delta);
                state.update(cx, |state, cx| {
                    state.active = next;
                    cx.notify();
                });
            }
        }
        "right" => {
            let (submenu, active) = {
                let state = state.read(cx);
                (state.submenu, state.active)
            };
            if let Some(parent) = submenu {
                let first = {
                    let state = state.read(cx);
                    state
                        .items
                        .get(parent)
                        .map(|item| enabled_indices(&item.children).into_iter().next())
                        .unwrap_or(None)
                };
                state.update(cx, |state, cx| {
                    state.sub_active = first;
                    cx.notify();
                });
            } else if let Some(index) = active {
                let has_children = state
                    .read(cx)
                    .items
                    .get(index)
                    .is_some_and(|item| item.children.iter().any(|child| !child.separator));
                if has_children {
                    open_submenu(state, index, cx);
                }
            }
        }
        "left" => {
            if state.read(cx).submenu.is_some() {
                state.update(cx, |state, cx| {
                    state.submenu = None;
                    state.sub_active = None;
                    cx.notify();
                });
            }
        }
        "enter" | "space" => {
            let (submenu, sub_active, active) = {
                let state = state.read(cx);
                (state.submenu, state.sub_active, state.active)
            };
            if let (Some(parent), Some(child)) = (submenu, sub_active) {
                activate_child(state, escape_id, parent, child, window, cx);
            } else if let Some(index) = active {
                activate_item(state, escape_id, index, window, cx);
            }
        }
        _ => return,
    }
    cx.stop_propagation();
}

/// 紧凑右键菜单。数据模型与 `MyContextMenu` 相同（[`MyMenuItem`]），
/// 但行高、宽度、分组与二级色板都按侧栏空间收紧。
#[derive(IntoElement)]
pub struct CompactMenu {
    id: SharedString,
    items: Vec<MyMenuItem>,
    position: (f32, f32),
    width: f32,
    state_key: Option<SharedString>,
    on_select: Option<SelectHandler>,
    on_close: Option<CloseHandler>,
}

impl CompactMenu {
    pub fn new(id: impl Into<SharedString>, items: Vec<MyMenuItem>) -> Self {
        Self {
            id: id.into(),
            items,
            position: (0.0, 0.0),
            width: DEFAULT_WIDTH,
            state_key: None,
            on_select: None,
            on_close: None,
        }
    }

    /// 每次打开用独立 key，避免关闭后残留的 dismissed 状态吞掉下一次打开。
    pub fn state_key(mut self, key: impl Into<SharedString>) -> Self {
        self.state_key = Some(key.into());
        self
    }

    pub fn position(mut self, x: f32, y: f32) -> Self {
        self.position = (x, y);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn on_select(mut self, handler: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for CompactMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let menu_id = self.id.to_string();
        let escape_id = format!("{menu_id}-menu");
        let state_key = self
            .state_key
            .clone()
            .unwrap_or_else(|| format!("{menu_id}-state").into());
        let state: Entity<MenuState> = window.use_keyed_state(
            ElementId::Name(state_key),
            cx,
            |_, cx| MenuState {
                focus: cx.focus_handle().tab_stop(true),
                opened: false,
                dismissed: false,
                restore: None,
                active: None,
                submenu: None,
                sub_active: None,
                items: Vec::new(),
                on_select: None,
                on_close: None,
            },
        );
        state.update(cx, |state, _| {
            state.items = self.items.clone();
            state.on_select = self.on_select.clone();
            state.on_close = self.on_close.clone();
        });
        if !state.read(cx).opened {
            let restore = window.focused(cx);
            state.update(cx, |state, _| {
                state.opened = true;
                state.restore = restore;
                state.active = None;
                state.submenu = None;
                state.sub_active = None;
            });
            let focus = state.read(cx).focus.clone();
            focus.focus(window, cx);
        }
        if state.read(cx).dismissed {
            clear_escape_handler(cx, &escape_id);
            return div().into_any_element();
        }

        let weak = state.downgrade();
        let escape_handler_id = escape_id.clone();
        register_escape_handler(cx, escape_id.clone(), move |window, cx| {
            if let Some(state) = weak.upgrade() {
                if state.read(cx).submenu.is_some() {
                    state.update(cx, |state, cx| {
                        state.submenu = None;
                        state.sub_active = None;
                        cx.notify();
                    });
                } else {
                    close_menu(&state, &escape_handler_id, window, cx);
                }
            }
        });

        let active = state.read(cx).active;
        let submenu = state.read(cx).submenu;
        let sub_active = state.read(cx).sub_active;
        let viewport = window.viewport_size();
        let max_height = (viewport.height.as_f32() - 24.0).max(96.0);
        let (x, y) = self.position;
        let main_width = self.width;
        let x_snap = x
            .min((viewport.width.as_f32() - main_width - 8.0).max(8.0))
            .max(8.0);
        let main_scroll: ScrollHandle = window
            .use_keyed_state(format!("{menu_id}-main-scroll"), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone();
        let sub_scroll: ScrollHandle = window
            .use_keyed_state(format!("{menu_id}-sub-scroll"), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone();
        let submenu_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

        let rows = self.items.iter().enumerate().map(|(index, item)| {
            if item.separator {
                return div()
                    .id(format!("{menu_id}-separator-{index}"))
                    .h(px(1.0))
                    .w_full()
                    .mx(px(4.0))
                    .my(px(2.0))
                    .rounded(px(999.0))
                    .bg(p.border_base)
                    .into_any_element();
            }
            let disabled = item.disabled;
            let danger = item.danger;
            let text_color = if danger { p.danger_text } else { p.text_primary };
            let has_children = item.children.iter().any(|child| !child.separator);
            let highlighted = (active == Some(index) && submenu.is_none()) || submenu == Some(index);
            let mut row = div()
                .id(format!("{menu_id}-item-{}", item.id))
                .test_support()
                .role(Role::MenuItem)
                .aria_label(item.label.clone())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .h(px(ROW_HEIGHT))
                .px(px(8.0))
                .rounded(px(ROW_RADIUS))
                .text_sm()
                .text_color(text_color)
                .when(disabled, |this| this.opacity(0.45))
                .when(highlighted, |this| this.bg(p.surface_translucent_hover))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .when_some(item.icon.clone(), |this, icon| {
                            this.child(MyIcon::new(icon).size(px(crate::ui_metrics::icon::INLINE)).color(text_color))
                        })
                        .child(div().truncate().child(item.label.clone())),
                )
                .when_some(item.shortcut.clone(), |this, shortcut| {
                    this.child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(shortcut),
                    )
                })
                .when(has_children, |this| {
                    this.child(MyIcon::new("ChevronRight").size(px(crate::ui_metrics::icon::CHEVRON)).color(p.text_tertiary))
                });
            if !disabled {
                let click_state = state.clone();
                let click_escape = escape_id.clone();
                row = row
                    .cursor_pointer()
                    .hover(move |style| style.bg(p.surface_translucent_hover))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        activate_item(&click_state, &click_escape, index, window, cx);
                    });
            }
            row.into_any_element()
        });

        let submenu_panel = submenu.and_then(|parent| {
            let parent_item = self.items.get(parent)?;
            let children = &parent_item.children;
            let offset = self
                .items
                .iter()
                .take(parent)
                .map(|item| {
                    if item.separator {
                        1.0 + 4.0 + ROW_GAP
                    } else {
                        ROW_HEIGHT + ROW_GAP
                    }
                })
                .sum::<f32>()
                + PANEL_PADDING;
            let palette_children = children
                .iter()
                .any(|child| !child.separator && child.label.starts_with('#'));
            let mut chips: Vec<AnyElement> = Vec::new();
            let mut others: Vec<AnyElement> = Vec::new();
            for (child_index, child) in children.iter().enumerate() {
                if child.separator {
                    others.push(
                        div()
                            .id(format!("{menu_id}-sub-separator-{child_index}"))
                            .h(px(1.0))
                            .w_full()
                            .my(px(2.0))
                            .bg(p.border_base)
                            .into_any_element(),
                    );
                    continue;
                }
                let is_color = child.label.starts_with('#');
                let highlighted = sub_active == Some(child_index);
                if palette_children && is_color {
                    let label = child.label.as_ref();
                    let (hex, name) = label.split_once(' ').unwrap_or((label, ""));
                    let dot_color: my_gpui_kit::Hsla = u32::from_str_radix(hex.trim_start_matches('#'), 16)
                        .map(my_gpui_kit::rgb)
                        .unwrap_or_else(|_| my_gpui_kit::rgb(0x888888))
                        .into();
                    let mut chip = div()
                        .id(format!("{menu_id}-sub-{}", child.id))
                        .test_support()
                        .role(Role::MenuItem)
                        .aria_label(child.label.clone())
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .w(px(66.0))
                        .h(px(SUBMENU_CHIP_HEIGHT))
                        .px(px(6.0))
                        .rounded(px(ROW_RADIUS))
                        .text_xs()
                        .text_color(p.text_primary)
                        .when(highlighted, |this| this.bg(p.surface_translucent_hover))
                        .child(div().w(px(8.0)).h(px(8.0)).rounded(px(999.0)).bg(dot_color))
                        .child(div().truncate().child(name.to_string()));
                    if !child.disabled {
                        let click_state = state.clone();
                        let click_escape = escape_id.clone();
                        let id = child_index;
                        chip = chip
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.surface_translucent_hover))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                activate_child(&click_state, &click_escape, parent, id, window, cx);
                            });
                    }
                    if palette_children {
                        chips.push(chip.into_any_element());
                    } else {
                        others.push(chip.into_any_element());
                    }
                } else {
                    let mut row = div()
                        .id(format!("{menu_id}-sub-{}", child.id))
                        .test_support()
                        .role(Role::MenuItem)
                        .aria_label(child.label.clone())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .h(px(ROW_HEIGHT))
                        .px(px(8.0))
                        .rounded(px(ROW_RADIUS))
                        .text_sm()
                        .text_color(p.text_primary)
                        .when(highlighted, |this| this.bg(p.surface_translucent_hover))
                        .child(div().truncate().child(child.label.clone()));
                    if !child.disabled {
                        let click_state = state.clone();
                        let click_escape = escape_id.clone();
                        let id = child_index;
                        row = row
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.surface_translucent_hover))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                activate_child(&click_state, &click_escape, parent, id, window, cx);
                            });
                    }
                    others.push(row.into_any_element());
                }
            }
            let others_len = others.len();
            let chips_len = chips.len();
            let chip_rows = if chips_len == 0 { 0 } else { (chips_len + 1) / 2 };
            let est_h = PANEL_PADDING * 2.0
                + others_len as f32 * (ROW_HEIGHT + ROW_GAP)
                + chip_rows as f32 * (SUBMENU_CHIP_HEIGHT + 2.0);
            let sub_max_h = est_h
                .min(viewport.height.as_f32() - 16.0)
                .max(96.0);
            let sub_y = (y + offset)
                .min((viewport.height.as_f32() - 8.0 - sub_max_h).max(8.0))
                .max(8.0);
            let right = x_snap + main_width + 4.0;
            let sub_x = if right + SUBMENU_WIDTH <= viewport.width.as_f32() - 8.0 {
                right
            } else {
                (x_snap - SUBMENU_WIDTH - 4.0).max(8.0)
            };
            let sub_scroll = sub_scroll.clone();
            let sub_bounds = submenu_bounds.clone();
            Some(
                anchored()
                    .position(point(px(sub_x), px(sub_y)))
                    .snap_to_window()
                    .child(
                        div()
                            .on_prepaint(move |bounds, _, _| sub_bounds.set(Some(bounds)))
                            .relative()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id(format!("{menu_id}-submenu"))
                                    .test_support()
                                    .role(Role::Menu)
                                    .flex()
                                    .flex_col()
                                    .gap(px(ROW_GAP))
                                    .p(px(PANEL_PADDING))
                                    .w(px(SUBMENU_WIDTH))
                                    .max_h(px(sub_max_h))
                                    .overflow_y_scroll()
                                    .track_scroll(&sub_scroll)
                                    .rounded(px(PANEL_RADIUS))
                                    .bg(p.bg_overlay)
                                    .border_1()
                                    .border_color(p.border_base)
                                    .when(palette_children && !chips.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(2.0))
                                                .children(chips),
                                        )
                                    })
                                    .children(others),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(
                                        my_gpui_kit::ext::thin_scrollbar(&sub_scroll)
                                            .mode(my_gpui_kit::ScrollbarMode::Always)
                                            .viewport_from_layout(),
                                    ),
                            ),
                    ),
            )
        });

        let key_state = state.clone();
        let key_escape = escape_id.clone();
        let main_panel = div()
            .id(menu_id.clone())
            .test_support()
            .role(Role::Menu)
            .track_focus(&state.read(cx).focus)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                handle_key(&key_state, &key_escape, event, window, cx);
            })
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .p(px(PANEL_PADDING))
            .w(px(main_width))
            .max_h(px(max_height))
            .overflow_y_scroll()
            .track_scroll(&main_scroll)
            .rounded(px(PANEL_RADIUS))
            .bg(p.bg_overlay)
            .border_1()
            .border_color(p.border_base)
            .children(rows);
        let main_panel = div()
            .relative()
            .flex()
            .flex_col()
            .child(main_panel)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(
                        my_gpui_kit::ext::thin_scrollbar(&main_scroll)
                            .mode(my_gpui_kit::ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
            );

        let out_state = state.clone();
        let out_escape = escape_id.clone();
        let out_submenu_bounds = submenu_bounds.clone();
        let wrapper = div()
            .id(format!("{menu_id}-wrap"))
            .relative()
            .flex()
            .flex_col()
            .occlude()
            .on_mouse_down_out(move |event: &MouseDownEvent, window, cx| {
                if let Some(bounds) = out_submenu_bounds.get() {
                    if bounds.contains(&event.position) {
                        return;
                    }
                }
                close_menu(&out_state, &out_escape, window, cx);
            })
            .child(main_panel)
            .when_some(submenu_panel, |this, panel| this.child(panel));

        deferred(
            anchored()
                .position(point(px(x), px(y)))
                .snap_to_window()
                .child(wrapper),
        )
        .into_any_element()
    }
}
