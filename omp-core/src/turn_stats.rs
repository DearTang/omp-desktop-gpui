//! 轮次（一问一答）统计：耗时与 token 消耗。
//!
//! 纯函数，输入消息流与当前时刻；界面「本轮小结」与顶部状态条共用。

use crate::session_transcript::{is_failure_stop_reason, TranscriptMessage};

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
    /// 轮内 assistant 输出 token 之和（速度口径）；没有上报时为 None。
    pub output_tokens: Option<i64>,
    /// 轮内 assistant 实际生成耗时之和（流式开始到 message_end；不含工具执行与等待）。
    pub output_duration_ms: i64,
    /// 该轮是否仍在进行（有消息在流式输出或工具仍在运行）。
    pub running: bool,
    /// 该轮以失败收尾（助手消息 stopReason=error/failed，不含用户主动中断）。
    pub failed: bool,
    /// 会话内仍在后台运行的工具数：只挂到最后一轮，其余轮为 0（对齐 Tauri `computeTurnSummaries`）。
    pub background_jobs: u32,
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
    let background_jobs = messages
        .iter()
        .filter(|message| message.background_job)
        .count()
        .min(u32::MAX as usize) as u32;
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
        let mut output_tokens: Option<i64> = None;
        let mut output_duration_ms = 0i64;
        let mut running = false;
        let mut failed = false;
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
                if message
                    .stop_reason
                    .as_deref()
                    .is_some_and(is_failure_stop_reason)
                {
                    failed = true;
                }
                if let Some(used) = message.usage {
                    *tokens.get_or_insert(0) += used;
                }
                if let Some(used) = message.output_usage {
                    *output_tokens.get_or_insert(0) += used;
                }
                // magpie 口径的 decode 窗口：从首个输出 token 算起，扣除 TTFT 等待。
                let generated = match message.duration_ms {
                    Some(ms) if ms > 0 => (ms - message.ttft_ms.unwrap_or(0).max(0)).max(0),
                    _ if message.streaming && live && message.created_at > 0 => {
                        (now_ms - message.created_at).max(0)
                    }
                    _ => 0,
                };
                output_duration_ms = output_duration_ms.saturating_add(generated);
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
            output_tokens,
            output_duration_ms,
            running: running && live,
            failed: failed && !running,
            background_jobs: 0,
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
    // 后台任务数是会话级状态，不归属于某一轮：只挂到最后一轮，避免每轮小结重复计数。
    if background_jobs > 0 {
        if let Some(last) = summaries.last_mut() {
            last.background_jobs = background_jobs;
        }
    }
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

/// 最后一次请求的平均输出速度（tok/s）：最近一条 assistant 消息的输出 token ÷ 请求耗时，
/// 与 omp `calculateTokensPerSecond` 同口径。流式请求的耗时按当前时刻累计；没有输出 token
/// 或耗时不足 100ms 时回退上一条有数据的请求，避免读数在停顿/工具阶段跳成 0。
pub fn last_request_speed(
    messages: &[TranscriptMessage],
    live_output_tokens: Option<i64>,
    now_ms: i64,
) -> Option<f64> {
    const MIN_DURATION_MS: i64 = 100;
    for message in messages.iter().rev().filter(|message| message.role == "assistant") {
        let output = if message.streaming {
            live_output_tokens.or(message.output_usage)
        } else {
            message.output_usage
        };
        let Some(output) = output.filter(|output| *output > 0) else {
            continue;
        };
        let duration_ms = match message.duration_ms.filter(|ms| *ms > 0) {
            Some(ms) => ms,
            None if message.streaming
                && message.created_at > 0
                && now_ms > message.created_at =>
            {
                now_ms - message.created_at
            }
            _ => continue,
        };
        if duration_ms >= MIN_DURATION_MS {
            return Some(average_tokens_per_second(output, duration_ms));
        }
    }
    None
}

