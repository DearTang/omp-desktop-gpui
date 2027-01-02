//! 当前会话执行过的文件修改；与 Git 工作区状态相互独立。
//!
//! 对应 Tauri 版 `src/services/omp/session-changes.ts`：从转录里的文件修改工具
//! 调用提取目标路径，按「根目录 + 相对路径」归并去重，供输入栏变更胶囊与
//! 会话变更面板共用。

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 会话文件变更账本单条记录上限，防止超长会话无限增长。
pub const MAX_FILE_CHANGE_RECORDS: usize = 2048;

/// 文件修改工具名单；会话变更清单与转录账本共用，避免两处分类漂移。
pub fn is_file_change_tool(name: &str) -> bool {
    static PATTERN: OnceLock<Option<Regex>> = OnceLock::new();
    PATTERN
        .get_or_init(|| {
            Regex::new(r"(?i)^(?:write|write_file|edit|edit_file|apply_patch|str_replace|str_replace_editor|replace)$").ok()
        })
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(name))
}

/// 相对所属根目录的路径；根目录见 `root`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFileChange {
    pub path: String,
    pub root: String,
    /// `added` | `modified`
    pub kind: String,
    pub source: String,
    pub count: u32,
    pub first_at: i64,
    pub last_at: i64,
    /// 工具终态：`success` / `error`
    pub status: String,
    pub tool_call_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionChanges {
    pub changes: Vec<SessionFileChange>,
    /// 工具参数无法定位的修改调用数；不把 bash 命令猜成文件。
    pub unmatched: usize,
}

/// 文件修改工具的轻量终态快照（对应 Tauri `TranscriptState.fileChanges` 的条目）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FileChangeTool {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub args: Option<Value>,
    pub status: String,
    pub started_at: i64,
    #[serde(default)]
    pub ended_at: Option<i64>,
}

impl FileChangeTool {
    /// 归并排序用的时刻：`endedAt ?? lastActivityAt ?? startedAt`。
    pub fn at(&self) -> i64 {
        self.ended_at.unwrap_or(self.started_at)
    }
}

/// omp 19.5+ 编辑载荷的方言识别（对齐 `@oh-my-pi/pi-utils/edit-input-paths`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditInputDialect {
    Sloppy,
    HistoricalSloppy,
    ApplyPatch,
    Hashline,
}

/// sloppy 载荷的终止行。`@@:end` 只出现在 19.7.0 之前的历史会话里（新版 edit 已拒绝该
/// 标记），`*** End Patch` 是 19.7.0 起允许的收尾行；终止行之后的内容不属于本次编辑，
/// 不能被计成新增行，也不能再从里面提取目标路径。
fn is_sloppy_terminator(line: &str) -> bool {
    matches!(line.trim_end(), "@@:end" | "*** End Patch")
}

fn decode_quoted_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('"') {
        return serde_json::from_str::<String>(trimmed)
            .ok()
            .filter(|parsed| !parsed.is_empty());
    }
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        let inner = &trimmed[1..trimmed.len() - 1];
        return (!inner.is_empty()).then(|| inner.to_string());
    }
    Some(trimmed.to_string())
}

fn sloppy_open_path(line: &str) -> Option<String> {
    let raw = line.strip_prefix("@@:open ")?.trim();
    if raw.to_lowercase().ends_with("all")
        && raw
            .get(..raw.len().saturating_sub(3))
            .is_some_and(|before| before.is_empty() || before.ends_with(char::is_whitespace))
    {
        return None;
    }
    decode_quoted_path(raw)
}

/// 跳过行首的空白行（仅空格 / 制表符），返回第一行非空白行及其在文本中的起始字节。
fn first_non_blank_line(text: &str) -> Option<(usize, &str)> {
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches('\n').trim_end_matches('\r');
        if !line.trim_matches([' ', '\t']).is_empty() {
            return Some((offset, line));
        }
        offset += raw.len();
    }
    None
}

fn starts_with_sloppy_start(text: &str) -> bool {
    let Some((_, line)) = first_non_blank_line(text) else {
        return false;
    };
    if let Some(rest) = line.strip_prefix("@@:begin") {
        return rest.is_empty();
    }
    if let Some(rest) = line.strip_prefix("@@:open") {
        return rest.is_empty() || rest.starts_with(' ');
    }
    false
}

