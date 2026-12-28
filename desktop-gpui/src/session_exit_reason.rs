//! 会话进程异常退出原因归类（对齐 Tauri `session-exit-reason.ts`）。
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExitReason {
    StdinDisconnected,
    RuntimeOutdated,
    OmpNotInstalled,
    ModelNotFound,
    SessionModelMissing,
    SessionNotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SessionFallback {
    Model,
    SessionModel,
    Resume,
}

const SOURCE_FRAME_MARKER: &str = "|";

fn lower(text: &str) -> String {
    text.to_lowercase()
}

/// 识别退出原因；判定顺序即特异度顺序（stdin 故障压过参数类，环境故障压过模型/会话类）。
pub fn classify_omp_exit(stderr: &str) -> Option<ExitReason> {
    if stderr.is_empty() {
        return None;
    }
    let lowered = lower(stderr);
    if ["enotconn", "socket is not connected", "readpipedinput", "piped stdin"]
        .iter()
        .any(|needle| lowered.contains(needle))
    {
        return Some(ExitReason::StdinDisconnected);
    }
    if stderr.contains("Bun runtime must be >=") {
        return Some(ExitReason::RuntimeOutdated);
    }
    if lowered.contains("not recognized as an internal or external command")
        || stderr.contains("不是内部或外部命令")
        || stderr.contains("不是可运行的程序")
    {
        return Some(ExitReason::OmpNotInstalled);
    }
    if has_quoted_phrase(stderr, "Model \"", "\" not found") {
        return Some(ExitReason::ModelNotFound);
    }
    if stderr.contains("Could not restore model") {
        return Some(ExitReason::SessionModelMissing);
    }
    if has_quoted_phrase(stderr, "Session \"", "\" not found") {
        return Some(ExitReason::SessionNotFound);
    }
    None
}

fn has_quoted_phrase(text: &str, prefix: &str, suffix: &str) -> bool {
    let mut rest = text;
    while let Some(start) = rest.find(prefix) {
        rest = &rest[start + prefix.len()..];
        if let Some(end) = rest.find(suffix) {
            let inner = &rest[..end];
            if !inner.trim().is_empty() && !inner.contains('\n') {
                return true;
            }
        } else {
            return false;
        }
    }
    false
}

/// 从 `Could not restore model <provider>/<id>` 取回原始模型名（限 provider/id 形态）。
pub fn restore_failed_model(stderr: &str) -> String {
    let marker = "Could not restore model ";
    let Some(start) = stderr.find(marker) else {
        return String::new();
    };
    let rest = &stderr[start + marker.len()..];
    let raw: String = rest
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '/'))
        .collect();
    let trimmed = raw.trim_matches('/');
    let mut parts = trimmed.split('/');
    let provider = parts.next().unwrap_or_default();
    let has_id = parts.next().is_some_and(|id| !id.is_empty());
    if provider.is_empty() || !has_id {
        return String::new();
    }
    trimmed.to_string()
}

/// 启动失败后的回退决策：三种回退各自独立、每次打开链只触发一次。
pub fn pick_session_fallback(
    reason: Option<ExitReason>,
    tried: &BTreeSet<SessionFallback>,
    fallback_model: &str,
    usable_recorded: &str,
) -> Option<SessionFallback> {
    match reason {
        Some(ExitReason::ModelNotFound) => {
            (!tried.contains(&SessionFallback::Model)).then_some(SessionFallback::Model)
        }
        Some(ExitReason::SessionModelMissing) => {
            if tried.contains(&SessionFallback::SessionModel) {
                None
            } else if !fallback_model.trim().is_empty() || !usable_recorded.trim().is_empty() {
                Some(SessionFallback::SessionModel)
            } else {
                None
            }
        }
        Some(ExitReason::SessionNotFound) => {
            (!tried.contains(&SessionFallback::Resume)).then_some(SessionFallback::Resume)
        }
        _ => None,
    }
}

/// 每次应用生命周期内，安装/修复引导只弹一次。
#[derive(Clone, Debug, Default)]
pub struct ExitGuideState {
    shown: HashSet<ExitReason>,
}

impl ExitGuideState {
    pub fn should_show(&mut self, reason: ExitReason) -> bool {
        matches!(reason, ExitReason::OmpNotInstalled | ExitReason::RuntimeOutdated)
            && self.shown.insert(reason)
    }

    pub fn reset(&mut self) {
        self.shown.clear();
    }
}

pub fn exit_guidance(reason: ExitReason) -> Option<&'static str> {
    match reason {
        ExitReason::OmpNotInstalled => Some("未在 PATH 中找到 omp，请先安装 omp 后重试"),
        ExitReason::RuntimeOutdated => Some("omp 运行时版本过旧，请更新或修复 omp 后重试"),
        _ => None,
    }
}

