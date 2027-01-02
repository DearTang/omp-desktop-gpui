use super::*;
use super::turn_plan::*;

/// 一轮执行状态的固定高度单行：运行中显示实时活动，完成后原地变为摘要；点击展开/收起过程。
pub(super) fn fold_header_row(
    fold: &TurnFold,
    activity: &str,
    session: &str,
    view: &Entity<TranscriptView>,
    store: &TranscriptStore,
    display: ProcessDisplay,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let default_expanded = display.fold_default_expanded(fold.running);
    let _ = store.is_expanded_with_default(session, &fold.key, default_expanded);
    let duration = if fold.running {
        (now_ms() - fold.start_at).max(0)
    } else {
        fold.duration_ms
    };
    let failed = fold.failed && !fold.running;
    let icon = if fold.running {
        status_spinner(p.warning_text, cx)
    } else if failed {
        status_error(p.danger_text)
    } else {
        status_check(p.text_tertiary)
    };
    let tone = if fold.running {
        p.warning_text
    } else if failed {
        p.danger_text
    } else {
        p.text_secondary
    };
    let mut text = if fold.running {
        format!("执行中 · {activity}")
    } else {
        let mut text = if failed {
            format!("异常 · 耗时 {}", format_duration_long(duration))
        } else {
            format!("已完成 · 耗时 {}", format_duration_long(duration))
        };
        if fold.thinking_count > 0 {
            text.push_str(&format!(" · 思考 {} 次", fold.thinking_count));
        }
        if fold.tool_count > 0 {
            text.push_str(&format!(" · 工具 {} 次", fold.tool_count));
        }
        if fold.background_jobs > 0 {
            text.push_str(&format!(
                " · {} 个后台任务运行中",
                fold.background_jobs
            ));
        }
        text
    };
    if fold.running {
        if fold.thinking_count > 0 {
            text.push_str(&format!(" · 思考 {} 次", fold.thinking_count));
        }
        if fold.tool_count > 0 {
            text.push_str(&format!(" · 工具 {} 次", fold.tool_count));
        }
    }
    let question_id = fold
        .key
        .strip_prefix("fold:")
        .unwrap_or(&fold.key);
    let id = SharedString::from(format!("turn-fold-{question_id}"));
    let click = (display != ProcessDisplay::Never).then(|| {
        let key = fold.key.clone();
        let session = session.to_owned();
        let view = view.clone();
        Rc::new(move |_: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                this.toggle(&session, &key, default_expanded, cx)
            });
        }) as Rc<dyn Fn(&mut Window, &mut App)>
    });
    turn_status_line(p, id, icon, text, tone, fold.tokens, click)
}

/// 独立运行状态行（尚无回复轮次时）：固定高度单行，与轮末状态行同高，显示活动 + 随机状态语。
pub(super) fn running_status_row(label: &str, warning: bool, cx: &mut App) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let (icon, tone) = if warning {
        (status_error(p.warning_text), p.warning_text)
    } else {
        (status_spinner(p.accent, cx), p.text_secondary)
    };
    turn_status_line(
        p,
        SharedString::from("transcript-running-status"),
        icon,
        label.to_owned(),
        tone,
        None,
        None,
    )
}

// ---------- 长正文折叠（对齐 Tauri MessageMarkdown：8000 字符 / 120 行阈值） ----------

pub(super) const LONG_TEXT_CHARS: usize = 8000;
pub(super) const LONG_TEXT_LINES: usize = 120;
pub(super) const COLLAPSED_PREVIEW_SEGMENTS: usize = 2;

pub(super) fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|value| *value == ch).count();
    (count >= 3).then_some((ch, count))
}

pub(super) fn strip_code_fences(text: &str) -> String {
    if !text.contains("```") && !text.contains("~~~") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<(char, usize)> = None;
    for line in text.split_inclusive('\n') {
        if let Some((ch, count)) = fence {
            if let Some((marker, marker_count)) = fence_marker(line) {
                if marker == ch && marker_count >= count {
                    fence = None;
                }
            }
            continue;
        }
        if let Some((ch, count)) = fence_marker(line) {
            fence = Some((ch, count));
            continue;
        }
        out.push_str(line);
    }
    out
}

