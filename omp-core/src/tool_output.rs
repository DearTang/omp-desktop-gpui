//! 超长工具输出落盘：超过 24 行或 4000 字节的输出写文件，消息流只保留一行摘要与完整路径；
//! 64 KiB 以内的 diff 保留逐行增删语义不落盘（对齐 Tauri `TranscriptRawOutput.vue`）。
//!
//! 每个会话目录最多保留 [`TOOL_OUTPUT_MAX_FILES`] 个文件，超出按修改时间淘汰最旧的。

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{json, Value};

use crate::file_storage::atomic_write;
use crate::host::AppDirs;

pub const TOOL_OUTPUT_MAX_FILES: usize = 50;
/// 长输出阈值：行数或字节数任一超过即落盘（字节阈值兜住压缩成单行的巨大 JSON）。
pub const RAW_OUTPUT_LINES: usize = 24;
pub const RAW_OUTPUT_BYTES: usize = 4000;
/// 编辑类工具超限 diff 保留逐行增删标记；只有超过此大小的 diff 才回落文件卡。
pub const DIFF_DOM_LIMIT_BYTES: usize = 64 * 1024;

fn safe_name(raw: &str) -> String {
    let mapped = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .take(80)
        .collect::<String>();
    if mapped.is_empty() {
        "output".into()
    } else {
        let upper = mapped.to_ascii_uppercase();
        if ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str()) {
            format!("_{mapped}")
        } else {
            mapped
        }
    }
}

fn output_dir(dirs: &AppDirs, session_id: &str) -> PathBuf {
    dirs.data_dir()
        .join("tool-outputs")
        .join(safe_name(session_id))
}

fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files = entries
        .flatten()
        .filter(|entry| entry.path().is_file())
        .map(|entry| {
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (modified, entry.path())
        })
        .collect::<Vec<_>>();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove = files.len().saturating_sub(keep);
    for (_, path) in files.into_iter().take(remove) {
        let _ = std::fs::remove_file(path);
    }
}

/// 行数（按换行计，末尾换行不额外算一行）。
pub fn line_count(text: &str) -> usize {
    text.lines().count()
}

/// 是否超过长输出阈值（[`RAW_OUTPUT_LINES`] 行 / [`RAW_OUTPUT_BYTES`] 字节任一）。
pub fn is_long_output(text: &str) -> bool {
    line_count(text) > RAW_OUTPUT_LINES || text.len() > RAW_OUTPUT_BYTES
}

/// 是否 diff 文本：某一行以 `@@ -a[,b] +c[,d] @@` 块头开头，且至少一行以 + / - 开头
/// （对齐 Tauri `isDiffText`：`/(^|\n)@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@/` 且 `/^[+-]/m`）。
pub fn is_diff_text(text: &str) -> bool {
    text.split('\n').any(is_hunk_header)
        && text
            .split(['\n', '\r', '\u{2028}', '\u{2029}'])
            .any(|line| line.starts_with(['+', '-']))
}

/// `@@ -1,2 +3 @@` 形态的块头（块头之后可跟段落文本）。
fn is_hunk_header(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("@@ -") else {
        return false;
    };
    let Some(rest) = skip_number(rest) else {
        return false;
    };
    let rest = skip_range_tail(rest);
    let Some(rest) = rest.strip_prefix(" +") else {
        return false;
    };
    let Some(rest) = skip_number(rest) else {
        return false;
    };
    skip_range_tail(rest).starts_with(" @@")
}

fn skip_number(rest: &str) -> Option<&str> {
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| &rest[digits..])
}

/// 跳过可选的 `,N` 范围尾巴。
fn skip_range_tail(rest: &str) -> &str {
    match rest.strip_prefix(',') {
        Some(tail) => &tail[tail.bytes().take_while(u8::is_ascii_digit).count()..],
        None => rest,
    }
}

/// 是否需要落盘：超过长输出阈值，且不是 [`DIFF_DOM_LIMIT_BYTES`] 以内的 diff。
fn should_spill(text: &str) -> bool {
    is_long_output(text) && !(text.len() <= DIFF_DOM_LIMIT_BYTES && is_diff_text(text))
}