/// 判断 `*** <kind> File:` 行，返回 `<kind>` 的小写形态。
fn starred_file_kind(line: &str) -> Option<String> {
    let rest = line.strip_prefix("***")?;
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = rest.trim_start_matches([' ', '\t']);
    for kind in ["edit", "add", "update", "delete"] {
        let Some(after) = strip_prefix_ci(rest, kind) else {
            continue;
        };
        if !after.starts_with([' ', '\t']) {
            continue;
        }
        let after = after.trim_start_matches([' ', '\t']);
        if strip_prefix_ci(after, "file:").is_some() {
            return Some(kind.to_string());
        }
    }
    None
}

fn starred_dialect(text: &str) -> Option<EditInputDialect> {
    let mut lines = text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line));
    // 跳过行首空白行。
    let mut current = loop {
        let line = lines.next()?;
        if !line.trim_matches([' ', '\t']).is_empty() {
            break line;
        }
    };
    if let Some(rest) = current.strip_prefix("***") {
        if rest.starts_with([' ', '\t']) {
            let body = rest.trim_start_matches([' ', '\t']);
            if body.trim_end_matches([' ', '\t']) == "Begin Patch" {
                current = loop {
                    let line = lines.next()?;
                    if !line.trim_matches([' ', '\t']).is_empty() {
                        break line;
                    }
                };
            }
        }
    }
    let kind = starred_file_kind(current)?;
    Some(if kind == "edit" {
        EditInputDialect::HistoricalSloppy
    } else {
        EditInputDialect::ApplyPatch
    })
}

/// `[path#TAG]`：文件头必须带 4 位十六进制 #TAG。
fn hashline_header_path(line: &str) -> Option<String> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    if inner.contains(['[', ']', '\r', '\n']) || inner.len() < 6 {
        return None;
    }
    let hash = inner.len() - 5;
    if inner.as_bytes()[hash] != b'#' {
        return None;
    }
    let tag = &inner[hash + 1..];
    if !tag.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let path = &inner[..hash];
    (!path.is_empty()).then(|| path.to_string())
}

fn hashline_op(line: &str) -> bool {
    static PATTERN: OnceLock<Option<Regex>> = OnceLock::new();
    PATTERN
        .get_or_init(|| Regex::new(r"^(?:(?:PUT|CUT)\s+\d+|REM$|MV\s+\S)").ok())
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(line.trim()))
}

fn detect_edit_input_dialect(input: &str) -> Option<EditInputDialect> {
    let text = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    if starts_with_sloppy_start(text) {
        return Some(EditInputDialect::Sloppy);
    }
    if let Some(dialect) = starred_dialect(text) {
        return Some(dialect);
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let first = lines
        .iter()
        .map(|line| line.trim_end_matches('\r'))
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim_end());
    if let Some(first) = first {
        if hashline_header_path(first).is_some() && lines.iter().any(|line| hashline_op(line)) {
            return Some(EditInputDialect::Hashline);
        }
    }
    None
}

fn push_unique(out: &mut Vec<String>, value: Option<String>) {
    let Some(value) = value else { return };
    if value.is_empty() || out.iter().any(|known| known == &value) {
        return;
    }
    out.push(value);
}

fn strip_all_suffix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 3
        && trimmed.is_char_boundary(trimmed.len() - 3)
        && trimmed[trimmed.len() - 3..].eq_ignore_ascii_case("all")
    {
        let before = &trimmed[..trimmed.len() - 3];
        if before.ends_with(char::is_whitespace) {
            return before.trim_end();
        }
    }
    trimmed
}

