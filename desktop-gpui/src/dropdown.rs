use std::rc::Rc;

use my_gpui_kit::{
    component::popover::Popover,
    config, div,
    prelude::FluentBuilder as _,
    px,
    services::{clear_escape_handler, register_escape_handler},
    Anchor, AnyElement, App, BorrowAppContext as _, ControlSize, Element, ElementId, Entity,
    FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, KitConfig, MouseButton,
    MyIcon, ParentElement as _, Pixels, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

#[derive(Clone)]
pub struct DropdownItem {
    value: SharedString,
    label: SharedString,
    description: Option<SharedString>,
    icon: Option<SharedString>,
    danger: bool,
    disabled: bool,
    separator: bool,
    children: Vec<DropdownItem>,
    on_click: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl DropdownItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        let label = label.into();
        Self {
            value: label.clone(),
            label,
            description: None,
            icon: None,
            danger: false,
            disabled: false,
            separator: false,
            children: Vec::new(),
            on_click: None,
        }
    }
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }
    pub fn separator() -> Self {
        Self {
            separator: true,
            ..Self::new("")
        }
    }
    pub fn description(mut self, value: impl Into<SharedString>) -> Self {
        self.description = Some(value.into());
        self
    }
    pub fn icon(mut self, value: impl Into<SharedString>) -> Self {
        self.icon = Some(value.into());
        self
    }
    pub fn danger(mut self, value: bool) -> Self {
        self.danger = value;
        self
    }
    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }
    pub fn children(mut self, items: impl IntoIterator<Item = DropdownItem>) -> Self {
        self.children.extend(items);
        self
    }
    pub fn submenu(mut self, items: impl IntoIterator<Item = DropdownItem>) -> Self {
        self.children(items)
    }
    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DropdownPlacement {
    #[default]
    BottomStart,
    Bottom,
    BottomEnd,
    TopStart,
    Top,
    TopEnd,
}

