use std::cell::RefCell;
use std::rc::Rc;

use my_gpui_kit::component::input::{MoveDown, MoveEnd, MoveHome, MoveUp};
use my_gpui_kit::{
    config, div, prelude::FluentBuilder as _, px, AnyElement, App, AppContext as _, ElementId,
    Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MyIcon,
    ParentElement as _, Role, ScrollableElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _,
    TestSupportExt as _, WeakEntity, Window,
};

use crate::welcome_state::{self, ModelPickerGroup};
use crate::workbench::{UiEvent, Workbench};

pub const MODEL_MENU_ID: &str = "welcome-model-menu";
const ROW_HEIGHT: f32 = 32.0;

#[derive(Clone, Debug, PartialEq)]
pub struct ModelChoice {
    pub provider_id: String,
    pub provider_label: String,
    pub label: String,
    pub selector: String,
    pub caps: Vec<String>,
}

/// 模型选择器一次性快照：分组（声明序）、扁平列表（搜索）与常用模型。
#[derive(Clone, Debug, Default)]
pub struct ModelMenuData {
    groups: Vec<ModelPickerGroup>,
    choices: Vec<ModelChoice>,
    frequent: Vec<ModelChoice>,
    /// 当前活动会话的 omp 模型预设（`get_state.modelPresets`）。
    presets: Vec<String>,
    active_preset: Option<String>,
    /// 当前会话是否上报过模型预设（omp ≥ 19.9.0）。
    presets_supported: bool,
}

impl ModelMenuData {
    pub fn from_workbench(wb: &Workbench) -> Self {
        let groups = welcome_state::model_picker_groups(&wb.models, &wb.model_providers);
        let mut choices = Vec::new();
        for group in &groups {
            for (label, selector) in &group.models {
                choices.push(ModelChoice {
                    provider_id: group.provider_id.clone(),
                    provider_label: group.provider_label.clone(),
                    label: label.clone(),
                    selector: selector.clone(),
                    caps: media_capabilities(wb, selector),
                });
            }
        }
        let selectors: Vec<String> = wb
            .models
            .iter()
            .map(|(_, selector)| selector.clone())
            .collect();
        let frequent = welcome_state::frequent_models(
            &selectors,
            &wb.model_choice_stats,
            &wb.selected_model,
        )
        .into_iter()
        .filter_map(|selector| {
            choices
                .iter()
                .find(|choice| choice.selector == selector)
                .cloned()
        })
        .collect();
        let (presets, active_preset) = wb.active_model_presets();
        let presets_supported = wb.model_presets_supported();
        Self {
            groups,
            choices,
            frequent,
            presets,
            active_preset,
            presets_supported,
        }
    }

    fn choice(&self, provider_id: &str, selector: &str) -> Option<&ModelChoice> {
        self.choices
            .iter()
            .find(|choice| choice.provider_id == provider_id && choice.selector == selector)
    }

    fn search(&self, query: &str) -> Vec<&ModelChoice> {
        welcome_state::search_model_picker(&self.groups, query)
            .into_iter()
            .filter_map(|(provider_id, _, selector)| self.choice(&provider_id, &selector))
            .collect()
    }
}

/// 模型行只显示模态标签（图像/视频/音频/文件），不把推理/上下文挤进行内。
fn media_capabilities(wb: &Workbench, selector: &str) -> Vec<String> {
    wb.model_capabilities(selector)
        .into_iter()
        .filter(|cap| matches!(cap.as_str(), "图像" | "视频" | "音频" | "文件"))
        .collect()
}

struct RowSpec {
    id: String,
    active: bool,
    selected: bool,
    children: Vec<AnyElement>,
    on_click: Rc<dyn Fn(&mut Window, &mut App)>,
    on_hover: Option<Rc<dyn Fn(&mut App)>>,
}

