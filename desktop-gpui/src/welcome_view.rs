use gpui_component::scroll::ScrollableElement as _;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use my_gpui_kit::component::button::{Button, ButtonVariants as _};
use my_gpui_kit::component::{Disableable as _, Icon, IconName};
use my_gpui_kit::speech::{
    Microphone, SpeechError, SpeechEvent, SpeechRecognizer as _, SpeechState, SystemRecognizer,
};
use my_gpui_kit::{
    config, div, prelude::FluentBuilder as _, px, App, AppContext as _, ClipboardEntry,
    ClipboardItem, Context, Entity, Global, Image, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Sizable as _, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, WeakEntity,
};

use crate::dropdown::{Dropdown, DropdownItem, DropdownPlacement};
use crate::welcome_state::WelcomeCompletion;
use crate::workbench::{UiEvent, Workbench};

struct DictationSlot {
    speech: Entity<SpeechState>,
    _subscription: Subscription,
    partial: Option<SharedString>,
    error: Option<String>,
}

#[derive(Default)]
struct DictationSlots {
    slots: RefCell<HashMap<u64, DictationSlot>>,
}

impl Global for DictationSlots {}

thread_local! {
    static SPEECH_AVAILABLE: std::cell::Cell<Option<bool>> = std::cell::Cell::new(None);
}

fn workbench_key(weak: &Rc<WeakEntity<Workbench>>) -> Option<u64> {
    weak.upgrade().map(|entity| entity.entity_id().as_u64())
}

/// 平台语音识别（zh-CN）是否可用；每次进程只探测一次，避免每帧查询系统语言包。
fn speech_platform_available(cx: &App) -> bool {
    SPEECH_AVAILABLE.with(|cached| {
        if let Some(value) = cached.get() {
            return value;
        }
        let value = SystemRecognizer::new().locale("zh-CN").is_available(cx);
        cached.set(Some(value));
        value
    })
}

fn speech_unavailable_text() -> &'static str {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        "当前系统未安装中文语音识别包或未开启在线语音识别"
    } else {
        "当前系统不支持语音输入（仅 Windows 与 macOS 可用）"
    }
}

fn speech_error_text(error: &SpeechError) -> String {
    match error {
        SpeechError::PermissionDenied => {
            "未获得麦克风权限，请在系统隐私设置中允许使用麦克风".into()
        }
        SpeechError::NoInputDevice => "未检测到可用的麦克风".into(),
        SpeechError::Unsupported => "当前系统未安装中文语音识别包或未开启在线语音识别".into(),
        SpeechError::Input(_) => "麦克风采集失败，请检查麦克风是否可用".into(),
        SpeechError::Recognizer(_) => "语音识别服务不可用，请检查网络与系统在线语音识别设置".into(),
    }
}

struct DictationSnapshot {
    active: bool,
    partial: Option<SharedString>,
    disabled: bool,
    tip: String,
}

fn dictation_snapshot(
    weak: &Rc<WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> DictationSnapshot {
    let Some(key) = workbench_key(weak) else {
        return DictationSnapshot {
            active: false,
            partial: None,
            disabled: true,
            tip: speech_unavailable_text().into(),
        };
    };
    let platform_available = speech_platform_available(cx);
    let slot_state = cx.try_global::<DictationSlots>().and_then(|globals| {
        let slots = globals.slots.borrow();
        let slot = slots.get(&key)?;
        Some((
            slot.speech.read(cx).status(),
            slot.partial.clone(),
            slot.error.clone(),
        ))
    });
    if let Some((status, partial, error)) = slot_state {
        if let Some(error) = error {
            return DictationSnapshot {
                active: false,
                partial: None,
                disabled: true,
                tip: error,
            };
        }
        if !platform_available {
            return DictationSnapshot {
                active: false,
                partial: None,
                disabled: true,
                tip: speech_unavailable_text().into(),
            };
        }
        let active = status.is_active();
        return DictationSnapshot {
            active,
            partial: if active { partial } else { None },
            disabled: false,
            tip: if active {
                "结束语音输入"
            } else {
                "语音输入"
            }
            .into(),
        };
    }
    if platform_available {
        DictationSnapshot {
            active: false,
            partial: None,
            disabled: false,
            tip: "语音输入".into(),
        }
    } else {
        DictationSnapshot {
            active: false,
            partial: None,
            disabled: true,
            tip: speech_unavailable_text().into(),
        }
    }
}

fn update_dictation_slot(cx: &App, key: u64, update: impl FnOnce(&mut DictationSlot)) {
    if let Some(globals) = cx.try_global::<DictationSlots>() {
        if let Some(slot) = globals.slots.borrow_mut().get_mut(&key) {
            update(slot);
        }
    }
}

fn on_speech_event(key: u64, event: &SpeechEvent, weak: &Rc<WeakEntity<Workbench>>, cx: &mut App) {
    match event {
        SpeechEvent::Started => update_dictation_slot(cx, key, |slot| {
            slot.partial = None;
            slot.error = None;
        }),
        SpeechEvent::Partial(text) => {
            update_dictation_slot(cx, key, |slot| slot.partial = Some(text.clone()));
        }
        SpeechEvent::Final(text) => {
            let text = text.to_string();
            update_dictation_slot(cx, key, |slot| slot.partial = None);
            if let Some(workbench) = weak.upgrade() {
                if text.is_empty() {
                    workbench.update(cx, |_, cx| cx.notify());
                } else {
                    workbench.update(cx, |wb, cx| {
                        let current = wb
                            .composer
                            .as_ref()
                            .map(|input| input.read(cx).value().to_string())
                            .unwrap_or_default();
                        wb.set_draft(format!("{current}{text}"), cx);
                    });
                }
            }
            return;
        }
        SpeechEvent::Cancelled => {
            update_dictation_slot(cx, key, |slot| slot.partial = None);
        }
        SpeechEvent::Error(error) => {
            let message = speech_error_text(error);
            update_dictation_slot(cx, key, |slot| {
                slot.partial = None;
                slot.error = Some(message);
            });
        }
    }
    if let Some(workbench) = weak.upgrade() {
        workbench.update(cx, |_, cx| cx.notify());
    }
}

fn toggle_dictation(weak: &Rc<WeakEntity<Workbench>>, cx: &mut App) {
    let Some(workbench) = weak.upgrade() else {
        return;
    };
    let key = workbench.entity_id().as_u64();
    let existing = cx.try_global::<DictationSlots>().and_then(|globals| {
        globals
            .slots
            .borrow()
            .get(&key)
            .map(|slot| slot.speech.clone())
    });
    let speech = if let Some(speech) = existing {
        speech
    } else {
        let speech = cx.new(|cx| {
            SpeechState::new(cx)
                .recognizer(SystemRecognizer::new().locale("zh-CN"))
                .input(Microphone::default())
                .system_fallback(false)
        });
        let weak_for_events = weak.clone();
        let subscription = cx.subscribe(&speech, move |_, event: &SpeechEvent, cx: &mut App| {
            on_speech_event(key, event, &weak_for_events, cx);
        });
        cx.default_global::<DictationSlots>()
            .slots
            .borrow_mut()
            .insert(
                key,
                DictationSlot {
                    speech: speech.clone(),
                    _subscription: subscription,
                    partial: None,
                    error: None,
                },
            );
        speech
    };
    speech.update(cx, |state, cx| state.toggle(cx));
}

fn dictation_tool(
    weak: &Rc<WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let snapshot = dictation_snapshot(weak, cx);
    let p = config(cx).theme.palette;
    let label = snapshot.tip.clone();
    let weak = weak.clone();
    div()
        .id("welcome-mic")
        .test_support()
        .h(px(26.0))
        .w(px(26.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Button::new("welcome-mic-button")
                .ghost()
                .accessibility_label(label.clone())
                .tooltip(label)
                .disabled(snapshot.disabled)
                .when(snapshot.active, |button| {
                    button.text_color(p.accent).bg(p.accent_subtle)
                })
                .on_click(move |_, _, cx| toggle_dictation(&weak, cx))
                .icon(Icon::new(IconName::Mic).with_size(px(16.0))),
        )
        .into_any_element()
}

fn dictation_preview(
    weak: &Rc<WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> Option<my_gpui_kit::AnyElement> {
    let snapshot = dictation_snapshot(weak, cx);
    if !snapshot.active && snapshot.partial.is_none() {
        return None;
    }
    let p = config(cx).theme.palette;
    let text: SharedString = snapshot
        .partial
        .unwrap_or_else(|| SharedString::from("正在聆听…"));
    Some(
        div()
            .id("welcome-dictation-preview")
            .test_support()
            .w_full()
            .px_3()
            .py_1()
            .rounded(px(8.0))
            .bg(p.bg_elevated)
            .text_xs()
            .text_color(p.text_secondary)
            .child(div().min_w_0().truncate().child(text))
            .into_any_element(),
    )
}

/// 剪贴板里的图片条目转为 `(文件名, base64)`，供纯图片粘贴写入 `Workbench::images`。
pub fn clipboard_image_entries(
    item: &ClipboardItem,
    start_sequence: usize,
) -> Vec<(String, String)> {
    item.entries()
        .iter()
        .filter_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        })
        .enumerate()
        .map(|(index, image)| pasted_image_entry(image, start_sequence + index))
        .collect()
}

pub(crate) fn pasted_image_entry(image: &Image, sequence: usize) -> (String, String) {
    use base64::Engine as _;
    (
        format!("粘贴图片-{sequence}.{}", image.format.extension()),
        base64::engine::general_purpose::STANDARD.encode(&image.bytes),
    )
}

fn emit(weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>, event: UiEvent, cx: &mut my_gpui_kit::App) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |_, cx| cx.emit(event));
    }
}