pub(super) fn prose_is_long(prose: &str) -> bool {
    if prose.chars().count() > LONG_TEXT_CHARS {
        return true;
    }
    let lines = prose.bytes().filter(|byte| *byte == b'\n').count() + 1;
    lines > LONG_TEXT_LINES
}

pub(super) fn heading_level(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    ((rest.starts_with(' ') || rest.starts_with('\t')) && !rest.trim().is_empty())
        .then_some(hashes)
}

pub(super) fn is_structured_list_line(trimmed: &str) -> bool {
    if trimmed.matches('|').count() >= 2 {
        return true;
    }
    let mut chars = trimmed.chars();
    match chars.next() {
        Some('-' | '*' | '+') => {
            let rest = trimmed.get(1..).unwrap_or_default();
            (rest.starts_with(' ') || rest.starts_with('\t')) && !rest.trim().is_empty()
        }
        Some(ch) if ch.is_ascii_digit() => {
            let digits = trimmed.chars().take_while(|ch| ch.is_ascii_digit()).count();
            let rest = trimmed.get(digits..).unwrap_or_default();
            (rest.starts_with('.') || rest.starts_with(')'))
                && rest
                    .get(1..)
                    .is_some_and(|tail| {
                        (tail.starts_with(' ') || tail.starts_with('\t')) && !tail.trim().is_empty()
                    })
        }
        _ => false,
    }
}

pub(super) fn is_structured_doc(outside: &str) -> bool {
    let mut headings = 0usize;
    let mut has_list = false;
    for line in outside.lines() {
        if heading_level(line).is_some() {
            headings += 1;
        }
        if is_structured_list_line(line.trim_start()) {
            has_list = true;
        }
    }
    if headings == 0 {
        return false;
    }
    headings >= 2 || has_list
}

pub(super) fn markdown_segments(text: &str) -> Vec<String> {
    let mut segments: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut fence: Option<(char, usize)> = None;
    let push_current = |current: &mut String, segments: &mut Vec<String>| {
        let trimmed = current.trim();
        if !trimmed.is_empty() {
            segments.push(trimmed.to_owned());
        }
        current.clear();
    };
    for line in text.split_inclusive('\n') {
        if let Some((ch, count)) = fence {
            current.push_str(line);
            if let Some((marker, marker_count)) = fence_marker(line) {
                if marker == ch && marker_count >= count {
                    fence = None;
                }
            }
            continue;
        }
        if let Some((ch, count)) = fence_marker(line) {
            push_current(&mut current, &mut segments);
            current.push_str(line);
            fence = Some((ch, count));
            continue;
        }
        if heading_level(line).is_some() {
            push_current(&mut current, &mut segments);
            segments.push(line.trim().to_owned());
            continue;
        }
        if line.trim().is_empty() {
            push_current(&mut current, &mut segments);
        } else {
            current.push_str(line);
        }
    }
    push_current(&mut current, &mut segments);
    if segments.is_empty() && !text.trim().is_empty() {
        segments.push(text.trim().to_owned());
    }
    segments
}

