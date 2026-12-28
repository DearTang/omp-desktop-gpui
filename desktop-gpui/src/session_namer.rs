//! 会话自动命名：把用户首条消息总结成不超过 [`AUTO_TITLE_LENGTH`] 字的会话标题。
//!
//! 对齐 Tauri 版 `services/omp/session-namer.ts` + `use-workbench-sessions.ts` 的
//! `autoNameSession`：优先让模型总结（概括用户真正想解决的问题），总结失败 /
//! 超时回落到「截取正文前 N 字」。
//!
//! 斜杠命令的处理口径（与 Tauri 不同，按本仓需求）：
//! - 正文里出现的 `/xxx` 片段统一剔除后再命名；
//! - 整条消息只有斜杠命令时，命令本身（如 `/compact`）就是会话名。

/// 标题长度上限（**唯一真源**）。
///
/// 三处必须同口径，改这一个常量即可（提示词与截取式兜底都从它取数）：
/// - 送给模型的提示词（`{n}` 插值，见 [`name_instruction`]）；
/// - 模型没守住约束时的字符截断兜底；
/// - 总结失败时由调用方执行的截取式命名。
pub const AUTO_TITLE_LENGTH: usize = 20;

/// 一次性会话的只读工具白名单：命名不需要任何工具，只留 `read`。
pub const NAME_ALLOWED_TOOLS: [&str; 1] = ["read"];

/// 命名用的一次性会话 CLI 旗标：不落盘、不带上下文/规则/技能/扩展/LSP。
///
/// 不带项目上下文是刻意的：否则模型会被 AGENTS.md 与插件指令带跑，答非所问。
pub const NAME_CLI_FLAGS: [&str; 7] = [
    "--no-context-files",
    "--no-rules",
    "--no-skills",
    "--no-extensions",
    "--no-lsp",
    "--no-session",
    "--no-title",
];

/// 送给模型的命名指令（长度上限由 [`AUTO_TITLE_LENGTH`] 插值）。
pub fn name_instruction() -> String {
    format!(
        "请把下面的用户消息总结成一个不超过 {AUTO_TITLE_LENGTH} 个字的会话标题。要求：概括用户真正想解决的问题，用名词性短语，不要句号、引号、前缀（如「标题：」）或任何解释。只输出标题本身。消息内容如下：\n"
    )
}