fn pill(
    id: &str,
    label: impl Into<my_gpui_kit::SharedString>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    div()
        .id(id.to_string())
        .h(px(26.0))
        .max_w(px(220.0))
        .px_2()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_1()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_base)
        .bg(p.bg_elevated)
        .text_sm()
        .text_color(p.text_secondary)
        .child(div().min_w_0().truncate().child(label.into()))
        .into_any_element()
}

pub(crate) fn icon_tool(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    event: UiEvent,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
) -> my_gpui_kit::AnyElement {
    let weak = weak.clone();
    div()
        .id(id)
        .test_support()
        .h(px(26.0))
        .w(px(26.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(
            my_gpui_kit::MyIconButton::new(format!("{id}-button"), icon)
                .accessibility_label(label)
                .size(px(16.0))
                .on_click(move |_, cx| emit(&weak, event.clone(), cx)),
        )
        .into_any_element()
}

fn remove_tool(
    id: &'static str,
    event: UiEvent,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
) -> my_gpui_kit::AnyElement {
    let weak = weak.clone();
    div()
        .id(id)
        .child(
            my_gpui_kit::component::button::Button::new(format!("{id}-action"))
                .accessibility_label("移除")
                .on_click(move |_, _, cx| emit(&weak, event.clone(), cx))
                .child(my_gpui_kit::MyIcon::new("Close").size(px(12.0))),
        )
        .into_any_element()
}

const WELCOME_ORDER: [&str; 5] = [
    "welcome-greeting",
    "welcome-quick-prompts",
    "welcome-composer",
    "welcome-quick-actions",
    "welcome-memories",
];
const WELCOME_WIDTH: f32 = 680.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WelcomeActionKind {
    Terminal,
    Agents,
    Usage,
    History,
}

impl WelcomeActionKind {
    fn key(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Agents => "agents",
            Self::Usage => "usage",
            Self::History => "history",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Agents => "Robot",
            Self::Usage => "DataLine",
            Self::History => "Search",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Terminal => "终端",
            Self::Agents => "Agent 管理",
            Self::Usage => "用量统计",
            Self::History => "历史任务",
        }
    }

    fn event(self) -> UiEvent {
        match self {
            Self::Terminal => UiEvent::ToggleTerminalDock,
            Self::Agents => UiEvent::OpenAgents,
            Self::Usage => UiEvent::OpenUsage,
            Self::History => UiEvent::OpenCommandPalette,
        }
    }
}

const WELCOME_ACTIONS: [WelcomeActionKind; 4] = [
    WelcomeActionKind::Terminal,
    WelcomeActionKind::Agents,
    WelcomeActionKind::Usage,
    WelcomeActionKind::History,
];

fn welcome_actions(remote: bool) -> &'static [WelcomeActionKind] {
    if remote {
        &WELCOME_ACTIONS[1..]
    } else {
        &WELCOME_ACTIONS
    }
}

