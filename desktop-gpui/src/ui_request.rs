//! 扩展 UI 请求（`extension_ui_request`）方法识别、应答字段映射与展示层汉化。
//!
//! 协议是单向 `extension_ui_response`，字段结构按 docs/22 §6：
//! confirm → `{confirmed}`；取消 → `{cancelled:true}`；input/editor/select → `{value}`；
//! ask → `{answers}`；form → `{data}`。
//!
//! 引擎审批正文是英文模板（`Allow tool: X / Reason: … / Command: …`），
//! 对齐 Tauri `UiRequestDialog.vue` 的口径：只在显示层翻译已知行首前缀，
//! 选项显示中文但回发的仍是引擎原始 value。

use serde_json::{json, Value};

pub const ASK_OTHER_LABEL: &str = "其他（自定义回答）";
/// omp 的 ask/select 工具追加在选项末尾的自由回答哨兵（原文）。
pub const OMP_OTHER_LABEL: &str = "Other (type your own)";

/// 从请求帧提取 request id：`id` 优先，兼容 `requestId`。
pub fn request_id(request: &Value) -> String {
    request
        .get("id")
        .or_else(|| request.get("requestId"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// 把协议方法归一到六类弹窗；未知方法按 confirm 处理。
pub fn method_of(request: &Value) -> &'static str {
    match request.get("method").and_then(Value::as_str).unwrap_or_default() {
        "select" => "select",
        "confirm" => "confirm",
        "input" => "input",
        "editor" => "editor",
        "ask" => "ask",
        "form" => "form",
        _ => "confirm",
    }
}

pub fn confirm_fields(confirmed: bool) -> Value {
    json!({ "confirmed": confirmed })
}

/// 取消（Esc/关闭）统一只带 `cancelled:true`，不附带方法的空值。
pub fn cancel_fields(_method: &str) -> Value {
    json!({ "cancelled": true })
}

pub fn value_fields(value: impl Into<String>) -> Value {
    json!({ "value": value.into() })
}

pub fn ask_fields(answers: Value) -> Value {
    json!({ "answers": answers })
}

pub fn form_fields(data: Value) -> Value {
    json!({ "data": data })
}

/// 去掉 ANSI 转义序列（omp 的 theme 前缀等）并 trim。
pub fn clean_option_label(label: &str) -> String {
    let mut clean = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if ch != '\r' {
            clean.push(ch);
        }
    }
    clean.trim().to_string()
}

/// 收卷行（omp 18 "Next →" / 19 "✓ Done selecting"）：勾完提交的动作行。
pub fn is_done_option(label: &str) -> bool {
    let clean = clean_option_label(label);
    clean == "Next →" || clean.ends_with("Done selecting")
}

/// ask/select 工具追加的「Other (type your own)」哨兵项。
pub fn is_other_option(label: &str) -> bool {
    let clean = clean_option_label(label);
    clean == OMP_OTHER_LABEL || clean.starts_with("Other (type your own")
}

fn strip_prefix_ci<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    if line.len() < prefix.len() {
        return None;
    }
    if line
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    {
        Some(&line[prefix.len()..])
    } else {
        None
    }
}

fn strip_label_prefix<'a>(line: &'a str, labels: &[&str]) -> Option<&'a str> {
    for label in labels {
        if let Some(rest) = strip_prefix_ci(line, label) {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('：')) {
                return Some(rest.trim_start());
            }
            // 冒号前可能有空格：`Command :`。
            if let Some(rest) = rest.trim_start().strip_prefix(':').or_else(|| rest.strip_prefix('：')) {
                return Some(rest.trim_start());
            }
        }
    }
    None
}

/// 正文一行：命中的前缀给中文标签，`text` 保留冒号后的原文；未命中时 label 为空。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageLine {
    /// 行类型：`tool` / `origin` / `reason` / `command` / `path` / `file` /
    /// `url` / `content` / `code` / `pattern` / 空串（未识别）。
    pub kind: &'static str,
    pub label: &'static str,
    pub text: String,
}

