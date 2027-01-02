//! 智能计划识别：从消息流里找出完整产出的计划卡片与待确认计划。
//!
//! 纯函数，只依赖 [`TranscriptMessage`]；界面行模型与 Actor 持久化共用同一口径。

use crate::session_transcript::TranscriptMessage;

pub const PLAN_HEADINGS: [&str; 2] = ["## 实施计划", "## Implementation Plan"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanCard {
    /// 计划卡片挂点：轮末最后一条成功助手消息。
    pub anchor_id: String,
    /// 计划标题所在消息 id。
    pub plan_id: String,
    /// 从标题起直到轮末的全部助手正文。
    pub text: String,
    /// 最后一轮且尚无新的用户消息、会话未在生成。
    pub pending: bool,
}

pub fn is_plan_message(role: &str, text: &str) -> bool {
    role == "assistant" && PLAN_HEADINGS.iter().any(|heading| text.contains(heading))
}

/// 助手消息是否以「未完整收尾」结束：流式中、中断、错误、截断，或仍停在工具调用上。
fn incomplete(message: &TranscriptMessage) -> bool {
    if message.streaming || message.interrupted {
        return true;
    }
    message.stop_reason.as_deref().is_some_and(|reason| {
        matches!(
            reason,
            "error"
                | "failed"
                | "aborted"
                | "interrupted"
                | "length"
                | "max_tokens"
                | "toolUse"
                | "tool_use"
        )
    })
}

fn assistant_indices(messages: &[TranscriptMessage], turn: &[usize]) -> Vec<usize> {
    turn.iter()
        .copied()
        .filter(|index| {
            let message = &messages[*index];
            message.role == "assistant" && message.tool_name.is_none()
        })
        .collect()
}

fn find_heading(joined: &str) -> Option<usize> {
    PLAN_HEADINGS
        .iter()
        .filter_map(|heading| joined.rfind(heading))
        .max()
}

fn plan_text_and_id(
    messages: &[TranscriptMessage],
    assistants: &[usize],
    joined: &str,
    heading_pos: usize,
) -> (String, String) {
    let text = joined[heading_pos..].trim().to_owned();
    let mut consumed = 0;
    for (offset, index) in assistants.iter().enumerate() {
        let message = &messages[*index];
        if offset > 0 {
            consumed += 2;
        }
        let end = consumed + message.text.len();
        if heading_pos <= end {
            return (text, message.id.clone());
        }
        consumed = end;
    }
    match assistants.last() {
        Some(last) => (text, messages[*last].id.clone()),
        None => (text, String::new()),
    }
}

pub fn compute_plan_cards(messages: &[TranscriptMessage], live: bool) -> Vec<PlanCard> {
    let mut turns: Vec<Vec<usize>> = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        if message.role == "user" || turns.is_empty() {
            turns.push(Vec::new());
        }
        if let Some(turn) = turns.last_mut() {
            turn.push(index);
        }
    }
    let last_turn = turns.len().saturating_sub(1);
    let mut cards = Vec::new();
    for (turn_index, turn) in turns.iter().enumerate() {
        let assistants = assistant_indices(messages, turn);
        let Some(&last) = assistants.last() else {
            continue;
        };
        if incomplete(&messages[last]) {
            continue;
        }
        let joined = assistants
            .iter()
            .map(|index| messages[*index].text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let Some(heading_pos) = find_heading(&joined) else {
            continue;
        };
        let (text, plan_id) = plan_text_and_id(messages, &assistants, &joined, heading_pos);
        cards.push(PlanCard {
            anchor_id: messages[last].id.clone(),
            plan_id,
            text,
            pending: !live && turn_index == last_turn,
        });
    }
    cards
}

/// 待确认计划：只有最后一轮完整产出的计划才算。
pub fn pending_plan(messages: &[TranscriptMessage], live: bool) -> Option<PlanCard> {
    compute_plan_cards(messages, live)
        .into_iter()
        .rev()
        .find(|card| card.pending)
}

/// 模型在最后一条完整回复里明确请求用户确认的措辞（如「确认后开始实施」）。
/// 没有标准「## 实施计划」标题时也停在这里等用户点头。
pub const CONFIRMATION_PHRASES: [&str; 10] = [
    "确认后开始",
    "确认后实施",
    "确认后执行",
    "确认后继续",
    "确认后我",
    "确认后再",
    "请确认后",
    "等你确认",
    "等待确认",
    "等待你的确认",
];

/// 等待确认的纯文本请求：最后一轮最后一条助手消息完整收尾且含确认请求措辞。
/// 返回该消息 id 作为「已查看」去重的锚点。
pub fn pending_confirmation(messages: &[TranscriptMessage], live: bool) -> Option<String> {
    if live {
        return None;
    }
    let last_user = messages.iter().rposition(|message| message.role == "user");
    let tail = match last_user {
        Some(index) => &messages[index + 1..],
        None => messages,
    };
    let last = tail
        .iter()
        .rev()
        .find(|message| message.role == "assistant" && message.tool_name.is_none())?;
    if incomplete(last) {
        return None;
    }
    CONFIRMATION_PHRASES
        .iter()
        .any(|phrase| last.text.contains(phrase))
        .then(|| last.id.clone())
}

/// 最新一份计划正文（按轮取最后一张计划卡）；没有返回空串。
pub fn latest_plan_text(messages: &[TranscriptMessage]) -> String {
    compute_plan_cards(messages, false)
        .last()
        .map(|card| card.text.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, role: &str, text: &str) -> TranscriptMessage {
        TranscriptMessage {
            id: id.into(),
            role: role.into(),
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn complete_plan_in_last_turn_is_pending() {
        let messages = vec![
            message("u1", "user", "做方案"),
            message("a1", "assistant", "先看代码\n## 实施计划\n1. 改 A\n2. 改 B"),
        ];
        let cards = compute_plan_cards(&messages, false);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].anchor_id, "a1");
        assert_eq!(cards[0].text, "## 实施计划\n1. 改 A\n2. 改 B");
        assert!(cards[0].pending);
        assert!(pending_plan(&messages, false).is_some());
        assert!(pending_plan(&messages, true).is_none());
    }

    #[test]
    fn new_user_message_cancels_pending() {
        let messages = vec![
            message("u1", "user", "做方案"),
            message("a1", "assistant", "## 实施计划\n1. 改 A"),
            message("u2", "user", "按计划执行"),
            message("a2", "assistant", "已开始"),
        ];
        assert!(pending_plan(&messages, false).is_none());
        assert_eq!(compute_plan_cards(&messages, false).len(), 1);
        assert_eq!(latest_plan_text(&messages), "## 实施计划\n1. 改 A");
    }

    #[test]
    fn interrupted_plan_is_not_complete() {
        let mut plan = message("a1", "assistant", "## 实施计划\n1. 改 A");
        plan.stop_reason = Some("aborted".into());
        let messages = vec![message("u1", "user", "做方案"), plan];
        assert!(compute_plan_cards(&messages, false).is_empty());
    }

    #[test]
    fn pending_confirmation_detects_explicit_request() {
        let messages = vec![
            message("u1", "user", "改一下"),
            message("a1", "assistant", "# 最终方案\n改 A\n确认后开始实施。"),
        ];
        assert_eq!(pending_confirmation(&messages, false).as_deref(), Some("a1"));
        assert!(pending_confirmation(&messages, true).is_none());

        let mut aborted = message("a2", "assistant", "确认后开始实施");
        aborted.stop_reason = Some("aborted".into());
        let incomplete_messages = vec![message("u1", "user", "改一下"), aborted];
        assert!(pending_confirmation(&incomplete_messages, false).is_none());

        let plain = vec![
            message("u1", "user", "改一下"),
            message("a1", "assistant", "已改完并通过测试。"),
        ];
        assert!(pending_confirmation(&plain, false).is_none());

        let replied = vec![
            message("u1", "user", "改一下"),
            message("a1", "assistant", "确认后开始实施"),
            message("u2", "user", "同意"),
            message("a2", "assistant", "已完成。"),
        ];
        assert!(pending_confirmation(&replied, false).is_none());
    }

    #[test]
    fn plan_text_spans_continuation_messages() {
        let messages = vec![
            message("u1", "user", "做方案"),
            message("a1", "assistant", "## 实施计划\n1. 改 A"),
            message("a2", "assistant", "2. 改 B"),
        ];
        let cards = compute_plan_cards(&messages, false);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].anchor_id, "a2");
        assert_eq!(cards[0].plan_id, "a1");
        assert!(cards[0].text.contains("2. 改 B"));
    }
}