/// 从自由格式编辑载荷（sloppy / historical_sloppy / apply_patch / hashline）提取目标路径。
/// 首个文件头决定方言，避免正文中转义或示例标记被误当成目标路径。
pub fn extract_edit_input_paths(input: &str) -> Vec<String> {
    if input.is_empty() {
        return Vec::new();
    }
    let text = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let Some(dialect) = detect_edit_input_dialect(text) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    match dialect {
        EditInputDialect::Sloppy => {
            for line in &lines {
                if is_sloppy_terminator(line) {
                    break;
                }
                if line.starts_with("@@:open ") {
                    push_unique(&mut out, sloppy_open_path(line));
                }
            }
        }
        EditInputDialect::HistoricalSloppy => {
            for line in &lines {
                let Some(rest) = line.strip_prefix("***") else { continue };
                if !rest.starts_with([' ', '\t']) {
                    continue;
                }
                let rest = rest.trim_start_matches([' ', '\t']);
                let Some(after) = strip_prefix_ci(rest, "edit") else { continue };
                if !after.starts_with([' ', '\t']) {
                    continue;
                }
                let after = after.trim_start_matches([' ', '\t']);
                let Some(raw) = strip_prefix_ci(after, "file:") else { continue };
                let raw = raw.trim_start_matches([' ', '\t']);
                if !raw.is_empty() {
                    push_unique(&mut out, decode_quoted_path(strip_all_suffix(raw)));
                }
            }
        }
        EditInputDialect::ApplyPatch => {
            for line in &lines {
                let Some(rest) = line.strip_prefix("***") else { continue };
                if !rest.starts_with([' ', '\t']) {
                    continue;
                }
                let rest = rest.trim_start_matches([' ', '\t']);
                let mut matched = false;
                for kind in ["add", "update", "delete"] {
                    let Some(after) = strip_prefix_ci(rest, kind) else { continue };
                    if !after.starts_with([' ', '\t']) {
                        continue;
                    }
                    let after = after.trim_start_matches([' ', '\t']);
                    let Some(raw) = strip_prefix_ci(after, "file:") else { continue };
                    let raw = raw.trim_start_matches([' ', '\t']);
                    if !raw.is_empty() {
                        push_unique(&mut out, decode_quoted_path(raw));
                    }
                    matched = true;
                    break;
                }
                if !matched {
                    if let Some(after) = strip_prefix_ci(rest, "move") {
                        if after.starts_with([' ', '\t']) {
                            let after = after.trim_start_matches([' ', '\t']);
                            if let Some(raw) = strip_prefix_ci(after, "to:") {
                                let raw = raw.trim_start_matches([' ', '\t']);
                                if !raw.is_empty() {
                                    push_unique(&mut out, decode_quoted_path(raw));
                                }
                            }
                        }
                    }
                }
            }
        }
        EditInputDialect::Hashline => {
            for line in &lines {
                if let Some(path) = hashline_header_path(line) {
                    push_unique(&mut out, decode_quoted_path(&path));
                    continue;
                }
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("MV ") {
                    push_unique(&mut out, decode_quoted_path(rest));
                }
            }
        }
    }
    out
}

/// 统计 sloppy 载荷中替换 / 插入操作体（@@:rep / @@:repn / @@:before / @@:after）的新增行数。
pub fn count_sloppy_added_lines(input: &str) -> usize {
    if input.is_empty() {
        return 0;
    }
    let text = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let text = if let Some(stripped) = text.strip_suffix('\n') {
        stripped.strip_suffix('\r').unwrap_or(stripped)
    } else {
        text
    };
    if detect_edit_input_dialect(text) != Some(EditInputDialect::Sloppy) {
        return 0;
    }
    let mut in_added = false;
    let mut count = 0;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if is_sloppy_terminator(line) {
            break;
        }
        if matches!(line, "@@:rep" | "@@:repn" | "@@:before" | "@@:after") {
            in_added = true;
            continue;
        }
        if line.starts_with("@@:") {
            in_added = false;
            continue;
        }
        if in_added {
            count += 1;
        }
    }
    count
}

fn normalized_root(root: &str) -> String {
    root.replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

fn strip_prefix_ci<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    if value.len() < prefix.len() || !value.is_char_boundary(prefix.len()) {
        return None;
    }
    let head = &value[..prefix.len()];
    if head.to_lowercase() == prefix.to_lowercase() {
        Some(&value[prefix.len()..])
    } else {
        None
    }
}