pub fn parse_message_lines(message: &str) -> Vec<MessageLine> {
    message
        .split('\n')
        .map(|raw| {
            let line = raw.trim_end_matches('\r');
            let trimmed = line.trim_start();
            if let Some(rest) = strip_prefix_ci(trimmed, "Origin") {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('：')) {
                    let rest = rest.trim_start();
                    if strip_prefix_ci(rest, "MCP server tool").is_some() {
                        let tail = &rest["MCP server tool".len()..];
                        return MessageLine {
                            kind: "origin",
                            label: "来源：MCP 服务器工具",
                            text: tail.trim_start().to_string(),
                        };
                    }
                }
            }
            let tool_prefixes = ["Allow tool", "Approve tool"];
            if let Some(rest) = strip_label_prefix(trimmed, &tool_prefixes) {
                return MessageLine {
                    kind: "tool",
                    label: "允许工具：",
                    text: rest.to_string(),
                };
            }
            const LABELS: [(&str, &str, &str); 8] = [
                ("Reason", "reason", "原因："),
                ("Command", "command", "命令："),
                ("Path", "path", "路径："),
                ("File", "file", "文件："),
                ("URL", "url", "地址："),
                ("Content", "content", "内容："),
                ("Code", "code", "代码："),
                ("Pattern", "pattern", "匹配模式："),
            ];
            for (prefix, kind, label) in LABELS {
                if let Some(rest) = strip_label_prefix(trimmed, &[prefix]) {
                    return MessageLine {
                        kind,
                        label,
                        text: rest.to_string(),
                    };
                }
            }
            MessageLine {
                kind: "",
                label: "",
                text: line.to_string(),
            }
        })
        .collect()
}

