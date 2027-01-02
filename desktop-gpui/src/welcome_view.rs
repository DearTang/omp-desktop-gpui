use my_gpui_kit::ScrollableElement as _;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use my_gpui_kit::component::button::{Button, ButtonVariants as _};
use my_gpui_kit::component::input::{Enter, MoveDown, MoveUp};
use my_gpui_kit::component::{Disableable as _, Icon, IconName};
use my_gpui_kit::speech::{
    Microphone, SpeechError, SpeechEvent, SpeechRecognizer as _, SpeechState, SystemRecognizer,
};
use my_gpui_kit::{
    config, div, prelude::FluentBuilder as _, px, App, AppContext as _, ClipboardEntry,
    ClipboardItem, Context, DialogSize, Entity, Global, Image, ImageFormat,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Role, SharedString,
    Sizable as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription,
    TestSupportExt as _, WeakEntity,
};

use my_gpui_kit::{
    DropdownPlacement, MyDropdown as Dropdown, MyDropdownItem as DropdownItem,
};
use crate::welcome_state::WelcomeCompletion;
use crate::workbench::{UiEvent, Workbench};

/// 把文本按命中区间切成着色片段（左对齐菜单的高亮）。
fn highlighted_label(
    text: &str,
    ranges: &[(usize, usize)],
    hit: my_gpui_kit::Hsla,
    base: my_gpui_kit::Hsla,
) -> Vec<my_gpui_kit::AnyElement> {
    let mut spans: Vec<(String, bool)> = Vec::new();
    let mut cursor = 0usize;
    for &(start, end) in ranges {
        // ranges 是在小写串上算的字节偏移：大小写映射改变字节长度时（如 İ/ẞ）可能落在字符中间，
        // 回退到最近字符边界，避免切片 panic
        let mut start = start.min(text.len());
        let mut end = end.min(text.len());
        while start > cursor && !text.is_char_boundary(start) {
            start -= 1;
        }
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        if start < cursor || end <= start {
            continue;
        }
        if start > cursor {
            spans.push((text[cursor..start].to_owned(), false));
        }
        spans.push((text[start..end].to_owned(), true));
        cursor = end;
    }
    if cursor < text.len() {
        spans.push((text[cursor..].to_owned(), false));
    }
    if spans.is_empty() {
        spans.push((text.to_owned(), false));
    }
    spans
        .into_iter()
        .map(|(chunk, matched)| {
            div()
                .text_color(if matched { hit } else { base })
                .child(chunk)
                .into_any_element()
        })
        .collect()
}

struct DictationSlot {
    speech: Entity<SpeechState>,
    _subscription: Subscription,
    partial: Option<SharedString>,
    error: Option<String>,
    /// 开启语音输入时的活动会话 id；切会话时据此自动停止。
    session_id: String,
}

#[derive(Default)]
struct DictationSlots {
    slots: RefCell<HashMap<u64, DictationSlot>>,
}

impl Global for DictationSlots {}

struct TempPromptEditor {
    label: Entity<my_gpui_kit::component::input::InputState>,
    prompt: Entity<my_gpui_kit::component::input::TextareaState>,
}

#[derive(Default)]
struct TempPromptEditors {
    editors: RefCell<HashMap<u64, TempPromptEditor>>,
}

impl Global for TempPromptEditors {}

#[derive(Default)]
struct ImagePreviewState {
    open: RefCell<Option<(u64, usize)>>,
}

impl Global for ImagePreviewState {}

/// 工具栏收进「更多」的窄屏阈值，与 Tauri 版一致（420px）。
const COMPACT_TOOLBAR_WIDTH: f32 = 420.0;

fn compact_toolbar(wb: &Workbench) -> bool {
    wb.main_width < COMPACT_TOOLBAR_WIDTH
}

/// 当前会话标签页 id，欢迎态为 `None`（与 `TempPromptStore` 的默认桶一致）。
fn temp_prompt_tab(wb: &Workbench) -> Option<&str> {
    wb.active_id.as_deref()
}

fn open_temp_prompt_editor(
    weak: &Rc<WeakEntity<Workbench>>,
    window: &mut my_gpui_kit::Window,
    cx: &mut App,
) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let key = entity.entity_id().as_u64();
    if cx
        .try_global::<TempPromptEditors>()
        .is_some_and(|globals| globals.editors.borrow().contains_key(&key))
    {
        return;
    }
    let label = cx.new(|cx| my_gpui_kit::component::input::InputState::new(window, cx));
    let prompt = cx.new(|cx| my_gpui_kit::component::input::TextareaState::new(window, cx));
    cx.default_global::<TempPromptEditors>()
        .editors
        .borrow_mut()
        .insert(key, TempPromptEditor { label, prompt });
    entity.update(cx, |_, cx| cx.notify());
}

fn close_temp_prompt_editor(weak: &Rc<WeakEntity<Workbench>>, cx: &mut App) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let key = entity.entity_id().as_u64();
    if let Some(globals) = cx.try_global::<TempPromptEditors>() {
        globals.editors.borrow_mut().remove(&key);
    }
    entity.update(cx, |_, cx| cx.notify());
}

fn save_temp_prompt(weak: &Rc<WeakEntity<Workbench>>, cx: &mut App) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let key = entity.entity_id().as_u64();
    let Some((label, prompt)) = cx.try_global::<TempPromptEditors>().and_then(|globals| {
        let editors = globals.editors.borrow();
        let editor = editors.get(&key)?;
        Some((
            editor.label.read(cx).value().to_string(),
            editor.prompt.read(cx).value().to_string(),
        ))
    }) else {
        return;
    };
    if label.trim().is_empty() || prompt.trim().is_empty() {
        my_gpui_kit::services::toast_warning(cx, "临时提示词的名称与正文不能为空".to_string());
        return;
    }
    entity.update(cx, |wb, cx| {
        let tab = wb.active_id.clone();
        wb.temp_prompts.add(tab.as_deref(), &label, &prompt);
        cx.notify();
    });
    close_temp_prompt_editor(weak, cx);
}

fn remove_temp_prompt(weak: &Rc<WeakEntity<Workbench>>, id: String, cx: &mut App) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    entity.update(cx, |wb, cx| {
        let tab = wb.active_id.clone();
        wb.temp_prompts.remove(tab.as_deref(), &id);
        cx.notify();
    });
}

fn open_image_preview_at(weak: &Rc<WeakEntity<Workbench>>, index: usize, cx: &mut App) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let key = entity.entity_id().as_u64();
    cx.default_global::<ImagePreviewState>()
        .open
        .replace(Some((key, index)));
    entity.update(cx, |_, cx| cx.notify());
}

/// 删除图片后同步图片预览下标：删的是当前项则关闭，删的是前项则前移。
pub(crate) fn adjust_image_preview_after_remove(
    cx: &mut App,
    workbench: &Entity<Workbench>,
    index: usize,
) {
    let key = workbench.entity_id().as_u64();
    if let Some(state) = cx.try_global::<ImagePreviewState>() {
        let mut open = state.open.borrow_mut();
        if let Some((owner, current)) = *open {
            if owner == key {
                if current == index {
                    *open = None;
                } else if current > index {
                    *open = Some((owner, current - 1));
                }
            }
        }
    }
}

fn close_image_preview(weak: &Rc<WeakEntity<Workbench>>, cx: &mut App) {
    let Some(entity) = weak.upgrade() else {
        return;
    };
    let key = entity.entity_id().as_u64();
    if let Some(state) = cx.try_global::<ImagePreviewState>() {
        let mut open = state.open.borrow_mut();
        if open.is_some_and(|(owner, _)| owner == key) {
            *open = None;
        }
    }
    entity.update(cx, |_, cx| cx.notify());
}

/// 把 `images` 里的 `(文件名, base64)` 解码为可渲染图片；格式按扩展名判定。
pub(crate) fn decode_attachment_image(name: &str, data: &str) -> Option<std::sync::Arc<Image>> {
    use base64::Engine as _;
    let format = match name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "bmp" => ImageFormat::Bmp,
        _ => ImageFormat::Png,
    };
    let payload = data
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,"))
        .map(|(_, payload)| payload)
        .unwrap_or(data);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.as_bytes())
        .ok()?;
    Some(std::sync::Arc::new(Image::from_bytes(format, bytes)))
}

static DECODED_IMAGES: std::sync::LazyLock<
    std::sync::Mutex<HashMap<String, Option<std::sync::Arc<Image>>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// 按 base64 数据缓存解码结果，避免流式渲染期间每帧重复解码同一张图。
fn decode_attachment_image_cached(name: &str, data: &str) -> Option<std::sync::Arc<Image>> {
    let cache = &*DECODED_IMAGES;
    if let Ok(entries) = cache.lock() {
        if let Some(decoded) = entries.get(data) {
            return decoded.clone();
        }
    }
    let decoded = decode_attachment_image(name, data);
    if let Ok(mut entries) = cache.lock() {
        if entries.len() >= 64 {
            entries.clear();
        }
        entries.insert(data.to_owned(), decoded.clone());
    }
    decoded
}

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
    error: Option<String>,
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
            error: None,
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
                disabled: false,
                tip: error.clone(),
                error: Some(error),
            };
        }
        if !platform_available {
            return DictationSnapshot {
                active: false,
                partial: None,
                disabled: true,
                tip: speech_unavailable_text().into(),
                error: None,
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
            error: None,
        };
    }
    if platform_available {
        DictationSnapshot {
            active: false,
            partial: None,
            disabled: false,
            tip: "语音输入".into(),
            error: None,
        }
    } else {
        DictationSnapshot {
            active: false,
            partial: None,
            disabled: true,
            tip: speech_unavailable_text().into(),
            error: None,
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
                    session_id: String::new(),
                },
            );
        speech
    };
    let session_id = workbench.read(cx).active_id.clone().unwrap_or_default();
    update_dictation_slot(cx, key, |slot| {
        slot.session_id = session_id;
        slot.error = None;
    });
    speech.update(cx, |state, cx| state.toggle(cx));
}