/// Token 数量按标准单位格式化（对齐 Tauri `formatTokenCount`）：
/// `12345 → 12.3K`、`131072 → 131K`、`999600 → 1M`、`2500000000 → 2.5B`。
/// ≥100 时不带小数，避免 `131.1K` 这类噪声；进位到 1000 时升一级单位。
pub fn format_token_count(value: i64) -> String {
    const UNITS: [(f64, &str); 3] = [
        (1_000_000_000.0, "B"),
        (1_000_000.0, "M"),
        (1_000.0, "K"),
    ];
    let abs = (value as f64).abs();
    let Some(mut index) = UNITS.iter().position(|(divisor, _)| abs >= *divisor) else {
        return value.to_string();
    };
    let format_unit = |value: f64, divisor: f64| {
        let number = value / divisor;
        let text = if number.abs() >= 100.0 {
            format!("{number:.0}")
        } else {
            format!("{number:.1}")
        };
        text
    };
    let (mut divisor, mut suffix) = UNITS[index];
    let mut text = format_unit(value as f64, divisor);
    if text.parse::<f64>().is_ok_and(|number| number.abs() >= 1000.0) && index > 0 {
        index -= 1;
        (divisor, suffix) = UNITS[index];
        text = format_unit(value as f64, divisor);
    }
    let text = text.strip_suffix(".0").unwrap_or(&text).to_string();
    format!("{text}{suffix}")
}