/// 审批正文逐行汉化：命中已知前缀才替换行首，尾巴原文保留。
pub fn localized_message(message: &str) -> String {
    parse_message_lines(message)
        .into_iter()
        .map(|line| format!("{}{}", line.label, line.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 审批抬头：工具名 / MCP 标记 / 结构化字段 / 未识别行。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApprovalInfo {
    pub tool: String,
    pub mcp: bool,
    pub details: Vec<MessageLine>,
    pub extra: Vec<MessageLine>,
}

pub fn approval_info(lines: &[MessageLine]) -> ApprovalInfo {
    let tool = lines
        .iter()
        .find(|line| line.kind == "tool")
        .map(|line| line.text.trim().to_string())
        .unwrap_or_default();
    let mcp = lines.iter().any(|line| line.kind == "origin");
    let details = lines
        .iter()
        .filter(|line| {
            !line.kind.is_empty()
                && line.kind != "tool"
                && line.kind != "origin"
                && !line.text.trim().is_empty()
        })
        .cloned()
        .collect();
    let extra = lines
        .iter()
        .filter(|line| line.kind.is_empty() && !line.text.trim().is_empty())
        .cloned()
        .collect();
    ApprovalInfo {
        tool,
        mcp,
        details,
        extra,
    }
}

/// 权限审批态：优先认 omp 19.5.1+ 的显式 `approval: true`，老版本回落正文解析。
pub fn is_approval_request(request: &Value, info: &ApprovalInfo) -> bool {
    request.get("approval").and_then(Value::as_bool) == Some(true) || !info.tool.is_empty()
}

/// 头部标题：审批 →「操作需要授权：工具名」，ask/form →「待用户确认问题」。
pub fn request_title(request: &Value, info: &ApprovalInfo) -> String {
    if !info.tool.is_empty() {
        return format!("操作需要授权：{}", info.tool);
    }
    if request.get("approval").and_then(Value::as_bool) == Some(true) {
        let title = request.get("title").and_then(Value::as_str).unwrap_or("");
        if let Some(rest) = title.strip_prefix("Approve plan ") {
            return format!(
                "批准计划：{}",
                rest.replacen(" and start implementation?", "（是否开始实施）", 1)
            );
        }
        if !title.is_empty() && title != "OMP" {
            return title.to_string();
        }
        return "操作需要授权".into();
    }
    let method = method_of(request);
    if method == "ask" || method == "form" {
        return "待用户确认问题".into();
    }
    request
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.is_empty())
        .unwrap_or("OMP 请求确认")
        .to_string()
}

/// 「Approve bash for this session」这类带工具名的会话级放行；返回工具名。
pub fn session_allow_tool(label: &str) -> Option<String> {
    let clean = clean_option_label(label);
    let lowered = clean.to_ascii_lowercase();
    let rest = lowered
        .strip_prefix("approve ")
        .or_else(|| lowered.strip_prefix("allow "))?;
    let suffix = " for this session";
    if !rest.ends_with(suffix) {
        return None;
    }
    let tool = &clean[clean.len() - rest.len()..clean.len() - suffix.len()];
    let tool = tool.trim();
    (!tool.is_empty()).then(|| tool.to_string())
}

pub fn is_allow_option(label: &str) -> bool {
    let clean = clean_option_label(label).to_ascii_lowercase();
    clean.starts_with("allow") || clean.starts_with("approve")
}

/// 引擎 plan mode 审批弹窗的「按计划执行」选项。
pub fn is_plan_approve_choice(label: &str) -> bool {
    clean_option_label(label).eq_ignore_ascii_case("Approve and execute")
}

/// 引擎 plan mode 审批弹窗的「调整计划」选项。
pub fn is_plan_refine_choice(label: &str) -> bool {
    clean_option_label(label).eq_ignore_ascii_case("Refine plan")
}

fn request_option_labels(request: &Value) -> Vec<String> {
    request
        .get("options")
        .or_else(|| request.get("choices"))
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .map(|option| {
                    option
                        .as_str()
                        .or_else(|| {
                            ["label", "name", "title", "value"]
                                .iter()
                                .find_map(|key| option.get(*key).and_then(Value::as_str))
                        })
                        .unwrap_or_default()
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 引擎 plan mode 的审批弹窗：select + approval:true，选项含「Approve and execute」/「Refine plan」。
pub fn is_plan_approval_request(request: &Value) -> bool {
    method_of(request) == "select"
        && request.get("approval").and_then(Value::as_bool) == Some(true)
        && request_option_labels(request)
            .iter()
            .any(|label| is_plan_approve_choice(label) || is_plan_refine_choice(label))
}

pub fn is_deny_option(label: &str) -> bool {
    let clean = clean_option_label(label).to_ascii_lowercase();
    clean.starts_with("deny") || clean.starts_with("reject")
}

/// 危险选项约定：label 以 ⚠ 开头的项常驻标红。
pub fn is_warning_option(label: &str) -> bool {
    clean_option_label(label).starts_with('⚠')
}

/// 选项显示文案：已知审批词走中文，其余原样（value 回发仍是引擎原文）。
pub fn localize_option_label(label: &str, tool: &str) -> String {
    if is_plan_approve_choice(label) {
        return "按计划执行".into();
    }
    if is_plan_refine_choice(label) {
        return "调整计划".into();
    }
    if is_done_option(label) {
        let clean = clean_option_label(label);
        return if clean == "Next →" {
            "继续".into()
        } else {
            "完成选择".into()
        };
    }
    if let Some(session_tool) = session_allow_tool(label) {
        return format!("本次会话允许 {session_tool}");
    }
    let clean = clean_option_label(label);
    if clean.eq_ignore_ascii_case("Approve") || clean.eq_ignore_ascii_case("Allow") {
        return "本次允许".into();
    }
    if clean.eq_ignore_ascii_case("Deny") || clean.eq_ignore_ascii_case("Reject") {
        return "拒绝".into();
    }
    if is_allow_option(&clean) {
        // 行首前缀兜底：只译动作词，后面的修饰语原样保留（与 Tauri 同口径）。
        let lowered = clean.to_ascii_lowercase();
        let prefix_len = if lowered.starts_with("approve") {
            "approve".len()
        } else {
            "allow".len()
        };
        let tail = clean[prefix_len..].trim();
        return if tail.is_empty() {
            "本次允许".into()
        } else {
            format!("本次允许 {tail}")
        };
    }
    if is_deny_option(&clean) {
        let lowered = clean.to_ascii_lowercase();
        let prefix_len = if lowered.starts_with("reject") {
            "reject".len()
        } else {
            "deny".len()
        };
        let tail = clean[prefix_len..].trim();
        return if tail.is_empty() {
            "拒绝".into()
        } else {
            format!("拒绝 {tail}")
        };
    }
    let _ = tool;
    label.to_string()
}

/// 选项作用范围说明：审批项补一句一次 / 本会话 / 不执行，其余保持原样。
pub fn option_description(
    raw_label: &str,
    explicit: Option<&str>,
    is_approval: bool,
    tool: &str,
) -> String {
    if let Some(description) = explicit.filter(|value| !value.trim().is_empty()) {
        return description.to_string();
    }
    if !is_approval {
        return String::new();
    }
    if is_deny_option(raw_label) {
        return "不执行，把拒绝结果告诉模型".into();
    }
    if let Some(session_tool) = session_allow_tool(raw_label) {
        return format!("本会话内所有 {session_tool} 命令不再询问");
    }
    if is_allow_option(raw_label) {
        return "执行这一条，下次仍会询问".into();
    }
    let _ = tool;
    String::new()
}

/// 选项 value：对象取 `value`/`id`/`name`，否则用 label 本身。
pub fn option_value(option: &Value) -> Option<String> {
    if let Some(label) = option.as_str() {
        return Some(label.to_string());
    }
    ["value", "id", "name", "label", "title"]
        .iter()
        .find_map(|key| option.get(*key).and_then(Value::as_str))
        .map(str::to_string)
}

/// 完全访问（yolo）档兜底：引擎仍发来工具审批 select 时，自动回一个允许项。
///
/// 正常路径下 yolo overlay 会让引擎不弹审批；这里覆盖旧会话/热切档失败等
/// 引擎仍弹窗的场景，避免「界面显示完全访问、却不停弹授权」。
pub fn automatic_approval_fields(request: &Value) -> Option<Value> {
    if method_of(request) != "select" {
        return None;
    }
    let message = request.get("message").and_then(Value::as_str).unwrap_or("");
    let lines = parse_message_lines(message);
    let info = approval_info(&lines);
    if !is_approval_request(request, &info) {
        return None;
    }
    // 引擎 plan 审批的「Approve and execute」是计划确认，不是工具授权，不能自动代选。
    if is_plan_approval_request(request) {
        return None;
    }
    let options = request
        .get("options")
        .or_else(|| request.get("choices"))
        .and_then(Value::as_array)?;
    let mut fallback = None;
    for option in options {
        let label = option
            .as_str()
            .or_else(|| {
                ["label", "name", "title", "value"]
                    .iter()
                    .find_map(|key| option.get(*key).and_then(Value::as_str))
            })
            .unwrap_or_default();
        let Some(value) = option_value(option) else {
            continue;
        };
        if !is_allow_option(label) {
            continue;
        }
        let clean = clean_option_label(label);
        if clean.eq_ignore_ascii_case("Approve") || clean.eq_ignore_ascii_case("Allow") {
            return Some(value_fields(value));
        }
        if fallback.is_none() {
            fallback = Some(value);
        }
    }
    fallback.map(value_fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_six_methods_and_defaults_to_confirm() {
        for method in ["select", "confirm", "input", "editor", "ask", "form"] {
            let request = json!({"id": "r1", "method": method});
            assert_eq!(method_of(&request), method);
            assert_eq!(request_id(&request), "r1");
        }
        assert_eq!(method_of(&json!({"method": "notify"})), "confirm");
        assert_eq!(request_id(&json!({"requestId": "r2"})), "r2");
    }

    #[test]
    fn builds_typed_response_fields() {
        assert_eq!(confirm_fields(true), json!({"confirmed": true}));
        assert_eq!(cancel_fields("confirm"), json!({"cancelled": true}));
        assert_eq!(cancel_fields("select"), json!({"cancelled": true}));
        assert_eq!(value_fields("abc"), json!({"value": "abc"}));
        assert_eq!(value_fields("x"), json!({"value": "x"}));
        assert_eq!(ask_fields(json!({"q1": "a"})), json!({"answers": {"q1": "a"}}));
        assert_eq!(form_fields(json!({"name": "n"})), json!({"data": {"name": "n"}}));
        assert_eq!(ASK_OTHER_LABEL, "其他（自定义回答）");
    }

    #[test]
    fn localizes_approval_message_and_splits_fields() {
        let message = "Allow tool: bash\nReason: approval mode is 'write'\nCommand: dir /b a\nPath: C:\\tmp\\a.txt\nUnknown detail";
        let lines = parse_message_lines(message);
        assert_eq!(lines[0].kind, "tool");
        assert_eq!(lines[0].label, "允许工具：");
        assert_eq!(lines[0].text, "bash");
        assert_eq!(lines[1].label, "原因：");
        assert_eq!(lines[2].label, "命令：");
        assert_eq!(lines[2].text, "dir /b a");
        assert_eq!(lines[3].label, "路径：");
        assert_eq!(lines[4].kind, "");
        assert_eq!(lines[4].text, "Unknown detail");
        let info = approval_info(&lines);
        assert_eq!(info.tool, "bash");
        assert_eq!(info.details.len(), 3);
        assert_eq!(info.extra.len(), 1);
        assert_eq!(
            localized_message(message),
            "允许工具：bash\n原因：approval mode is 'write'\n命令：dir /b a\n路径：C:\\tmp\\a.txt\nUnknown detail"
        );
        let request = json!({"method": "select", "approval": true});
        assert!(is_approval_request(&request, &info));
        assert_eq!(request_title(&request, &info), "操作需要授权：bash");
    }

    #[test]
    fn localizes_approval_options_and_keeps_raw_values() {
        assert_eq!(localize_option_label("Approve", "bash"), "本次允许");
        assert_eq!(localize_option_label("Allow", "bash"), "本次允许");
        assert_eq!(localize_option_label("Deny", "bash"), "拒绝");
        assert_eq!(
            localize_option_label("Approve bash for this session", "bash"),
            "本次会话允许 bash"
        );
        assert_eq!(
            localize_option_label("Allow all", "bash"),
            "本次允许 all"
        );
        assert_eq!(localize_option_label("⚠ 本会话允许", "bash"), "⚠ 本会话允许");
        assert_eq!(
            option_description("Approve", None, true, "bash"),
            "执行这一条，下次仍会询问"
        );
        assert_eq!(
            option_description("Approve bash for this session", None, true, "bash"),
            "本会话内所有 bash 命令不再询问"
        );
        assert_eq!(
            option_description("Deny", None, true, "bash"),
            "不执行，把拒绝结果告诉模型"
        );
        assert_eq!(option_description("Approve", Some("自定义"), true, "bash"), "自定义");
        assert_eq!(option_description("Approve", None, false, "bash"), "");
    }

    #[test]
    fn localizes_engine_plan_approval_dialog() {
        let request = json!({
            "id": "plan-1",
            "method": "select",
            "approval": true,
            "title": "Approve plan \"登录重构\" and start implementation?\n\n## 计划\n1. 改代码",
            "options": ["Approve and execute", "Refine plan"],
            "planFilePath": "local://auth-plan.md"
        });
        assert!(is_plan_approval_request(&request));
        assert_eq!(localize_option_label("Approve and execute", ""), "按计划执行");
        assert_eq!(localize_option_label("Refine plan", ""), "调整计划");
        let lines = parse_message_lines("");
        let info = approval_info(&lines);
        assert_eq!(
            request_title(&request, &info),
            "批准计划：\"登录重构\"（是否开始实施）\n\n## 计划\n1. 改代码"
        );
        // plan 审批是计划确认，yolo 不自动代选。
        assert_eq!(automatic_approval_fields(&request), None);
        assert!(is_plan_approve_choice("Approve and execute"));
        assert!(!is_plan_approve_choice("Refine plan"));
    }

    #[test]
    fn recognizes_done_and_other_options() {
        assert!(is_done_option("Next →"));
        assert!(is_done_option("\u{1b}[32m✓ Done selecting\u{1b}[0m"));
        assert!(is_other_option("Other (type your own)"));
        assert!(!is_other_option("Approve"));
        assert_eq!(clean_option_label("\u{1b}[31mDeny\u{1b}[0m\r"), "Deny");
    }

    #[test]
    fn yolo_auto_answers_only_approval_selects_with_allow_option() {
        let request = json!({
            "id": "r1",
            "method": "select",
            "approval": true,
            "message": "Allow tool: bash\nCommand: echo hi",
            "options": ["Approve", "Approve bash for this session", "Deny"]
        });
        assert_eq!(
            automatic_approval_fields(&request),
            Some(json!({"value": "Approve"}))
        );
        let plain_select = json!({"id": "r2", "method": "select", "message": "选一个", "options": ["A", "B"]});
        assert_eq!(automatic_approval_fields(&plain_select), None);
        let legacy = json!({
            "id": "r3",
            "method": "select",
            "message": "Allow tool:bash\nCommand: x",
            "options": ["Allow", "Deny"]
        });
        assert_eq!(
            automatic_approval_fields(&legacy),
            Some(json!({"value": "Allow"}))
        );
        let labeled = json!({
            "id": "r4",
            "method": "select",
            "approval": true,
            "message": "Allow tool: bash\nCommand: echo hi",
            "options": [{"label": "Deny"}, {"title": "Approve"}]
        });
        assert_eq!(
            automatic_approval_fields(&labeled),
            Some(json!({"value": "Approve"}))
        );
    }
}