pub(super) fn markdown_preview(text: &str) -> String {
    let segments = markdown_segments(text);
    segments
        .into_iter()
        .take(COLLAPSED_PREVIEW_SEGMENTS)
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(super) fn image_strip(
    images: &[String],
    id_prefix: &str,
    cache: &ImageCache,
    view: &Entity<TranscriptView>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let blobs_dir = omp_blobs_dir();
    div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(images.iter().enumerate().map(|(index, uri)| {
            let key = format!("{id_prefix}-{index}");
            thumbnail(uri, &key, cache, blobs_dir.as_deref(), view, cx)
        }))
        .into_any_element()
}

/// omp 会话把用户图片落在 `~/.omp/agent/blobs/<sha256>`，转录里存的是 blob: 引用。
/// 不读 TranscriptView 实体：lightbox_overlay 在 render 的 update 租约内同步调用，自读会 panic。
pub(super) fn omp_blobs_dir() -> Option<PathBuf> {
    omp_core::host::try_host()
        .and_then(|host| host.dirs().omp_dir().ok())
        .map(|dir| dir.join("blobs"))
}

pub(super) fn thumbnail(
    uri: &str,
    key: &str,
    cache: &ImageCache,
    blobs_dir: Option<&Path>,
    view: &Entity<TranscriptView>,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let content: my_gpui_kit::AnyElement = match cached_image(cache, uri, blobs_dir) {
        Some(image) => my_gpui_kit::img(image)
            .object_fit(ObjectFit::Contain)
            .max_w(px(240.0))
            .max_h(px(150.0))
            .into_any_element(),
        None if uri.starts_with("http") => my_gpui_kit::img(SharedString::from(uri.to_string()))
            .object_fit(ObjectFit::Contain)
            .max_w(px(240.0))
            .max_h(px(150.0))
            .into_any_element(),
        None => div()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(p.text_tertiary)
            .child("[图片无法加载]")
            .into_any_element(),
    };
    div()
        .id(SharedString::from(format!("thumb-{key}")))
        .rounded(px(6.0))
        .border_1()
        .border_color(p.border_subtle)
        .overflow_hidden()
        .cursor_pointer()
        .child(content)
        .on_click({
            let uri = uri.to_owned();
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.open_image(&uri, cx));
            }
        })
        .into_any_element()
}

/// 灯箱挂在 workbench 根节点的 overlays 上（全窗口覆盖）。状态由调用方先拍快照，
/// 渲染租约内不得再读 TranscriptView（否则 entity_map 双重租约 panic）。
pub(crate) fn render_image_lightbox(
    view: &Entity<TranscriptView>,
    overlays: &mut Vec<my_gpui_kit::AnyElement>,
    window: &Window,
    cx: &mut App,
) {
    let (snapshot, cache) = {
        let state = view.read(cx);
        (state.lightbox_snapshot(), state.image_cache.clone())
    };
    let Some((uri, scale, offset)) = snapshot else {
        return;
    };
    let viewport = window.viewport_size();
    // 基准盒（scale=1 时整张图完整可见）：扣掉右上关闭按钮与底部工具条的位置。
    let base = (
        (viewport.width.as_f32() - 96.0).max(200.0),
        (viewport.height.as_f32() - 150.0).max(150.0),
    );
    overlays.push(lightbox_overlay(
        &uri,
        scale,
        offset,
        base,
        view.clone(),
        &cache,
        cx,
    ));
}