/// 速度文案：四舍五入到整数 tok/s（与 Tauri 状态条口径一致）。
pub fn format_tokens_per_second(value: f64) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "0".into();
    }
    format!("{:.0}", value.round())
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
    fn 后台任务数只挂到最后一轮() {
        let mut user = message("u1", "user", 1_000);
        user.text = "问题".into();
        let mut tool = message("t1", "tool", 1_500);
        tool.tool_name = Some("bash".into());
        tool.tool_status = Some("success".into());
        tool.background_job = true;
        let mut assistant = message("a1", "assistant", 2_000);
        assistant.completed_at = Some(3_000);
        let mut user2 = message("u2", "user", 4_000);
        user2.text = "第二个问题".into();
        let mut tool2 = message("t2", "tool", 4_500);
        tool2.tool_name = Some("bash".into());
        tool2.tool_status = Some("success".into());
        tool2.background_job = true;
        let mut assistant2 = message("a2", "assistant", 5_000);
        assistant2.completed_at = Some(6_000);
        let turns = compute_turn_summaries(
            &[user, tool, assistant, user2, tool2, assistant2],
            9_000,
            false,
        );
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].background_jobs, 0, "后台任务数只挂最后一轮");
        assert_eq!(turns[1].background_jobs, 2, "会话内全部后台任务计数");

        // 没有后台任务时每轮都是 0
        let plain = message("u3", "user", 1_000);
        let mut reply = message("a3", "assistant", 2_000);
        reply.completed_at = Some(3_000);
        let turns = compute_turn_summaries(&[plain, reply], 3_000, false);
        assert_eq!(turns[0].background_jobs, 0);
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
    fn turn_generation_duration_excludes_tool_time() {
        let user = message("u1", "user", 0);
        let mut assistant = message("a1", "assistant", 1_000);
        assistant.completed_at = Some(5_000);
        assistant.duration_ms = Some(400);
        assistant.output_usage = Some(100);
        let mut tool = message("t1", "tool", 5_500);
        tool.tool_name = Some("bash".into());
        tool.tool_status = Some("success".into());
        tool.duration_ms = Some(10_000);
        let turns = compute_turn_summaries(&[user, assistant, tool], 20_000, false);
        assert_eq!(turns[0].output_duration_ms, 400);
        assert_eq!(turns[0].duration_ms, 15_500);
        let speed = average_tokens_per_second(100, turns[0].output_duration_ms);
        assert_eq!(format_tokens_per_second(speed), "250");

        let user = message("u2", "user", 100_000);
        let mut live = message("a2", "assistant", 101_000);
        live.streaming = true;
        let running = compute_turn_summaries(&[user, live], 103_000, true);
        assert_eq!(running[0].output_duration_ms, 2_000);

        // magpie 口径的 decode 窗口：生成耗时扣除首 token 等待（TTFT）。
        let user = message("u3", "user", 200_000);
        let mut timed = message("a3", "assistant", 201_000);
        timed.completed_at = Some(205_000);
        timed.duration_ms = Some(2_000);
        timed.ttft_ms = Some(800);
        timed.output_usage = Some(240);
        let turns = compute_turn_summaries(&[user, timed], 205_000, false);
        assert_eq!(turns[0].output_duration_ms, 1_200);
        assert_eq!(
            format_tokens_per_second(average_tokens_per_second(240, 1_200)),
            "200"
        );
    }

    #[test]
    fn last_request_speed_averages_latest_request_and_falls_back() {
        let user = message("u1", "user", 1_000);
        let mut done = message("a1", "assistant", 2_000);
        done.output_usage = Some(100);
        done.duration_ms = Some(2_000);
        assert_eq!(last_request_speed(&[user.clone(), done.clone()], None, 9_000), Some(50.0));

        // 流式请求：已输出 token ÷ 已耗时，随时间平滑变化，停顿不归 0。
        let mut live = message("a2", "assistant", 10_000);
        live.streaming = true;
        let messages = [user.clone(), done.clone(), live.clone()];
        assert_eq!(last_request_speed(&messages, Some(50), 11_000), Some(50.0));
        assert_eq!(last_request_speed(&messages, Some(50), 12_000), Some(25.0));
        // 刚开始还没拿到输出 token：回退上一次请求的平均速度，不显示 0。
        assert_eq!(last_request_speed(&messages, None, 10_050), Some(50.0));
        assert_eq!(last_request_speed(&messages, Some(0), 11_000), Some(50.0));

        // 不足 100ms 或没有输出 token 的请求不产出读数。
        let mut instant = message("a3", "assistant", 20_000);
        instant.streaming = true;
        assert_eq!(last_request_speed(&[instant], Some(5), 20_050), None);
        assert_eq!(last_request_speed(&[], None, 0), None);
    }

    #[test]
    fn formats_long_duration() {
        assert_eq!(format_duration_long(500), "不足 1 秒");
        assert_eq!(format_duration_long(42_000), "42秒");
        assert_eq!(format_duration_long(125_000), "2分5秒");
        assert_eq!(format_duration_long(90_061_000), "1天1时1分1秒");
    }

    #[test]
    fn formats_token_counts_like_tauri() {
        assert_eq!(format_token_count(42), "42");
        assert_eq!(format_token_count(12_345), "12.3K");
        assert_eq!(format_token_count(131_072), "131K");
        assert_eq!(format_token_count(999_600), "1M");
        assert_eq!(format_token_count(1_000_000), "1M");
        assert_eq!(format_token_count(2_500_000_000), "2.5B");
        assert_eq!(format_tokens_per_second(54.4), "54");
    }

    #[test]
    fn turn_output_tokens_use_output_side_only() {
        let user = message("u1", "user", 1_000);
        let mut assistant = message("a1", "assistant", 2_000);
        assistant.completed_at = Some(3_000);
        assistant.usage = Some(31_711);
        assistant.output_usage = Some(310);
        let turns = compute_turn_summaries(&[user, assistant], 3_000, false);
        assert_eq!(turns[0].tokens, Some(31_711));
        assert_eq!(turns[0].output_tokens, Some(310));
        let speed = average_tokens_per_second(turns[0].output_tokens.unwrap(), 1_000);
        assert_eq!(format_tokens_per_second(speed), "310");
    }

    #[test]
    fn failed_turn_marks_summary_and_abort_is_not_failure() {
        let user = message("u1", "user", 1_000);
        let mut assistant = message("a1", "assistant", 2_000);
        assistant.completed_at = Some(3_000);
        assistant.stop_reason = Some("error".into());
        let turns = compute_turn_summaries(&[user, assistant], 4_000, false);
        assert!(turns[0].failed);

        let user = message("u2", "user", 1_000);
        let mut aborted = message("a2", "assistant", 2_000);
        aborted.completed_at = Some(3_000);
        aborted.stop_reason = Some("aborted".into());
        let turns = compute_turn_summaries(&[user, aborted], 4_000, false);
        assert!(!turns[0].failed, "用户主动中断不算异常");
    }
}