fn is_remote_project(wb: &Workbench) -> bool {
    let Some(cwd) = wb.active_cwd.as_deref() else {
        return false;
    };
    omp_core::sidebar_state::ProjectsState::load(&wb.dirs)
        .ok()
        .and_then(|state| state.projects.get(cwd).map(|meta| meta.remote.is_some()))
        .unwrap_or(false)
}

pub fn render_welcome(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &my_gpui_kit::Context<Workbench>,
) -> impl my_gpui_kit::IntoElement {
    let remote = is_remote_project(wb);
    div()
        .id("welcome-root")
        .test_support()
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .child(
            div()
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .p_6()
                .child(
                    div()
                        .id("welcome-column")
                        .test_support()
                        .w_full()
                        .max_w(px(WELCOME_WIDTH))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_5()
                        .child(
                            div()
                                .id("welcome-greeting")
                                .test_support()
                                .text_2xl()
                                .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                .child(crate::workbench::greeting()),
                        )
                        .child(quick_prompts(wb, weak, cx))
                        .child(composer(wb, weak, cx))
                        .child(welcome_actions_row(remote, weak, cx))
                        .when(!remote, |this| {
                            this.child(
                                div()
                                    .id("welcome-memories")
                                    .test_support()
                                    .w_full()
                                    .when_some(wb.memories_panel.clone(), |this, panel| {
                                        this.child(panel)
                                    }),
                            )
                        }),
                ),
        )
}

fn welcome_actions_row(
    remote: bool,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    div()
        .id("welcome-quick-actions")
        .test_support()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap_2()
        .children(welcome_actions(remote).iter().map(|action| {
            let action = *action;
            let weak = weak.clone();
            div()
                .id(format!("welcome-action-{}", action.key()))
                .test_support()
                .child(
                    Button::new(format!("welcome-action-{}-button", action.key()))
                        .ghost()
                        .h(px(30.0))
                        .px_3()
                        .rounded(px(999.0))
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.bg_surface)
                        .text_sm()
                        .text_color(p.text_secondary)
                        .accessibility_label(action.label())
                        .on_click(move |_, _, cx| emit(&weak, action.event(), cx))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(my_gpui_kit::MyIcon::new(action.icon()).size(px(14.0)))
                                .child(action.label()),
                        ),
                )
        }))
        .into_any_element()
}

fn quick_prompts(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    div()
        .id("welcome-quick-prompts")
        .test_support()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .overflow_hidden()
        .child(icon_tool(
            "welcome-prompt-manage",
            "Setting",
            "管理提示词",
            UiEvent::OpenPrompts,
            weak,
        ))
        .child(
            div()
                .id("welcome-prompt-scroll")
                .test_support()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .overflow_x_scrollbar()
                .children(
                    wb.quick_prompts
                        .iter()
                        .enumerate()
                        .map(|(index, (label, prompt))| {
                            let weak = weak.clone();
                            let prompt = prompt.clone();
                            div()
                                .id(format!("welcome-prompt-{index}"))
                                .test_support()
                                .h(px(26.0))
                                .flex_shrink_0()
                                .child(
                                    my_gpui_kit::component::button::Button::new(format!(
                                        "welcome-prompt-{index}-action"
                                    ))
                                    .size_full()
                                    .px_3()
                                    .rounded(px(999.0))
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .bg(p.bg_surface)
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .accessibility_label(label.clone())
                                    .on_click(move |_, _, cx| {
                                        emit(&weak, UiEvent::UsePrompt(prompt.clone()), cx)
                                    })
                                    .child(div().truncate().child(label.clone())),
                                )
                        }),
                ),
        )
        .into_any_element()
}

fn composer(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
    let input = wb.composer.as_ref().expect("composer initialized");
    let card = div()
        .id("welcome-composer")
        .test_support()
        .w_full()
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .rounded(px(12.0))
        .border_1()
        .border_color(p.glass_border)
        .bg(p.glass_bg_strong)
        .child(completion(wb, weak, cx))
        .child(project_row(wb, weak, cx))
        .child(extras(wb, weak, cx))
        .child(
            div()
                .id("welcome-input")
                .test_support()
                .flex_1()
                .min_w_0()
                .min_h(px(110.0))
                .max_h(px(224.0))
                .overflow_hidden()
                .child(composer_textarea(input, 2, 8, "消息输入", cx)),
        )
        .when_some(dictation_preview(weak, cx), |this, preview| {
            this.child(preview)
        })
        .child(
            div()
                .id("welcome-toolbar")
                .test_support()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(p.border_subtle)
                .child(toolbar(wb, weak, cx)),
        );
    attachment_drop_card(card, "welcome-drop-overlay", weak, cx).into_any_element()
}

fn attachment_drop_card<
    E: my_gpui_kit::InteractiveElement
        + my_gpui_kit::Styled
        + my_gpui_kit::ParentElement
        + my_gpui_kit::IntoElement
        + 'static,
>(
    card: E,
    overlay_id: &'static str,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    let weak = weak.clone();
    card.relative()
        .can_drop(|payload, _, _| payload.is::<my_gpui_kit::ExternalPaths>())
        .on_drop::<my_gpui_kit::ExternalPaths>(move |paths, _, cx| {
            let paths = paths.paths().to_vec();
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |wb, cx| wb.add_attachments(paths, cx));
            }
        })
        .child(
            div()
                .id(overlay_id)
                .test_support()
                .invisible()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .rounded(px(12.0))
                .bg(my_gpui_kit::with_alpha(p.bg_overlay, 0.85))
                .drag_over::<my_gpui_kit::ExternalPaths>(|style, _, _, _| style.visible())
                .child(my_gpui_kit::MyIcon::new("Plus").size(px(16.0)))
                .child(
                    div()
                        .text_sm()
                        .text_color(p.text_primary)
                        .child("松开以添加附件"),
                ),
        )
        .into_any_element()
}