pub(super) fn lightbox_overlay(
    uri: &str,
    scale: f32,
    offset: (f32, f32),
    base: (f32, f32),
    view: Entity<TranscriptView>,
    cache: &ImageCache,
    cx: &mut App,
) -> my_gpui_kit::AnyElement {
    let p = my_gpui_kit::palette(cx);
    let blobs_dir = omp_blobs_dir();
    // 显式盒尺寸 + ObjectFit::Contain：无需图片固有尺寸即可适配视口并等比缩放。
    let box_w = (base.0 * scale).max(1.0);
    let box_h = (base.1 * scale).max(1.0);
    let image: my_gpui_kit::AnyElement = match cached_image(cache, uri, blobs_dir.as_deref()) {
        Some(image) => my_gpui_kit::img(image)
            .object_fit(ObjectFit::Contain)
            .w(px(box_w))
            .h(px(box_h))
            .into_any_element(),
        None if uri.starts_with("http") => my_gpui_kit::img(SharedString::from(uri.to_string()))
            .object_fit(ObjectFit::Contain)
            .w(px(box_w))
            .h(px(box_h))
            .into_any_element(),
        None => div()
            .text_sm()
            .text_color(p.text_primary)
            .child("图片无法加载")
            .into_any_element(),
    };
    let zoom_button = |id: &'static str, icon: &'static str, label: &'static str, factor: f32| {
        let view = view.clone();
        my_gpui_kit::MyIconButton::new(id, icon)
            .size(px(crate::ui_metrics::icon::HERO))
            .accessibility_label(label)
            .tooltip(label)
            .on_click(move |_, cx| {
                view.update(cx, |this, cx| this.zoom_lightbox(factor, cx));
            })
    };
    div()
        .id("transcript-image-lightbox")
        .test_support()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .bg(my_gpui_kit::rgba(0x000000b8))
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.close_lightbox(cx));
            }
        })
        .on_scroll({
            let view = view.clone();
            move |event: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                view.update(cx, |this, cx| this.zoom_lightbox_by_scroll(&event.delta, cx));
            }
        })
        .on_mouse_move({
            let view = view.clone();
            move |event: &MouseMoveEvent, _, cx| {
                let x = event.position.x.as_f32();
                let y = event.position.y.as_f32();
                let pressed = event.pressed_button.is_some();
                view.update(cx, |this, cx| this.drag_lightbox(x, y, pressed, cx));
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| this.end_lightbox_drag(cx));
            }
        })
        .child(
            div()
                .id("transcript-lightbox-image")
                .relative()
                .left(px(offset.0))
                .top(px(offset.1))
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, {
                    let view = view.clone();
                    move |event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let x = event.position.x.as_f32();
                        let y = event.position.y.as_f32();
                        let click_count = event.click_count;
                        view.update(cx, |this, cx| {
                            this.begin_lightbox_drag(x, y, click_count, cx)
                        });
                    }
                })
                .child(image),
        )
        .child(
            div()
                .id("transcript-lightbox-close-wrap")
                .absolute()
                .top_2()
                .right_2()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    my_gpui_kit::MyIconButton::new("transcript-lightbox-close", "Close")
                        .size(px(crate::ui_metrics::icon::HERO))
                        .accessibility_label("关闭图片预览")
                        .tooltip("关闭图片预览")
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| this.close_lightbox(cx));
                            }
                        }),
                ),
        )
        .child(
            div()
                .absolute()
                .bottom_4()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("transcript-lightbox-toolbar")
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded(px(999.0))
                        .bg(my_gpui_kit::rgba(0x000000a0))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(zoom_button(
                            "transcript-lightbox-zoom-out",
                            "ZoomOut",
                            "缩小",
                            1.0 / LIGHTBOX_ZOOM_STEP,
                        ))
                        .child(
                            div()
                                .min_w(px(44.0))
                                .text_center()
                                .text_xs()
                                .text_color(p.text_primary)
                                .child(format!("{:.0}%", scale * 100.0)),
                        )
                        .child(zoom_button(
                            "transcript-lightbox-zoom-in",
                            "ZoomIn",
                            "放大",
                            LIGHTBOX_ZOOM_STEP,
                        ))
                        .child(
                            div()
                                .id("transcript-lightbox-fit")
                                .test_support()
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .rounded(px(999.0))
                                .text_xs()
                                .text_color(p.text_primary)
                                .hover(|style| style.bg(my_gpui_kit::rgba(0xffffff20)))
                                .child("适应窗口")
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        view.update(cx, |this, cx| this.reset_lightbox_view(cx));
                                    }
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child("滚轮缩放 · 拖拽平移 · Esc 关闭"),
                        ),
                ),
        )
        .into_any_element()
}

thread_local! {
    /// 缺失 blob 的重试记账：uri → (首次尝试时间, 次数)。短暂重试后写负缓存，避免每帧读盘。
    static BLOB_MISS: RefCell<HashMap<String, (Instant, u32)>> = RefCell::new(HashMap::new());
}

pub(super) fn cached_image(cache: &ImageCache, uri: &str, blobs_dir: Option<&Path>) -> Option<Arc<Image>> {
    if let Some(found) = cache.borrow().get(uri) {
        return found.clone();
    }
    let parsed = decode_image(uri, blobs_dir);
    // blob 文件可能晚于首帧落盘：文件还不存在时保留有限重试；文件已存在但解码失败
    // 或重试次数/时限已过，则缓存失败结果，避免渲染热路径每次重绘都同步读盘。
    let blob_missing = parsed.is_none()
        && uri.strip_prefix("blob:sha256:").is_some_and(|hash| {
            !hash.is_empty()
                && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                && blobs_dir.is_some_and(|dir| !dir.join(hash).exists())
        });
    if parsed.is_some() {
        BLOB_MISS.with(|miss| {
            miss.borrow_mut().remove(uri);
        });
        cache.borrow_mut().insert(uri.to_owned(), parsed.clone());
    } else if blob_missing {
        let give_up = BLOB_MISS.with(|miss| {
            let mut miss = miss.borrow_mut();
            if miss.len() >= 256 && !miss.contains_key(uri) {
                miss.clear();
            }
            let entry = miss.entry(uri.to_owned()).or_insert((Instant::now(), 0));
            entry.1 += 1;
            entry.1 >= 3 || entry.0.elapsed() >= std::time::Duration::from_secs(2)
        });
        if give_up {
            cache.borrow_mut().insert(uri.to_owned(), None);
        }
    } else {
        cache.borrow_mut().insert(uri.to_owned(), parsed.clone());
    }
    parsed
}