fn is_source_frame(line: &str) -> bool {
    let trimmed = line.trim_start();
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    digits > 0
        && trimmed[digits..]
            .trim_start()
            .starts_with(SOURCE_FRAME_MARKER)
}

fn is_hook_log_line(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('[') else {
        return false;
    };
    let Some(end) = rest.find(']') else {
        return false;
    };
    let tag = &rest[..end];
    if tag.is_empty() {
        return false;
    }
    let mut chars = tag.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    if !chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-'))
    {
        return false;
    }
    rest[end + 1..].starts_with(char::is_whitespace)
}

fn has_hook_error_marker(line: &str) -> bool {
    let lowered = lower(line);
    [
        "error", "exception", "warn", "failed", "failure", "fatal", "panic", "timeout", "refused",
        "denied", "econn", "rejection", "错误", "失败", "异常", "拒绝", "超时",
    ]
    .iter()
    .any(|word| lowered.contains(word))
}

fn first_meaningful_line(stderr: &str) -> String {
    stderr
        .lines()
        .map(str::trim)
        .find(|line| {
            !line.is_empty()
                && !is_source_frame(line)
                && (!is_hook_log_line(line) || has_hook_error_marker(line))
        })
        .unwrap_or_default()
        .to_string()
}

/// 取 omp 真正的错误行：优先 `error:` 行，否则跳过源码帧与 hook 信息行的首个非空行。
pub fn error_line(stderr: &str) -> String {
    for line in stderr.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("error:") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    first_meaningful_line(stderr)
}

/// 兜底退出摘要：取错误行，超长按字符截断并补省略号。
pub fn fallback_exit_detail(stderr: &str, limit: usize) -> String {
    let line = error_line(stderr);
    if line.is_empty() || limit == 0 {
        return String::new();
    }
    if line.chars().count() <= limit {
        line
    } else {
        let mut out: String = line.chars().take(limit).collect();
        out.push('…');
        out
    }
}