/// 统一 32px 行：同一份 hover/选中/焦点/键盘逻辑。
fn render_row(
    window: &mut Window,
    cx: &mut App,
    handles: &Rc<RefCell<Vec<(FocusHandle, Rc<dyn Fn(&mut Window, &mut App)>)>>>,
    spec: RowSpec,
) -> AnyElement {
    let p = config(cx).theme.palette;
    let focus = window
        .use_keyed_state(
            ElementId::Name(format!("{}-focus", spec.id).into()),
            cx,
            |_, cx| cx.focus_handle(),
        )
        .read(cx)
        .clone();
    let RowSpec {
        id,
        active,
        selected,
        children,
        on_click,
        on_hover,
    } = spec;
    let activate_for_click = on_click.clone();
    let activate_for_key = on_click;
    handles
        .borrow_mut()
        .push((focus.clone(), activate_for_key.clone()));
    let mut row = div()
        .id(id)
        .test_support()
        .role(Role::MenuItem)
        .aria_selected(selected)
        .flex()
        .items_center()
        .gap_2()
        .h(px(ROW_HEIGHT))
        .flex_shrink_0()
        .px(px(8.))
        .rounded(px(4.))
        .text_sm()
        .text_color(p.text_primary)
        .cursor_pointer()
        .hover(|style| style.bg(p.surface_translucent_hover))
        .focus_visible(move |style| style.bg(p.surface_translucent_hover))
        .when(active, |this| this.bg(p.surface_translucent_hover))
        .children(children)
        .track_focus(&focus)
        .on_mouse_down(MouseButton::Left, {
            let focus = focus.clone();
            move |_, window, cx| focus.focus(window, cx)
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            activate_for_click.as_ref()(window, cx);
        });
    if let Some(on_hover) = on_hover {
        row = row.on_hover(move |hovered: &bool, _, cx| {
            if *hovered {
                on_hover.as_ref()(cx);
            }
        });
    }
    let nav_handles = handles.clone();
    row.on_key_down(move |event: &KeyDownEvent, window, cx| {
        match event.keystroke.key.as_str() {
            "enter" | "space" => {
                cx.stop_propagation();
                activate_for_key.as_ref()(window, cx);
            }
            "up" | "down" | "home" | "end" => {
                let list = nav_handles.borrow();
                if list.is_empty() {
                    return;
                }
                let current = list.iter().position(|(handle, _)| handle.is_focused(window));
                let target = match (event.keystroke.key.as_str(), current) {
                    ("home", _) => Some(0),
                    ("end", _) => Some(list.len() - 1),
                    ("up", None) => Some(list.len() - 1),
                    ("down", None) => Some(0),
                    ("up", Some(index)) => Some(index.saturating_sub(1)),
                    ("down", Some(index)) => Some((index + 1).min(list.len() - 1)),
                    _ => None,
                };
                if let Some(target) = target {
                    let focus = list[target].0.clone();
                    drop(list);
                    focus.focus(window, cx);
                    cx.stop_propagation();
                }
            }
            _ => {}
        }
    })
    .into_any_element()
}

fn emit(weak: &Rc<WeakEntity<Workbench>>, event: UiEvent, cx: &mut App) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |_, cx| cx.emit(event));
    }
}

fn set_active(weak: &Rc<WeakEntity<Workbench>>, provider_id: &str, cx: &mut App) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |wb, cx| {
            if wb.model_picker_active.as_deref() != Some(provider_id) {
                wb.model_picker_active = Some(provider_id.to_string());
                cx.notify();
            }
        });
    }
}

type ModelRowHandles = Rc<RefCell<Vec<(FocusHandle, Rc<dyn Fn(&mut Window, &mut App)>)>>>;

/// 菜单导航：enter 激活当前/首行，方向键/home/end 在结果行之间移动焦点。
fn navigate_model_rows(
    handles: &ModelRowHandles,
    key: &str,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if key == "enter" {
        let activate = {
            let list = handles.borrow();
            if list.is_empty() {
                return false;
            }
            list.iter()
                .find(|(handle, _)| handle.is_focused(window))
                .map(|(_, activate)| activate.clone())
                .unwrap_or_else(|| list[0].1.clone())
        };
        cx.stop_propagation();
        activate(window, cx);
        return true;
    }
    if !matches!(key, "up" | "down" | "home" | "end") {
        return false;
    }
    let focus = {
        let list = handles.borrow();
        if list.is_empty() {
            return false;
        }
        let current = list.iter().position(|(handle, _)| handle.is_focused(window));
        let target = match (key, current) {
            ("home", _) => Some(0),
            ("end", _) => Some(list.len() - 1),
            ("up", None) => Some(list.len() - 1),
            ("down", None) => Some(0),
            ("up", Some(index)) => Some(index.saturating_sub(1)),
            ("down", Some(index)) => Some((index + 1).min(list.len() - 1)),
            _ => None,
        };
        target.map(|index| list[index].0.clone())
    };
    if let Some(focus) = focus {
        focus.focus(window, cx);
        cx.stop_propagation();
        true
    } else {
        false
    }
}