/// 切换会话时停止仍运行的语音输入（槽记录开启时的会话 id）。
fn stop_dictation_on_session_change(
    wb: &Workbench,
    weak: &Rc<WeakEntity<Workbench>>,
    cx: &mut Context<Workbench>,
) {
    let Some(key) = workbench_key(weak) else {
        return;
    };
    let current = wb.active_id.clone().unwrap_or_default();
    let stale: Option<Entity<SpeechState>> = cx.try_global::<DictationSlots>().and_then(|globals| {
        let slots = globals.slots.borrow();
        let slot = slots.get(&key)?;
        if slot.session_id != current && slot.speech.read(cx).status().is_active() {
            Some(slot.speech.clone())
        } else {
            None
        }
    });
    if let Some(speech) = stale {
        speech.update(cx, |state, cx| state.toggle(cx));
        update_dictation_slot(cx, key, |slot| {
            slot.partial = None;
            slot.error = None;
            slot.session_id = current;
        });
    }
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
    if !snapshot.active && snapshot.partial.is_none() && snapshot.error.is_none() {
        return None;
    }
    let p = config(cx).theme.palette;
    let is_error = snapshot.error.is_some();
    let text: SharedString = snapshot
        .error
        .map(SharedString::from)
        .or(snapshot.partial)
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
            .text_color(if is_error {
                p.danger_text
            } else {
                p.text_secondary
            })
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
    // Windows 剪贴板截图常以 CF_DIB 到达（GPUI 转成 BMP），多数模型只收 png/jpeg/gif/webp，先转 PNG。
    let png = if image.format == ImageFormat::Bmp {
        bmp_to_png(&image.bytes)
    } else {
        None
    };
    let (extension, bytes) = match png {
        Some(bytes) => ("png", bytes),
        None => (image.format.extension(), image.bytes.clone()),
    };
    (
        format!("粘贴图片-{sequence}.{extension}"),
        base64::engine::general_purpose::STANDARD.encode(bytes),
    )
}

fn bmp_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    use image::ImageEncoder as _;
    let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Bmp).ok()?;
    let rgba = decoded.to_rgba8();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(png)
}

fn emit(weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>, event: UiEvent, cx: &mut my_gpui_kit::App) {
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |_, cx| cx.emit(event));
    }
}

fn pill(
    id: &str,
    label: impl Into<my_gpui_kit::SharedString>,
    danger: bool,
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
        .border_color(if danger { p.danger } else { p.border_base })
        .bg(if danger { p.danger_subtle } else { p.bg_elevated })
        .text_sm()
        .text_color(if danger { p.danger_text } else { p.text_secondary })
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
    icon_tool_sized(
        id,
        icon,
        label,
        event,
        weak,
        crate::ui_metrics::icon::BUTTON,
    )
}

/// 同 [`icon_tool`]，但允许单独指定字形盒尺寸（如加号用 `icon::PLUS` 做视觉补偿）。
pub(crate) fn icon_tool_sized(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    event: UiEvent,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    size: f32,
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
                .tooltip(label)
                .size(px(size))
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
                .tooltip("移除")
                .on_click(move |_, _, cx| emit(&weak, event.clone(), cx))
                .child(my_gpui_kit::MyIcon::new("Close").size(px(crate::ui_metrics::icon::TINY))),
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
/// 输入框正文的行高（px）。Textarea 组件默认约 17.5px，行距偏挤，这里放宽到 22px。
const COMPOSER_LINE_HEIGHT: f32 = 22.0;
/// 输入框最多显示的行数：9 行 × 22px + 上下内边距 16px = 214px，不超过输入区 224px 上限，
/// 超过的行由 Textarea 组件内部滚动显示。
pub(crate) const COMPOSER_MAX_ROWS: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WelcomeActionKind {
    Terminal,
    Agents,
    Usage,
    History,
    Schedules,
}

impl WelcomeActionKind {
    fn key(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Agents => "agents",
            Self::Usage => "usage",
            Self::History => "history",
            Self::Schedules => "schedules",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Agents => "Robot",
            Self::Usage => "DataLine",
            Self::History => "Search",
            Self::Schedules => "Clock",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Terminal => "终端",
            Self::Agents => "Agent 管理",
            Self::Usage => "用量统计",
            Self::History => "历史任务",
            Self::Schedules => "任务",
        }
    }

    fn event(self) -> Option<UiEvent> {
        match self {
            Self::Terminal => Some(UiEvent::ToggleTerminalDock),
            Self::Agents => Some(UiEvent::OpenAgents),
            Self::Usage => Some(UiEvent::OpenUsage),
            Self::History => Some(UiEvent::OpenCommandPalette),
            Self::Schedules => None,
        }
    }
}

const WELCOME_ACTIONS: [WelcomeActionKind; 5] = [
    WelcomeActionKind::Terminal,
    WelcomeActionKind::Agents,
    WelcomeActionKind::Usage,
    WelcomeActionKind::History,
    WelcomeActionKind::Schedules,
];

fn welcome_actions(remote: bool) -> &'static [WelcomeActionKind] {
    if remote {
        &WELCOME_ACTIONS[1..]
    } else {
        &WELCOME_ACTIONS
    }
}

fn is_remote_project(wb: &Workbench) -> bool {
    wb.is_remote_active()
}

pub(crate) const REMOTE_ATTACHMENTS_MESSAGE: &str = "附件与图片只属于本机会话，不能发送到远端服务器。";

pub(crate) fn toast(cx: &mut Context<Workbench>, message: impl Into<String>, kind: my_gpui_kit::services::FeedbackKind) {
    my_gpui_kit::services::toast(
        cx,
        message.into(),
        my_gpui_kit::services::ToastOptions {
            kind: Some(kind),
            ..Default::default()
        },
    );
}

pub(crate) fn is_image_path(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|value| value.to_str()),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp")
    )
}

/// 把本地图片读成 base64（名称, 数据）；读取失败返回可直接提示的中文错误。
pub(crate) fn read_image_base64(path: &std::path::Path) -> Result<(String, String), String> {
    use base64::Engine as _;
    let bytes = std::fs::read(path).map_err(|error| format!("读取图片失败：{error}"))?;
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok((
        name,
        base64::engine::general_purpose::STANDARD.encode(bytes),
    ))
}

pub fn render_welcome(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    window: &mut my_gpui_kit::Window,
    cx: &mut my_gpui_kit::Context<Workbench>,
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
                        .child(composer(wb, weak, window, cx))
                        .child(welcome_actions_row(remote, wb.idle_badges, weak, cx))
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
    idle_badges: (usize, usize),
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
            let mut badges: Vec<my_gpui_kit::AnyElement> = Vec::new();
            if action == WelcomeActionKind::Schedules {
                let (pending, done) = idle_badges;
                if pending > 0 {
                    badges.push(
                        my_gpui_kit::MyBadge::new()
                            .label(pending.to_string())
                            .tone(my_gpui_kit::MyTone::Info)
                            .into_any_element(),
                    );
                }
                if done > 0 {
                    badges.push(
                        my_gpui_kit::MyBadge::new()
                            .label(done.to_string())
                            .tone(my_gpui_kit::MyTone::Success)
                            .into_any_element(),
                    );
                }
            }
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
                        .on_click(move |_, _, cx| match action.event() {
                            Some(event) => emit(&weak, event, cx),
                            None => crate::sidebar_view::open_sidebar_panel(
                                crate::sidebar_view::Panel::Schedules,
                                cx,
                            ),
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(my_gpui_kit::MyIcon::new(action.icon()).size(px(crate::ui_metrics::icon::INLINE)))
                                .child(action.label())
                                .when(!badges.is_empty(), |this| this.children(badges)),
                        ),
                )
        }))
        .into_any_element()
}