/// 去掉模型偶尔加的代码块/引号包裹与换行，标题必须是一行。
fn sanitize_title(text: &str) -> String {
    let trimmed = text.trim();
    let body = match trimmed.strip_prefix("```") {
        Some(rest) => match rest.split_once('\n') {
            Some((_, tail)) => tail.trim_end_matches("```").trim(),
            None => trimmed,
        },
        None => trimmed,
    };
    let chars: Vec<char> = body.chars().collect();
    let unwrapped = if chars.len() > 1 {
        let first = chars[0];
        let last = chars[chars.len() - 1];
        let is_open = matches!(first, '"' | '\'' | '“' | '「' | '『');
        let is_close = matches!(last, '"' | '\'' | '”' | '」' | '』');
        if is_open && is_close {
            chars[1..chars.len() - 1].iter().collect()
        } else {
            body.to_string()
        }
    } else {
        body.to_string()
    };
    // 标题只能是一行：模型常用换行折行输出，逐行拼接后再统一折叠空白。
    unwrapped
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// 清洗模型回答并截断到长度上限；空回答 / 单字符残片返回空串。
pub fn sanitize_model_title(answer: &str) -> String {
    let title = sanitize_title(answer);
    if title.chars().count() < 2 {
        return String::new();
    }
    title.chars().take(AUTO_TITLE_LENGTH).collect()
}

/// 一个 token 是不是斜杠命令（`/compact`、`/mcp`）。
fn is_command_token(token: &str) -> bool {
    let Some(name) = token.strip_prefix('/') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

/// 整条消息是不是「只有斜杠命令」（命令 + 可选的一个子命令）。
///
/// 命中时命令本身（含子命令）就是会话名，不再剔除、不再问模型。
pub fn is_command_only_message(text: &str) -> bool {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    match tokens.as_slice() {
        [command] => is_command_token(command),
        [command, sub] => is_command_token(command) && !sub.starts_with('/'),
        _ => false,
    }
}

/// 剔除正文里的斜杠命令片段（`/compact`、`/mcp list` 之类）。
///
/// 规则：
/// - `/` 出现在词首（前面是空白或行首）时，其后连续的字母 / 数字 / `-` `_` 视为命令名，
///   连同其后紧跟的空白一起剔除；
/// - `路径/子目录`、`https://…` 这类中间的 `/` 不剔除（前面不是空白）。
///
/// 剔除后返回 (正文, 是否整条消息只有命令)。
pub fn strip_slash_commands(text: &str) -> (String, bool) {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    let mut removed_any = false;
    let mut body_has_content = false;
    while index < chars.len() {
        let current = chars[index];
        if current == '/' && (index == 0 || chars[index - 1].is_whitespace()) {
            let mut end = index + 1;
            while end < chars.len()
                && (chars[end].is_ascii_alphanumeric() || chars[end] == '-' || chars[end] == '_')
            {
                end += 1;
            }
            if end > index + 1 && (end == chars.len() || chars[end].is_whitespace()) {
                let mut after = end;
                while after < chars.len() && chars[after].is_whitespace() {
                    after += 1;
                }
                removed_any = true;
                index = after;
                continue;
            }
        }
        if !current.is_whitespace() {
            body_has_content = true;
        }
        out.push(current);
        index += 1;
    }
    let body = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let only_commands = removed_any && !body_has_content;
    (body, only_commands)
}

/// 会话名截取（兜底）：折叠空白后取前 [`AUTO_TITLE_LENGTH`] 个字。
pub fn title_from_text(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(AUTO_TITLE_LENGTH)
        .collect()
}

/// 从用户首条消息推导会话名。
///
/// - 整条消息只有斜杠命令 → 命令本身就是会话名；
/// - 否则先剔除正文里的斜杠命令片段，再用模型总结的标题（缺失则回落截取正文）。
pub fn derive_title(raw: &str, summarized: Option<&str>) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if is_command_only_message(trimmed) {
        return title_from_text(trimmed);
    }
    let (body, only_commands) = strip_slash_commands(trimmed);
    if only_commands {
        return title_from_text(trimmed);
    }
    if body.is_empty() {
        return String::new();
    }
    if let Some(title) = summarized
        .map(sanitize_model_title)
        .filter(|title| !title.is_empty())
    {
        return title;
    }
    title_from_text(&body)
}

/// 命名用的一次性会话指令：指令 + 用户消息正文。
pub fn build_instruction(body: &str) -> String {
    format!("{}{body}", name_instruction())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 斜杠命令片段从正文中剔除() {
        let (body, only) = strip_slash_commands("帮我 /compact 一下上下文");
        assert_eq!(body, "帮我 一下上下文");
        assert!(!only);
        // 词中间的斜杠（路径 / URL）不剔除。
        let (body, only) = strip_slash_commands("看下 src/main.rs 和 https://a.b/c");
        assert_eq!(body, "看下 src/main.rs 和 https://a.b/c");
        assert!(!only);
    }

    #[test]
    fn 整条只有命令时命令本身就是会话名() {
        assert!(is_command_only_message("/compact"));
        assert!(is_command_only_message("/mcp list"));
        assert!(!is_command_only_message("帮我 /compact 上下文"));
        assert_eq!(derive_title("/compact", None), "/compact");
        assert_eq!(derive_title("  /mcp list  ", None), "/mcp list");
        assert_eq!(derive_title("/compact 上下文", None), "/compact 上下文");
    }

    #[test]
    fn 总结优先失败回落截取正文() {
        assert_eq!(
            derive_title("修复侧栏红点", Some("修复侧栏红点")),
            "修复侧栏红点"
        );
        // 总结为空（模型没给出可用标题）→ 截取正文。
        assert_eq!(derive_title("修复侧栏红点问题", Some("")), "修复侧栏红点问题");
        // 截取最多 20 字。
        let long = "一".repeat(50);
        assert_eq!(derive_title(&long, None).chars().count(), AUTO_TITLE_LENGTH);
    }

    #[test]
    fn 模型回答清洗掉代码块与引号() {
        assert_eq!(sanitize_model_title("```text\n修复问题\n```"), "修复问题");
        assert_eq!(sanitize_model_title("\"修复问题\""), "修复问题");
        assert_eq!(sanitize_model_title("修复问题\n补充说明"), "修复问题 补充说明");
        // 单字符残片不算标题。
        assert_eq!(sanitize_model_title("o"), "");
        // 超长截断到 20 字。
        assert_eq!(
            sanitize_model_title(&"字".repeat(40)).chars().count(),
            AUTO_TITLE_LENGTH
        );
    }
}