#[derive(Clone)]
pub struct ModelMenuHooks {
    pub on_select: Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_provider: Rc<dyn Fn(&str, &mut App)>,
    pub on_manage: Rc<dyn Fn(&mut Window, &mut App)>,
    /// 选择模型预设（透传 `/modelpreset switch <name>`）；不提供预设的菜单传空钩子。
    pub on_preset: Rc<dyn Fn(String, &mut Window, &mut App)>,
    /// 打开模型预设管理弹窗（保存当前为预设 / 删除预设）。
    pub on_manage_presets: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl ModelMenuHooks {
    pub fn for_workbench(weak: &Rc<WeakEntity<Workbench>>) -> Self {
        let select_weak = weak.clone();
        let provider_weak = weak.clone();
        let manage_weak = weak.clone();
        let preset_weak = weak.clone();
        let manage_presets_weak = weak.clone();
        Self {
            on_select: Rc::new(move |selector, _window, cx| {
                emit(&select_weak, UiEvent::SetModel(selector), cx);
            }),
            on_provider: Rc::new(move |provider_id, cx| {
                set_active(&provider_weak, provider_id, cx);
            }),
            on_manage: Rc::new(move |_window, cx| {
                emit(&manage_weak, UiEvent::ManageModels, cx);
            }),
            on_preset: Rc::new(move |name, _window, cx| {
                emit(&preset_weak, UiEvent::ModelPreset(name), cx);
            }),
            on_manage_presets: Rc::new(move |_window, cx| {
                emit(&manage_presets_weak, UiEvent::ManageModelPresets, cx);
            }),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_model_menu(
    window: &mut Window,
    cx: &mut App,
    data: &ModelMenuData,
    search: &Entity<my_gpui_kit::InputState>,
    query: &str,
    selected: &str,
    active: Option<&str>,
    menu_id: &str,
    menu_focus: FocusHandle,
    hooks: ModelMenuHooks,
    close: Rc<dyn Fn(&mut Window, &mut App)>,
) -> AnyElement {
    let p = config(cx).theme.palette;
    let handles: ModelRowHandles = Rc::new(RefCell::new(Vec::new()));
    let pane_h = (window.viewport_size().height.as_f32() - 150.0).clamp(120.0, 340.0);

    let select_action = |selector: String| -> Rc<dyn Fn(&mut Window, &mut App)> {
        let on_select = hooks.on_select.clone();
        let close = close.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            on_select(selector.clone(), window, cx);
            close(window, cx);
        })
    };
    let provider_hover = |provider_id: &str| -> Option<Rc<dyn Fn(&mut App)>> {
        let on_provider = hooks.on_provider.clone();
        let provider_id = provider_id.to_string();
        Some(Rc::new(move |cx: &mut App| {
            on_provider(&provider_id, cx)
        }))
    };
    let provider_click = |provider_id: &str| -> Rc<dyn Fn(&mut Window, &mut App)> {
        let on_provider = hooks.on_provider.clone();
        let provider_id = provider_id.to_string();
        Rc::new(move |_: &mut Window, cx: &mut App| {
            on_provider(&provider_id, cx)
        })
    };
    let hint = |id: &str, text: &str| -> AnyElement {
        div()
            .id(id.to_string())
            .test_support()
            .h(px(ROW_HEIGHT))
            .px(px(8.))
            .flex()
            .items_center()
            .flex_shrink_0()
            .text_sm()
            .text_color(p.text_tertiary)
            .child(text.to_string())
            .into_any_element()
    };
    let section_title = |text: &str| -> AnyElement {
        div()
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .flex_shrink_0()
            .text_xs()
            .text_color(p.text_tertiary)
            .child(text.to_string())
            .into_any_element()
    };
    let model_children = |choice: &ModelChoice, show_provider: bool| -> Vec<AnyElement> {
        let mut children: Vec<AnyElement> = Vec::new();
        if show_provider {
            children.push(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(SharedString::from(choice.provider_label.clone()))
                    .into_any_element(),
            );
        }
        children.push(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(SharedString::from(choice.label.clone()))
                .into_any_element(),
        );
        if !choice.caps.is_empty() {
            children.push(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(SharedString::from(choice.caps.join(" · ")))
                    .into_any_element(),
            );
        }
        if choice.selector == selected {
            children.push(
                MyIcon::new("Check")
                    .size(px(14.0))
                    .color(p.accent)
                    .into_any_element(),
            );
        }
        children
    };

    let mut body = div()
        .id(format!("{menu_id}-body"))
        .flex()
        .flex_col()
        .gap_1()
        .child(
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .px(px(4.))
            .child(
                my_gpui_kit::MyInput::new(search)
                    .id(format!("{menu_id}-search"))
                    .bare(true)
                    .placeholder("搜索模型"),
            ),
    );

    let trimmed = query.trim();
    if !trimmed.is_empty() {
        let hits = data.search(trimmed);
        let mut list = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_0p5()
            .h(px(pane_h))
            .overflow_y_scrollbar();
        if hits.is_empty() {
            list = list.child(hint(
                &format!("{menu_id}-empty"),
                "没有匹配的模型",
            ));
        } else {
            for (index, choice) in hits.iter().enumerate() {
                list = list.child(render_row(
                    window,
                    cx,
                    &handles,
                    RowSpec {
                        id: format!("{menu_id}-search-{index}"),
                        active: false,
                        selected: choice.selector == selected,
                        children: model_children(choice, true),
                        on_click: select_action(choice.selector.clone()),
                        on_hover: None,
                    },
                ));
            }
        }
        body = body.child(list);
    } else {
        let active_group = data
            .groups
            .iter()
            .find(|group| active == Some(group.provider_id.as_str()))
            .or_else(|| {
                data.groups
                    .iter()
                    .find(|group| group.models.iter().any(|(_, selector)| selector == selected))
            })
            .or_else(|| data.groups.first());

        let mut left = div()
            .flex_shrink_0()
            .w(px(252.))
            .h(px(pane_h))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap_0p5();
        if data.groups.is_empty() {
            left = left.child(hint(
                &format!("{menu_id}-no-models"),
                "暂无可用模型",
            ));
        } else {
            if !data.frequent.is_empty() {
                left = left.child(section_title("常用模型"));
                for (index, choice) in data.frequent.iter().enumerate() {
                    let mut children = vec![
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(SharedString::from(choice.provider_label.clone()))
                            .into_any_element(),
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(choice.label.clone()))
                            .into_any_element(),
                    ];
                    if choice.selector == selected {
                        children.push(
                            MyIcon::new("Check")
                                .size(px(14.0))
                                .color(p.accent)
                                .into_any_element(),
                        );
                    }
                    left = left.child(render_row(
                        window,
                        cx,
                        &handles,
                        RowSpec {
                            id: format!("{menu_id}-frequent-{index}"),
                            active: false,
                            selected: choice.selector == selected,
                            children,
                            on_click: select_action(choice.selector.clone()),
                            on_hover: None,
                        },
                    ));
                }
                left = left.child(
                    div()
                        .h(px(1.))
                        .my(px(2.))
                        .mx(px(4.))
                        .bg(p.border_subtle),
                );
            }
            for group in &data.groups {
                let is_active = active_group.is_some_and(|active| active.provider_id == group.provider_id);
                let contains_selected = group
                    .models
                    .iter()
                    .any(|(_, selector)| selector == selected);
                let count = group.models.len();
                let on_click = if count == 1 {
                    select_action(group.models[0].1.clone())
                } else {
                    provider_click(&group.provider_id)
                };
                let children = vec![
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(contains_selected, |this| this.text_color(p.accent))
                        .child(SharedString::from(group.provider_label.clone()))
                        .into_any_element(),
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(SharedString::from(count.to_string()))
                        .into_any_element(),
                    MyIcon::new("ChevronRight")
                        .size(px(crate::ui_metrics::icon::CHEVRON))
                        .color(p.text_tertiary)
                        .into_any_element(),
                ];
                left = left.child(render_row(
                    window,
                    cx,
                    &handles,
                    RowSpec {
                        id: format!("{menu_id}-provider-{}", group.provider_id),
                        active: is_active,
                        selected: false,
                        children,
                        on_click,
                        on_hover: provider_hover(&group.provider_id),
                    },
                ));
            }
            if data.presets_supported {
                left = left
                    .child(
                        div()
                            .h(px(1.))
                            .my(px(2.))
                            .mx(px(4.))
                            .bg(p.border_subtle),
                    )
                    .child(section_title("模型预设"));
                for (index, name) in data.presets.iter().enumerate() {
                    let is_active_preset = data.active_preset.as_deref() == Some(name.as_str());
                    let preset_action = {
                        let on_preset = hooks.on_preset.clone();
                        let close = close.clone();
                        let name = name.clone();
                        Rc::new(move |window: &mut Window, cx: &mut App| {
                            on_preset(name.clone(), window, cx);
                            close(window, cx);
                        })
                    };
                    let mut children = vec![div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(is_active_preset, |this| this.text_color(p.accent))
                        .child(SharedString::from(name.clone()))
                        .into_any_element()];
                    if is_active_preset {
                        children.push(
                            MyIcon::new("Check")
                                .size(px(14.0))
                                .color(p.accent)
                                .into_any_element(),
                        );
                    }
                    left = left.child(render_row(
                        window,
                        cx,
                        &handles,
                        RowSpec {
                            id: format!("{menu_id}-preset-{index}"),
                            active: false,
                            selected: is_active_preset,
                            children,
                            on_click: preset_action,
                            on_hover: None,
                        },
                    ));
                }
                let manage_presets_action = {
                    let on_manage_presets = hooks.on_manage_presets.clone();
                    let close = close.clone();
                    Rc::new(move |window: &mut Window, cx: &mut App| {
                        on_manage_presets(window, cx);
                        close(window, cx);
                    })
                };
                left = left.child(render_row(
                    window,
                    cx,
                    &handles,
                    RowSpec {
                        id: format!("{menu_id}-preset-manage"),
                        active: false,
                        selected: false,
                        children: vec![
                            MyIcon::new("Setting")
                                .size(px(crate::ui_metrics::icon::INLINE))
                                .color(p.text_secondary)
                                .into_any_element(),
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from("管理预设…"))
                                .into_any_element(),
                        ],
                        on_click: manage_presets_action,
                        on_hover: None,
                    },
                ));
            }
        }

        let mut columns = div().flex().gap_1().child(left);
        if let Some(group) = active_group {
            let mut right = div()
                .flex_1()
                .min_w_0()
                .h(px(pane_h))
                .overflow_y_scrollbar()
                .flex()
                .flex_col()
                .gap_0p5()
                .border_l(px(1.))
                .border_color(p.border_subtle)
                .pl(px(4.));
            for (index, (_, selector)) in group.models.iter().enumerate() {
                if let Some(choice) = data.choice(&group.provider_id, selector) {
                    right = right.child(render_row(
                        window,
                        cx,
                        &handles,
                        RowSpec {
                            id: format!("{menu_id}-model-{}-{index}", group.provider_id),
                            active: false,
                            selected: choice.selector == selected,
                            children: model_children(choice, false),
                            on_click: select_action(choice.selector.clone()),
                            on_hover: None,
                        },
                    ));
                }
            }
            columns = columns.child(right);
        }
        body = body.child(columns);
    }