/// 只接收明确授权的根目录；URL、glob、目录与越界路径不进入清单。
pub fn session_file_target(raw: &str, roots: &[String]) -> Option<(String, String)> {
    let value = raw.trim().replace('\\', "/");
    if value.is_empty()
        || raw.trim().ends_with('/')
        || raw.trim().ends_with('\\')
        || value.contains("://")
        || value.starts_with("//")
        || value.starts_with("~/")
    {
        return None;
    }
    if value.contains(['*', '?', '[', ']']) {
        return None;
    }
    let absolute = value
        .as_bytes()
        .get(1)
        .is_some_and(|byte| *byte == b':')
        && value.starts_with(|ch: char| ch.is_ascii_alphabetic())
        && value.as_bytes().get(2) == Some(&b'/')
        || value.starts_with('/');
    let path = if absolute {
        value.trim_end_matches('/').to_string()
    } else {
        value
            .strip_prefix("./")
            .unwrap_or(&value)
            .trim_end_matches('/')
            .to_string()
    };
    if path.is_empty() || path == "." {
        return None;
    }
    let candidates: &[String] = if absolute { roots } else { roots.get(..1).unwrap_or(&[]) };
    for root in candidates {
        let home = normalized_root(root);
        if home.is_empty() {
            continue;
        }
        let relative = if absolute {
            let Some(rest) = strip_prefix_ci(&path, &format!("{home}/")) else {
                continue;
            };
            rest.to_string()
        } else {
            if path.starts_with('/') {
                return None;
            }
            path.clone()
        };
        let parts: Vec<&str> = relative.split('/').collect();
        if parts
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
        {
            return None;
        }
        return Some((home, parts.join("/")));
    }
    None
}

fn args_object(args: Option<&Value>) -> Option<serde_json::Map<String, Value>> {
    match args? {
        Value::Object(map) => Some(map.clone()),
        Value::String(text) => serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|value| value.as_object().cloned()),
        _ => None,
    }
}

fn targets_of(tool: &FileChangeTool, roots: &[String]) -> Vec<(String, String)> {
    let Some(args) = args_object(tool.args.as_ref()) else {
        return Vec::new();
    };
    if !is_file_change_tool(&tool.name) {
        return Vec::new();
    }
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |value: Option<&Value>| {
        let Some(Value::String(raw)) = value else { return };
        if let Some(target) = session_file_target(raw, roots) {
            out.push(target);
        }
    };
    // 显式结构化路径优先：避免工具同时传 path 与文本参数时被正文里的标记反客为主。
    if let Some(edits) = args.get("edits").and_then(Value::as_array) {
        for item in edits {
            if let Some(edit) = item.as_object() {
                for key in ["path", "file_path", "filePath"] {
                    add(edit.get(key));
                }
            }
        }
    }
    for key in ["path", "file_path", "filePath", "filename", "file"] {
        add(args.get(key));
    }
    if !out.is_empty() {
        return out;
    }
    let patch = args
        .get("patch")
        .and_then(Value::as_str)
        .or_else(|| args.get("input").and_then(Value::as_str))
        .unwrap_or("");
    if !patch.is_empty() {
        // omp 19.5 默认编辑模式为 sloppy（edit 工具仅传 input），同时兼容 apply_patch / hashline。
        let extracted = extract_edit_input_paths(patch);
        if !extracted.is_empty() {
            for file in extracted {
                if let Some(target) = session_file_target(&file, roots) {
                    out.push(target);
                }
            }
            return out;
        }
        // str_replace_editor 的 instance_id 形态：[Tool: str_replace_editor] 之后的首个参数。
        if tool.name.to_lowercase().contains("str_replace_editor") {
            if let Some(instance) = str_replace_editor_instance(patch) {
                if let Some(target) = session_file_target(instance, roots) {
                    out.push(target);
                }
            }
        }
    }
    out
}

fn str_replace_editor_instance(patch: &str) -> Option<&str> {
    let lower = patch.to_lowercase();
    let marker = "[tool: str_replace_editor]";
    let index = lower.find(marker)?;
    let rest = &patch[index + marker.len()..];
    let rest = rest.trim_start();
    // 对齐 JS 的 `\s*\n\s*([^\n]+)`：标记后必须有换行，再取下一行非空文本。
    let rest = rest.strip_prefix('\n')?;
    let rest = rest.trim_start();
    let line = rest.split('\n').next()?.trim();
    (!line.is_empty()).then_some(line)
}