/// 会话退出提示文案（对齐 Tauri exitWithReason / exitStdinDisconnectedKnownGood / agentExited）。
pub fn exit_text(code: Option<i32>, reason: Option<ExitReason>, detail: &str, omp_version: &str) -> String {
    let code_text = code.map(|value| value.to_string()).unwrap_or_else(|| "?".into());
    if detail.trim().is_empty() && matches!(reason, Some(ExitReason::SessionNotFound)) {
        return "原历史会话不存在（可能已被删除），已自动新建会话".into();
    }
    if reason == Some(ExitReason::StdinDisconnected) {
        let version = if omp_version.trim().is_empty() {
            "未知版本"
        } else {
            omp_version.trim()
        };
        return format!(
            "会话进程已退出（code {code_text}）：应用启动会话时切断了 omp {version} 的输入通道，与 omp 版本无关。"
        );
    }
    match reason.and_then(exit_guidance) {
        Some(guidance) if !detail.trim().is_empty() => {
            format!("会话进程已退出（code {code_text}）：{}（{detail}）", guidance)
        }
        Some(guidance) => format!("会话进程已退出（code {code_text}）：{guidance}"),
        None if !detail.trim().is_empty() => {
            format!("会话进程已退出（code {code_text}）：{detail}")
        }
        None => format!("会话进程已退出（code {code_text}）"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tried(items: &[SessionFallback]) -> BTreeSet<SessionFallback> {
        items.iter().copied().collect()
    }

    #[test]
    fn classify_omp_exit识别全部已知故障且遵循特异度顺序() {
        assert_eq!(
            classify_omp_exit("Error: ENOTCONN socket is not connected while reading piped stdin"),
            Some(ExitReason::StdinDisconnected)
        );
        assert_eq!(
            classify_omp_exit("Bun runtime must be >= 1.2.0, but found 1.1.0"),
            Some(ExitReason::RuntimeOutdated)
        );
        assert_eq!(
            classify_omp_exit("'omp' 不是内部或外部命令，也不是可运行的程序"),
            Some(ExitReason::OmpNotInstalled)
        );
        assert_eq!(
            classify_omp_exit("'omp' is not recognized as an internal or external command"),
            Some(ExitReason::OmpNotInstalled)
        );
        assert_eq!(
            classify_omp_exit("error: Model \"foo/bar\" not found"),
            Some(ExitReason::ModelNotFound)
        );
        assert_eq!(
            classify_omp_exit("error: Could not restore model stepFun/step-5-preview"),
            Some(ExitReason::SessionModelMissing)
        );
        assert_eq!(
            classify_omp_exit("error: Session \"abc\" not found"),
            Some(ExitReason::SessionNotFound)
        );
        assert_eq!(classify_omp_exit("something unexpected"), None);
        assert_eq!(classify_omp_exit(""), None);
        // stdin 故障压过参数类
        assert_eq!(
            classify_omp_exit("ENOTCONN ... Model \"x\" not found"),
            Some(ExitReason::StdinDisconnected)
        );
        // 不是命令找不到时不误判
        assert_eq!(classify_omp_exit("model not found, command failed"), None);
    }

    #[test]
    fn restore_failed_model只接受_provider_id_形态() {
        assert_eq!(
            restore_failed_model("error: Could not restore model stepFun/step-5-preview\nstack"),
            "stepFun/step-5-preview"
        );
        assert_eq!(
            restore_failed_model("error: Could not restore model openrouter/inclusionai/ling-3.1-flash"),
            "openrouter/inclusionai/ling-3.1-flash"
        );
        assert_eq!(restore_failed_model("error: Could not restore model broken"), "");
        assert_eq!(restore_failed_model("nothing"), "");
    }

    #[test]
    fn pick_session_fallback每类回退只触发一次() {
        assert_eq!(
            pick_session_fallback(Some(ExitReason::ModelNotFound), &tried(&[]), "", ""),
            Some(SessionFallback::Model)
        );
        assert_eq!(
            pick_session_fallback(
                Some(ExitReason::ModelNotFound),
                &tried(&[SessionFallback::Model]),
                "",
                ""
            ),
            None
        );
        assert_eq!(
            pick_session_fallback(Some(ExitReason::SessionNotFound), &tried(&[]), "", ""),
            Some(SessionFallback::Resume)
        );
        assert_eq!(
            pick_session_fallback(
                Some(ExitReason::SessionNotFound),
                &tried(&[SessionFallback::Resume]),
                "",
                ""
            ),
            None
        );
        assert_eq!(
            pick_session_fallback(Some(ExitReason::SessionModelMissing), &tried(&[]), "", ""),
            None,
            "既没有默认模型也没有可用记录模型时不能回退"
        );
        assert_eq!(
            pick_session_fallback(
                Some(ExitReason::SessionModelMissing),
                &tried(&[]),
                "p/default",
                ""
            ),
            Some(SessionFallback::SessionModel)
        );
        assert_eq!(
            pick_session_fallback(
                Some(ExitReason::SessionModelMissing),
                &tried(&[SessionFallback::SessionModel]),
                "p/default",
                "p/a"
            ),
            None
        );
        assert_eq!(
            pick_session_fallback(Some(ExitReason::RuntimeOutdated), &tried(&[]), "p/a", ""),
            None
        );
    }

    #[test]
    fn 安装与运行时修复引导每生命周期只出现一次() {
        let mut guide = ExitGuideState::default();
        assert!(guide.should_show(ExitReason::OmpNotInstalled));
        assert!(!guide.should_show(ExitReason::OmpNotInstalled), "同生命周期不重复引导");
        assert!(guide.should_show(ExitReason::RuntimeOutdated));
        assert!(!guide.should_show(ExitReason::RuntimeOutdated));
        assert!(!guide.should_show(ExitReason::ModelNotFound), "模型类不需要安装引导");
        guide.reset();
        assert!(guide.should_show(ExitReason::OmpNotInstalled), "新生命周期重新允许");
        assert!(exit_guidance(ExitReason::OmpNotInstalled).is_some());
        assert!(exit_guidance(ExitReason::RuntimeOutdated).is_some());
    }

    #[test]
    fn fallback_exit_detail跳过源码帧与_hook_信息行并截断二百字() {
        let stderr = "1 | (function (stream, autoAllocateChunkSize) {\n[mem0-bridge] recall 注入 4 条\n34242 | del _make_archive\nerror: Could not restore model p/m";
        assert_eq!(fallback_exit_detail(stderr, 200), "Could not restore model p/m");
        let hook_only = "1 | source frame\n[mem0-bridge] recall 注入 4 条";
        assert_eq!(fallback_exit_detail(hook_only, 200), "");
        let long = format!("error: {}", "错".repeat(250));
        let detail = fallback_exit_detail(&long, 200);
        assert_eq!(detail.chars().count(), 201);
        assert!(detail.ends_with('…'));
        let with_error_marker = "[plugin] error: failed to load";
        assert_eq!(fallback_exit_detail(with_error_marker, 200), "[plugin] error: failed to load");
    }

    #[test]
    fn 退出提示文案覆盖_stdin_已知缺陷与通用退出() {
        assert!(
            exit_text(
                Some(1),
                Some(ExitReason::StdinDisconnected),
                "",
                "19.8.0"
            )
            .contains("切断了 omp 19.8.0 的输入通道")
        );
        assert_eq!(
            exit_text(Some(2), Some(ExitReason::SessionNotFound), "", ""),
            "原历史会话不存在（可能已被删除），已自动新建会话"
        );
        assert_eq!(
            exit_text(Some(3), None, "boom", ""),
            "会话进程已退出（code 3）：boom"
        );
        assert_eq!(exit_text(Some(0), None, "", ""), "会话进程已退出（code 0）");
    }
}