/// 写入完整输出并返回落盘路径；失败返回中文原因。
fn write_output(
    dirs: &AppDirs,
    session_id: &str,
    call_id: &str,
    text: &str,
) -> Result<String, String> {
    let dir = output_dir(dirs, session_id);
    let path = dir.join(format!("{}-{}.txt", safe_name(call_id), text.len()));
    // 重开历史会话会再次走落盘：同 call_id、同字节数的文件已存在时直接复用，不再重写。
    if path.is_file() {
        return Ok(path.to_string_lossy().into_owned());
    }
    std::fs::create_dir_all(&dir).map_err(|error| format!("创建工具输出目录失败：{error}"))?;
    prune(&dir, TOOL_OUTPUT_MAX_FILES - 1);
    atomic_write(&path, text.as_bytes())?;
    Ok(path.to_string_lossy().into_owned())
}

/// 写入完整输出；返回落盘路径。未超阈值（或 64 KiB 以内的 diff）返回 `Ok(None)`。
pub fn spill_tool_output(
    dirs: &AppDirs,
    session_id: &str,
    call_id: &str,
    text: &str,
) -> Result<Option<String>, String> {
    if !should_spill(text) {
        return Ok(None);
    }
    write_output(dirs, session_id, call_id, text).map(Some)
}

/// 落盘成功时写回帧 / 历史消息的 `fileOutput`：路径、行数、字节数。
fn file_output_value(path: &str, text: &str) -> Value {
    json!({"path": path, "lines": line_count(text), "bytes": text.len()})
}

fn spill_summary(text: &str, path: &str) -> String {
    format!(
        "[输出过长（{} 行，{} 字节），完整内容已保存：{path}]",
        line_count(text),
        text.len()
    )
}

fn call_id_of(value: &Value) -> &str {
    ["toolCallId", "tool_call_id", "id"]
        .iter()
        .find_map(|key| value.get(*key)?.as_str())
        .unwrap_or("output")
}

/// 处理 `tool_execution_end` 帧：超长输出落盘，帧内 output 换成一行摘要并写 `fileOutput`；
/// 落盘失败写 `fileOutput.failed`（中文原因）且保留原输出，不吞掉失败。
/// 返回落盘路径；未超阈值或落盘失败返回 `None`。
pub fn spill_frame_tool_output(
    dirs: &AppDirs,
    session_id: &str,
    frame: &mut Value,
) -> Option<String> {
    if frame.get("type").and_then(Value::as_str) != Some("tool_execution_end") {
        return None;
    }
    let key = if frame.get("output").is_some() {
        "output"
    } else if frame.get("result").is_some() {
        "result"
    } else {
        return None;
    };
    let text = extract_text(frame.get(key)?);
    if !should_spill(&text) {
        return None;
    }
    let call_id = call_id_of(frame);
    match write_output(dirs, session_id, call_id, &text) {
        Ok(path) => {
            let summary = spill_summary(&text, &path);
            let payload = &mut frame[key];
            // 结果是对象时只换 content：details（裁剪说明 / 后台任务态 / 浏览器信息）要留给转录解析。
            if payload.is_object() {
                payload["content"] = Value::String(summary.clone());
                for field in ["text", "output"] {
                    if payload.get(field).is_some() {
                        payload[field] = Value::String(summary.clone());
                    }
                }
            } else {
                *payload = Value::String(summary);
            }
            frame["fileOutput"] = file_output_value(&path, &text);
            Some(path)
        }
        Err(reason) => {
            frame["fileOutput"] = json!({"failed": reason});
            None
        }
    }
}

/// 历史页里的超长工具结果同样落盘，避免重开大会话时把整段输出塞回界面。
/// 失败同样写 `fileOutput.failed` 并保留原 content；返回成功落盘的条数。
pub fn spill_history_tool_outputs(
    dirs: &AppDirs,
    session_id: &str,
    messages: &mut [Value],
) -> usize {
    let mut spilled = 0;
    for raw in messages {
        if raw.get("type").and_then(Value::as_str) == Some("tool_execution_end") {
            if spill_frame_tool_output(dirs, session_id, raw).is_some() {
                spilled += 1;
            }
            continue;
        }
        let target = match raw.get_mut("message") {
            Some(message) if message.get("role").is_some() => message,
            _ => raw,
        };
        let role = target.get("role").and_then(Value::as_str).unwrap_or_default();
        if !matches!(role, "toolResult" | "tool_result") {
            continue;
        }
        let Some(content) = target.get("content") else {
            continue;
        };
        let text = extract_text(content);
        if !should_spill(&text) {
            continue;
        }
        let call_id = ["toolCallId", "tool_call_id", "id"]
            .iter()
            .find_map(|key| target.get(*key)?.as_str())
            .unwrap_or("history");
        match write_output(dirs, session_id, call_id, &text) {
            Ok(path) => {
                target["content"] = Value::String(spill_summary(&text, &path));
                target["fileOutput"] = file_output_value(&path, &text);
                spilled += 1;
            }
            Err(reason) => target["fileOutput"] = json!({"failed": reason}),
        }
    }
    spilled
}