fn key_of(root: &str, path: &str) -> String {
    format!("{root}\0{path}").to_lowercase()
}

/// 从工具终态账本提取清单。重复消息按 toolCallId + 终态去重，历史重载不累加次数。
/// shortcut: 只认结构化文件编辑工具，bash/终端里的间接写入不推断；需要时由 Git 差异补充。
pub fn collect_tool_changes(
    tools: &[FileChangeTool],
    roots: &[String],
    source: &str,
) -> SessionChanges {
    let mut changes: HashMap<String, SessionFileChange> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut unmatched = 0usize;
    for tool in tools {
        if tool.status == "running" || !is_file_change_tool(&tool.name) {
            continue;
        }
        let targets = targets_of(tool, roots);
        if targets.is_empty() {
            unmatched += 1;
            continue;
        }
        let at = tool.at();
        let mut unique: Vec<((String, String), String)> = Vec::new();
        for target in targets {
            let key = key_of(&target.0, &target.1);
            if unique.iter().any(|(_, known)| *known == key) {
                continue;
            }
            unique.push(((target.0, target.1), key));
        }
        for ((root, path), key) in unique {
            if let Some(previous) = changes.get_mut(&key) {
                let latest = at >= previous.last_at;
                previous.count += 1;
                previous.last_at = previous.last_at.max(at);
                if latest || previous.tool_call_id.is_empty() {
                    previous.status = tool.status.clone();
                    previous.tool_call_id = tool.id.clone();
                }
            } else {
                let kind = if tool.name.to_lowercase().contains("write") {
                    "added"
                } else {
                    "modified"
                };
                changes.insert(
                    key.clone(),
                    SessionFileChange {
                        path,
                        root,
                        kind: kind.to_string(),
                        source: source.to_string(),
                        count: 1,
                        first_at: at,
                        last_at: at,
                        status: tool.status.clone(),
                        tool_call_id: tool.id.clone(),
                    },
                );
                order.push(key);
            }
        }
    }
    let mut list: Vec<SessionFileChange> = order
        .into_iter()
        .filter_map(|key| changes.remove(&key))
        .collect();
    list.sort_by(|a, b| {
        b.last_at
            .cmp(&a.last_at)
            .then_with(|| a.path.cmp(&b.path))
    });
    SessionChanges {
        changes: list,
        unmatched,
    }
}

/// 子智能体转录里的时间戳 → 毫秒（秒 / 毫秒 / ISO 字符串均可）。
fn value_timestamp_ms(value: &Value) -> Option<i64> {
    let raw = value
        .get("timestamp")
        .or_else(|| value.get("createdAt"))
        .or_else(|| value.get("completedAt"))?;
    match raw {
        Value::Number(number) => number.as_i64().map(|at| {
            if at > 1_000_000_000_000 {
                at
            } else {
                at.saturating_mul(1000)
            }
        }),
        Value::String(text) => text
            .parse::<i64>()
            .ok()
            .map(|at| {
                if at > 1_000_000_000_000 {
                    at
                } else {
                    at.saturating_mul(1000)
                }
            })
            .or_else(|| {
                chrono::DateTime::parse_from_rfc3339(text)
                    .ok()
                    .map(|stamp| stamp.timestamp_millis())
            }),
        _ => None,
    }
}

fn value_str<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .filter(|text| !text.is_empty())
}

