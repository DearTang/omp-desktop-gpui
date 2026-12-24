//! 轮次（一问一答）统计：耗时与 token 消耗。
//!
//! 纯函数，输入消息流与当前时刻；界面「本轮小结」与顶部状态条共用。

use crate::session_transcript::TranscriptMessage;

#[derive(Debug, Clone, PartialEq)]
pub struct TurnSummary {
    /// 该轮最后一条消息 id，小结行挂在它下面。
    pub anchor_id: String,
    /// 该轮首条用户消息 id。
    pub question_id: String,
    pub start_at: i64,
    pub end_at: i64,
    pub duration_ms: i64,
    /// 轮内 assistant usage 之和；没有用量数据时为 None。
    pub tokens: Option<i64>,
    /// 该轮是否仍在进行（有消息在流式输出或工具仍在运行）。
    pub running: bool,
}

/// 切分轮次：每条 user 消息开启一轮，到下一条 user 之前结束。
///
/// 只有用户消息、尚无回复的轮次不产出小结（等待占位另行展示）。
pub fn compute_turn_summaries(
    messages: &[TranscriptMessage],
    now_ms: i64,
    live: bool,
) -> Vec<TurnSummary> {
    let mut summaries = Vec::new();
    let mut turn: Vec<&TranscriptMessage> = Vec::new();
    let mut question: Option<&TranscriptMessage> = None;
    let flush = |turn: &[&TranscriptMessage],
                 question: Option<&TranscriptMessage>,
                 out: &mut Vec<TurnSummary>| {
        let Some(question) = question else { return };
        let has_reply = turn.iter().any(|m| m.role != "user");
        if !has_reply {
            return;
        }
        let start_at = question.created_at;
        let mut end_at = start_at;
        let mut tokens: Option<i64> = None;
        let mut running = false;
        for message in turn {
            if let Some(completed) = message.completed_at {
                end_at = end_at.max(completed);
            }
            end_at = end_at.max(message.created_at);
            if let Some(duration) = message.duration_ms {
                end_at = end_at.max(message.created_at + duration);
            }
            if message.streaming || message.tool_status.as_deref() == Some("running") {
                running = true;
            }
            if message.role == "assistant" {
                if let Some(used) = message.usage {
                    *tokens.get_or_insert(0) += used;
                }
            }
        }
        if running && live {
            end_at = end_at.max(now_ms);
        }
        let anchor_id = turn
            .last()
            .map(|message| message.id.clone())
            .unwrap_or_else(|| question.id.clone());
        out.push(TurnSummary {
            anchor_id,
            question_id: question.id.clone(),
            start_at,
            end_at,
            duration_ms: (end_at - start_at).max(0),
            tokens,
            running: running && live,
        });
    };
    for message in messages {
        if message.role == "user" {
            flush(&turn, question, &mut summaries);
            turn.clear();
            question = Some(message);
        }
        turn.push(message);
    }
    flush(&turn, question, &mut summaries);
    summaries
}

pub fn sum_turn_duration(turns: &[TurnSummary]) -> i64 {
    turns.iter().map(|turn| turn.duration_ms).sum()
}

pub fn average_tokens_per_second(tokens: i64, elapsed_ms: i64) -> f64 {
    if elapsed_ms <= 0 {
        return 0.0;
    }
    tokens as f64 / (elapsed_ms as f64 / 1000.0)
}

/// 长时长文案（中文口径，未满 1 秒显示「不足 1 秒」）。
pub fn format_duration_long(ms: i64) -> String {
    let total = (ms.max(0) / 1000) as i64;
    if total < 1 {
        return "不足 1 秒".into();
    }
    let days = total / 86_400;
    let hours = (total % 86_400) / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if days > 0 {
        let head = if hours > 0 {
            format!("{days}天{hours}时")
        } else {
            format!("{days}天")
        };
        return if minutes > 0 || seconds > 0 {
            format!("{head}{minutes}分{seconds}秒")
        } else {
            head
        };
    }
    if hours > 0 {
        return format!("{hours}时{minutes}分{seconds}秒");
    }
    if minutes > 0 {
        format!("{minutes}分{seconds}秒")
    } else {
        format!("{seconds}秒")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, role: &str, created_at: i64) -> TranscriptMessage {
        TranscriptMessage {
            id: id.into(),
            role: role.into(),
            created_at,
            ..Default::default()
        }
    }

    #[test]
    fn turn_uses_latest_evidence_and_live_clock() {
        let mut user = message("u1", "user", 1_000);
        user.text = "问题".into();
        let mut assistant = message("a1", "assistant", 2_000);
        assistant.text = "回答".into();
        assistant.completed_at = Some(5_000);
        assistant.usage = Some(120);
        let mut tool = message("t1", "tool", 2_500);
        tool.tool_name = Some("read".into());
        tool.tool_status = Some("done".into());
        tool.duration_ms = Some(4_000);
        let messages = vec![user, assistant, tool];
        let turns = compute_turn_summaries(&messages, 9_000, false);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].start_at, 1_000);
        assert_eq!(turns[0].end_at, 6_500);
        assert_eq!(turns[0].duration_ms, 5_500);
        assert_eq!(turns[0].tokens, Some(120));
        assert!(!turns[0].running);
        let live = compute_turn_summaries(&messages, 9_000, true);
        assert!(!live[0].running, "无流式/运行中工具时不应判进行中");
    }

    #[test]
    fn streaming_turn_accumulates_now() {
        let user = message("u1", "user", 0);
        let mut assistant = message("a1", "assistant", 1_000);
        assistant.streaming = true;
        let turns = compute_turn_summaries(&[user, assistant], 4_000, true);
        assert!(turns[0].running);
        assert_eq!(turns[0].duration_ms, 4_000);
    }

    #[test]
    fn formats_long_duration() {
        assert_eq!(format_duration_long(500), "不足 1 秒");
        assert_eq!(format_duration_long(42_000), "42秒");
        assert_eq!(format_duration_long(125_000), "2分5秒");
        assert_eq!(format_duration_long(90_061_000), "1天1时1分1秒");
    }
}