fn project_row(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    let title = wb
        .active_cwd
        .as_deref()
        .map(|path| wb.project_display_name(path))
        .unwrap_or_else(|| "选择项目".into());
    let mut projects = Dropdown::new("welcome-project", "项目")
        .width(px(260.0))
        .placement(DropdownPlacement::TopStart)
        .trigger(pill("welcome-project-trigger", title, cx));
    let project_weak = weak.clone();
    projects = projects.item(
        DropdownItem::new("新建项目")
            .icon("Plus")
            .on_click(move |_, cx| emit(&project_weak, UiEvent::CreateProject, cx)),
    );
    for (path, label) in wb.project_options() {
        let weak = weak.clone();
        projects = projects.item(
            DropdownItem::new(label)
                .value(path.clone())
                .on_click(move |_, cx| emit(&weak, UiEvent::SelectProject(path.clone()), cx)),
        );
    }
    let branch = wb
        .git
        .branches
        .iter()
        .find(|branch| branch.current)
        .map(|branch| branch.name.clone())
        .unwrap_or_default();
    let branch = wb.selected_branch.clone().unwrap_or(branch);
    let mut branches = Dropdown::new("welcome-branch", "分支")
        .width(px(220.0))
        .placement(DropdownPlacement::TopStart)
        .trigger(pill(
            "welcome-branch-trigger",
            if branch.is_empty() { "分支" } else { &branch },
            cx,
        ));
    let branch_weak = weak.clone();
    branches = branches.item(
        DropdownItem::new("新建分支")
            .on_click(move |_, cx| emit(&branch_weak, UiEvent::NewBranch, cx)),
    );
    branches = branches.item(DropdownItem::new("AI 生成分支名").on_click({
        let weak = weak.clone();
        let prompt = wb
            .composer
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        move |_, cx| emit(&weak, UiEvent::AiBranchName(prompt.clone()), cx)
    }));
    let manage_weak = weak.clone();
    branches = branches.item(
        DropdownItem::new("管理分支")
            .on_click(move |_, cx| emit(&manage_weak, UiEvent::OpenGit, cx)),
    );
    for branch in &wb.git.branches {
        let weak = weak.clone();
        let value = branch.name.clone();
        branches = branches.item(
            DropdownItem::new(branch.name.clone())
                .on_click(move |_, cx| emit(&weak, UiEvent::SelectBranch(value.clone()), cx)),
        );
    }
    let worktree_label = weak.clone();
    let worktree = weak.clone();
    let lean_label = weak.clone();
    let lean = weak.clone();
    div()
        .id("welcome-project-row")
        .test_support()
        .flex()
        .items_center()
        .gap_2()
        .pb_2()
        .border_b_1()
        .border_color(p.border_subtle)
        .child(projects)
        .child(branches)
        .child(div().flex_1().min_w_0())
        .child(
            div()
                .id("welcome-worktree-toggle")
                .test_support()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id("welcome-worktree-label")
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| emit(&worktree_label, UiEvent::ToggleWorktree, cx))
                        .child(
                            my_gpui_kit::MyIcon::new("CopyDocument")
                                .size(px(14.0))
                                .color(p.text_secondary),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text_secondary)
                                .child("Worktree"),
                        ),
                )
                .child(
                    my_gpui_kit::MyToggle::new("welcome-worktree")
                        .checked(wb.worktree)
                        .label("Worktree")
                        .bare(true)
                        .on_change(move |_, _, cx| emit(&worktree, UiEvent::ToggleWorktree, cx)),
                ),
        )
        .child(
            div()
                .id("welcome-lean-toggle")
                .test_support()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id("welcome-lean-label")
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| emit(&lean_label, UiEvent::ToggleLean, cx))
                        .child(
                            my_gpui_kit::MyIcon::new("Lightning")
                                .size(px(14.0))
                                .color(p.text_secondary),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text_secondary)
                                .child("精简"),
                        ),
                )
                .child(
                    my_gpui_kit::MyToggle::new("welcome-lean")
                        .checked(wb.lean)
                        .label("精简")
                        .bare(true)
                        .on_change(move |_, _, cx| emit(&lean, UiEvent::ToggleLean, cx)),
                ),
        )
        .into_any_element()
}