impl DropdownPlacement {
    fn anchor(self) -> Anchor {
        match self {
            Self::BottomStart => Anchor::TopLeft,
            Self::Bottom => Anchor::TopCenter,
            Self::BottomEnd => Anchor::TopRight,
            Self::TopStart => Anchor::BottomLeft,
            Self::Top => Anchor::BottomCenter,
            Self::TopEnd => Anchor::BottomRight,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DropdownTrigger {
    #[default]
    Click,
    Hover,
    ContextMenu,
}

#[derive(Default)]
struct DropdownState {
    open: bool,
    expanded: Vec<String>,
}

// One active menu at a time, including across windows. The entity lets opening
// another id close the previous menu even when it belongs to another window.
#[derive(Default)]
struct ActiveDropdown(Option<(ElementId, Entity<DropdownState>)>);
impl gpui::Global for ActiveDropdown {}

impl ActiveDropdown {
    fn activate(&mut self, id: ElementId, state: &Entity<DropdownState>, cx: &mut App) {
        if self
            .0
            .as_ref()
            .is_some_and(|(current, active_state)| current == &id && active_state == state)
        {
            return;
        }
        if let Some((_, previous)) = self.0.take() {
            previous.update(cx, |state, cx| {
                state.open = false;
                state.expanded.clear();
                cx.notify();
            });
        }
        self.0 = Some((id, state.clone()));
        state.update(cx, |state, cx| {
            state.open = true;
            cx.notify();
        });
    }
    fn clear(&mut self, cx: &mut App) {
        if let Some((_, state)) = self.0.take() {
            state.update(cx, |state, cx| {
                state.open = false;
                state.expanded.clear();
                cx.notify();
            });
        }
    }
}

#[derive(gpui::IntoElement)]
pub struct Dropdown {
    id: SharedString,
    label: SharedString,
    trigger: Option<AnyElement>,
    header: Option<Rc<dyn Fn() -> AnyElement>>,
    items: Vec<DropdownItem>,
    placement: DropdownPlacement,
    trigger_mode: DropdownTrigger,
    hide_on_click: bool,
    width: Pixels,
    size: Option<ControlSize>,
    on_select: Option<Rc<dyn Fn(SharedString, &mut Window, &mut App)>>,
}

impl Dropdown {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            trigger: None,
            header: None,
            items: Vec::new(),
            placement: DropdownPlacement::BottomStart,
            trigger_mode: DropdownTrigger::Click,
            hide_on_click: true,
            width: px(200.0),
            size: None,
            on_select: None,
        }
    }
    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = Some(size);
        self
    }
    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }
    pub fn header(mut self, header: impl Fn() -> AnyElement + 'static) -> Self {
        self.header = Some(Rc::new(header));
        self
    }
    pub fn item(mut self, item: DropdownItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn placement(mut self, placement: DropdownPlacement) -> Self {
        self.placement = placement;
        self
    }
    pub fn trigger_mode(mut self, mode: DropdownTrigger) -> Self {
        self.trigger_mode = mode;
        self
    }
    pub fn hide_on_click(mut self, hide: bool) -> Self {
        self.hide_on_click = hide;
        self
    }
    pub fn width(mut self, width: impl Into<Pixels>) -> Self {
        self.width = width.into();
        self
    }
    pub fn on_select(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

#[derive(gpui::IntoElement)]
struct TriggerWrap {
    el: AnyElement,
    open: bool,
}

impl my_gpui_kit::RenderOnce for TriggerWrap {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.el
    }
}
impl my_gpui_kit::base::Selectable for TriggerWrap {
    fn selected(self, _: bool) -> Self {
        self
    }
    fn is_selected(&self) -> bool {
        self.open
    }
    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    fn is_open(&self) -> bool {
        self.open
    }
}

fn focus_handle(window: &mut Window, cx: &mut App, id: ElementId) -> FocusHandle {
    window
        .use_keyed_state(id, cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone()
}

type Activate = Rc<dyn Fn(&mut Window, &mut App)>;

fn render_rows(
    window: &mut Window,
    cx: &mut App,
    state: &Entity<DropdownState>,
    menu_id: &str,
    items: &[DropdownItem],
    path: &str,
    on_select: &Option<Rc<dyn Fn(SharedString, &mut Window, &mut App)>>,
    hide_on_click: bool,
    size: ControlSize,
    focuses: &mut Vec<FocusHandle>,
) -> Vec<AnyElement> {
    let p = config(cx).theme.palette;
    let mut out = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let key = if path.is_empty() {
            index.to_string()
        } else {
            format!("{path}-{index}")
        };
        if item.separator {
            out.push(
                div()
                    .id(format!("{menu_id}-separator-{key}"))
                    .h(px(1.))
                    .my(px(2.))
                    .bg(p.border_subtle)
                    .into_any_element(),
            );
            continue;
        }
        let has_children = !item.children.is_empty();
        let expanded = state.read(cx).expanded.iter().any(|entry| entry == &key);
        let row_id = format!("{menu_id}-item-{key}");
        let focus = focus_handle(
            window,
            cx,
            ElementId::Name(format!("{row_id}-focus").into()),
        );
        let activate: Activate = {
            let state = state.clone();
            let value = item.value.clone();
            let on_click = item.on_click.clone();
            let on_select = on_select.clone();
            let expanded_key = key.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                if has_children {
                    state.update(cx, |state, cx| {
                        if let Some(position) = state
                            .expanded
                            .iter()
                            .position(|entry| entry == &expanded_key)
                        {
                            state.expanded.remove(position);
                        } else {
                            state.expanded.push(expanded_key.clone());
                        }
                        cx.notify();
                    });
                } else {
                    if let Some(callback) = &on_select {
                        callback(value.clone(), window, cx);
                    }
                    if let Some(callback) = &on_click {
                        callback(window, cx);
                    }
                    if hide_on_click {
                        cx.update_global::<ActiveDropdown, _>(|active, cx| active.clear(cx));
                    }
                }
                window.refresh();
            })
        };
        let row = div()
            .id(row_id)
            .test_support()
            .role(Role::MenuItem)
            .aria_label(item.label.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px(px(8.))
            .py(px(match size {
                ControlSize::Small => 4.,
                ControlSize::Default => 8.,
                ControlSize::Large => 12.,
            }))
            .rounded(px(4.))
            .text_sm()
            .text_color(if item.danger {
                p.danger_text
            } else if item.disabled {
                p.text_disabled
            } else {
                p.text_primary
            })
            .when(item.disabled, |this| this.opacity(0.5))
            .hover(|this| this.bg(p.surface_translucent_hover))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(item.icon.clone(), |this, icon| {
                        this.child(MyIcon::new(icon).size(px(crate::ui_metrics::icon::INLINE)).color(p.text_secondary))
                    })
                    .child(div().flex().flex_col().child(item.label.clone()).when_some(
                        item.description.clone(),
                        |this, description| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child(description),
                            )
                        },
                    )),
            )
            .when(has_children, |this| {
                this.child(
                    MyIcon::new(if expanded {
                        "ChevronDown"
                    } else {
                        "ChevronRight"
                    })
                    .size(px(crate::ui_metrics::icon::CHEVRON)),
                )
            });
        if item.disabled {
            out.push(row.into_any_element());
        } else {
            focuses.push(focus.clone());
            out.push(
                row.cursor_pointer()
                    .track_focus(&focus.tab_stop(false))
                    .on_click({
                        let activate = activate.clone();
                        move |_, window, cx| {
                            cx.stop_propagation();
                            activate(window, cx);
                        }
                    })
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            activate(window, cx);
                        }
                    })
                    .into_any_element(),
            );
        }
        if has_children && expanded {
            out.extend(render_rows(
                window,
                cx,
                state,
                menu_id,
                &item.children,
                &key,
                on_select,
                hide_on_click,
                size,
                focuses,
            ));
        }
    }
    out
}

