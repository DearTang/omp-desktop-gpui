//! 上下文守卫：越界判定、压缩/交接 RPC 标签与 no-op 识别（对应 Tauri `context-guard.ts`）。

use serde_json::Value;

/// 压缩 RPC 标签（`Workbench::drain_updates` 据此识别结果）。
pub const COMPACT_TAG: &str = "context-compact";
/// 交接 RPC 标签。
pub const HANDOFF_TAG: &str = "context-handoff";

/// omp 在无可压缩内容时返回的固定文案（`context-guard.ts` 的 COMPACT_NOOP_MARKERS）。
pub const COMPACT_NOOP_MARKERS: [&str; 3] = [
    "Nothing to compact (no messages yet)",
    "Nothing to compact (session too small)",
    "Nothing to compact (session too small or already rolled over)",
];

pub fn effective_window_of(context_window: u64) -> u64 {
    context_window
}

pub fn is_context_overflow(context_tokens: u64, window: u64) -> bool {
    window > 0 && context_tokens > window
}

pub fn session_context_overflow(context_tokens: Option<u64>, context_window: Option<u64>) -> bool {
    is_context_overflow(
        context_tokens.unwrap_or(0),
        effective_window_of(context_window.unwrap_or(0)),
    )
}

pub fn is_compact_no_op_error(error: &str) -> bool {
    let text = error.trim();
    COMPACT_NOOP_MARKERS
        .iter()
        .any(|marker| text.contains(marker))
}

/// 压缩前置条件：会话空闲且未在压缩中。
pub fn can_compact(busy: bool, compacting: bool) -> bool {
    !busy && !compacting
}

/// 交接文档保存路径（omp `handoff` 响应 `{ savedPath }`）。
pub fn handoff_saved_path(result: &Value) -> Option<String> {
    result
        .get("savedPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompactOutcome {
    Compressed,
    NoOp,
    Failed(String),
}

/// 把 `compact` RPC 结果归并成 UI 提示（no-op 不算错误）。
pub fn compact_outcome(result: &Result<Value, String>) -> CompactOutcome {
    match result {
        Ok(_) => CompactOutcome::Compressed,
        Err(error) if is_compact_no_op_error(error) => CompactOutcome::NoOp,
        Err(error) => CompactOutcome::Failed(error.clone()),
    }
}

pub fn compact_notice(outcome: &CompactOutcome) -> String {
    match outcome {
        CompactOutcome::Compressed => "上下文已压缩".to_string(),
        CompactOutcome::NoOp => "当前会话无需压缩".to_string(),
        CompactOutcome::Failed(error) => format!("压缩失败：{error}"),
    }
}

pub fn handoff_notice(result: &Result<Value, String>) -> String {
    match result {
        Ok(value) => match handoff_saved_path(value) {
            Some(path) => format!("交接文档已保存：{path}"),
            None => "交接完成".to_string(),
        },
        Err(error) => format!("交接失败：{error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn overflow_requires_positive_window_and_more_tokens() {
        assert!(!is_context_overflow(1000, 0));
        assert!(!is_context_overflow(1000, 1000));
        assert!(is_context_overflow(1001, 1000));
        assert!(session_context_overflow(Some(200), Some(100)));
        assert!(!session_context_overflow(None, Some(100)));
        assert!(!session_context_overflow(Some(200), None));
    }

    #[test]
    fn noop_markers_match_trimmed_error() {
        for marker in COMPACT_NOOP_MARKERS {
            assert!(is_compact_no_op_error(&format!("  RPC 失败：{marker} ")));
        }
        assert!(!is_compact_no_op_error("请求超时"));
        let outcome = compact_outcome(&Err(format!("error: {}", COMPACT_NOOP_MARKERS[1])));
        assert_eq!(outcome, CompactOutcome::NoOp);
        assert_eq!(compact_notice(&outcome), "当前会话无需压缩");
        assert_eq!(
            compact_notice(&compact_outcome(&Ok(json!({})))),
            "上下文已压缩"
        );
        assert_eq!(
            compact_notice(&compact_outcome(&Err("boom".into()))),
            "压缩失败：boom"
        );
    }

    #[test]
    fn handoff_notice_reports_saved_path() {
        let ok = Ok(json!({"savedPath": " D:/docs/handoff.md "}));
        assert_eq!(handoff_notice(&ok), "交接文档已保存：D:/docs/handoff.md");
        assert_eq!(handoff_notice(&Ok(json!({}))), "交接完成");
        assert_eq!(handoff_notice(&Err("bad".into())), "交接失败：bad");
    }

    #[test]
    fn can_compact_rejects_busy_or_compacting() {
        assert!(can_compact(false, false));
        assert!(!can_compact(true, false));
        assert!(!can_compact(false, true));
    }
}