fn extras(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    let mut extras = div().id("welcome-extras").flex().flex_wrap().gap_2();
    for (index, path) in wb.attachments.iter().enumerate() {
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        extras = extras.child(
            div()
                .id(format!("welcome-attachment-{index}"))
                .test_support()
                .max_w(px(240.0))
                .h(px(26.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(8.0))
                .bg(p.bg_elevated)
                .text_xs()
                .child(my_gpui_kit::MyIcon::new("Document").size(px(12.0)))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(remove_tool(
                    "welcome-attachment-remove",
                    UiEvent::RemoveAttachment(index),
                    weak,
                )),
        );
    }
    for (index, (name, _)) in wb.images.iter().enumerate() {
        extras = extras.child(
            div()
                .id(format!("welcome-image-{index}"))
                .test_support()
                .h(px(26.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(8.0))
                .bg(p.bg_elevated)
                .text_xs()
                .child(my_gpui_kit::MyIcon::new("Picture").size(px(12.0)))
                .child(div().max_w(px(160.0)).truncate().child(name.clone()))
                .child(remove_tool(
                    "welcome-image-remove",
                    UiEvent::RemoveImage(index),
                    weak,
                )),
        );
    }
    if let Some(goal) = &wb.draft_goal {
        extras = extras.child(
            div()
                .id("welcome-goal")
                .test_support()
                .max_w(px(300.0))
                .h(px(26.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(8.0))
                .bg(p.bg_elevated)
                .text_xs()
                .child(my_gpui_kit::MyIcon::new("Aim").size(px(12.0)))
                .child(div().flex_1().min_w_0().truncate().child(goal.clone()))
                .child(remove_tool("welcome-goal-edit", UiEvent::EditGoal, weak)),
        );
    }
    extras.into_any_element()
}

fn completion(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let (kind, items, index) = match &wb.completion {
        WelcomeCompletion::Slash { items, index } => ("slash", items, *index),
        WelcomeCompletion::File { items, index } => ("file", items, *index),
        WelcomeCompletion::None => return div().id("welcome-completion-empty").into_any_element(),
    };
    let p = config(cx).theme.palette;
    div()
        .id(format!("welcome-completion-{kind}"))
        .test_support()
        .w_full()
        .max_h(px(180.0))
        .overflow_y_scrollbar()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.border_base)
        .bg(p.bg_overlay)
        .p_1()
        .children(items.iter().enumerate().map(|(item_index, item)| {
            let weak = weak.clone();
            let label = if kind == "slash" && item == "mcp" {
                "mcp  ›".to_string()
            } else {
                item.clone()
            };
            div()
                .id(format!("welcome-completion-{kind}-{item_index}"))
                .test_support()
                .min_h(px(30.0))
                .px_2()
                .flex()
                .items_center()
                .rounded(px(6.0))
                .text_sm()
                .when(item_index == index, |this| {
                    this.bg(p.bg_elevated).text_color(p.accent)
                })
                .child(
                    my_gpui_kit::component::button::Button::new(format!(
                        "welcome-completion-{kind}-{item_index}-action"
                    ))
                    .size_full()
                    .accessibility_label(item.clone())
                    .on_click(move |_, _, cx| {
                        emit(&weak, UiEvent::AcceptCompletion(item_index), cx)
                    })
                    .child(label),
                )
        }))
        .into_any_element()
}

/// 输入区：与 Tauri 版 `.composer-textarea textarea.my-textarea` 同款（无边框、透明底、撑满卡片），
/// 避免输入区在卡片里再套一层描边。
fn composer_textarea(
    input: &Entity<my_gpui_kit::component::input::TextareaState>,
    min_rows: usize,
    max_rows: usize,
    aria_label: &'static str,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let lines = input
        .read(cx)
        .value()
        .split('\n')
        .count()
        .max(1)
        .clamp(min_rows, max_rows);
    let height = px(22.0 + 20.0 * lines as f32);
    my_gpui_kit::component::input::Textarea::new(input)
        .appearance(false)
        .bordered(false)
        .h(height)
        .aria_label(aria_label.to_string())
        .into_any_element()
}

fn toolbar(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let compact = wb.main_width < 560.0;
    // 顺序对标 Tauri：附件(+) → 语音 → 模式 → 人格 → 次要簇（优化 / 还原 / 记忆 / 目标）
    // → [窄屏时收进「更多」] → 弹性 → 模型 → 思考 → 发送。
    let mut toolbar = div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .child(icon_tool(
            "welcome-attach",
            "Plus",
            "添加附件",
            UiEvent::Attach,
            weak,
        ))
        .child(dictation_tool(weak, cx));
    if !compact {
        toolbar = toolbar
            .child(mode_menu(wb, weak, cx))
            .child(persona_menu(wb, weak, cx))
            .child(icon_tool(
                "welcome-optimize",
                "MagicStick",
                "优化提示词",
                UiEvent::OptimizeDraft,
                weak,
            ));
        if wb.original_prompt.is_some() {
            toolbar = toolbar.child(icon_tool(
                "welcome-restore",
                "Refresh",
                "还原草稿",
                UiEvent::RestoreDraft,
                weak,
            ));
        }
        toolbar = toolbar
            .child(icon_tool(
                "welcome-memories-tool",
                "Collection",
                "会话记忆",
                UiEvent::OpenMemoriesPanel,
                weak,
            ))
            .child(icon_tool(
                "welcome-goal-button",
                "Aim",
                "目标",
                UiEvent::EditGoal,
                weak,
            ));
    } else {
        toolbar = toolbar.child(more_menu(wb, weak));
    }
    toolbar = toolbar
        .child(div().flex_1().min_w_0())
        .child(model_menu(wb, weak, cx));
    if !compact && !wb.lean {
        toolbar = toolbar.child(thinking_menu(wb, weak, cx));
    }
    toolbar
        .when(!wb.optimizing.is_none(), |toolbar| {
            toolbar.child(icon_tool(
                "welcome-cancel-optimize",
                "Close",
                "取消优化",
                UiEvent::CancelOptimize,
                weak,
            ))
        })
        .child(icon_tool(
            "welcome-send",
            "Promotion",
            "发送",
            UiEvent::Send,
            weak,
        ))
        .into_any_element()
}

fn mode_menu(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let mut menu = Dropdown::new("welcome-mode-menu", wb.mode_label())
        .placement(DropdownPlacement::TopStart)
        .trigger(pill("welcome-mode-trigger", wb.mode_label(), cx));
    for label in ["规划", "确认", "编辑", "完全"] {
        let weak = weak.clone();
        let value = label.to_string();
        menu = menu.item(
            DropdownItem::new(label)
                .on_click(move |_, cx| emit(&weak, UiEvent::SetMode(value.clone()), cx)),
        );
    }
    let weak = weak.clone();
    let fast = wb.active_fast_mode();
    let fast_weak = weak.clone();
    menu = menu.item(DropdownItem::separator()).item(
        DropdownItem::new("快速模式")
            .description(if fast { "已开启" } else { "已关闭" })
            .on_click(move |_, cx| emit(&fast_weak, UiEvent::SetFastMode(!fast), cx)),
    );
    menu.into_any_element()
}

fn persona_menu(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let mut menu = Dropdown::new("welcome-persona-menu", "人格")
        .placement(DropdownPlacement::TopStart)
        .trigger(pill("welcome-persona-trigger", wb.persona_label(), cx));
    for (id, name) in wb.personas() {
        let weak = weak.clone();
        let label = if name.trim().is_empty() {
            id.clone()
        } else {
            name
        };
        menu = menu.item(
            DropdownItem::new(label)
                .description(id.clone())
                .value(id.clone())
                .on_click(move |_, cx| emit(&weak, UiEvent::SelectPersona(id.clone()), cx)),
        );
    }
    menu.into_any_element()
}

fn thinking_options(wb: &Workbench) -> Vec<String> {
    wb.thinking_options()
}

fn thinking_label(wb: &Workbench, options: &[String]) -> String {
    if wb.lean {
        return "精简".into();
    }
    options
        .iter()
        .find(|option| {
            option.eq_ignore_ascii_case(&wb.thinking)
                || (*option == "关闭"
                    && matches!(wb.thinking.to_ascii_lowercase().as_str(), "off" | "none"))
        })
        .cloned()
        .unwrap_or_else(|| "中".into())
}

fn thinking_menu(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let options = thinking_options(wb);
    let mut menu = Dropdown::new("welcome-thinking-menu", "思考")
        .placement(DropdownPlacement::TopEnd)
        .trigger(pill(
            "welcome-thinking-trigger",
            thinking_label(wb, &options),
            cx,
        ));
    for label in options {
        let weak = weak.clone();
        let value = label.clone();
        menu = menu.item(
            DropdownItem::new(label)
                .on_click(move |_, cx| emit(&weak, UiEvent::SetThinking(value.clone()), cx)),
        );
    }
    menu.into_any_element()
}

fn model_menu(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let search = wb
        .model_search
        .as_ref()
        .expect("model search initialized")
        .clone();
    let query = search.read(cx).value().to_ascii_lowercase();
    let mut menu = Dropdown::new("welcome-model-menu", "模型")
        .width(px(320.0))
        .placement(DropdownPlacement::TopEnd)
        .trigger(pill(
            "welcome-model-trigger",
            if wb.selected_model.is_empty() {
                "选择模型"
            } else {
                &wb.selected_model
            },
            cx,
        ));
    let input = search.clone();
    menu = menu.header(move || {
        my_gpui_kit::MyInput::new(&input)
            .id("welcome-model-search")
            .bare(true)
            .placeholder("搜索模型")
            .into_any_element()
    });
    let weak = weak.clone();
    let settings_weak = weak.clone();
    menu = menu.item(
        DropdownItem::new("管理模型")
            .on_click(move |_, cx| emit(&settings_weak, UiEvent::ManageModels, cx)),
    );
    let mut groups: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (label, value) in &wb.models {
        if label.to_ascii_lowercase().contains(&query)
            || value.to_ascii_lowercase().contains(&query)
        {
            let provider = value
                .split_once('/')
                .map(|(provider, _)| provider)
                .filter(|provider| !provider.is_empty())
                .unwrap_or("常用");
            groups
                .entry(provider.to_string())
                .or_default()
                .push((label.clone(), value.clone()));
        }
    }
    for (provider, choices) in groups {
        menu = menu
            .item(DropdownItem::separator())
            .item(
                DropdownItem::new(provider).children(choices.into_iter().map(|(label, value)| {
                    let weak = weak.clone();
                    DropdownItem::new(label)
                        .value(value.clone())
                        .description({
                            let mut description = value.clone();
                            description.push_str(" · ");
                            description.push_str(&wb.model_capabilities(&value).join(" · "));
                            description
                        })
                        .on_click(move |_, cx| emit(&weak, UiEvent::SetModel(value.clone()), cx))
                })),
            );
    }
    menu.into_any_element()
}

pub fn render_session_composer(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::config(cx).theme.palette;
    let input = wb.composer.as_ref().expect("composer initialized");
    div()
        .id("session-composer")
        .test_support()
        .flex_shrink_0()
        .pr_4()
        .pb_2()
        .when(!wb.active_queue().is_empty(), |this| {
            this.child(queued_prompts(wb, weak, cx))
        })
        .child(attachment_drop_card(
            div()
                .w_full()
                .px_4()
                .py_2()
                .flex()
                .flex_col()
                .gap_3()
                .rounded(px(12.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.glass_bg_strong)
                .child(quick_prompts(wb, weak, cx))
                .child(completion(wb, weak, cx))
                .child(extras(wb, weak, cx))
                .child(
                    div()
                        .id("session-input")
                        .test_support()
                        .min_h(px(110.0))
                        .flex_1()
                        .min_w_0()
                        .max_h(px(224.0))
                        .overflow_hidden()
                        .child(composer_textarea(input, 3, 14, "消息输入", cx)),
                )
                .when_some(dictation_preview(weak, cx), |this, preview| {
                    this.child(preview)
                })
                .child(
                    div()
                        .id("session-toolbar")
                        .test_support()
                        .pt_2()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .child(toolbar(wb, weak, cx)),
                ),
            "session-drop-overlay",
            weak,
            cx,
        ))
        .into_any_element()
}

fn queued_prompts(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::config(cx).theme.palette;
    let mut column = div()
        .id("session-queue")
        .test_support()
        .flex()
        .flex_col()
        .gap_1()
        .px_4()
        .pb_2();
    for (index, item) in wb.active_queue().iter().enumerate() {
        let preview = item.raw.replace('\n', " ");
        let preview: String = preview.chars().take(90).collect();
        let id = item.id;
        let edit = {
            let weak = weak.clone();
            my_gpui_kit::component::button::Button::new(format!("queue-edit-{id}"))
                .accessibility_label("编辑排队消息")
                .text_xs()
                .on_click(move |_, _, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |wb, cx| wb.edit_queued(id, cx));
                    }
                })
                .child("编辑")
        };
        let run_now = {
            let weak = weak.clone();
            my_gpui_kit::component::button::Button::new(format!("queue-run-{id}"))
                .accessibility_label("立即执行排队消息")
                .text_xs()
                .on_click(move |_, _, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |wb, cx| wb.run_queued_now(id, cx));
                    }
                })
                .child("立即")
        };
        let steer = {
            let weak = weak.clone();
            my_gpui_kit::component::button::Button::new(format!("queue-steer-{id}"))
                .accessibility_label("立即插入当前回合")
                .text_xs()
                .on_click(move |_, _, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |wb, cx| wb.steer_queued(id, cx));
                    }
                })
                .child("插入")
        };
        let remove = {
            let weak = weak.clone();
            my_gpui_kit::component::button::Button::new(format!("queue-remove-{id}"))
                .accessibility_label("删除排队消息")
                .text_xs()
                .on_click(move |_, _, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |wb, cx| wb.remove_queued(id, cx));
                    }
                })
                .child("删除")
        };
        column = column.child(
            div()
                .id(format!("queue-item-{id}"))
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(px(8.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.bg_surface)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(format!("排队 {}", index + 1)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(p.text_primary)
                        .child(preview),
                )
                .child(edit)
                .child(run_now)
                .child(steer)
                .child(remove),
        );
    }
    column.into_any_element()
}