fn extract_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().map(extract_text).collect(),
        Value::Object(object) => {
            if let Some(Value::String(text)) = object.get("text") {
                return text.clone();
            }
            object
                .get("content")
                .or_else(|| object.get("output"))
                .map(extract_text)
                .unwrap_or_default()
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(temp: &tempfile::TempDir) -> AppDirs {
        AppDirs::new(
            "tool-output-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        )
    }

    fn lines(count: usize) -> String {
        (0..count)
            .map(|index| format!("line {index}\n"))
            .collect::<String>()
    }

    #[test]
    fn 超过24行或4000字节才落盘() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        assert_eq!(
            spill_tool_output(&dirs, "s1", "c1", &lines(RAW_OUTPUT_LINES)).unwrap(),
            None,
            "恰好 24 行不落盘"
        );
        let path = spill_tool_output(&dirs, "s1", "c2", &lines(RAW_OUTPUT_LINES + 1))
            .unwrap()
            .expect("25 行应落盘");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap().lines().count(),
            RAW_OUTPUT_LINES + 1
        );
        let single_line = "x".repeat(RAW_OUTPUT_BYTES);
        assert_eq!(
            spill_tool_output(&dirs, "s1", "c3", &single_line).unwrap(),
            None,
            "恰好 4000 字节不落盘"
        );
        assert!(
            spill_tool_output(&dirs, "s1", "c4", &format!("{single_line}x"))
                .unwrap()
                .is_some(),
            "4001 字节单行也要落盘"
        );
    }

    #[test]
    fn 同callid同长度重复落盘复用已存在文件() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let text = lines(RAW_OUTPUT_LINES + 1);
        let first = spill_tool_output(&dirs, "s1", "c1", &text)
            .unwrap()
            .expect("首次落盘");
        // 同 call_id、同字节数（路径相同）时复用已有文件，不重写内容。
        let replaced = text.replace("line 0", "LINE 0");
        assert_eq!(replaced.len(), text.len());
        let second = spill_tool_output(&dirs, "s1", "c1", &replaced)
            .unwrap()
            .expect("复用路径");
        assert_eq!(first, second);
        assert_eq!(std::fs::read_to_string(&second).unwrap(), text);
    }

    #[test]
    fn diff在64k内不落盘超过才落盘() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let body = (0..40)
            .map(|index| {
                if index % 2 == 0 {
                    format!("+added {index}\n")
                } else {
                    format!("-removed {index}\n")
                }
            })
            .collect::<String>();
        let small_diff = format!("@@ -1,3 +1,4 @@\n{body}");
        assert!(is_diff_text(&small_diff) && is_long_output(&small_diff));
        assert_eq!(
            spill_tool_output(&dirs, "s1", "d1", &small_diff).unwrap(),
            None,
            "64 KiB 内的 diff 留正文"
        );
        let mut frame = json!({
            "type": "tool_execution_end",
            "toolCallId": "d1",
            "output": small_diff,
            "success": true
        });
        assert_eq!(spill_frame_tool_output(&dirs, "s1", &mut frame), None);
        assert!(frame.get("fileOutput").is_none(), "未落盘不写 fileOutput");

        let half = DIFF_DOM_LIMIT_BYTES / 2 + 1;
        let huge_diff = format!(
            "@@ -1 +1 @@\n+{}\n-{}\n",
            "a".repeat(half),
            "b".repeat(half)
        );
        let path = spill_tool_output(&dirs, "s1", "d2", &huge_diff)
            .unwrap()
            .expect("超过 64 KiB 的 diff 回落文件卡");
        assert!(Path::new(&path).is_file());
    }

    #[test]
    fn diff判定对齐tauri规则() {
        assert!(is_diff_text("@@ -1,2 +3,4 @@ section\n+add\n-old"));
        assert!(is_diff_text("prefix\n@@ -1 +1 @@\n+add"));
        assert!(!is_diff_text("@@ -1 +1 @@ section\n context"), "没有 +/- 行不算 diff");
        assert!(!is_diff_text("text @@ -1 +1 @@\n+add"), "块头必须在行首");
        assert!(!is_diff_text("@@ -a +1 @@\n+add"), "行号必须是数字");
        assert!(!is_diff_text("@@ -1,2 3,4 @@\n+add"), "缺少 + 侧");
    }

    #[test]
    fn 落盘成功写fileoutput并保留result_details() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let long = lines(40);
        let mut frame = json!({
            "type": "tool_execution_end",
            "toolCallId": "call-1",
            "success": true,
            "result": {
                "content": [{"type": "text", "text": long}],
                "details": {"async": {"state": "running"}}
            }
        });
        let path = spill_frame_tool_output(&dirs, "s1", &mut frame).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), long);
        assert_eq!(frame["fileOutput"]["path"], json!(path));
        assert_eq!(frame["fileOutput"]["lines"], json!(40));
        assert_eq!(frame["fileOutput"]["bytes"], json!(long.len()));
        assert_eq!(
            frame["result"]["content"],
            json!(format!(
                "[输出过长（40 行，{} 字节），完整内容已保存：{path}]",
                long.len()
            ))
        );
        assert_eq!(
            frame["result"]["details"]["async"]["state"],
            json!("running"),
            "details 必须留给转录解析"
        );
    }

    #[test]
    fn 落盘失败写failed并保留原输出() {
        let temp = tempfile::tempdir().unwrap();
        // 用同名文件占住数据目录，让创建 tool-outputs 目录必然失败。
        std::fs::write(temp.path().join("data"), b"not a dir").unwrap();
        let dirs = dirs(&temp);
        let long = lines(40);
        let mut frame = json!({
            "type": "tool_execution_end",
            "toolCallId": "call-1",
            "output": long,
            "success": true
        });
        assert_eq!(spill_frame_tool_output(&dirs, "s1", &mut frame), None);
        let failed = frame["fileOutput"]["failed"]
            .as_str()
            .expect("失败原因应写回帧");
        assert!(failed.contains("创建工具输出目录失败"), "原因={failed}");
        assert_eq!(frame["output"], json!(long), "落盘失败时原输出保留");

        let mut history = vec![json!({
            "message": {"role": "toolResult", "toolCallId": "h1", "content": long}
        })];
        assert_eq!(spill_history_tool_outputs(&dirs, "s1", &mut history), 0);
        assert!(history[0]["message"]["fileOutput"]["failed"].is_string());
        assert_eq!(history[0]["message"]["content"], json!(long));
    }

    #[test]
    fn history_tool_result_spills_before_restore() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let long = "x".repeat(RAW_OUTPUT_BYTES + 10);
        let mut messages = vec![json!({
            "type": "message",
            "message": {
                "role": "toolResult",
                "toolCallId": "call-history",
                "content": [{"type": "text", "text": long}]
            }
        })];
        assert_eq!(spill_history_tool_outputs(&dirs, "s1", &mut messages), 1);
        let message = &messages[0]["message"];
        let path = message["fileOutput"]["path"].as_str().unwrap();
        assert_eq!(
            message["content"],
            json!(format!(
                "[输出过长（1 行，{} 字节），完整内容已保存：{path}]",
                long.len()
            ))
        );
        assert!(path.contains("tool-outputs"));
    }

    #[test]
    fn session_keeps_at_most_fifty_files() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let long = "y".repeat(RAW_OUTPUT_BYTES + 1);
        for index in 0..55 {
            spill_tool_output(&dirs, "s1", &format!("call-{index}"), &long).unwrap();
        }
        let dir = output_dir(&dirs, "s1");
        let count = std::fs::read_dir(dir).unwrap().count();
        assert!(count <= TOOL_OUTPUT_MAX_FILES, "count={count}");
    }
}