fn temp_prompt_dialog(
    weak: &Rc<WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> Option<my_gpui_kit::AnyElement> {
    let key = workbench_key(weak)?;
    let (label, prompt) = {
        let globals = cx.try_global::<TempPromptEditors>()?;
        let editors = globals.editors.borrow();
        let editor = editors.get(&key)?;
        (editor.label.clone(), editor.prompt.clone())
    };
    let save_weak = weak.clone();
    let cancel_weak = weak.clone();
    let close_weak = weak.clone();
    Some(
        my_gpui_kit::MyDialog::new("welcome-temp-prompt-dialog", "新增临时提示词")
            .open(true)
            .size(DialogSize::Md)
            .confirm_text("保存")
            .cancel_text("取消")
            .on_confirm(move |_, cx| save_temp_prompt(&save_weak, cx))
            .on_cancel(move |_, cx| close_temp_prompt_editor(&cancel_weak, cx))
            .on_close(move |_, cx| close_temp_prompt_editor(&close_weak, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(my_gpui_kit::MyInput::new(&label).placeholder("名称"))
                    .child(
                        my_gpui_kit::MyTextArea::new(&prompt)
                            .rows(3)
                            .placeholder("提示词正文"),
                    ),
            )
            .into_any_element(),
    )
}

fn quick_prompts(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    let temp_prompts: Vec<_> = wb.temp_prompts.list(temp_prompt_tab(wb)).to_vec();
    // 提示词条数不设上限：溢出时换行展示，不截断也不藏进滚动区。
    let mut chips = div()
        .id("welcome-prompt-scroll")
        .test_support()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2();
    for (index, item) in temp_prompts.iter().enumerate() {
        let use_weak = weak.clone();
        let prompt = item.prompt.clone();
        let label = item.label.clone();
        let remove_weak = weak.clone();
        let item_id = item.id.clone();
        chips = chips.child(
            div()
                .id(format!("welcome-temp-prompt-{index}"))
                .test_support()
                .h(px(26.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1()
                .px_1()
                .rounded(px(999.0))
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.accent_subtle)
                .child(
                    my_gpui_kit::component::button::Button::new(format!(
                        "welcome-temp-prompt-{index}-action"
                    ))
                    .ghost()
                    .px_2()
                    .text_xs()
                    .text_color(p.text_primary)
                    .accessibility_label(label.clone())
                    .on_click(move |_, _, cx| {
                        emit(&use_weak, UiEvent::UsePrompt(prompt.clone()), cx)
                    })
                    .child(div().truncate().child(label.clone())),
                )
                .child(
                    my_gpui_kit::component::button::Button::new(format!(
                        "welcome-temp-prompt-{index}-remove"
                    ))
                    .ghost()
                    .accessibility_label("删除临时提示词")
                    .on_click(move |_, _, cx| remove_temp_prompt(&remove_weak, item_id.clone(), cx))
                    .child(my_gpui_kit::MyIcon::new("Close").size(px(crate::ui_metrics::icon::TINY))),
                ),
        );
    }
    for (index, (label, prompt)) in wb.quick_prompts.iter().enumerate() {
        let weak = weak.clone();
        let prompt = prompt.clone();
        chips = chips.child(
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
                ),
        );
    }
    let add_weak = weak.clone();
    let auto_send_weak = weak.clone();
    let row = div()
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
        .child(chips)
        .child(
            div()
                .id("auto-send-prompt-toggle")
                .test_support()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("自动发送"),
                )
                .child(
                    my_gpui_kit::MyToggle::new("auto-send-prompt")
                        .checked(wb.auto_send_prompt)
                        .label("自动发送")
                        .bare(true)
                        .on_change(move |_, _, cx| {
                            emit(&auto_send_weak, UiEvent::ToggleAutoSendPrompt, cx)
                        }),
                ),
        )
        .child(
            div()
                .id("welcome-temp-prompt-add")
                .test_support()
                .flex_shrink_0()
                .child(
                    my_gpui_kit::component::button::Button::new("welcome-temp-prompt-add-button")
                        .ghost()
                        .accessibility_label("新增临时提示词")
                        .on_click(move |_, window, cx| {
                            open_temp_prompt_editor(&add_weak, window, cx)
                        })
                        .child(my_gpui_kit::MyIcon::new("Plus").size(px(crate::ui_metrics::icon::INLINE))),
                ),
        );
    let mut column = div()
        .id("welcome-quick-prompts")
        .test_support()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(row);
    if let Some(dialog) = temp_prompt_dialog(weak, cx) {
        column = column.child(dialog);
    }
    column.into_any_element()
}

fn composer(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    window: &mut my_gpui_kit::Window,
    cx: &mut Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let Some(input) = wb.composer.as_ref() else {
        return div().into_any_element();
    };
    let card = with_completion_keys(
        div()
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
                    .child(composer_textarea(input, "消息输入", wb.composer_disabled(), weak)),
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
                    .child(toolbar(wb, weak, window, cx)),
            ),
        weak,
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
    let drag_weak = weak.clone();
    card.relative()
        .can_drop(|payload, _, _| {
            payload.is::<my_gpui_kit::ExternalPaths>()
                || payload.is::<crate::file_tree_panel::FileTreeDrag>()
        })
        .on_drop::<my_gpui_kit::ExternalPaths>(move |paths, _, cx| {
            let paths = paths.paths().to_vec();
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |wb, cx| {
                    if wb.is_remote_active() {
                        toast(cx, REMOTE_ATTACHMENTS_MESSAGE, my_gpui_kit::services::FeedbackKind::Info);
                        return;
                    }
                    let images = paths.iter().filter(|path| is_image_path(path)).count();
                    let files = paths.len().saturating_sub(images);
                    wb.add_attachments(paths, cx);
                    if images > 0 {
                        toast(
                            cx,
                            format!("已添加 {images} 张图片"),
                            my_gpui_kit::services::FeedbackKind::Success,
                        );
                    }
                    if files > 0 {
                        toast(
                            cx,
                            format!("已添加 {files} 个附件"),
                            my_gpui_kit::services::FeedbackKind::Success,
                        );
                    }
                });
            }
        })
        .on_drop::<crate::file_tree_panel::FileTreeDrag>(move |drag, _, cx| {
            let reference = drag.reference.clone();
            if let Some(entity) = drag_weak.upgrade() {
                entity.update(cx, |wb, cx| {
                    if wb.is_remote_active() {
                        toast(cx, REMOTE_ATTACHMENTS_MESSAGE, my_gpui_kit::services::FeedbackKind::Info);
                        return;
                    }
                    let mut draft = wb.draft_text();
                    if !draft.is_empty() && !draft.ends_with(char::is_whitespace) {
                        draft.push(' ');
                    }
                    draft.push('@');
                    draft.push_str(&reference);
                    draft.push(' ');
                    wb.set_draft(draft, cx);
                });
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
                .child(my_gpui_kit::MyIcon::new("Plus").size(px(crate::ui_metrics::icon::ROW)))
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
    let remote = wb.is_remote_active();
    let title = wb
        .active_cwd
        .as_deref()
        .map(|path| wb.project_display_name(path))
        .unwrap_or_else(|| "选择项目".into());
    let mut projects = Dropdown::new("welcome-project", "项目")
        .width(px(260.0))
        .placement(DropdownPlacement::TopStart)
        .searchable("搜索项目")
        .trigger(pill("welcome-project-trigger", title, false, cx));
    let project_weak = weak.clone();
    projects = projects.item(
        DropdownItem::new("新建项目")
            .icon("Plus")
            .on_click(move |_, cx| emit(&project_weak, UiEvent::CreateProject, cx)),
    );
    let remote_weak = weak.clone();
    projects = projects.item(
        DropdownItem::new("新建远程项目")
            .icon("Monitor")
            .on_click(move |_, cx| emit(&remote_weak, UiEvent::OpenRemoteProject, cx)),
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
        .selected_branch
        .clone()
        .or_else(|| wb.git.current_branch.clone())
        .unwrap_or_default();
    let mut branches = Dropdown::new("welcome-branch", "分支")
        .width(px(220.0))
        .placement(DropdownPlacement::TopStart)
        .trigger(pill(
            "welcome-branch-trigger",
            if branch.is_empty() { "分支" } else { &branch },
            false,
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
    for branch in &wb.git.branches {
        let weak = weak.clone();
        let value = branch.name.clone();
        let current = branch.current;
        let occupied = !current && wb.git.occupied_branches.contains(&branch.name);
        let mut item = DropdownItem::new(branch.name.clone()).disabled(occupied);
        if occupied {
            item = item.description("该分支已在其他 worktree 中检出");
        }
        branches = branches.item(item.on_click(move |_, cx| {
            if occupied {
                return;
            }
            let Some(entity) = weak.upgrade() else {
                return;
            };
            entity.update(cx, |wb, cx| {
                wb.select_branch(value.clone());
                cx.notify();
            });
        }));
    }
    let lean_label = weak.clone();
    let lean = weak.clone();
    let mut row = div()
        .id("welcome-project-row")
        .test_support()
        .flex()
        .items_center()
        .gap_2()
        .pb_2()
        .border_b_1()
        .border_color(p.border_subtle)
        .child(projects);
    if !remote {
        row = row.child(branches);
    }
    row = row.child(div().flex_1().min_w_0());
    if remote {
        row = row.child(remote_history_entry(weak, cx));
    }
    if !remote {
        row = row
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
                                .size(px(crate::ui_metrics::icon::INLINE))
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
        );
    }
    row.into_any_element()
}

/// 远程项目的历史会话入口；GPUI 版尚未接入远程会话列表，点击给出诚实提示。
fn remote_history_entry(
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = config(cx).theme.palette;
    let weak = weak.clone();
    div()
        .id("welcome-remote-history")
        .test_support()
        .flex_shrink_0()
        .child(
            my_gpui_kit::component::button::Button::new("welcome-remote-history-button")
                .ghost()
                .h(px(28.0))
                .px_2()
                .rounded(px(999.0))
                .border_1()
                .border_color(p.border_subtle)
                .text_xs()
                .accessibility_label("历史会话")
                .on_click(move |_, _, cx| {
                    let Some(entity) = weak.upgrade() else {
                        return;
                    };
                    entity.update(cx, |_, cx| {
                        toast(
                            cx,
                            "远程历史会话列表暂未接入 GPUI 版，请切回本机项目查看历史会话。",
                            my_gpui_kit::services::FeedbackKind::Warning,
                        );
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(my_gpui_kit::MyIcon::new("Collection").size(px(crate::ui_metrics::icon::INLINE)))
                        .child("历史会话"),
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
                .child(my_gpui_kit::MyIcon::new("Document").size(px(crate::ui_metrics::icon::INLINE)))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(remove_tool(
                    "welcome-attachment-remove",
                    UiEvent::RemoveAttachment(index),
                    weak,
                )),
        );
    }
    for (index, (name, data)) in wb.images.iter().enumerate() {
        let thumb_weak = weak.clone();
        let decoded = decode_attachment_image_cached(name, data);
        let thumb = match decoded {
            Some(image) => my_gpui_kit::img(image)
                .object_fit(ObjectFit::Cover)
                .w(px(36.0))
                .h(px(36.0))
                .into_any_element(),
            None => div()
                .size(px(36.0))
                .flex()
                .items_center()
                .justify_center()
                .child(my_gpui_kit::MyIcon::new("Picture").size(px(crate::ui_metrics::icon::INLINE)))
                .into_any_element(),
        };
        extras = extras.child(
            div()
                .id(format!("welcome-image-{index}"))
                .test_support()
                .h(px(38.0))
                .px_1()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(8.0))
                .bg(p.bg_elevated)
                .text_xs()
                .child(
                    div()
                        .id(format!("welcome-image-thumb-{index}"))
                        .test_support()
                        .size(px(36.0))
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| open_image_preview_at(&thumb_weak, index, cx))
                        .child(thumb),
                )
                .child(div().max_w(px(140.0)).truncate().child(name.clone()))
                .child(remove_tool(
                    "welcome-image-remove",
                    UiEvent::RemoveImage(index),
                    weak,
                )),
        );
    }
    if let Some((owner, index)) = cx
        .try_global::<ImagePreviewState>()
        .and_then(|state| *state.open.borrow())
    {
        if Some(owner) == workbench_key(weak) {
            if let Some((name, data)) = wb.images.get(index) {
                let close_weak = weak.clone();
                let body = match decode_attachment_image_cached(name, data) {
                    Some(image) => div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            my_gpui_kit::img(image)
                                .object_fit(ObjectFit::Contain)
                                .max_w(px(880.0))
                                .max_h(px(640.0)),
                        )
                        .into_any_element(),
                    None => div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .py_8()
                        .child("无法预览该图片")
                        .into_any_element(),
                };
                extras = extras.child(
                    my_gpui_kit::MyDialog::new("welcome-image-preview", format!("图片预览 · {name}"))
                        .open(true)
                        .size(DialogSize::Lg)
                        .hide_footer(true)
                        .on_close(move |_, cx| close_image_preview(&close_weak, cx))
                        .child(body),
                );
            }
        }
    }
    if let Some(goal) = &wb.draft_goal {
        let state = wb.goal_state.as_ref();
        let inner = state
            .and_then(|value| value.get("goal"))
            .filter(|value| !value.is_null())
            .or(state);
        let status = inner
            .and_then(|value| value.get("status"))
            .and_then(serde_json::Value::as_str);
        let paused = state
            .and_then(|value| value.get("enabled"))
            .and_then(serde_json::Value::as_bool)
            == Some(false);
        let budget = inner
            .and_then(|value| value.get("tokenBudget"))
            .and_then(serde_json::Value::as_i64);
        let used = inner
            .and_then(|value| value.get("tokensUsed"))
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        let elapsed = inner
            .and_then(|value| value.get("timeUsedSeconds"))
            .and_then(serde_json::Value::as_i64);
        let elapsed_label = elapsed.map(crate::welcome_state::goal_elapsed_label);
        let status_text = match status {
            Some(status) => crate::welcome_state::goal_status_label(status),
            None => "待创建",
        };
        extras = extras.child(
            div()
                .id("welcome-goal")
                .test_support()
                .max_w(px(320.0))
                .h(px(26.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(8.0))
                .bg(p.bg_elevated)
                .text_xs()
                .when(paused, |this| this.opacity(0.7))
                .child(my_gpui_kit::MyIcon::new("Aim").size(px(crate::ui_metrics::icon::INLINE)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(crate::welcome_state::goal_chip_summary(goal)),
                )
                .when_some(
                    crate::welcome_state::goal_budget_percent(used, budget),
                    |this, percent| this.child(div().text_color(p.text_secondary).child(format!("{percent}%"))),
                )
                .child(div().text_color(p.text_secondary).child(status_text))
                .when_some(elapsed_label, |this, label| {
                    this.child(div().text_color(p.text_secondary).child(label))
                })
                .child(remove_tool("welcome-goal-edit", UiEvent::EditGoal, weak)),
        );
    }
    extras.into_any_element()
}

/// 补全菜单打开时在捕获阶段拦截输入框的 Up/Down/Enter，避免 gpui-base 的
/// Input key_context 绑定先把方向键消费掉。
fn with_completion_keys<E: my_gpui_kit::InteractiveElement>(
    card: E,
    weak: &Rc<WeakEntity<Workbench>>,
) -> E {
    let up = weak.clone();
    let down = weak.clone();
    let enter = weak.clone();
    card.capture_action::<MoveUp>(move |_, _, cx| {
        if let Some(entity) = up.upgrade() {
            if entity.update(cx, |wb, cx| wb.completion_key_move(-1, cx)) {
                cx.stop_propagation();
            }
        }
    })
    .capture_action::<MoveDown>(move |_, _, cx| {
        if let Some(entity) = down.upgrade() {
            if entity.update(cx, |wb, cx| wb.completion_key_move(1, cx)) {
                cx.stop_propagation();
            }
        }
    })
    .capture_action::<Enter>(move |action: &Enter, _, cx| {
        if action.shift || action.secondary {
            return;
        }
        if let Some(entity) = enter.upgrade() {
            if entity.update(cx, |wb, cx| wb.completion_key_accept(cx)) {
                cx.stop_propagation();
            }
        }
    })
}

fn completion(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let (kind, count, total) = match &wb.completion {
        WelcomeCompletion::Slash { items, total, .. } => ("slash", items.len(), *total),
        WelcomeCompletion::File { items, .. } => ("file", items.len(), items.len()),
        WelcomeCompletion::None => return div().id("welcome-completion-empty").into_any_element(),
    };
    let p = config(cx).theme.palette;
    let rows: Vec<my_gpui_kit::AnyElement> = match &wb.completion {
        WelcomeCompletion::Slash { items, index, .. } => items
            .iter()
            .enumerate()
            .map(|(item_index, item)| {
                let weak = weak.clone();
                let selected = item_index == *index;
                let source = crate::welcome_state::command_source_label(&item.source);
                // omp 给技能的通用占位提示 "arguments" 没有信息量，不占行宽。
                let hint = if item.hint.eq_ignore_ascii_case("arguments") {
                    ""
                } else {
                    item.hint.as_str()
                };
                let row = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(6.0))
                    .child(
                        div()
                            .w(px(3.0))
                            .h(px(18.0))
                            .flex_shrink_0()
                            .rounded(px(999.0))
                            .when(selected, |this| this.bg(p.accent)),
                    )
                    .child(
                        // 名字列固定宽，描述左对齐成列；各高亮片段不加 gap，否则名字被拆开成带空格。
                        div()
                            .w(px(240.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(selected, |this| this.font_weight(my_gpui_kit::FontWeight::SEMIBOLD))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .child(div().text_color(p.text_tertiary).child("/"))
                                    .children(highlighted_label(
                                        &item.name,
                                        &item.ranges,
                                        p.accent,
                                        p.text_primary,
                                    )),
                            )
                            .when(!hint.is_empty(), |this| {
                                this.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(hint.to_owned()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if selected { p.text_secondary } else { p.text_tertiary })
                            .child(item.description.clone()),
                    )
                    .when(!item.alias.is_empty(), |this| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .child(format!("别名 {}", item.alias)),
                        )
                    })
                    .when(!source.is_empty(), |this| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(999.0))
                                .bg(if selected { p.bg_overlay } else { p.bg_elevated })
                                .text_xs()
                                .text_color(if selected { p.accent } else { p.text_tertiary })
                                .child(source),
                        )
                    });
                div()
                    .id(format!("welcome-completion-slash-{item_index}"))
                    .test_support()
                    .w_full()
                    .min_h(px(40.0))
                    .rounded(px(8.0))
                    .border_1()
                    // 未选中用容器底色占位，选中时换成 accent 描边且不抖动布局
                    .border_color(if selected { p.accent } else { p.bg_overlay })
                    .text_sm()
                    .when(selected, |this| this.bg(p.accent_subtle))
                    .when(!selected, |this| {
                        this.hover(move |style| style.bg(p.surface_translucent_hover))
                    })
                    .child(
                        my_gpui_kit::component::button::Button::new(format!(
                            "welcome-completion-slash-{item_index}-action"
                        ))
                        .size_full()
                        .accessibility_label(format!("/{} {}", item.name, item.description))
                        .on_click(move |_, _, cx| {
                            emit(&weak, UiEvent::AcceptCompletion(item_index), cx)
                        })
                        .child(row),
                    )
                    .into_any_element()
            })
            .collect(),
        WelcomeCompletion::File { items, index, query } => items
            .iter()
            .enumerate()
            .map(|(item_index, item)| {
                let weak = weak.clone();
                let selected = item_index == *index;
                let is_dir = crate::welcome_state::is_directory_completion(item);
                let icon = if is_dir { "Folder" } else { "Document" };
                let ranges = crate::welcome_state::highlight_ranges(query, item);
                let row = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(6.0))
                    .child(
                        div()
                            .w(px(3.0))
                            .h(px(18.0))
                            .flex_shrink_0()
                            .rounded(px(999.0))
                            .when(selected, |this| this.bg(p.accent)),
                    )
                    .child(
                        div()
                            .size(px(24.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.0))
                            .bg(if selected { p.bg_overlay } else { p.bg_elevated })
                            .child(
                                my_gpui_kit::MyIcon::new(icon)
                                    .size(px(crate::ui_metrics::icon::INLINE))
                                    .color(if selected { p.accent } else { p.text_secondary }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .when(selected, |this| this.font_weight(my_gpui_kit::FontWeight::SEMIBOLD))
                            .children(highlighted_label(item, &ranges, p.accent, p.text_primary)),
                    )
                    .when(is_dir, |this| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(999.0))
                                .bg(if selected { p.bg_overlay } else { p.bg_elevated })
                                .text_xs()
                                .text_color(if selected { p.accent } else { p.text_tertiary })
                                .child("目录"),
                        )
                    });
                div()
                    .id(format!("welcome-completion-file-{item_index}"))
                    .test_support()
                    .w_full()
                    .min_h(px(40.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(if selected { p.accent } else { p.bg_overlay })
                    .text_sm()
                    .when(selected, |this| this.bg(p.accent_subtle))
                    .when(!selected, |this| {
                        this.hover(move |style| style.bg(p.surface_translucent_hover))
                    })
                    .child(
                        my_gpui_kit::component::button::Button::new(format!(
                            "welcome-completion-file-{item_index}-action"
                        ))
                        .size_full()
                        .accessibility_label(item.clone())
                        .on_click(move |_, _, cx| {
                            emit(&weak, UiEvent::AcceptCompletion(item_index), cx)
                        })
                        .child(row),
                    )
                    .into_any_element()
            })
            .collect(),
        WelcomeCompletion::None => Vec::new(),
    };
    let completion = div()
        .id(format!("welcome-completion-{kind}"))
        .test_support()
        .w_full()
        .max_h(px(240.0))
        .track_scroll(&wb.completion_scroll)
        .overflow_y_scrollbar()
        .rounded(px(12.0))
        .border_1()
        .border_color(p.border_base)
        .bg(p.bg_overlay)
        .p_1()
        .child(div().flex().flex_col().gap(px(2.0)).children(rows))
        .child(
            div()
                .id(format!("welcome-completion-{kind}-footer"))
                .test_support()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .mx_1()
                .mt_1()
                .pt_1()
                .border_t_1()
                .border_color(p.border_subtle)
                .text_xs()
                .text_color(p.text_tertiary)
                .child("↑↓ 选择 · Enter 确认 · Esc 关闭")
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(if total > count {
                            format!("显示 {count} / {total} 项")
                        } else {
                            format!("{total} 项")
                        }),
                ),
        );
    my_gpui_kit::ext::SmoothScroll::new(
        format!("welcome-completion-{kind}-glide"),
        &wb.completion_scroll,
        completion,
    )
    .into_any_element()
}

/// 输入区：与 Tauri 版 `.composer-textarea textarea.my-textarea` 同款（无边框、透明底、撑满卡片），
/// 避免输入区在卡片里再套一层描边。
///
/// 高度由 `TextareaState::auto_grow` 按实际折行数自增（含软换行），超过最大行数后内部滚动；
/// 不要在这里按 `\n` 数量写死高度，软换行会多出显示行并把首行裁掉。
fn composer_textarea(
    input: &Entity<my_gpui_kit::component::input::TextareaState>,
    aria_label: &'static str,
    disabled: bool,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
) -> my_gpui_kit::AnyElement {
    // 行高：输入区正文用 14px 字，行高给 22px（1.57 倍），多行时行与行之间留得开。
    // Textarea 组件默认 `text_sm()` + `line_height(1.25)` ≈ 17.5px，行距偏挤。
    let paste_weak = weak.clone();
    my_gpui_kit::component::input::Textarea::new(input)
        .appearance(false)
        .bordered(false)
        .disabled(disabled)
        .line_height(px(COMPOSER_LINE_HEIGHT))
        .aria_label(aria_label.to_string())
        .on_paste(move |item, _window, cx| handle_composer_paste(&paste_weak, item, cx))
        .into_any_element()
}

/// Ctrl+V 粘贴：带文本时不接管（保留默认文本粘贴）；纯图片/文件写入待发送列表。
fn handle_composer_paste(
    weak: &Rc<WeakEntity<Workbench>>,
    item: &ClipboardItem,
    cx: &mut App,
) -> bool {
    if item.text().is_some_and(|text| !text.is_empty()) {
        return false;
    }
    let paths: Vec<std::path::PathBuf> = item
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
            _ => None,
        })
        .flatten()
        .collect();
    let has_image = item
        .entries()
        .iter()
        .any(|entry| matches!(entry, ClipboardEntry::Image(_)));
    if !has_image && paths.is_empty() {
        return false;
    }
    let Some(entity) = weak.upgrade() else {
        return false;
    };
    let _ = entity.update(cx, |wb, cx| {
        if wb.is_remote_active() {
            toast(
                cx,
                REMOTE_ATTACHMENTS_MESSAGE,
                my_gpui_kit::services::FeedbackKind::Info,
            );
            return;
        }
        let pasted = clipboard_image_entries(item, wb.images.len() + 1);
        if !pasted.is_empty() {
            let count = pasted.len();
            wb.add_images(pasted, cx);
            toast(
                cx,
                format!("已添加 {count} 张图片"),
                my_gpui_kit::services::FeedbackKind::Success,
            );
        }
        if !paths.is_empty() {
            let files = paths.iter().filter(|path| !is_image_path(path)).count();
            let images = paths.len() - files;
            wb.add_attachments(paths, cx);
            if images > 0 {
                toast(
                    cx,
                    format!("已添加 {images} 张图片"),
                    my_gpui_kit::services::FeedbackKind::Success,
                );
            }
            if files > 0 {
                toast(
                    cx,
                    format!("已添加 {files} 个附件"),
                    my_gpui_kit::services::FeedbackKind::Success,
                );
            }
        }
    });
    true
}

