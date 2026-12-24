//! 超长工具输出落盘：单条超 64 KiB 时写文件，消息流只保留路径与首尾摘要。
//!
//! 每个会话目录最多保留 [`TOOL_OUTPUT_MAX_FILES`] 个文件，超出按修改时间淘汰最旧的。

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::file_storage::atomic_write;
use crate::host::AppDirs;
use crate::session_transcript::TOOL_RESULT_LIMIT;

pub const TOOL_OUTPUT_MAX_FILES: usize = 50;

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

/// 写入完整输出；返回落盘路径。未超阈值返回 `Ok(None)`。
pub fn spill_tool_output(
    dirs: &AppDirs,
    session_id: &str,
    call_id: &str,
    text: &str,
) -> Result<Option<String>, String> {
    if text.len() <= TOOL_RESULT_LIMIT {
        return Ok(None);
    }
    let dir = output_dir(dirs, session_id);
    std::fs::create_dir_all(&dir).map_err(|error| format!("创建工具输出目录失败：{error}"))?;
    prune(&dir, TOOL_OUTPUT_MAX_FILES - 1);
    let path = dir.join(format!("{}-{}.txt", safe_name(call_id), text.len()));
    atomic_write(&path, text.as_bytes())?;
    Ok(Some(path.to_string_lossy().into_owned()))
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

fn head_tail(text: &str) -> String {
    let chars = text.chars().count();
    let head = text.chars().take(1200).collect::<String>();
    let tail = if chars > 1600 {
        text.chars()
            .skip(chars.saturating_sub(400))
            .collect::<String>()
    } else {
        String::new()
    };
    if tail.is_empty() {
        head
    } else {
        format!("{head}\n…\n{tail}")
    }
}

/// 处理 `tool_execution_end` 帧：超长输出落盘并把帧内 output 换成路径 + 摘要。
pub fn spill_frame_tool_output(dirs: &AppDirs, session_id: &str, frame: &mut Value) -> Option<String> {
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
    if text.len() <= TOOL_RESULT_LIMIT {
        return None;
    }
    let call_id = ["toolCallId", "tool_call_id", "id"]
        .iter()
        .find_map(|key| frame.get(*key)?.as_str())
        .unwrap_or("output");
    let path = spill_tool_output(dirs, session_id, call_id, &text).ok()??;
    let summary = spill_summary(&text, &path);
    frame[key] = Value::String(summary);
    Some(path)
}

fn spill_summary(text: &str, path: &str) -> String {
    format!(
        "[输出过长（{} 字节），完整内容已保存：{}]\n\n{}",
        text.len(),
        path,
        head_tail(text)
    )
}

/// 历史页里的超长工具结果同样落盘，避免重开大会话时把整段输出塞回界面。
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
        if let Value::String(text) = content {
            if text.len() <= TOOL_RESULT_LIMIT {
                continue;
            }
        }
        let text = extract_text(content);
        if text.len() <= TOOL_RESULT_LIMIT {
            continue;
        }
        let call_id = ["toolCallId", "tool_call_id", "id"]
            .iter()
            .find_map(|key| target.get(*key)?.as_str())
            .unwrap_or("history");
        if let Ok(Some(path)) = spill_tool_output(dirs, session_id, call_id, &text) {
            target["content"] = Value::String(spill_summary(&text, &path));
            spilled += 1;
        }
    }
    spilled
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dirs(temp: &tempfile::TempDir) -> AppDirs {
        AppDirs::new(
            "tool-output-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        )
    }

    #[test]
    fn history_tool_result_spills_before_restore() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let long = "x".repeat(TOOL_RESULT_LIMIT + 10);
        let mut messages = vec![json!({
            "type": "message",
            "message": {
                "role": "toolResult",
                "toolCallId": "call-history",
                "content": [{"type": "text", "text": long}]
            }
        })];
        assert_eq!(spill_history_tool_outputs(&dirs, "s1", &mut messages), 1);
        let summary = messages[0]["message"]["content"].as_str().unwrap();
        assert!(summary.contains("完整内容已保存"));
        assert!(summary.contains("tool-outputs"));
    }

    #[test]
    fn short_output_stays_in_memory() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        assert_eq!(spill_tool_output(&dirs, "s1", "c1", "ok").unwrap(), None);
    }

    #[test]
    fn oversized_output_spills_and_frame_keeps_path() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let long = "x".repeat(TOOL_RESULT_LIMIT + 10);
        let mut frame = json!({
            "type": "tool_execution_end",
            "toolCallId": "call-1",
            "output": long,
            "success": true
        });
        let path = spill_frame_tool_output(&dirs, "s1", &mut frame).unwrap();
        assert!(Path::new(&path).is_file());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap().len(),
            TOOL_RESULT_LIMIT + 10
        );
        let output = frame["output"].as_str().unwrap();
        assert!(output.contains(&path));
        assert!(output.len() < TOOL_RESULT_LIMIT);
    }

    #[test]
    fn session_keeps_at_most_fifty_files() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let long = "y".repeat(TOOL_RESULT_LIMIT + 1);
        for index in 0..55 {
            spill_tool_output(&dirs, "s1", &format!("call-{index}"), &long).unwrap();
        }
        let dir = output_dir(&dirs, "s1");
        let count = std::fs::read_dir(dir).unwrap().count();
        assert!(count <= TOOL_OUTPUT_MAX_FILES, "count={count}");
    }
}