pub(super) fn decode_image(uri: &str, blobs_dir: Option<&Path>) -> Option<Arc<Image>> {
    if let Some(hash) = uri.strip_prefix("blob:sha256:") {
        // hash 只允许十六进制，防止引用越出 blobs 目录。
        if hash.is_empty() || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = std::fs::read(blobs_dir?.join(hash)).ok()?;
        let format = image_format_of_bytes(&bytes)?;
        return Some(Arc::new(Image::from_bytes(format, bytes)));
    }
    // 浏览器工具截图等本地绝对路径：只读、限制大小、按魔数识别图片。
    let local = Path::new(uri);
    if local.is_absolute() {
        let metadata = std::fs::metadata(local).ok()?;
        if !metadata.is_file() || metadata.len() > 32 * 1024 * 1024 {
            return None;
        }
        let bytes = std::fs::read(local).ok()?;
        let format = image_format_of_bytes(&bytes)?;
        return Some(Arc::new(Image::from_bytes(format, bytes)));
    }
    decode_data_image(uri)
}

pub(super) fn image_format_of_bytes(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if bytes.starts_with(b"BM") {
        Some(ImageFormat::Bmp)
    } else {
        None
    }
}

pub(super) fn decode_data_image(uri: &str) -> Option<Arc<Image>> {
    let rest = uri.strip_prefix("data:")?;
    let (header, payload) = rest.split_once(";base64,")?;
    let format = match header {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        "image/gif" => ImageFormat::Gif,
        "image/bmp" => ImageFormat::Bmp,
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.as_bytes())
        .ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 工具名去掉命名空间前缀，只留最后一段。
pub fn short_tool_name(name: &str) -> &str {
    name.rsplit(['.', '/', ':']).next().unwrap_or(name)
}

/// 工具卡摘要：路径 > 命令 > 查询 > 模式，都没有时退回参数首行。
pub fn tool_summary(name: &str, args: Option<&serde_json::Value>) -> String {
    let Some(args) = args else {
        return name.to_string();
    };
    for key in [
        "file_path",
        "notebook_path",
        "path",
        "command",
        "cmd",
        "pattern",
        "query",
        "url",
        "description",
    ] {
        if let Some(value) = args.get(key).and_then(serde_json::Value::as_str) {
            let line = value.lines().next().unwrap_or(value);
            return line.chars().take(120).collect();
        }
    }
    let text = args.to_string();
    text.chars().take(120).collect()
}

/// 从工具输出里解析改动行数：`+N -M`、`N insertions(+), M deletions(-)`。
pub fn edit_stats(output: &str) -> Option<(usize, usize)> {
    let mut added = None;
    let mut removed = None;
    for token in output.split_whitespace() {
        if let Some(rest) = token.strip_prefix('+') {
            if let Ok(value) = rest.parse::<usize>() {
                added = Some(value);
            }
        } else if let Some(rest) = token.strip_prefix('-') {
            if let Ok(value) = rest.parse::<usize>() {
                removed = Some(value);
            }
        }
    }
    if let (Some(added), Some(removed)) = (added, removed) {
        return Some((added, removed));
    }
    let insertions = output
        .split_whitespace()
        .position(|token| token.starts_with("insertion"))
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| output.split_whitespace().nth(index))
        .and_then(|token| token.parse::<usize>().ok());
    let deletions = output
        .split_whitespace()
        .position(|token| token.starts_with("deletion"))
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| output.split_whitespace().nth(index))
        .and_then(|token| token.parse::<usize>().ok());
    match (insertions, deletions) {
        (Some(added), Some(removed)) => Some((added, removed)),
        (Some(added), None) => Some((added, 0)),
        _ => None,
    }
}