fn more_menu(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
) -> my_gpui_kit::AnyElement {
    let mut menu = Dropdown::new("welcome-more-menu", "更多")
        .width(px(220.0))
        .placement(DropdownPlacement::TopEnd)
        .trigger(
            my_gpui_kit::MyIconButton::new("welcome-more-trigger", "Ellipsis")
                .accessibility_label("更多输入选项")
                .size(px(24.0))
                .into_any_element(),
        );
    let weak = weak.clone();
    let cost_weak = weak.clone();
    menu = menu.item(
        DropdownItem::new("费用上限")
            .description(
                wb.max_cost
                    .map(|value| format!("${value:.2}"))
                    .unwrap_or_else(|| "未设置".into()),
            )
            .on_click(move |_, cx| emit(&cost_weak, UiEvent::EditMaxCost, cx)),
    );
    let weak = weak.clone();
    let optimize_weak = weak.clone();
    menu = menu.item(
        DropdownItem::new("优化提示词")
            .on_click(move |_, cx| emit(&optimize_weak, UiEvent::OptimizeDraft, cx)),
    );
    let weak = weak.clone();
    let memory_weak = weak.clone();
    menu = menu.item(
        DropdownItem::new("会话记忆")
            .on_click(move |_, cx| emit(&memory_weak, UiEvent::OpenMemoriesPanel, cx)),
    );
    let weak = weak.clone();
    let goal_weak = weak.clone();
    menu = menu.item(
        DropdownItem::new("目标")
            .description(wb.draft_goal.clone().unwrap_or_default())
            .on_click(move |_, cx| emit(&goal_weak, UiEvent::EditGoal, cx)),
    );
    let agents_weak = weak.clone();
    menu = menu.item(
        DropdownItem::new("智能体")
            .on_click(move |_, cx| emit(&agents_weak, UiEvent::OpenAgents, cx)),
    );
    let weak = weak.clone();
    menu = menu.item(DropdownItem::separator()).item(
        DropdownItem::new("还原草稿").on_click(move |_, cx| emit(&weak, UiEvent::RestoreDraft, cx)),
    );
    menu.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use my_gpui_kit::test::TestWindowExt as _;
    use my_gpui_kit::{size, AnyWindowHandle, Entity};

    fn open(cx: &mut TestAppContext) -> (Entity<Workbench>, AnyWindowHandle) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "welcome-layout-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let _ = crate::install_runtime(dirs.clone());
        let status = crate::app::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: None,
            install_state: crate::InstallState::Missing,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        cx.update(|cx| my_gpui_kit::init(cx));
        let cell = Rc::new(std::cell::RefCell::new(None));
        let build = cell.clone();
        let window = cx.open_window(size(px(760.0), px(800.0)), |window, cx| {
            let entity = cx.new(|_| Workbench::new(dirs, status));
            *build.borrow_mut() = Some(entity.clone());
            my_gpui_kit::component::Root::new(entity, window, cx)
        });
        let entity = cell.borrow().clone().unwrap();
        (entity, window.into())
    }

    #[test]
    fn welcome_layout_order_width_project_row_and_toolbar() {
        assert_eq!(WELCOME_WIDTH, 680.0);
        assert_eq!(
            WELCOME_ORDER,
            [
                "welcome-greeting",
                "welcome-quick-prompts",
                "welcome-composer",
                "welcome-quick-actions",
                "welcome-memories",
            ]
        );
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.main_width = 700.0;
            wb.lean = false;
            wb.models = vec![("vendor/model".into(), "model".into())];
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let snapshots: Vec<_> = WELCOME_ORDER.iter().map(|id| window.find(*id)).collect();
            for (index, pair) in snapshots.windows(2).enumerate() {
                assert!(
                    pair[0].bounds().origin.y < pair[1].bounds().origin.y,
                    "{} must precede {}",
                    WELCOME_ORDER[index],
                    WELCOME_ORDER[index + 1]
                );
            }
            let composer = window.find("welcome-composer");
            let project_row = window.find("welcome-project-row");
            let input = window.find("welcome-input");
            assert!(
                project_row.bounds().origin.y < input.bounds().origin.y,
                "project controls must be rendered inside the composer above its input"
            );
            assert!(
                project_row.bounds().origin.y >= composer.bounds().origin.y
                    && input.bounds().bottom() <= composer.bounds().bottom(),
                "project controls and input must stay within the composer"
            );
            assert!(
                window.find("welcome-column").bounds().size.width <= px(WELCOME_WIDTH),
                "welcome column must stay within its maximum width"
            );
            assert!(window.try_find("welcome-worktree").is_some());
            assert!(window.try_find("welcome-lean").is_some());
            assert!(window.try_find("welcome-branch-trigger").is_some());
            for id in [
                "welcome-mic",
                "welcome-attach",
                "welcome-mode-menu-trigger",
                "welcome-persona-menu-trigger",
                "welcome-model-menu-trigger",
                "welcome-thinking-menu-trigger",
                "welcome-send",
            ] {
                assert!(window.try_find(id).is_some(), "missing toolbar {id}");
            }
            assert!(
                window.find("welcome-attach").bounds().origin.x
                    < window.find("welcome-mic").bounds().origin.x,
                "attach button must sit left of the dictation button"
            );
            for key in ["terminal", "agents", "usage", "history"] {
                assert!(
                    welcome_action_present(&mut *window, key),
                    "missing quick action {key}"
                );
            }
            assert!(
                window.find("welcome-quick-actions").bounds().origin.y
                    >= window.find("welcome-composer").bounds().bottom(),
                "quick actions must sit below the composer"
            );
            assert!(window.try_find("welcome-memories").is_some());
            assert!(
                window.find("welcome-model-menu-trigger").bounds().origin.x
                    < window
                        .find("welcome-thinking-menu-trigger")
                        .bounds()
                        .origin
                        .x,
                "model menu must sit left of the thinking selector"
            );
        })
        .unwrap();
    }

    #[test]
    fn persona_label_uses_real_name_and_id() {
        let mut cx = TestAppContext::single();
        let (entity, _) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            let root = wb.dirs.data_dir().join("ompdesktop");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                root.join("ompdesktop-personas.json"),
                r#"{"personas":[{"id":"reviewer","name":"代码审查员","body":"审查代码","enabled":true}],"activeId":"","personaBySession":{}}"#,
            )
            .unwrap();
            assert_eq!(wb.personas(), vec![("reviewer".into(), "代码审查员".into())]);
            wb.draft_persona = "reviewer".into();
            assert_eq!(wb.persona_label(), "代码审查员 (reviewer)");
        });
    }

    #[test]
    fn model_catalog_menu_keeps_chat_models_only() {
        let mut cx = TestAppContext::single();
        let (entity, _) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            let model = |id: &str, kind: &str| omp_core::model_catalog::ModelInfo {
                id: id.into(),
                provider: "demo".into(),
                name: format!("{kind}-{id}"),
                selector: format!("demo/{id}"),
                kind: kind.into(),
                context_window: 128000,
                max_tokens: 32000,
                reasoning: true,
                input: vec!["text".into()],
                thinking: None,
                extra: BTreeMap::new(),
            };
            wb.apply_model_catalog(vec![
                model("chat", "chat"),
                model("search", "search"),
                model("speech", "stt"),
                model("default", ""),
            ]);
            let selectors: Vec<_> = wb.models.iter().map(|(_, value)| value.as_str()).collect();
            assert_eq!(selectors, ["demo/chat", "demo/default"]);
        });
    }

    #[test]
    fn welcome_menus_are_isolated_and_more_has_cost_memory_goal() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.main_width = 700.0;
            wb.lean = false;
            wb.models = vec![("vendor/model".into(), "model".into())];
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-mode-menu-trigger", cx);
            assert!(window.try_find("welcome-mode-menu-menu").is_some());
            assert!(window.try_find("welcome-mode-menu-item-0").is_some());
            window.click("welcome-model-menu-trigger", cx);
            assert!(window.try_find("welcome-mode-menu-menu").is_none());
            assert!(window.try_find("welcome-model-menu-menu").is_some());
            assert!(window.try_find("welcome-model-menu-item-0").is_some());
            // 宽屏下「更多」收进次要簇，只有窄屏才出现。
            assert!(window.try_find("welcome-more-trigger").is_none());
        })
        .unwrap();
        entity.update(&mut cx, |wb, _| wb.main_width = 500.0);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("welcome-more-trigger", cx);
            assert!(window.try_find("welcome-model-menu-menu").is_none());
            assert!(window.try_find("welcome-more-menu-menu").is_some());
            for id in [
                "welcome-more-menu-item-0",
                "welcome-more-menu-item-2",
                "welcome-more-menu-item-3",
                "welcome-more-menu-item-4",
            ] {
                assert!(window.try_find(id).is_some(), "missing {id}");
            }
        })
        .unwrap();
    }

    #[test]
    fn welcome_action_chips_order_and_remote_hiding() {
        assert_eq!(
            welcome_actions(false).to_vec(),
            vec![
                WelcomeActionKind::Terminal,
                WelcomeActionKind::Agents,
                WelcomeActionKind::Usage,
                WelcomeActionKind::History,
            ]
        );
        assert_eq!(
            welcome_actions(true).to_vec(),
            vec![
                WelcomeActionKind::Agents,
                WelcomeActionKind::Usage,
                WelcomeActionKind::History,
            ]
        );
        let labels: Vec<_> = welcome_actions(false).iter().map(|a| a.label()).collect();
        assert_eq!(labels, vec!["终端", "Agent 管理", "用量统计", "历史任务"]);
        let icons: Vec<_> = welcome_actions(false).iter().map(|a| a.icon()).collect();
        assert_eq!(icons, vec!["Terminal", "Robot", "DataLine", "Search"]);
        assert!(matches!(
            WelcomeActionKind::Terminal.event(),
            UiEvent::ToggleTerminalDock
        ));
        assert!(matches!(
            WelcomeActionKind::Agents.event(),
            UiEvent::OpenAgents
        ));
        assert!(matches!(
            WelcomeActionKind::Usage.event(),
            UiEvent::OpenUsage
        ));
        assert!(matches!(
            WelcomeActionKind::History.event(),
            UiEvent::OpenCommandPalette
        ));
    }

    #[test]
    fn clipboard_image_entries_encode_base64_with_sequence_names() {
        use base64::Engine as _;
        let image = Image::from_bytes(my_gpui_kit::ImageFormat::Png, vec![137, 80, 78, 71]);
        let item = ClipboardItem {
            entries: vec![ClipboardEntry::Image(image.clone())],
        };
        let entries = clipboard_image_entries(&item, 3);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "粘贴图片-3.png");
        assert_eq!(
            entries[0].1,
            base64::engine::general_purpose::STANDARD.encode(&image.bytes)
        );
        let jpeg = Image::from_bytes(my_gpui_kit::ImageFormat::Jpeg, vec![1, 2, 3]);
        assert_eq!(pasted_image_entry(&jpeg, 4).0, "粘贴图片-4.jpg");
        let text = ClipboardItem::new_string("纯文本".into());
        assert!(clipboard_image_entries(&text, 1).is_empty());
    }

    /// 测试辅助：ElementId 借用期只在本次调用内，无法直接传临时字符串。
    fn welcome_action_present(window: &mut my_gpui_kit::Window, key: &str) -> bool {
        match key {
            "terminal" => window.try_find("welcome-action-terminal").is_some(),
            "agents" => window.try_find("welcome-action-agents").is_some(),
            "usage" => window.try_find("welcome-action-usage").is_some(),
            "history" => window.try_find("welcome-action-history").is_some(),
            _ => false,
        }
    }

    #[test]
    fn speech_errors_map_to_chinese_reasons() {
        assert!(speech_error_text(&SpeechError::PermissionDenied).contains("麦克风权限"));
        assert!(speech_error_text(&SpeechError::NoInputDevice).contains("麦克风"));
        assert!(speech_error_text(&SpeechError::Unsupported).contains("中文语音识别"));
        assert!(
            speech_error_text(&SpeechError::input(std::io::Error::other("device gone")))
                .contains("麦克风")
        );
        assert!(
            speech_error_text(&SpeechError::recognizer(std::io::Error::other("offline")))
                .contains("语音识别")
        );
    }

    #[test]
    fn welcome_mode_selection_updates_label_and_prompt() {
        let mut cx = TestAppContext::single();
        let (entity, _window) = open(&mut cx);
        entity.update(&mut cx, |wb, cx| {
            wb.set_mode("完全".into(), cx);
            assert_eq!(wb.mode_label(), "完全");
            assert!(wb.compose_prompt("测试").contains("完全访问档"));
            wb.set_mode("规划".into(), cx);
            assert_eq!(wb.mode_label(), "规划");
            assert!(wb.compose_prompt("测试").contains("先输出完整实施计划"));
        });
    }

    #[test]
    fn enter_sends_and_shift_enter_keeps_newline_in_welcome_composer() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.active_cwd = Some(std::env::temp_dir().to_string_lossy().into_owned());
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("welcome-input", cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.input("line one", cx);
            window.press("shift-enter", cx);
            window.input("line two", cx);
        })
        .unwrap();
        let value = entity.read_with(&cx, |wb, cx| {
            wb.composer
                .as_ref()
                .map(|input| input.read(cx).value().to_string())
        });
        assert_eq!(value.as_deref(), Some("line one\nline two"));
        cx.update_window(window, |_, window, cx| window.press("enter", cx))
            .unwrap();
        // 发送成功后输入框的文本等 omp 回显用户消息才清空，这里只看会话是否建起来。
        let (active, error) = entity.read_with(&cx, |wb, _| (wb.active_id.clone(), wb.error.clone()));
        assert!(active.is_some(), "Enter 应发起新会话（error={error:?}）");
    }
}