fn toolbar(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    window: &mut my_gpui_kit::Window,
    cx: &mut Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    stop_dictation_on_session_change(wb, weak, cx);
    let compact = compact_toolbar(wb);
    // 顺序对标 Tauri：附件(+) → 语音 → 模式 → 次要簇（优化 / 还原 / 记忆 / 目标）
    // → [窄屏时收进「更多」] → 弹性 → 模型 → 思考 → 发送。
    let mut toolbar = div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .child(icon_tool_sized(
            "welcome-attach",
            "Plus",
            "添加附件",
            UiEvent::Attach,
            weak,
            crate::ui_metrics::icon::PLUS,
        ))
        .when(!wb.is_remote_active(), |bar| {
            bar.child(dictation_tool(weak, cx))
        });
    if !compact {
        toolbar = toolbar
            .child(mode_menu(wb, weak, cx))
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
        .when(wb.active_id.is_none(), |toolbar| {
            toolbar.child(idle_tool(wb, weak))
        })
        .child(send_tool(wb, weak, window, cx))
        .into_any_element()
}

/// 「发起闲时」：把当前输入框草稿存为闲时任务（发送键左侧）。
fn idle_tool(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
) -> my_gpui_kit::AnyElement {
    let disabled = wb.draft_text().trim().is_empty()
        || wb.active_cwd.is_none()
        || wb.sending
        || wb.optimizing.is_some();
    let weak = weak.clone();
    my_gpui_kit::MyIconButton::new("welcome-idle-button", "AlarmClock")
        .accessibility_label("发起闲时")
        .tooltip("发起闲时：把当前输入保存为闲时任务")
        .disabled(disabled)
        .size(px(crate::ui_metrics::icon::BUTTON))
        .on_click(move |_, cx| emit(&weak, UiEvent::SaveIdleTask, cx))
        .into_any_element()
}

/// 发送键：会话运行中换成红色圆形停止键（白方块图形，对齐 Tauri streaming 态 danger 停止按钮）；
/// 否则空草稿/优化中/发送中禁用，发送中换成转圈图标。
fn send_tool(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    window: &mut my_gpui_kit::Window,
    cx: &mut Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    if wb.active_busy() {
        let p = config(cx).theme.palette;
        let weak = weak.clone();
        let stop_focus = window
            .use_keyed_state(
                my_gpui_kit::ElementId::Name("welcome-stop-focus".into()),
                cx,
                |_, cx| cx.focus_handle(),
            )
            .read(cx)
            .clone()
            .tab_stop(true);
        return div()
            .id("welcome-send")
            .test_support()
            .h(px(26.0))
            .w(px(26.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(
                div()
                    .id("welcome-stop-button")
                    .test_support()
                    .role(Role::Button)
                    .aria_label("停止")
                    // Ø24 圆 + 8px 方块：(24-8)/2=8 的边距在 100%/125%/150%/175% 缩放下都是整数
                    // 设备像素，GPUI 按绝对边缘取整时方块不会偏心；原 16/10 在 150% 下边距 4.5dp，方块偏 1dp。
                    .size(px(24.0))
                    .rounded_full()
                    .bg(p.danger)
                    .hover(move |style| style.bg(p.danger_text))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .track_focus(&stop_focus)
                    .on_mouse_down(my_gpui_kit::MouseButton::Left, {
                        let focus = stop_focus.clone();
                        move |_, window, cx| focus.focus(window, cx)
                    })
                    .on_key_down({
                        let weak = weak.clone();
                        move |event: &my_gpui_kit::KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                emit(&weak, UiEvent::Stop, cx);
                            }
                        }
                    })
                    .on_click(move |_, _, cx| emit(&weak, UiEvent::Stop, cx))
                    .child(
                        div()
                            .id("welcome-stop-glyph")
                            .test_support()
                            .size(px(8.0))
                            .rounded(px(1.5))
                            .bg(p.danger_fg),
                    ),
            )
            .into_any_element();
    }
    let (disabled, loading) = wb.send_button_state();
    let weak = weak.clone();
    div()
        .id("welcome-send")
        .test_support()
        .h(px(26.0))
        .w(px(26.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(
            my_gpui_kit::MyIconButton::new(
                "welcome-send-button",
                if loading { "Loading" } else { "Promotion" },
            )
            .accessibility_label("发送")
            .tooltip("发送")
            .disabled(disabled)
            .size(px(crate::ui_metrics::icon::BUTTON))
            .on_click(move |_, cx| emit(&weak, UiEvent::Send, cx)),
        )
        .into_any_element()
}

fn mode_menu(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    cx: &Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let mut menu = Dropdown::new("welcome-mode-menu", wb.mode_label())
        .placement(DropdownPlacement::TopStart)
        // 「完全」为高危档位：展示态与下拉项都标红。
        .trigger(pill(
            "welcome-mode-trigger",
            wb.mode_label(),
            wb.mode_label() == "完全",
            cx,
        ));
    for label in ["规划", "确认", "编辑", "完全"] {
        let weak = weak.clone();
        let value = label.to_string();
        menu = menu.item(
            DropdownItem::new(label)
                // 「完全」是高风险档位，danger 标红提醒。
                .danger(label == "完全")
                .on_click(move |_, cx| emit(&weak, UiEvent::SetMode(value.clone()), cx)),
        );
    }
    if let Some((slow, tip)) = wb.active_slow_mode() {
        menu = menu.item(DropdownItem::separator());
        let slow_weak = weak.clone();
        menu = menu.item(
            DropdownItem::new(format!(
                "低优先级模式（{}）",
                if slow { "已开启" } else { "已关闭" }
            ))
            .description(tip)
            .on_click(move |_, cx| emit(&slow_weak, UiEvent::SetSlowMode(!slow), cx)),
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
        .find(|option| option.eq_ignore_ascii_case(&wb.thinking))
        .cloned()
        .unwrap_or_else(|| "medium".into())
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
            false,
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
    let Some(search) = wb.model_search.as_ref() else {
        return div().into_any_element();
    };
    let search = search.clone();
    let query = wb.model_query.trim().to_string();
    let selected = wb.selected_model.clone();
    let active = wb.model_picker_active.clone();
    let weak = weak.clone();
    let open_weak = weak.clone();
    // 搜索态只有单列；非搜索态默认左栏，悬停供应商后向右展开模型。
    let width = if !query.is_empty() {
        px(360.0)
    } else if active.is_some() {
        px(500.0)
    } else {
        px(270.0)
    };
    Dropdown::new("welcome-model-menu", "模型")
        .width(width)
        .placement(DropdownPlacement::TopEnd)
        .trigger(pill(
            "welcome-model-trigger",
            if wb.selected_model.is_empty() {
                "选择模型"
            } else {
                &wb.selected_model
            },
            false,
            cx,
        ))
        .body(move |window, cx, close, menu_focus| {
            let Some(entity) = weak.upgrade() else {
                return div().into_any_element();
            };
            let data = crate::model_picker::ModelMenuData::from_workbench(entity.read(cx));
            crate::model_picker::render_model_menu(
                window,
                cx,
                &data,
                &search,
                &query,
                &selected,
                active.as_deref(),
                crate::model_picker::MODEL_MENU_ID,
                menu_focus,
                crate::model_picker::ModelMenuHooks::for_workbench(&weak),
                close,
            )
        })
        .on_open_change(move |open, _window, cx| {
            if open {
                return;
            }
            if let Some(entity) = open_weak.upgrade() {
                entity.update(cx, |wb, cx| {
                    if wb.model_picker_active.take().is_some() {
                        cx.notify();
                    }
                });
            }
        })
        .into_any_element()
}

pub fn render_session_composer(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
    window: &mut my_gpui_kit::Window,
    cx: &mut Context<Workbench>,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::config(cx).theme.palette;
    let Some(input) = wb.composer.as_ref() else {
        return div().into_any_element();
    };
    let root = div()
        .id("session-composer")
        .test_support()
        .flex_shrink_0()
        .pb_2()
        .flex()
        .flex_col();
    let card = with_completion_keys(
        div()
            .w_full()
            .px_4()
            .py_2()
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.glass_bg_strong)
            // 提示词行下面一条分隔线；输入区紧贴这条线（不再留空隙）。
            // 这里不用 gap：输入区要“顶着”横线，多一档间距就会重新出现空白。
            .child(
                div()
                    .id("session-quick-prompts")
                    .pb_2()
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .child(quick_prompts(wb, weak, cx)),
            )
            .when(
                !matches!(wb.completion, WelcomeCompletion::None),
                |this| this.child(div().mt_2().child(completion(wb, weak, cx))),
            )
            .when(!wb.attachments.is_empty() || !wb.images.is_empty(), |this| {
                this.child(div().mt_2().child(extras(wb, weak, cx)))
            })
            .child(
                div()
                    .id("session-input")
                    .test_support()
                    .min_h(px(96.0))
                    .flex_1()
                    .min_w_0()
                    .max_h(px(224.0))
                    .overflow_hidden()
                    .child(composer_textarea(input, "消息输入", wb.composer_disabled(), weak)),
            )
            .when_some(dictation_preview(weak, cx), |this, preview| {
                this.child(div().mt_2().child(preview))
            })
            .child(
                div()
                    .id("session-toolbar")
                    .test_support()
                    .pt_2()
                    .mt_2()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .child(toolbar(wb, weak, window, cx)),
            ),
        weak,
    );
    root.child(attachment_drop_card(card, "session-drop-overlay", weak, cx))
        .into_any_element()
}

fn more_menu(
    wb: &Workbench,
    weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
) -> my_gpui_kit::AnyElement {
    let mut menu = Dropdown::new("welcome-more-menu", "更多")
        .width(px(220.0))
        // 展开「模式」子菜单后约 12 行，放宽默认高度上限以免被裁剪。
        .max_height(px(560.0))
        .placement(DropdownPlacement::TopEnd)
        .trigger(
            my_gpui_kit::MyIconButton::new("welcome-more-trigger", "Ellipsis")
                .accessibility_label("更多输入选项")
                .tooltip("更多输入选项")
                .size(px(crate::ui_metrics::icon::BUTTON))
                .into_any_element(),
        );
    let weak = weak.clone();
    let budget_weak = weak.clone();
    menu = menu.item(
        DropdownItem::new("Token 预算")
            .description(crate::goal_dialog::format_token_budget(wb.goal_token_budget))
            .on_click(move |_, cx| emit(&budget_weak, UiEvent::EditGoal, cx)),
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
    // 窄屏下模式菜单收进「更多」，保证窄窗口仍可切换。
    let mode_children: Vec<DropdownItem> = ["规划", "确认", "编辑", "完全"]
        .into_iter()
        .map(|label| {
            let weak = weak.clone();
            DropdownItem::new(label)
                .danger(label == "完全")
                .on_click(move |_, cx| {
                    emit(&weak, UiEvent::SetMode(label.to_string()), cx)
                })
        })
        .chain(wb.active_slow_mode().map(|(slow, tip)| {
            let weak = weak.clone();
            DropdownItem::new(format!(
                "低优先级模式（{}）",
                if slow { "已开启" } else { "已关闭" }
            ))
            .description(tip)
            .on_click(move |_, cx| emit(&weak, UiEvent::SetSlowMode(!slow), cx))
        }))
        .collect();
    menu = menu.item(DropdownItem::new("模式").submenu(mode_children));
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
        open_with_width(cx, 760.0)
    }

    fn open_model_test(cx: &mut TestAppContext) -> (Entity<Workbench>, AnyWindowHandle) {
        open_with_width(cx, 1400.0)
    }

    fn open_with_width(cx: &mut TestAppContext, width: f32) -> (Entity<Workbench>, AnyWindowHandle) {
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
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: dirs.data_dir().to_path_buf(),
            log_dir: dirs.log_dir().to_path_buf(),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        };
        cx.update(|cx| my_gpui_kit::init(cx));
        let cell = Rc::new(std::cell::RefCell::new(None));
        let build = cell.clone();
        let window = cx.open_window(size(px(width), px(800.0)), |window, cx| {
            let entity = cx.new(|_| Workbench::new(dirs, status));
            *build.borrow_mut() = Some(entity.clone());
            my_gpui_kit::component::Root::new(entity, window, cx)
        });
        let entity = cell.borrow().clone().unwrap();
        (entity, window.into())
    }

    /// 等弹出菜单的入场展开动画结束；动画中内容被裁剪不可点击。
    fn settle_menu(cx: &mut TestAppContext, window: AnyWindowHandle) {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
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
            assert!(window.try_find("welcome-lean").is_some());
            assert!(window.try_find("welcome-branch-trigger").is_some());
            for id in [
                "welcome-mic",
                "welcome-attach",
                "welcome-mode-menu-trigger",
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
    fn stop_button_glyph_stays_centered_at_fractional_scale() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.active_id = Some("s".into());
            wb.running.insert("s".into(), true);
            assert!(wb.active_busy());
        });
        cx.run_until_parked();
        for scale in [1.25f32, 1.5, 1.75, 2.0] {
            cx.simulate_window_scale_factor_change(window, scale);
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let button = window.find("welcome-stop-button").bounds();
                let glyph = window.find("welcome-stop-glyph").bounds();
                assert_eq!(button.size, size(px(24.0), px(24.0)));
                assert_eq!(glyph.size, size(px(8.0), px(8.0)));
                let (left, right) = (glyph.left() - button.left(), button.right() - glyph.right());
                let (top, bottom) = (glyph.top() - button.top(), button.bottom() - glyph.bottom());
                assert!(
                    (left - right).abs() < px(0.01) && (top - bottom).abs() < px(0.01),
                    "scale={scale} button={button:?} glyph={glyph:?}"
                );
            })
            .unwrap();
        }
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
            let root = wb.dirs.data_dir().join("ompdesktop");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                root.join("ompdesktop-personas.json"),
                r#"{"personas":[{"id":"reviewer","name":"代码审查员","body":"审查代码","enabled":true}],"activeId":"","personaBySession":{}}"#,
            )
            .unwrap();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-mode-menu-trigger", cx);
            assert!(window.try_find("welcome-mode-menu-menu").is_some());
            assert!(window.try_find("welcome-mode-menu-item-0").is_some());
            window.click("welcome-model-menu-trigger", cx);
            assert!(window.try_find("welcome-mode-menu-menu").is_none());
            assert!(window.try_find("welcome-model-menu-menu").is_some());
            assert!(window
                .try_find("welcome-model-menu-provider-常用")
                .is_some());
            // 宽屏下「更多」收进次要簇，只有窄屏才出现。
            assert!(window.try_find("welcome-more-trigger").is_none());
        })
        .unwrap();
        // 阈值 420：500 仍属宽屏，模式留在工具栏，不出现「更多」。
        entity.update(&mut cx, |wb, _| wb.main_width = 500.0);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-mode-menu-trigger").is_some());
            assert!(window.try_find("welcome-more-trigger").is_none());
        })
        .unwrap();
        entity.update(&mut cx, |wb, _| wb.main_width = 400.0);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-mode-menu-trigger").is_none());
            window.click("welcome-more-trigger", cx);
        })
        .unwrap();
        settle_menu(&mut cx, window);
        cx.update_window(window, |_, window, cx| {
            assert!(window.try_find("welcome-model-menu-menu").is_none());
            assert!(window.try_find("welcome-more-menu-menu").is_some());
            for id in [
                "welcome-more-menu-item-0",
                "welcome-more-menu-item-2",
                "welcome-more-menu-item-3",
                "welcome-more-menu-item-4",
                "welcome-more-menu-item-5",
            ] {
                assert!(window.try_find(id).is_some(), "missing {id}");
            }
            // 展开「模式」子菜单：4 个模式，快速模式已隐藏。
            window.click("welcome-more-menu-item-5", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for id in [
                "welcome-more-menu-item-5-0",
                "welcome-more-menu-item-5-1",
                "welcome-more-menu-item-5-2",
                "welcome-more-menu-item-5-3",
            ] {
                assert!(window.try_find(id).is_some(), "missing {id}");
            }
            assert!(
                window.try_find("welcome-more-menu-item-5-4").is_none(),
                "快速模式应已隐藏"
            );
        })
        .unwrap();
    }

    #[test]
    fn model_menu_prioritizes_frequent_and_auto_selects_single_provider() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open_model_test(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.models = vec![
                ("Pair A".into(), "pair/a".into()),
                ("Pair B".into(), "pair/b".into()),
                ("Solo".into(), "solo/only".into()),
            ];
            wb.model_choice_stats.insert("pair/a".into(), (1, 20));
            wb.model_choice_stats.insert("pair/b".into(), (5, 30));
            wb.model_choice_stats.insert("solo/only".into(), (2, 10));
            wb.selected_model = "pair/a".into();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-model-menu-trigger", cx);
        })
        .unwrap();
        settle_menu(&mut cx, window);
        cx.update_window(window, |_, window, cx| {
            for id in [
                "welcome-model-menu-frequent-0",
                "welcome-model-menu-frequent-1",
                "welcome-model-menu-frequent-2",
                "welcome-model-menu-provider-pair",
                "welcome-model-menu-provider-solo",
                "welcome-model-menu-manage",
            ] {
                assert!(window.try_find(id).is_some(), "缺失模型菜单项 {id}");
            }
            assert!(
                window.try_find("welcome-model-menu-model-pair-0").is_none(),
                "默认只显示供应商，不应展开模型栏"
            );
            let menu = window.find("welcome-model-menu-menu").bounds();
            let trigger = window.find("welcome-model-menu-trigger").bounds();
            assert!(
                (menu.right() - trigger.right()).abs() <= px(8.0),
                "菜单右边缘应与按钮对齐: menu={menu:?} trigger={trigger:?}"
            );
            let collapsed_left = menu.left();
            // 悬停供应商后右侧模型栏才展开。
            window.hover("welcome-model-menu-provider-pair", cx);
            window.render_frame(cx);
            assert!(window.try_find("welcome-model-menu-model-pair-0").is_some());
            assert!(window.try_find("welcome-model-menu-model-pair-1").is_some());
            let expanded = window.find("welcome-model-menu-menu").bounds();
            assert_eq!(expanded.right(), menu.right(), "展开时右边缘不得移动");
            assert!(expanded.left() < collapsed_left, "模型栏应向左展开");
            // 常用模型 / 供应商 / 模型 / 管理入口统一行高。
            let heights: Vec<_> = [
                "welcome-model-menu-frequent-0",
                "welcome-model-menu-provider-pair",
                "welcome-model-menu-provider-solo",
                "welcome-model-menu-model-pair-0",
                "welcome-model-menu-manage",
            ]
            .map(|id| window.find(id).bounds().size.height)
            .to_vec();
            assert!(
                heights.windows(2).all(|pair| pair[0] == pair[1]),
                "模型菜单行高必须统一: {heights:?}"
            );
            // 单模型供应商点击直接选中并收起菜单。
            window.click("welcome-model-menu-provider-solo", cx);
            assert!(window.try_find("welcome-model-menu-menu").is_none());
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-model-menu-trigger", cx);
        })
        .unwrap();
        settle_menu(&mut cx, window);
        cx.update_window(window, |_, window, cx| {
            // 点击供应商切换右侧模型面板，不关闭菜单。
            window.click("welcome-model-menu-provider-pair", cx);
            window.render_frame(cx);
            assert!(window.try_find("welcome-model-menu-menu").is_some());
            assert!(window.try_find("welcome-model-menu-model-pair-1").is_some());
            window.click("welcome-model-menu-model-pair-1", cx);
            assert!(window.try_find("welcome-model-menu-menu").is_none());
        })
        .unwrap();
        // 搜索态：跨供应商平铺，匹配不到时给出空结果提示。
        entity.update(&mut cx, |wb, _| wb.model_query = "solo".into());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-model-menu-trigger", cx);
            assert!(window.try_find("welcome-model-menu-search-0").is_some());
            assert!(window.try_find("welcome-model-menu-search-1").is_none());
            assert!(window
                .try_find("welcome-model-menu-provider-pair")
                .is_none());
        })
        .unwrap();
        entity.update(&mut cx, |wb, _| wb.model_query = "no-such-model".into());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-model-menu-search-0").is_none());
            assert!(window.try_find("welcome-model-menu-empty").is_some());
            assert!(window.try_find("welcome-model-menu-manage").is_some());
        })
        .unwrap();
    }

    #[test]
    fn model_menu_keyboard_navigation_selects_and_closes() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open_model_test(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.models = vec![
                ("Pair A".into(), "pair/a".into()),
                ("Pair B".into(), "pair/b".into()),
            ];
            wb.selected_model = "pair/a".into();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-model-menu-trigger", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-model-menu-menu").is_some());
            window.press("down", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("welcome-model-menu-menu").is_none());
        })
        .unwrap();
        // 搜索态：Enter 直接确认首个匹配项。
        entity.update(&mut cx, |wb, _| wb.model_query = "Pair B".into());
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-model-menu-trigger", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-model-menu-search-0").is_some());
            window.press("enter", cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, _| {
            assert!(window.try_find("welcome-model-menu-menu").is_none());
        })
        .unwrap();
    }

    #[test]
    fn model_menu_search_input_arrows_select_rows() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open_model_test(&mut cx);
        let (selected_tx, selected_rx) = std::sync::mpsc::channel();
        let _sub = cx.update(|cx| {
            cx.subscribe(&entity, move |_, event: &UiEvent, _| {
                if let UiEvent::SetModel(value) = event {
                    let _ = selected_tx.send(value.clone());
                }
            })
        });
        entity.update(&mut cx, |wb, _| {
            wb.models = vec![
                ("Pair A".into(), "pair/a".into()),
                ("Pair B".into(), "pair/b".into()),
            ];
            wb.selected_model = "pair/a".into();
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-model-menu-trigger", cx);
        })
        .unwrap();
        settle_menu(&mut cx, window);
        cx.update_window(window, |_, window, cx| {
            window.activate_window();
            window.render_frame(cx);
            window.click("welcome-model-menu-search", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.simulate_input(window, "Pair");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-model-menu-search-0").is_some());
            assert!(window.try_find("welcome-model-menu-search-1").is_some());
            // 搜索框聚焦时方向键应移动到结果行，而不是被输入框吃掉。
            window.press("down", cx);
            window.press("down", cx);
            window.press("enter", cx);
        })
        .unwrap();
        assert_eq!(
            selected_rx.try_recv().ok().as_deref(),
            Some("pair/b"),
            "搜索框聚焦时 down/down/enter 应选中第二项"
        );
    }

    #[test]
    fn model_menu_height_is_fixed_across_providers() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open_model_test(&mut cx);
        entity.update(&mut cx, |wb, _| {
            let mut models: Vec<(String, String)> = (0..40)
                .map(|i| (format!("mag-{i}"), format!("magpie/m{i}")))
                .collect();
            models.push(("One".into(), "solo/one".into()));
            wb.models = models;
            wb.selected_model = "solo/one".into();
            wb.model_picker_active = None;
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-model-menu-trigger", cx);
        })
        .unwrap();
        settle_menu(&mut cx, window);
        cx.update_window(window, |_, window, cx| {
            let before = window.find("welcome-model-menu-menu").bounds().size.height;
            assert!(
                window
                    .try_find("welcome-model-menu-model-magpie-0")
                    .is_none(),
                "即使当前模型属于该供应商，也不应默认展开"
            );
            window.hover("welcome-model-menu-provider-magpie", cx);
            window.render_frame(cx);
            assert!(window
                .try_find("welcome-model-menu-model-magpie-0")
                .is_some());
            let after = window.find("welcome-model-menu-menu").bounds().size.height;
            assert_eq!(
                before, after,
                "切换供应商不得改变菜单高度，否则顶部锚定会抖动/闪烁"
            );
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
                WelcomeActionKind::Schedules,
            ]
        );
        assert_eq!(
            welcome_actions(true).to_vec(),
            vec![
                WelcomeActionKind::Agents,
                WelcomeActionKind::Usage,
                WelcomeActionKind::History,
                WelcomeActionKind::Schedules,
            ]
        );
        let labels: Vec<_> = welcome_actions(false).iter().map(|a| a.label()).collect();
        assert_eq!(
            labels,
            vec!["终端", "Agent 管理", "用量统计", "历史任务", "任务"]
        );
        let icons: Vec<_> = welcome_actions(false).iter().map(|a| a.icon()).collect();
        assert_eq!(
            icons,
            vec!["Terminal", "Robot", "DataLine", "Search", "Clock"]
        );
        assert!(matches!(
            WelcomeActionKind::Terminal.event(),
            Some(UiEvent::ToggleTerminalDock)
        ));
        assert!(matches!(
            WelcomeActionKind::Agents.event(),
            Some(UiEvent::OpenAgents)
        ));
        assert!(matches!(
            WelcomeActionKind::Usage.event(),
            Some(UiEvent::OpenUsage)
        ));
        assert!(matches!(
            WelcomeActionKind::History.event(),
            Some(UiEvent::OpenCommandPalette)
        ));
        assert!(WelcomeActionKind::Schedules.event().is_none());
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

    #[test]
    fn bmp_clipboard_image_is_converted_to_png() {
        use base64::Engine as _;
        use image::ImageEncoder as _;
        let mut bmp = Vec::new();
        image::codecs::bmp::BmpEncoder::new(&mut bmp)
            .write_image(&[255, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let image = Image::from_bytes(ImageFormat::Bmp, bmp);
        let (name, data) = pasted_image_entry(&image, 2);
        assert_eq!(name, "粘贴图片-2.png");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap();
        assert_eq!(&bytes[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    }

    /// 测试辅助：ElementId 借用期只在本次调用内，无法直接传临时字符串。
    fn welcome_action_present(window: &mut my_gpui_kit::Window, key: &str) -> bool {
        match key {
            "terminal" => window.try_find("welcome-action-terminal").is_some(),
            "agents" => window.try_find("welcome-action-agents").is_some(),
            "usage" => window.try_find("welcome-action-usage").is_some(),
            "history" => window.try_find("welcome-action-history").is_some(),
            "schedules" => window.try_find("welcome-action-schedules").is_some(),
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
    fn composer_grows_with_soft_wrap_and_scrolls_after_max_rows() {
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

        let metrics = |cx: &mut TestAppContext| -> (String, my_gpui_kit::Pixels, my_gpui_kit::Pixels, my_gpui_kit::Pixels) {
            entity.read_with(cx, |wb, cx| {
                let input = wb.composer.as_ref().expect("composer").read(cx);
                (
                    input.value().to_string(),
                    input.text_bounds().expect("composer laid out").size.height,
                    input.scroll_offset().y,
                    input.line_height().unwrap_or(px(0.)),
                )
            })
        };

        // 无换行符，靠软换行达到 3 行以上：高度应随显示行增长，首行不被滚动裁掉。
        // 长文本用 set_value 写入（等价于粘贴），避免逐字符模拟耗时。
        let soft_wrap = "1".repeat(210);
        let composer = entity.read_with(&cx, |wb, _| wb.composer.clone().unwrap());
        cx.update_window(window, |_, window, cx| {
            composer.update(cx, |input, cx| input.set_value(soft_wrap.clone(), window, cx));
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (value, height, scroll_y, line_height) = metrics(&mut cx);
        assert_eq!(value, soft_wrap);
        assert!(line_height > px(0.));
        assert_eq!(
            scroll_y,
            px(0.),
            "未超过最大行数时不应滚动裁掉首行，height={height:?}, line_height={line_height:?}"
        );
        assert!(
            height >= line_height * 3.0,
            "软换行到 3 行以上时输入框应自动增高，height={height:?}, line_height={line_height:?}"
        );

        // 继续输入到超过 9 行：仍能写入，高度封顶，内部滚动跟随光标。
        let long = format!("{soft_wrap}{}", "2".repeat(900));
        cx.update_window(window, |_, window, cx| {
            composer.update(cx, |input, cx| {
                input.set_value(long.clone(), window, cx);
                input.set_selected_range(long.len()..long.len(), cx);
            });
            window.render_frame(cx);
            window.render_frame(cx);
            window.input("end", cx);
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (value, height, scrolled, _) = metrics(&mut cx);
        assert_eq!(
            value,
            format!("{long}end"),
            "超过最大行数后仍能继续输入"
        );
        assert!(
            height <= px(224.0),
            "输入区高度不应超过容器上限，height={height:?}"
        );
        assert!(
            scrolled < px(0.),
            "超过最大行数后应由组件内部滚动跟随光标，scroll_y={scrolled:?}"
        );

        // 滚轮向上应能回看被滚出视口的上方内容。
        cx.update_window(window, |_, window, cx| {
            window.scroll(
                "welcome-input",
                my_gpui_kit::ScrollDelta::Pixels(my_gpui_kit::point(px(0.0), px(240.0))),
                cx,
            );
        })
        .unwrap();
        for _ in 0..10 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
        let (_, _, scrolled_up, _) = metrics(&mut cx);
        assert!(
            scrolled_up > scrolled,
            "滚轮向上应能查看上方内容，before={scrolled:?}, after={scrolled_up:?}"
        );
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

    #[test]
    fn slash_completion_keyboard_moves_selection_and_accepts() {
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
            window.input("/", cx);
        })
        .unwrap();
        let (len, index, value) = entity.read_with(&cx, |wb, cx| {
            (
                wb.completion.len(),
                wb.completion.index(),
                wb.composer
                    .as_ref()
                    .map(|input| input.read(cx).value().to_string()),
            )
        });
        assert!(len > 1, "输入 / 应展示多个命令，实际 {len}，value={value:?}");
        assert_eq!(index, 0);
        cx.update_window(window, |_, window, cx| window.press("down", cx))
            .unwrap();
        assert_eq!(
            entity.read_with(&cx, |wb, _| wb.completion.index()),
            1,
            "下方向键应移动补全选中项"
        );
        cx.update_window(window, |_, window, cx| window.press("up", cx))
            .unwrap();
        assert_eq!(
            entity.read_with(&cx, |wb, _| wb.completion.index()),
            0,
            "上方向键应回到第一项"
        );
        let expected = entity.read_with(&cx, |wb, _| {
            wb.completion.values().get(1).cloned().unwrap_or_default()
        });
        cx.update_window(window, |_, window, cx| {
            window.press("down", cx);
            window.press("enter", cx);
        })
        .unwrap();
        let (value, open) = entity.read_with(&cx, |wb, cx| {
            (
                wb.composer
                    .as_ref()
                    .map(|input| input.read(cx).value().to_string()),
                !wb.completion.is_none(),
            )
        });
        assert!(!open, "Enter 接受后应关闭补全菜单");
        assert!(
            value.unwrap_or_default().starts_with(&expected),
            "输入框应替换为选中的命令"
        );
    }

    #[test]
    fn temp_prompts_render_add_and_remove_in_welcome() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.temp_prompts.add(None, "简短", "请一句话回答");
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-temp-prompt-0").is_some());
            assert!(window.try_find("welcome-temp-prompt-0-remove").is_some());
            // 打开新增对话框。
            window.click("welcome-temp-prompt-add-button", cx);
            window.render_frame(cx);
            assert!(window.try_find("welcome-temp-prompt-dialog").is_some());
        })
        .unwrap();
        let entity_id = entity.entity_id().as_u64();
        cx.update_window(window, |_, window, cx| {
            let (label, prompt) = cx
                .try_global::<TempPromptEditors>()
                .map(|globals| {
                    let editors = globals.editors.borrow();
                    let editor = editors.get(&entity_id).expect("编辑框应存在");
                    (editor.label.clone(), editor.prompt.clone())
                })
                .expect("编辑框全局状态应存在");
            label.update(cx, |input, cx| input.set_value("要点", window, cx));
            prompt.update(cx, |input, cx| input.set_value("分三点回答", window, cx));
            window.click("dialog-confirm-welcome-temp-prompt-dialog", cx);
        })
        .unwrap();
        cx.run_until_parked();
        entity.update(&mut cx, |wb, _| {
            let items = wb.temp_prompts.list(None);
            assert_eq!(items.len(), 2);
            assert_eq!(items[1].label, "要点");
            assert_eq!(items[1].prompt, "分三点回答");
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-temp-prompt-dialog").is_none());
            window.click("welcome-temp-prompt-0-remove", cx);
        })
        .unwrap();
        cx.run_until_parked();
        entity.update(&mut cx, |wb, _| {
            let items = wb.temp_prompts.list(None);
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].label, "要点");
        });
    }

    #[test]
    fn removing_image_adjusts_or_closes_preview_index() {
        let mut cx = TestAppContext::single();
        let (entity, _window) = open(&mut cx);
        let key = entity.entity_id().as_u64();
        cx.update(|cx| {
            cx.default_global::<ImagePreviewState>()
                .open
                .replace(Some((key, 2)));
        });
        cx.update(|cx| adjust_image_preview_after_remove(cx, &entity, 0));
        assert_eq!(
            cx.update(|cx| *cx.default_global::<ImagePreviewState>().open.borrow()),
            Some((key, 1))
        );
        cx.update(|cx| adjust_image_preview_after_remove(cx, &entity, 1));
        assert_eq!(
            cx.update(|cx| *cx.default_global::<ImagePreviewState>().open.borrow()),
            None
        );
    }

    #[test]
    fn image_attachments_render_thumbnail_and_open_preview() {
        // 1x1 透明 PNG，确保缩略图与大图都能真实解码。
        let data = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==".to_string();
        assert!(decode_attachment_image("a.png", &data).is_some());
        assert!(
            decode_attachment_image("a.png", &format!("data:image/png;base64,{data}")).is_some()
        );
        assert!(decode_attachment_image("a.png", "不是base64").is_none());
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.images = vec![("a.png".into(), data.clone())];
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-image-thumb-0").is_some());
            window.click("welcome-image-thumb-0", cx);
            window.render_frame(cx);
            assert!(window.try_find("welcome-image-preview").is_some());
            window.click("dialog-close-welcome-image-preview", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-image-preview").is_none());
        })
        .unwrap();
    }

    #[test]
    fn remote_project_hides_branch_controls_and_shows_history_entry() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.active_cwd = Some(format!(
                "{}demo-host:/repo",
                omp_core::sidebar_state::REMOTE_PROJECT_PREFIX
            ));
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-remote-history").is_some());
            assert!(window.try_find("welcome-branch-trigger").is_none());
            assert!(window.try_find("welcome-lean").is_none());
        })
        .unwrap();
    }

    #[test]
    fn selecting_non_current_branch_enables_worktree_for_new_session() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.active_cwd = Some(std::env::temp_dir().to_string_lossy().into_owned());
            wb.git = crate::project_ops::GitInspection {
                is_repo: true,
                branches: vec![
                    crate::project_ops::GitBranch {
                        name: "main".into(),
                        current: true,
                    },
                    crate::project_ops::GitBranch {
                        name: "feat/x".into(),
                        current: false,
                    },
                ],
                ..Default::default()
            };
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("welcome-branch-trigger", cx);
        })
        .unwrap();
        settle_menu(&mut cx, window);
        cx.update_window(window, |_, window, cx| {
            window.click("welcome-branch-item-3", cx);
        })
        .unwrap();
        cx.run_until_parked();
        entity.update(&mut cx, |wb, _| {
            assert_eq!(wb.selected_branch.as_deref(), Some("feat/x"));
            assert_eq!(
                wb.selected_branch_mode,
                crate::project_ops::WorktreeMode::Existing,
                "选中非当前分支应按 worktree 模式开会话"
            );
        });
    }

    #[test]
    fn welcome_task_entry_shows_idle_badges_and_idle_button() {
        let mut cx = TestAppContext::single();
        let (entity, window) = open(&mut cx);
        entity.update(&mut cx, |wb, _| {
            wb.idle_badges = (3, 2);
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("welcome-action-schedules").is_some());
            assert!(window.try_find("welcome-idle-button").is_some());
        })
        .unwrap();
    }

    #[test]
    fn highlighted_label_survives_case_mapping_length_change() {
        let hit = my_gpui_kit::hsla(0.0, 0.0, 1.0, 1.0);
        let base = my_gpui_kit::hsla(0.0, 0.0, 0.5, 1.0);
        // ranges 来自小写串 "i̇stanbul"（İ 小写后 3 字节）；原串 "İstanbul" 的 İ 只有 2 字节，
        // 直接按区间切片会落在字符中间 panic；修复后回退到字符边界
        let spans = highlighted_label("İstanbul", &[(0, 3)], hit, base);
        assert!(!spans.is_empty());
    }
}