/// 从子智能体转录原始消息里提取文件修改工具快照（对应 Tauri
/// `subagentTranscriptToMessages` 的 toolCall / toolResult 归并）。
pub fn collect_subagent_tools(messages: &[Value]) -> Vec<FileChangeTool> {
    let mut tools: Vec<FileChangeTool> = Vec::new();
    let mut fallback_id = 0usize;
    for item in messages {
        if !item.is_object() {
            continue;
        }
        let role = value_str(item, &["role"]).unwrap_or_default();
        if role == "toolResult" || role == "tool_result" {
            let Some(call_id) = value_str(item, &["toolCallId", "tool_call_id", "id"]) else {
                continue;
            };
            if let Some(tool) = tools.iter_mut().rev().find(|tool| tool.id == call_id) {
                let is_error = item.get("isError").and_then(Value::as_bool) == Some(true)
                    || item.get("is_error").and_then(Value::as_bool) == Some(true);
                tool.status = if is_error { "error" } else { "success" }.into();
                if let Some(at) = value_timestamp_ms(item) {
                    tool.ended_at = Some(at);
                }
            }
            continue;
        }
        if role != "user" && role != "assistant" {
            continue;
        }
        let at = value_timestamp_ms(item);
        let Some(parts) = item.get("content").and_then(Value::as_array) else {
            continue;
        };
        for part in parts {
            let kind = part.get("type").and_then(Value::as_str).unwrap_or_default();
            if !matches!(kind, "toolCall" | "tool_call" | "toolcall") {
                continue;
            }
            let name = value_str(part, &["name"]).unwrap_or("tool").to_string();
            let id = value_str(part, &["id"]).map(str::to_string).unwrap_or_else(|| {
                fallback_id += 1;
                format!("subagent-tool-{fallback_id}")
            });
            let args = part
                .get("arguments")
                .or_else(|| part.get("args"))
                .or_else(|| part.get("input"))
                .cloned();
            if let Some(existing) = tools.iter_mut().find(|tool| tool.id == id) {
                existing.name = name;
                existing.args = args;
                existing.status = "success".into();
                if let Some(at) = at {
                    existing.started_at = at;
                    existing.ended_at = Some(at);
                }
            } else {
                tools.push(FileChangeTool {
                    id,
                    name,
                    args,
                    status: "success".into(),
                    started_at: at.unwrap_or(0),
                    ended_at: at,
                });
            }
        }
    }
    tools
}