fn arrow_navigation(
    handles: Vec<FocusHandle>,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    move |event: &KeyDownEvent, window, cx| {
        if handles.is_empty() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if !matches!(key, "up" | "down" | "home" | "end") {
            return;
        }
        let current = handles.iter().position(|handle| handle.is_focused(window));
        let target = match (key, current) {
            ("home", _) => Some(0),
            ("end", _) => Some(handles.len() - 1),
            ("up", None) => Some(handles.len() - 1),
            ("down", None) => Some(0),
            ("up", Some(index)) => Some(index.saturating_sub(1)),
            ("down", Some(index)) => Some((index + 1).min(handles.len() - 1)),
            _ => None,
        };
        if let Some(target) = target {
            handles[target].focus(window, cx);
            cx.stop_propagation();
        }
    }
}

impl RenderOnce for Dropdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = config(cx).theme.palette;
        let size = self.size.unwrap_or_else(|| cx.global::<KitConfig>().size);
        if !cx.has_global::<ActiveDropdown>() {
            cx.set_global(ActiveDropdown::default());
        }
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| DropdownState::default());
        let is_open = state.read(cx).open;
        let trigger_focus = focus_handle(
            window,
            cx,
            ElementId::Name(format!("{}-trigger-focus", self.id).into()),
        );
        let menu_focus = focus_handle(
            window,
            cx,
            ElementId::Name(format!("{}-menu-focus", self.id).into()),
        )
        .tab_stop(true);
        let esc_id = format!("{}-menu-escape", self.id);
        if is_open && self.trigger_mode != DropdownTrigger::Hover {
            let state = state.clone();
            register_escape_handler(cx, esc_id.clone(), move |window, cx| {
                cx.update_global::<ActiveDropdown, _>(|active, cx| active.clear(cx));
                window.refresh();
            });
        } else {
            clear_escape_handler(cx, &esc_id);
        }
        let open_self: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new({
            let state = state.clone();
            let id: ElementId = self.id.clone().into();
            move |window: &mut Window, cx: &mut App| {
                cx.update_global::<ActiveDropdown, _>(|active, cx| {
                    active.activate(id.clone(), &state, cx)
                });
                window.refresh();
            }
        });
        let close_self: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new({
            let state = state.clone();
            move |window: &mut Window, cx: &mut App| {
                if cx
                    .global::<ActiveDropdown>()
                    .0
                    .as_ref()
                    .is_some_and(|(id, current)| current == &state)
                {
                    cx.update_global::<ActiveDropdown, _>(|active, cx| active.clear(cx));
                }
                window.refresh();
            }
        });
        let default_trigger = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px(px(8.))
            .h(px(match size {
                ControlSize::Small => 24.,
                ControlSize::Default => 32.,
                ControlSize::Large => 40.,
            }))
            .rounded(px(4.))
            .border_1()
            .border_color(p.control_border)
            .bg(p.bg_surface)
            .text_color(p.text_primary)
            .child(self.label.clone())
            .child(MyIcon::new("ChevronDown").size(px(crate::ui_metrics::icon::CHEVRON)))
            .into_any_element();
        let inner = self.trigger.unwrap_or(default_trigger);
        let trigger = div()
            .id(format!("{}-trigger", self.id))
            .test_support()
            .role(Role::Button)
            .aria_label(self.label.clone())
            .aria_expanded(is_open)
            .track_focus(&trigger_focus.clone().tab_stop(true))
            .on_mouse_down(MouseButton::Left, {
                let open_for_click = open_self.clone();
                let close_for_click = close_self.clone();
                move |_, window, cx| {
                    cx.stop_propagation();
                    if is_open {
                        close_for_click(window, cx);
                    } else {
                        open_for_click(window, cx);
                    }
                }
            })
            .on_mouse_down(MouseButton::Right, {
                let open_for_right = open_self.clone();
                let context_menu = self.trigger_mode == DropdownTrigger::ContextMenu;
                move |_, window, cx| {
                    if context_menu {
                        cx.stop_propagation();
                        open_for_right(window, cx);
                    }
                }
            })
            .on_key_down({
                let open_for_key = open_self.clone();
                move |event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down") {
                        cx.stop_propagation();
                        open_for_key(window, cx);
                    }
                }
            })
            .child(inner)
            .into_any_element();
        let menu_id = self.id.clone();
        let header = self.header;
        let items = self.items;
        let on_select = self.on_select;
        let hide_on_click = self.hide_on_click;
        let width = self.width;
        let render_content: Rc<dyn Fn(&mut Window, &mut App) -> AnyElement> = Rc::new({
            let state = state.clone();
            move |window: &mut Window, cx: &mut App| {
                let mut focuses = Vec::new();
                let rows = render_rows(
                    window,
                    cx,
                    &state,
                    &menu_id,
                    &items,
                    "",
                    &on_select,
                    hide_on_click,
                    size,
                    &mut focuses,
                );
                let nav = arrow_navigation(focuses);
                div()
                    .id(format!("{menu_id}-menu"))
                    .test_support()
                    .role(Role::Menu)
                    .track_focus(
                        &focus_handle(
                            window,
                            cx,
                            ElementId::Name(format!("{menu_id}-menu-focus").into()),
                        )
                        .tab_stop(true),
                    )
                    .on_key_down(nav)
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .p_2()
                    .w(width)
                    .max_w(px((window.viewport_size().width.as_f32() - 16.0).max(1.0)))
                    .max_h(px((window.viewport_size().height.as_f32() - 16.0).max(1.0)))
                    .overflow_y_scroll()
                    .rounded(px(6.))
                    .bg(p.bg_overlay)
                    .border_1()
                    .border_color(p.border_base)
                    .children(header.as_ref().map(|make_header| make_header()))
                    .children(rows)
                    .into_any_element()
            }
        });
        Popover::new(format!("{}-menu", self.id))
            .anchor(self.placement.anchor())
            .mouse_button(if self.trigger_mode == DropdownTrigger::ContextMenu {
                MouseButton::Right
            } else {
                MouseButton::Left
            })
            .overlay_closable(self.trigger_mode != DropdownTrigger::Hover)
            .open(is_open)
            .track_focus(&menu_focus)
            .on_open_change({
                let state_for_popover = state.clone();
                let id: ElementId = self.id.clone().into();
                let active_id = id.clone();
                move |open: &bool, window, cx| {
                    cx.update_global::<ActiveDropdown, _>(|active, cx| {
                        if *open {
                            active.activate(active_id.clone(), &state_for_popover, cx);
                        } else if active
                            .0
                            .as_ref()
                            .is_some_and(|(_, current)| current == &state_for_popover)
                        {
                            active.clear(cx);
                        }
                    });
                    window.refresh();
                }
            })
            .trigger(TriggerWrap {
                el: trigger,
                open: is_open,
            })
            .content(move |_, window, cx| render_content(window, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use gpui::{AppContext as _, Render};
    use my_gpui_kit::test::TestWindowExt as _;
    use my_gpui_kit::{size, AnyWindowHandle, Context, Entity};
    use std::cell::RefCell;

    struct HarnessRoot(Entity<Harness>);

    impl Render for HarnessRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    struct Harness {
        selections: Rc<RefCell<Vec<SharedString>>>,
        clicks: Rc<RefCell<usize>>,
    }
    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let selections = self.selections.clone();
            let first_selections = selections.clone();
            let clicks = self.clicks.clone();
            div()
                .size_full()
                .p_4()
                .flex()
                .gap_4()
                .child(
                    Dropdown::new("first", "First menu")
                        .on_select(move |value, _, _| first_selections.borrow_mut().push(value))
                        .item(
                            DropdownItem::new("First choice")
                                .value("one")
                                .on_click(move |_, _| *clicks.borrow_mut() += 1),
                        )
                        .item(DropdownItem::new("Disabled").disabled(true))
                        .item(DropdownItem::new("Nested").children([DropdownItem::new("Child")])),
                )
                .child(
                    Dropdown::new("second", "Second menu")
                        .on_select(move |value, _, _| selections.borrow_mut().push(value))
                        .item(DropdownItem::new("Second choice").value("two")),
                )
                .child(
                    div()
                        .id("outside")
                        .test_support()
                        .size(px(100.))
                        .child("Outside"),
                )
        }
    }

    fn open(
        cx: &mut my_gpui_kit::TestAppContext,
    ) -> (
        Entity<Harness>,
        AnyWindowHandle,
        Rc<RefCell<Vec<SharedString>>>,
        Rc<RefCell<usize>>,
    ) {
        cx.update(|cx| {
            my_gpui_kit::init(cx);
            if !cx.has_global::<ActiveDropdown>() {
                cx.set_global(ActiveDropdown::default());
            }
        });
        let selections = Rc::new(RefCell::new(Vec::new()));
        let clicks = Rc::new(RefCell::new(0));
        let build = Rc::new(RefCell::new(None));
        let window = cx.open_window(size(px(640.), px(480.)), |_, cx| {
            let entity = cx.new(|_| Harness {
                selections: selections.clone(),
                clicks: clicks.clone(),
            });
            *build.borrow_mut() = Some(entity.clone());
            HarnessRoot(entity)
        });
        let entity = build.borrow().clone().unwrap();
        (entity, window.into(), selections, clicks)
    }
    fn active(cx: &mut App) -> Option<ElementId> {
        cx.global::<ActiveDropdown>()
            .0
            .as_ref()
            .map(|(id, _)| id.clone())
    }

    #[test]
    fn different_ids_are_mutually_exclusive_and_selection_clears_active() {
        let mut cx = TestAppContext::single();
        let (_, window, selections, clicks) = open(&mut cx);
        cx.update_window(window, |_, window, cx| {
            window.click("first-trigger", cx);
            assert_eq!(active(cx), Some("first".into()));
            assert!(window.try_find("first-menu").is_some());
            assert!(window.try_find("first-item-0").is_some());
            window.click("second-trigger", cx);
            assert_eq!(active(cx), Some("second".into()));
            assert!(window.try_find("first-menu").is_none());
            window.click("second-item-0", cx);
            assert_eq!(active(cx), None);
            assert!(window.try_find("second-menu").is_none());
            assert_eq!(&*selections.borrow(), &[SharedString::from("two")]);
        });
    }

    #[test]
    fn same_id_state_is_isolated_between_windows() {
        let mut cx = my_gpui_kit::TestAppContext::single();
        let (_, first, _, _) = open(&mut cx);
        cx.update_window(first, |_, window, cx| {
            window.click("first-trigger", cx);
            assert!(window.try_find("first-menu").is_some());
            window.click("first-item-2", cx);
            assert!(window.try_find("first-menu").is_some());
            assert!(window.try_find("first-item-2-0").is_some());
        });
        let (_, second, _, _) = open(&mut cx);
        // The active menu is global, but its state belongs to a specific window.
        cx.run_until_parked();
        cx.update_window(second, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("first-menu").is_none());
            assert_eq!(active(cx), Some("first".into()));
            window.click("first-trigger", cx);
            assert_eq!(active(cx), Some("first".into()));
            assert!(window.try_find("first-menu").is_some());
            assert!(window.try_find("first-item-2-0").is_none());
        });
        cx.run_until_parked();
        cx.update_window(first, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("first-menu").is_none());
            assert!(window.try_find("first-item-2-0").is_none());
            window.click("first-trigger", cx);
            assert!(window.try_find("first-menu").is_some());
            assert!(window.try_find("first-item-2-0").is_none());
        });
        cx.run_until_parked();
        cx.update_window(second, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("first-menu").is_none());
            assert!(window.try_find("first-item-2-0").is_none());
        });
    }

    #[test]
    fn escape_and_outside_click_clear_active() {
        let mut cx = my_gpui_kit::TestAppContext::single();
        let (_, window, _, _) = open(&mut cx);
        cx.update_window(window, |_, window, cx| {
            window.click("first-trigger", cx);
            assert!(window.try_find("first-menu").is_some());
            window.press("escape", cx);
            assert_eq!(active(cx), None);
            assert!(window.try_find("first-menu").is_none());
            window.click("first-trigger", cx);
            assert!(window.try_find("first-menu").is_some());
            window.click("outside", cx);
            assert_eq!(active(cx), None);
            assert!(window.try_find("first-menu").is_none());
        });
    }

    #[test]
    fn menu_activation_and_local_submenu_do_not_leak() {
        let mut cx = my_gpui_kit::TestAppContext::single();
        let (_, window, selections, clicks) = open(&mut cx);
        cx.update_window(window, |_, window, cx| {
            window.click("first-trigger", cx);
            assert!(window.try_find("first-menu").is_some());
            window.click("first-item-2", cx);
            assert!(window.try_find("first-item-2-0").is_some());
            assert!(window.try_find("second-menu").is_none());
            window.click("first-item-2", cx);
            assert!(window.try_find("first-item-2-0").is_none());
            window.click("first-item-0", cx);
            assert_eq!(&*selections.borrow(), &[SharedString::from("one")]);
            assert_eq!(*clicks.borrow(), 1);
            assert_eq!(active(cx), None);
            assert!(window.try_find("first-menu").is_none());
        })
        .unwrap();
    }
}