    let manage_action: Rc<dyn Fn(&mut Window, &mut App)> = {
        let on_manage = hooks.on_manage.clone();
        let close = close.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            on_manage(window, cx);
            close(window, cx);
        })
    };
    let nav_handles = handles.clone();
    let body = body
        .child(div().h(px(1.)).mx(px(4.)).bg(p.border_subtle))
        .child(render_row(
            window,
            cx,
            &handles,
            RowSpec {
                id: format!("{menu_id}-manage"),
                active: false,
                selected: false,
                children: vec![
                    MyIcon::new("Setting")
                        .size(px(crate::ui_metrics::icon::INLINE))
                        .color(p.text_secondary)
                        .into_any_element(),
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from("管理模型"))
                        .into_any_element(),
                ],
                on_click: manage_action,
                on_hover: None,
            },
        ))
        .track_focus(&menu_focus)
        .capture_action::<MoveUp>({
            let handles = handles.clone();
            move |_: &MoveUp, window, cx| {
                navigate_model_rows(&handles, "up", window, cx);
            }
        })
        .capture_action::<MoveDown>({
            let handles = handles.clone();
            move |_: &MoveDown, window, cx| {
                navigate_model_rows(&handles, "down", window, cx);
            }
        })
        .capture_action::<MoveHome>({
            let handles = handles.clone();
            move |_: &MoveHome, window, cx| {
                navigate_model_rows(&handles, "home", window, cx);
            }
        })
        .capture_action::<MoveEnd>({
            let handles = handles.clone();
            move |_: &MoveEnd, window, cx| {
                navigate_model_rows(&handles, "end", window, cx);
            }
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            navigate_model_rows(&nav_handles, event.keystroke.key.as_str(), window, cx);
        })
        .into_any_element();
    body
}