/// 子智能体的修改并入父会话清单；同路径同来源合并，不重复计数。
pub fn merge_subagent_changes(
    main: &SessionChanges,
    subagent: &SessionChanges,
    label: &str,
) -> SessionChanges {
    let mut changes: Vec<SessionFileChange> = main.changes.clone();
    let mut index: HashMap<String, usize> = changes
        .iter()
        .enumerate()
        .map(|(position, change)| (key_of(&change.root, &change.path), position))
        .collect();
    for item in &subagent.changes {
        let key = key_of(&item.root, &item.path);
        let source = format!("subagent:{label}");
        if let Some(&position) = index.get(&key) {
            let previous = &mut changes[position];
            previous.count += item.count;
            previous.first_at = previous.first_at.min(item.first_at);
            let latest = item.last_at >= previous.last_at;
            previous.last_at = previous.last_at.max(item.last_at);
            if latest {
                previous.status = item.status.clone();
            }
        } else {
            index.insert(key, changes.len());
            let mut copy = item.clone();
            copy.source = source;
            changes.push(copy);
        }
    }
    SessionChanges {
        changes,
        unmatched: main.unmatched + subagent.unmatched,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(id: &str, name: &str, args: Value, status: &str, at: i64) -> FileChangeTool {
        FileChangeTool {
            id: id.into(),
            name: name.into(),
            args: Some(args),
            status: status.into(),
            started_at: at,
            ended_at: Some(at),
        }
    }

    #[test]
    fn detects_file_change_tool_names_case_insensitively() {
        for name in [
            "write",
            "Write",
            "write_file",
            "edit",
            "edit_file",
            "apply_patch",
            "str_replace",
            "str_replace_editor",
            "replace",
        ] {
            assert!(is_file_change_tool(name), "{name} 应识别为文件修改工具");
        }
        for name in ["read", "bash", "grep", "task", "write_more"] {
            assert!(!is_file_change_tool(name), "{name} 不应识别为文件修改工具");
        }
    }

    #[test]
    fn extracts_sloppy_open_paths_and_stops_at_terminator() {
        let input = "@@:begin\n@@:open src/main.rs\n@@:rep\n-old\n+new\n@@:open src/lib.rs\n@@:end\n@@:open ignored.rs";
        assert_eq!(
            extract_edit_input_paths(input),
            vec!["src/main.rs".to_string(), "src/lib.rs".to_string()]
        );
        assert_eq!(
            extract_edit_input_paths("@@:begin\n@@:open src/main.rs all"),
            Vec::<String>::new()
        );
        assert_eq!(
            extract_edit_input_paths("@@:begin\n@@:open \"a b.rs\""),
            vec!["a b.rs".to_string()]
        );
    }

    #[test]
    fn extracts_apply_patch_and_hashline_paths() {
        let patch = "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-x\n+y\n*** Add File: src/b.rs\n+hello\n*** Move to: src/c.rs\n*** End Patch";
        assert_eq!(
            extract_edit_input_paths(patch),
            vec![
                "src/a.rs".to_string(),
                "src/b.rs".to_string(),
                "src/c.rs".to_string()
            ]
        );

        let hashline = "[src/a.rs#A1F0]\nPUT 12\n[src/b.rs#00ff]\nMV src/c.rs";
        assert_eq!(
            extract_edit_input_paths(hashline),
            vec![
                "src/a.rs".to_string(),
                "src/b.rs".to_string(),
                "src/c.rs".to_string()
            ]
        );
    }

    #[test]
    fn extracts_historical_sloppy_edit_file_paths() {
        let input = "*** Edit File: src/a.rs all\n@@:rep\n-a\n+b";
        assert_eq!(extract_edit_input_paths(input), vec!["src/a.rs".to_string()]);
    }

    #[test]
    fn counts_sloppy_added_lines_only_inside_edit_bodies() {
        let input = "@@:begin\n@@:open a.rs\n@@:rep\n-old\n+new1\n+new2\n@@:open b.rs\n@@:after\n+new3\n@@:end\n+ignored";
        // 对齐 Tauri 口径：操作体（@@:rep / @@:after 等）内的每一行都计数，终止行之后不算。
        assert_eq!(count_sloppy_added_lines(input), 4);
        assert_eq!(count_sloppy_added_lines("plain text"), 0);
    }

    #[test]
    fn resolves_targets_under_workspace_and_rejects_unsafe_paths() {
        let roots = vec!["G:/work/app".to_string(), "G:/shared".to_string()];
        assert_eq!(
            session_file_target("src/main.rs", &roots),
            Some(("G:/work/app".into(), "src/main.rs".into()))
        );
        assert_eq!(
            session_file_target("g:\\work\\app\\src\\lib.rs", &roots),
            Some(("G:/work/app".into(), "src/lib.rs".into()))
        );
        // 相对路径只认第一个根目录；绝对路径可命中附加目录。
        assert_eq!(
            session_file_target("G:/shared/a.rs", &roots),
            Some(("G:/shared".into(), "a.rs".into()))
        );
        for bad in [
            "",
            "src/",
            "https://example.com/a.rs",
            "//server/share/a.rs",
            "~/a.rs",
            "src/*.rs",
            "../secret.rs",
            "src/../secret.rs",
            "G:/other/a.rs",
        ] {
            assert_eq!(session_file_target(bad, &roots), None, "{bad} 应被拒绝");
        }
    }

    #[test]
    fn collects_dedupes_and_orders_tool_changes() {
        let roots = vec!["G:/work/app".to_string()];
        let tools = vec![
            tool("c1", "edit", json!({"file_path": "src/a.rs"}), "success", 100),
            tool("c2", "write", json!({"file_path": "src/b.rs"}), "success", 200),
            tool("c3", "edit", json!({"file_path": "src/a.rs"}), "error", 300),
            tool("c4", "read", json!({"file_path": "src/c.rs"}), "success", 400),
            tool("c5", "edit", json!({"input": "no path here"}), "success", 500),
            FileChangeTool {
                id: "c6".into(),
                name: "edit".into(),
                args: Some(json!({"file_path": "src/a.rs"})),
                status: "running".into(),
                started_at: 600,
                ended_at: None,
            },
        ];
        let result = collect_tool_changes(&tools, &roots, "main");
        assert_eq!(result.unmatched, 1);
        assert_eq!(result.changes.len(), 2);
        assert_eq!(result.changes[0].path, "src/a.rs");
        assert_eq!(result.changes[0].count, 2);
        assert_eq!(result.changes[0].status, "error");
        assert_eq!(result.changes[0].last_at, 300);
        assert_eq!(result.changes[0].kind, "modified");
        assert_eq!(result.changes[1].path, "src/b.rs");
        assert_eq!(result.changes[1].kind, "added");
    }

    #[test]
    fn supports_edits_array_and_sloppy_input_payloads() {
        let roots = vec!["G:/work/app".to_string()];
        let edits = tool(
            "c1",
            "edit",
            json!({"edits": [{"file_path": "src/a.rs"}, {"path": "src/b.rs"}]}),
            "success",
            10,
        );
        let sloppy = tool(
            "c2",
            "edit",
            json!({"input": "@@:begin\n@@:open src/c.rs\n@@:rep\n-a\n+b"}),
            "success",
            20,
        );
        let result = collect_tool_changes(&[edits, sloppy], &roots, "main");
        let paths: Vec<&str> = result.changes.iter().map(|item| item.path.as_str()).collect();
        assert_eq!(paths, vec!["src/c.rs", "src/a.rs", "src/b.rs"]);
    }

    #[test]
    fn collects_subagent_tools_across_tool_result_pages() {
        let messages = vec![
            json!({
                "role": "assistant",
                "timestamp": 1_700_000_000_000_i64,
                "content": [
                    {"type": "text", "text": "改一下"},
                    {"type": "toolCall", "id": "t1", "name": "edit", "arguments": {"file_path": "src/a.rs"}},
                    {"type": "toolCall", "id": "t2", "name": "write", "arguments": {"file_path": "src/b.rs"}}
                ]
            }),
            json!({"role": "toolResult", "toolCallId": "t1", "content": "failed", "isError": true, "timestamp": 1_700_000_001_000_i64}),
            json!({"role": "toolResult", "toolCallId": "t2", "content": "ok", "timestamp": 1_700_000_002_000_i64}),
        ];
        let tools = collect_subagent_tools(&messages);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].id, "t1");
        assert_eq!(tools[0].status, "error");
        assert_eq!(tools[0].ended_at, Some(1_700_000_001_000));
        assert_eq!(tools[1].status, "success");
        assert_eq!(tools[1].ended_at, Some(1_700_000_002_000));

        let roots = vec!["G:/work/app".to_string()];
        let changes = collect_tool_changes(&tools, &roots, "main");
        assert_eq!(changes.changes.len(), 2);
    }

    #[test]
    fn merges_subagent_changes_with_source_label() {
        let main = SessionChanges {
            changes: vec![SessionFileChange {
                path: "src/a.rs".into(),
                root: "G:/work/app".into(),
                kind: "modified".into(),
                source: "main".into(),
                count: 1,
                first_at: 100,
                last_at: 100,
                status: "success".into(),
                tool_call_id: "m1".into(),
            }],
            unmatched: 1,
        };
        let sub = SessionChanges {
            changes: vec![
                SessionFileChange {
                    path: "src/a.rs".into(),
                    root: "G:/work/app".into(),
                    kind: "modified".into(),
                    source: "main".into(),
                    count: 2,
                    first_at: 50,
                    last_at: 200,
                    status: "error".into(),
                    tool_call_id: "s1".into(),
                },
                SessionFileChange {
                    path: "src/b.rs".into(),
                    root: "G:/work/app".into(),
                    kind: "added".into(),
                    source: "main".into(),
                    count: 1,
                    first_at: 150,
                    last_at: 150,
                    status: "success".into(),
                    tool_call_id: "s2".into(),
                },
            ],
            unmatched: 2,
        };
        let merged = merge_subagent_changes(&main, &sub, "sub-1:探查");
        assert_eq!(merged.unmatched, 3);
        assert_eq!(merged.changes.len(), 2);
        assert_eq!(merged.changes[0].count, 3);
        assert_eq!(merged.changes[0].first_at, 50);
        assert_eq!(merged.changes[0].last_at, 200);
        assert_eq!(merged.changes[0].status, "error");
        assert_eq!(merged.changes[1].source, "subagent:sub-1:探查");
    }
}
