use super::*;
use super::tools::*;
use super::turn_plan::*;

pub(super) fn tool_args_object(value: &serde_json::Value) -> Option<serde_json::Map<String, serde_json::Value>> {
    match value {
        serde_json::Value::Object(map) => Some(map.clone()),
        serde_json::Value::String(text) => {
            let trimmed = text.trim();
            if !trimmed.starts_with('{') {
                return None;
            }
            serde_json::from_str::<serde_json::Value>(trimmed)
                .ok()
                .and_then(|value| value.as_object().cloned())
        }
        _ => None,
    }
}

pub(super) fn tool_args_text(args: &serde_json::Value) -> String {
    match args {
        serde_json::Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

pub(super) fn basename(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .last()
        .map(str::to_owned)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_owned())
}

pub(super) fn truncate_chars(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

pub(super) fn tool_headline(
    message: &TranscriptMessage,
    category: ToolCategory,
    ask_pairs: Option<&[AskPair]>,
) -> String {
    if tool_status_of(message) == ToolStatus::Error {
        if let Some(line) = message
            .tool_result
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
        {
            return truncate_chars(line, 120);
        }
    }
    if let Some(pairs) = ask_pairs {
        if let Some(first) = pairs.first() {
            return truncate_chars(&first.question, 120);
        }
    }
    let Some(args) = message.tool_args.as_ref() else {
        return String::new();
    };
    if let Some(record) = tool_args_object(args) {
        for key in category.headline_keys() {
            if let Some(value) = record.get(*key).and_then(serde_json::Value::as_str) {
                if !value.trim().is_empty() {
                    return truncate_chars(&basename(value), 120);
                }
            }
        }
        if category == ToolCategory::Edit {
            let paths = edit_input_paths(&record);
            if let Some(first) = paths.first() {
                let name = basename(first);
                let summary = if paths.len() > 1 {
                    format!("{name} (+{})", paths.len() - 1)
                } else {
                    name
                };
                return truncate_chars(&summary, 120);
            }
        }
        for value in record.values() {
            if let Some(value) = value.as_str() {
                if !value.trim().is_empty() {
                    return truncate_chars(&basename(value), 120);
                }
            }
        }
        return String::new();
    }
    truncate_chars(&tool_args_text(args), 120)
}

pub(super) fn edit_input_paths(record: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    let payload = record
        .get("input")
        .or_else(|| record.get("patch"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let payload = payload.strip_prefix('\u{FEFF}').unwrap_or(payload);
    if payload.is_empty() {
        return Vec::new();
    }
    let mut paths = Vec::new();
    for raw_line in payload.lines() {
        let line = raw_line.trim_end_matches('\r');
        if matches!(line.trim_end(), "@@:end" | "*** End Patch") {
            break;
        }
        let candidate = if let Some(rest) = line.strip_prefix("@@:open ") {
            Some(rest.trim())
        } else if let Some(rest) = line
            .strip_prefix("*** Add File:")
            .or_else(|| line.strip_prefix("*** Update File:"))
            .or_else(|| line.strip_prefix("*** Delete File:"))
            .or_else(|| line.strip_prefix("*** Move to:"))
        {
            Some(rest.trim())
        } else if let Some(rest) = line.strip_prefix("MV ") {
            Some(rest.trim())
        } else if let Some(rest) = line.strip_prefix('[') {
            rest.strip_suffix(']').and_then(|inner| {
                let (path, tag) = inner.rsplit_once('#')?;
                (tag.len() == 4 && tag.chars().all(|c| c.is_ascii_hexdigit())).then_some(path)
            })
        } else {
            None
        };
        if let Some(path) = candidate {
            let path = path
                .trim_matches('"')
                .split('#')
                .next()
                .unwrap_or(path)
                .trim();
            if !path.is_empty() && !paths.iter().any(|existing| existing == path) {
                paths.push(path.to_owned());
            }
        }
    }
    paths
}

pub(super) fn count_text_lines(value: Option<&serde_json::Value>) -> usize {
    value
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
        .map(|text| text.split('\n').count())
        .unwrap_or(0)
}

pub(super) fn is_sloppy_dialect(input: &str) -> bool {
    let trimmed = input.trim_start_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'));
    if let Some(rest) = trimmed.strip_prefix("@@:open") {
        rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\n') || rest.starts_with('\r')
    } else if let Some(rest) = trimmed.strip_prefix("@@:begin") {
        rest.is_empty() || rest.starts_with('\n') || rest.starts_with('\r')
    } else {
        false
    }
}

pub(super) fn count_sloppy_added_lines(input: &str) -> usize {
    let text = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    if !is_sloppy_dialect(text) {
        return 0;
    }
    let mut in_added = false;
    let mut count = 0;
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if matches!(line.trim_end(), "@@:end" | "*** End Patch") {
            break;
        }
        if line == "@@:rep"
            || line == "@@:repn"
            || line == "@@:before"
            || line == "@@:after"
        {
            in_added = true;
            continue;
        }
        if line.starts_with("@@:") || line.starts_with("@@​:") {
            in_added = false;
            continue;
        }
        if in_added {
            count += 1;
        }
    }
    count
}

pub(super) fn added_lines(
    message: &TranscriptMessage,
    category: ToolCategory,
    status: ToolStatus,
) -> Option<usize> {
    if category != ToolCategory::Edit || status == ToolStatus::Error {
        return None;
    }
    let record = tool_args_object(message.tool_args.as_ref()?)?;
    let mut total = count_text_lines(record.get("new_string"))
        + count_text_lines(record.get("newText"))
        + count_text_lines(record.get("content"));
    if let Some(edits) = record.get("edits").and_then(serde_json::Value::as_array) {
        for edit in edits {
            if let Some(edit) = edit.as_object() {
                total += count_text_lines(edit.get("new_text"));
            }
        }
    }
    if total == 0 {
        if let Some(input) = record.get("input").and_then(serde_json::Value::as_str) {
            total = count_sloppy_added_lines(input);
        }
    }
    (total > 0).then_some(total)
}

