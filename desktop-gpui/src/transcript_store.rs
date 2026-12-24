//! 会话对话行模型：把消息流压成稳定 key 的行，供 ListState 增量 splice。
//!
//! 行只保存消息下标与轻量摘要，正文渲染时回读 Transcript；流式 token 更新
//! 不重建行模型，只在结构变化（新增消息、流式结束、工具状态、历史替换）时重建。

use std::collections::{HashMap, HashSet};

use omp_core::plan_detect::{compute_plan_cards, PlanCard};
use omp_core::session_transcript::{Transcript, TranscriptMessage};
use omp_core::turn_stats::{compute_turn_summaries, TurnSummary};

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    Message { index: usize },
    ToolGroup { indices: Vec<usize> },
    TurnSummary { summary: TurnSummary },
    PlanCard { card: PlanCard },
    Waiting,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptRow {
    pub key: String,
    pub kind: RowKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowPatch {
    pub start: usize,
    pub removed: usize,
    pub inserted: usize,
}

#[derive(Clone, Debug, Default)]
pub struct StoreSync {
    /// 切换会话或需要整体重建（ListState::reset）。
    pub reset: bool,
    pub patch: Option<RowPatch>,
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct MessageSig {
    id: String,
    role: String,
    streaming: bool,
    interrupted: bool,
    tool_status: Option<String>,
    stop_reason: Option<String>,
    completed_at: Option<i64>,
    tool_name: Option<String>,
    usage: Option<i64>,
}

impl MessageSig {
    fn from(message: &TranscriptMessage) -> Self {
        Self {
            id: message.id.clone(),
            role: message.role.clone(),
            streaming: message.streaming,
            interrupted: message.interrupted,
            tool_status: message.tool_status.clone(),
            stop_reason: message.stop_reason.clone(),
            completed_at: message.completed_at,
            tool_name: message.tool_name.clone(),
            usage: message.usage,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Structure {
    len: usize,
    epoch: u64,
    busy: bool,
    awaiting: bool,
    compacting: bool,
    retrying: bool,
    queued: u32,
    first_id: Option<String>,
    tail: Vec<MessageSig>,
}

impl Structure {
    fn from(transcript: &Transcript) -> Self {
        let messages = &transcript.messages;
        let skip = messages.len().saturating_sub(3);
        Self {
            len: messages.len(),
            epoch: transcript.structure_epoch,
            busy: transcript.busy,
            awaiting: transcript.awaiting_response,
            compacting: transcript.compacting,
            retrying: transcript.retrying,
            queued: transcript.queued_count,
            first_id: messages.first().map(|message| message.id.clone()),
            tail: messages[skip..]
                .iter()
                .map(MessageSig::from)
                .collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Totals {
    duration_ms: i64,
    tokens: i64,
    running_start: Option<i64>,
    running_duration_ms: i64,
}

pub struct TranscriptStore {
    session: String,
    rows: Vec<TranscriptRow>,
    structure: Option<Structure>,
    revision: Option<u64>,
    totals: Totals,
    expanded: HashMap<String, HashSet<String>>,
    collapsed: HashMap<String, HashSet<String>>,
    expand_all: HashSet<String>,
}

impl Default for TranscriptStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TranscriptStore {
    pub fn new() -> Self {
        Self {
            session: String::new(),
            rows: Vec::new(),
            structure: None,
            revision: None,
            totals: Totals::default(),
            expanded: HashMap::new(),
            collapsed: HashMap::new(),
            expand_all: HashSet::new(),
        }
    }

    pub fn rows(&self) -> &[TranscriptRow] {
        &self.rows
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    /// 本会话累计用时（进行中的轮按当前时刻实时累计）。
    pub fn total_duration_ms(&self, now_ms: i64) -> i64 {
        let running = self
            .totals
            .running_start
            .map_or(0, |start| (now_ms - start).max(0));
        (self.totals.duration_ms - self.totals.running_duration_ms + running).max(0)
    }

    pub fn total_tokens(&self) -> i64 {
        self.totals.tokens
    }

    /// 同步最新转录。返回需要执行的增量 splice 或 reset。
    pub fn sync(&mut self, session: &str, transcript: &Transcript) -> StoreSync {
        let switched = self.session != session;
        if switched {
            self.session = session.to_owned();
            self.rows.clear();
            self.structure = None;
            self.revision = None;
        }
        let structure = Structure::from(transcript);
        let structure_changed = self.structure.as_ref() != Some(&structure);
        let revision_changed = self.revision != Some(transcript.revision);
        if !switched && !structure_changed && !revision_changed {
            return StoreSync::default();
        }
        let old_rows = std::mem::take(&mut self.rows);
        if structure_changed || switched {
            let (rows, totals) = build_rows(transcript);
            self.rows = rows;
            self.totals = totals;
            self.structure = Some(structure);
            self.revision = Some(transcript.revision);
            if switched {
                return StoreSync {
                    reset: true,
                    patch: None,
                    changed: true,
                };
            }
            let patch = diff_rows(&old_rows, &self.rows);
            return StoreSync {
                reset: false,
                patch,
                changed: patch.is_some(),
            };
        }
        // 仅正文变化：行模型保持不变，只让承载最后一条消息的行重新测量。
        self.rows = old_rows;
        self.revision = Some(transcript.revision);
        let last_message = transcript.messages.len().saturating_sub(1);
        let row_index = self
            .rows
            .iter()
            .position(|row| row_contains(row, last_message))
            .unwrap_or_else(|| self.rows.len().saturating_sub(1));
        if self.rows.is_empty() {
            return StoreSync::default();
        }
        StoreSync {
            reset: false,
            patch: Some(RowPatch {
                start: row_index,
                removed: 1,
                inserted: 1,
            }),
            changed: true,
        }
    }

    pub fn is_expanded(&self, session: &str, key: &str) -> bool {
        if self.expand_all.contains(session) {
            !self
                .collapsed
                .get(session)
                .is_some_and(|set| set.contains(key))
        } else {
            self.expanded
                .get(session)
                .is_some_and(|set| set.contains(key))
        }
    }

    pub fn toggle_expanded(&mut self, session: &str, key: &str) {
        if self.expand_all.contains(session) {
            let set = self.collapsed.entry(session.to_owned()).or_default();
            if !set.remove(key) {
                set.insert(key.to_owned());
            }
        } else {
            let set = self.expanded.entry(session.to_owned()).or_default();
            if !set.remove(key) {
                set.insert(key.to_owned());
            }
        }
    }

    pub fn expand_all(&self, session: &str) -> bool {
        self.expand_all.contains(session)
    }

    pub fn toggle_expand_all(&mut self, session: &str) {
        if !self.expand_all.remove(session) {
            self.expand_all.insert(session.to_owned());
        }
        self.expanded.remove(session);
        self.collapsed.remove(session);
    }
}

fn row_contains(row: &TranscriptRow, index: usize) -> bool {
    match &row.kind {
        RowKind::Message { index: row_index } => *row_index == index,
        RowKind::ToolGroup { indices } => indices.contains(&index),
        RowKind::TurnSummary { .. } | RowKind::PlanCard { .. } | RowKind::Waiting => false,
    }
}

fn diff_rows(old: &[TranscriptRow], new: &[TranscriptRow]) -> Option<RowPatch> {
    if old == new {
        return None;
    }
    let min = old.len().min(new.len());
    let mut prefix = 0;
    while prefix < min && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < min - prefix && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix] {
        suffix += 1;
    }
    Some(RowPatch {
        start: prefix,
        removed: old.len() - prefix - suffix,
        inserted: new.len() - prefix - suffix,
    })
}

fn build_rows(transcript: &Transcript) -> (Vec<TranscriptRow>, Totals) {
    let messages = &transcript.messages;
    let live = transcript.busy || transcript.awaiting_response || transcript.retrying;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0);

    let mut extras: HashMap<usize, Vec<RowKind>> = HashMap::new();
    let summaries = compute_turn_summaries(messages, now, live);
    let mut totals = Totals::default();
    for summary in &summaries {
        totals.duration_ms += summary.duration_ms;
        totals.tokens += summary.tokens.unwrap_or(0);
        if summary.running {
            totals.running_start = Some(summary.start_at);
            totals.running_duration_ms = summary.duration_ms;
        }
    }
    let id_to_index: HashMap<&str, usize> = messages
        .iter()
        .enumerate()
        .map(|(index, message)| (message.id.as_str(), index))
        .collect();
    for summary in summaries {
        if let Some(index) = id_to_index.get(summary.anchor_id.as_str()) {
            extras.entry(*index).or_default().push(RowKind::TurnSummary {
                summary: summary.clone(),
            });
        }
    }
    for card in compute_plan_cards(messages, live) {
        if let Some(index) = id_to_index.get(card.anchor_id.as_str()) {
            extras.entry(*index).or_default().push(RowKind::PlanCard {
                card: card.clone(),
            });
        }
    }

    let mut rows = Vec::with_capacity(messages.len() + extras.len() + 1);
    let mut index = 0;
    while index < messages.len() {
        if messages[index].tool_name.is_some() {
            let start = index;
            while index < messages.len() && messages[index].tool_name.is_some() {
                index += 1;
            }
            let first = &messages[start];
            rows.push(TranscriptRow {
                key: format!("tools:{start}:{}", first.id),
                kind: RowKind::ToolGroup {
                    indices: (start..index).collect(),
                },
            });
            if let Some(mut items) = extras.remove(&(index - 1)) {
                for kind in items.drain(..) {
                    rows.push(extra_row(kind));
                }
            }
        } else {
            let message = &messages[index];
            rows.push(TranscriptRow {
                key: format!("msg:{index}:{}", message.id),
                kind: RowKind::Message { index },
            });
            if let Some(mut items) = extras.remove(&index) {
                for kind in items.drain(..) {
                    rows.push(extra_row(kind));
                }
            }
            index += 1;
        }
    }
    let has_running_tool = messages
        .iter()
        .any(|message| message.tool_status.as_deref() == Some("running"));
    let has_streaming = messages.iter().any(|message| message.streaming);
    if (transcript.busy || transcript.awaiting_response) && !has_running_tool && !has_streaming {
        rows.push(TranscriptRow {
            key: "waiting".into(),
            kind: RowKind::Waiting,
        });
    }
    (rows, totals)
}

fn extra_row(kind: RowKind) -> TranscriptRow {
    let key = match &kind {
        RowKind::TurnSummary { summary } => format!("turn:{}", summary.anchor_id),
        RowKind::PlanCard { card } => format!("plan:{}:{}", card.anchor_id, card.plan_id),
        RowKind::Message { index } => format!("msg:{index}"),
        RowKind::ToolGroup { indices } => format!("tools:{}", indices.first().copied().unwrap_or(0)),
        RowKind::Waiting => "waiting".into(),
    };
    TranscriptRow { key, kind }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, role: &str, text: &str) -> TranscriptMessage {
        TranscriptMessage {
            id: id.into(),
            role: role.into(),
            text: text.into(),
            created_at: 1_000,
            ..Default::default()
        }
    }

    #[test]
    fn groups_tools_and_adds_turn_summary_and_plan() {
        let mut transcript = Transcript::default();
        let mut user = message("u1", "user", "做计划");
        user.created_at = 0;
        let mut assistant = message("a1", "assistant", "## 实施计划\n\n步骤");
        assistant.created_at = 1_000;
        assistant.completed_at = Some(2_000);
        let mut t1 = message("t1", "tool", "");
        t1.tool_name = Some("read".into());
        t1.created_at = 1_100;
        t1.tool_status = Some("done".into());
        let mut t2 = message("t2", "tool", "");
        t2.tool_name = Some("grep".into());
        t2.created_at = 1_200;
        t2.tool_status = Some("done".into());
        assistant.id = "a0".into();
        let mut assistant2 = message("a2", "assistant", "## 实施计划\n\n步骤");
        assistant2.created_at = 2_100;
        assistant2.completed_at = Some(3_000);
        transcript.messages = vec![user, assistant, t1, t2, assistant2];

        let mut store = TranscriptStore::new();
        let sync = store.sync("s1", &transcript);
        assert!(sync.reset);
        let kinds: Vec<_> = store.rows().iter().map(|row| row.kind.clone()).collect();
        assert!(matches!(kinds[0], RowKind::Message { index: 0 }));
        assert!(matches!(kinds[1], RowKind::Message { index: 1 }));
        let mut tool_positions = Vec::new();
        for (index, kind) in kinds.iter().enumerate() {
            if matches!(kind, RowKind::ToolGroup { .. }) {
                tool_positions.push(index);
            }
        }
        assert_eq!(tool_positions.len(), 1);
        assert!(kinds.iter().any(|kind| matches!(kind, RowKind::TurnSummary { .. })));
        assert!(kinds.iter().any(|kind| matches!(kind, RowKind::PlanCard { .. })));
        let plan = kinds
            .iter()
            .find_map(|kind| match kind {
                RowKind::PlanCard { card } => Some(card),
                _ => None,
            })
            .unwrap();
        assert!(plan.pending);
    }

    #[test]
    fn content_update_patches_only_last_message_row() {
        let mut transcript = Transcript::default();
        transcript.messages = vec![message("u1", "user", "hi")];
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        let rows = store.rows().len();
        transcript.messages.push(message("a1", "assistant", "he"));
        transcript.revision += 1;
        let sync = store.sync("s1", &transcript);
        let patch = sync.patch.unwrap();
        assert_eq!(patch.start, rows);
        assert_eq!(store.rows().len(), rows + 2);
        transcript.messages.last_mut().unwrap().text.push_str("llo");
        transcript.revision += 1;
        let sync = store.sync("s1", &transcript);
        let patch = sync.patch.unwrap();
        assert_eq!(patch, RowPatch { start: rows, removed: 1, inserted: 1 });
        assert!(!sync.reset);
    }

    #[test]
    fn waiting_row_appears_while_awaiting() {
        let mut transcript = Transcript::default();
        transcript.messages = vec![message("u1", "user", "hi")];
        transcript.awaiting_response = true;
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert!(matches!(store.rows().last().unwrap().kind, RowKind::Waiting));
        transcript.awaiting_response = false;
        transcript.revision += 1;
        let sync = store.sync("s1", &transcript);
        assert!(sync.patch.is_some());
        assert!(!matches!(store.rows().last().unwrap().kind, RowKind::Waiting));
    }

    #[test]
    fn expand_all_and_individual_overrides() {
        let mut store = TranscriptStore::new();
        assert!(!store.is_expanded("s", "k"));
        store.toggle_expanded("s", "k");
        assert!(store.is_expanded("s", "k"));
        store.toggle_expand_all("s");
        assert!(store.is_expanded("s", "k"));
        assert!(store.is_expanded("s", "other"));
        store.toggle_expanded("s", "other");
        assert!(!store.is_expanded("s", "other"));
        assert!(store.is_expanded("s", "k"));
    }
}
