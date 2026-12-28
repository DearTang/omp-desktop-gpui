//! 会话对话行模型：把消息流压成稳定 key 的行，供 ListState 增量 splice。
//!
//! 行只保存消息下标与轻量摘要，正文渲染时回读 Transcript；流式 token 更新
//! 不重建行模型，只在结构变化（新增消息、流式结束、工具状态、历史替换）时重建。
//!
//! 助手正文与紧随其后的工具调用合并为同一行（对齐 Tauri `MessageRow` 把
//! `tools` 挂在 assistant 消息上的结构），落单的连续工具调用仍单独成组。

use std::collections::{HashMap, HashSet, VecDeque};

use omp_core::plan_detect::{compute_plan_cards, PlanCard};
use omp_core::session_transcript::{Transcript, TranscriptMessage};
use omp_core::turn_stats::{compute_turn_summaries, TurnSummary};

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    /// 用户 / 系统 / 命令等非工具消息。
    Message { index: usize },
    /// 助手正文 + 紧随其后的工具调用；`latest` 表示属于最新一轮（工具卡默认展开）。
    Assistant {
        message: usize,
        tools: Vec<usize>,
        latest: bool,
        /// 该消息是计划卡片挂点（计划正文不参与长文折叠）。
        plan_anchor: bool,
    },
    /// 没有前置助手正文的连续工具调用（例如历史片段只有工具卡）。
    ToolGroup { indices: Vec<usize>, latest: bool },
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
    output_usage: Option<i64>,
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
            output_usage: message.output_usage,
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
    prose_only: bool,
    first_id: Option<String>,
    tail: Vec<MessageSig>,
}

impl Structure {
    fn from(transcript: &Transcript, prose_only: bool) -> Self {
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
            prose_only,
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

/// 单个折叠块的状态：`expanded` 为当前展开态，`user_toggled` 标记用户是否手动切过。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollapseState {
    pub expanded: bool,
    pub user_toggled: bool,
}

/// 一条消息下的折叠状态（对齐 Tauri transcript-collapse.ts）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageCollapse {
    /// 思考块覆盖：None 未手动切换。
    pub thinking_open: Option<bool>,
    /// Markdown 折叠。
    pub markdown: Option<CollapseState>,
    /// 工具卡 / 工具组 / 原始输出 / 代码块等按 key 索引的折叠或换行状态。
    pub tools: HashMap<String, CollapseState>,
}

pub const MAX_COLLAPSE_SESSIONS: usize = 20;

pub struct TranscriptStore {
    session: String,
    rows: Vec<TranscriptRow>,
    structure: Option<Structure>,
    revision: Option<u64>,
    totals: Totals,
    /// 按会话保存的折叠表；超过 MAX_COLLAPSE_SESSIONS 个会话时按首次写入顺序淘汰。
    collapses: HashMap<String, HashMap<String, MessageCollapse>>,
    collapse_order: VecDeque<String>,
    /// 会话级「展开全部 / 折叠全部」覆盖；未手动切换的块按它决定默认态。
    forced_expanded: HashMap<String, bool>,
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
            collapses: HashMap::new(),
            collapse_order: VecDeque::new(),
            forced_expanded: HashMap::new(),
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
        self.sync_with_prose(session, transcript, false)
    }

    /// 同步最新转录，并按「只看对话」决定是否跳过工具卡。
    pub fn sync_with_prose(
        &mut self,
        session: &str,
        transcript: &Transcript,
        prose_only: bool,
    ) -> StoreSync {
        let switched = self.session != session;
        if switched {
            self.session = session.to_owned();
            self.rows.clear();
            self.structure = None;
            self.revision = None;
        }
        let structure = Structure::from(transcript, prose_only);
        let structure_changed = self.structure.as_ref() != Some(&structure);
        let revision_changed = self.revision != Some(transcript.revision);
        if !switched && !structure_changed && !revision_changed {
            return StoreSync::default();
        }
        let old_rows = std::mem::take(&mut self.rows);
        if structure_changed || switched {
            let (rows, totals) = build_rows(transcript, prose_only);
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
        self.is_expanded_with_default(session, key, false)
    }

    /// 读取展开态；`default` 是该块在用户未手动切换时的默认值。
    pub fn is_expanded_with_default(&self, session: &str, key: &str, default: bool) -> bool {
        if let Some(state) = self.collapse_state(session, key) {
            return state.expanded;
        }
        self.forced_expanded.get(session).copied().unwrap_or(default)
    }

    /// 设置会话级三态折叠：None 自动，Some(true) 展开全部，Some(false) 折叠全部。
    /// 返回是否发生了变化。
    pub fn set_force_expanded(&mut self, session: &str, value: Option<bool>) -> bool {
        let changed = self.forced_expanded.get(session).copied() != value;
        match value {
            Some(value) => {
                self.forced_expanded.insert(session.to_owned(), value);
            }
            None => {
                self.forced_expanded.remove(session);
            }
        }
        changed
    }

    /// 用户是否手动切换过该块（自动折叠遇到用户切换后不再改动）。
    pub fn user_toggled(&self, session: &str, key: &str) -> bool {
        self.collapse_state(session, key)
            .is_some_and(|state| state.user_toggled)
    }

    pub fn message_collapse(&self, session: &str, message_id: &str) -> Option<&MessageCollapse> {
        self.collapses.get(session)?.get(message_id)
    }

    pub fn toggle_expanded(&mut self, session: &str, key: &str) {
        self.toggle_expanded_with_default(session, key, false);
    }

    pub fn toggle_expanded_with_default(&mut self, session: &str, key: &str, default: bool) {
        let current = self.is_expanded_with_default(session, key, default);
        self.set_collapse(session, key, !current);
    }

    /// 直接写入某个折叠块的展开态。思考块用 `thinking_open = Some(v)` 表达。
    pub fn set_collapse(&mut self, session: &str, key: &str, expanded: bool) {
        self.ensure_session(session);
        let entries = self.collapses.entry(session.to_owned()).or_default();
        let state = CollapseState {
            expanded,
            user_toggled: true,
        };
        let (prefix, rest) = key.split_once(':').unwrap_or(("", key));
        match prefix {
            "think" => {
                entries.entry(rest.to_owned()).or_default().thinking_open = Some(expanded);
            }
            "md" => {
                entries.entry(rest.to_owned()).or_default().markdown = Some(state);
            }
            _ => {
                entries
                    .entry(rest.to_owned())
                    .or_default()
                    .tools
                    .insert(key.to_owned(), state);
            }
        }
    }

    /// 会话被关闭 / 清理时丢弃其折叠表。
    pub fn discard_session(&mut self, session: &str) {
        self.collapses.remove(session);
        self.collapse_order.retain(|item| item != session);
        self.forced_expanded.remove(session);
    }

    fn collapse_state(&self, session: &str, key: &str) -> Option<CollapseState> {
        let entries = self.collapses.get(session)?;
        let (prefix, rest) = key.split_once(':').unwrap_or(("", key));
        match prefix {
            "think" => entries
                .get(rest)?
                .thinking_open
                .map(|open| CollapseState {
                    expanded: open,
                    user_toggled: true,
                }),
            "md" => entries.get(rest)?.markdown,
            _ => entries.get(rest)?.tools.get(key).copied(),
        }
    }

    fn ensure_session(&mut self, session: &str) {
        if self.collapses.contains_key(session) {
            return;
        }
        while self.collapse_order.len() >= MAX_COLLAPSE_SESSIONS {
            if let Some(oldest) = self.collapse_order.pop_front() {
                self.collapses.remove(&oldest);
            }
        }
        self.collapse_order.push_back(session.to_owned());
        self.collapses.insert(session.to_owned(), HashMap::new());
    }
}

fn row_contains(row: &TranscriptRow, index: usize) -> bool {
    match &row.kind {
        RowKind::Message { index: row_index } => *row_index == index,
        RowKind::Assistant { message, tools, .. } => {
            *message == index || tools.contains(&index)
        }
        RowKind::ToolGroup { indices, .. } => indices.contains(&index),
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

fn build_rows(transcript: &Transcript, prose_only: bool) -> (Vec<TranscriptRow>, Totals) {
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
    let last_turn_anchor = summaries
        .last()
        .and_then(|summary| id_to_index.get(summary.anchor_id.as_str()).copied());
    let mut plan_anchors: HashSet<usize> = HashSet::new();
    for card in compute_plan_cards(messages, live) {
        if let Some(index) = id_to_index.get(card.anchor_id.as_str()) {
            plan_anchors.insert(*index);
            extras.entry(*index).or_default().push(RowKind::PlanCard {
                card: card.clone(),
            });
        }
    }
    for summary in summaries {
        if let Some(index) = id_to_index.get(summary.anchor_id.as_str()) {
            extras
                .entry(*index)
                .or_default()
                .push(RowKind::TurnSummary {
                    summary: summary.clone(),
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
            if !prose_only {
                let latest = last_turn_anchor.is_some_and(|anchor| anchor >= start && anchor < index);
                let first = &messages[start];
                rows.push(TranscriptRow {
                    key: format!("tools:{start}:{}", first.id),
                    kind: RowKind::ToolGroup {
                        indices: (start..index).collect(),
                        latest,
                    },
                });
            }
            for at in start..index {
                if let Some(items) = extras.remove(&at) {
                    for kind in items {
                        rows.push(extra_row(kind));
                    }
                }
            }
            continue;
        }
        if messages[index].role == "assistant" {
            let message_index = index;
            index += 1;
            let tool_start = index;
            while index < messages.len() && messages[index].tool_name.is_some() {
                index += 1;
            }
            let tools: Vec<usize> = (tool_start..index).collect();
            let latest = last_turn_anchor.is_some_and(|anchor| {
                anchor == message_index || tools.contains(&anchor)
            });
            let message = &messages[message_index];
            rows.push(TranscriptRow {
                key: format!("msg:{message_index}:{}", message.id),
                kind: RowKind::Assistant {
                    message: message_index,
                    tools: if prose_only { Vec::new() } else { tools },
                    latest,
                    plan_anchor: plan_anchors.contains(&message_index),
                },
            });
            for at in message_index..index {
                if let Some(items) = extras.remove(&at) {
                    for kind in items {
                        rows.push(extra_row(kind));
                    }
                }
            }
            continue;
        }
        let message = &messages[index];
        rows.push(TranscriptRow {
            key: format!("msg:{index}:{}", message.id),
            kind: RowKind::Message { index },
        });
        if let Some(items) = extras.remove(&index) {
            for kind in items {
                rows.push(extra_row(kind));
            }
        }
        index += 1;
    }
    let has_running_tool = messages
        .iter()
        .any(|message| message.tool_status.as_deref() == Some("running"));
    let has_streaming = messages.iter().any(|message| message.streaming);
    if (transcript.busy || transcript.awaiting_response || transcript.retrying)
        && !has_running_tool
        && !has_streaming
    {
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
        RowKind::Assistant { message, .. } => format!("msg:{message}"),
        RowKind::ToolGroup { indices, .. } => {
            format!("tools:{}", indices.first().copied().unwrap_or(0))
        }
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
        let mut assistant2 = message("a2", "assistant", "## 实施计划\n\n步骤");
        assistant2.created_at = 2_100;
        assistant2.completed_at = Some(3_000);
        transcript.messages = vec![user, assistant, t1, t2, assistant2];

        let mut store = TranscriptStore::new();
        let sync = store.sync("s1", &transcript);
        assert!(sync.reset);
        let kinds: Vec<_> = store.rows().iter().map(|row| row.kind.clone()).collect();
        assert!(matches!(kinds[0], RowKind::Message { index: 0 }));
        match &kinds[1] {
            RowKind::Assistant {
                message,
                tools,
                latest,
                ..
            } => {
                assert_eq!(*message, 1);
                assert_eq!(tools, &vec![2, 3]);
                assert!(!*latest);
            }
            other => panic!("expected assistant row, got {other:?}"),
        }
        assert!(matches!(
            kinds[2],
            RowKind::Assistant {
                message: 4,
                latest: true,
                ..
            }
        ));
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
    fn orphan_tools_keep_group_row_and_extras() {
        let mut transcript = Transcript::default();
        let mut user = message("u1", "user", "问");
        user.created_at = 0;
        let mut t1 = message("t1", "tool", "");
        t1.tool_name = Some("read".into());
        t1.tool_status = Some("done".into());
        t1.created_at = 100;
        let mut assistant = message("a1", "assistant", "答");
        assistant.created_at = 200;
        assistant.completed_at = Some(500);
        transcript.messages = vec![user, t1, assistant];
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        let keys: Vec<_> = store.rows().iter().map(|row| row.key.clone()).collect();
        assert_eq!(keys[0], "msg:0:u1");
        assert_eq!(keys[1], "tools:1:t1");
        assert!(matches!(store.rows()[1].kind, RowKind::ToolGroup { .. }));
        assert_eq!(keys[2], "msg:2:a1");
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
    fn prose_only_hides_tool_groups_and_keeps_extras() {
        let mut transcript = Transcript::default();
        let mut user = message("u1", "user", "问");
        user.created_at = 0;
        let mut t1 = message("t1", "tool", "");
        t1.tool_name = Some("read".into());
        t1.tool_status = Some("done".into());
        t1.created_at = 100;
        let mut assistant = message("a1", "assistant", "答");
        assistant.created_at = 200;
        assistant.completed_at = Some(500);
        transcript.messages = vec![user, t1, assistant];
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert!(store
            .rows()
            .iter()
            .any(|row| matches!(row.kind, RowKind::ToolGroup { .. })));
        let sync = store.sync_with_prose("s1", &transcript, true);
        assert!(!sync.reset);
        assert!(sync.patch.is_some());
        assert!(!store
            .rows()
            .iter()
            .any(|row| matches!(row.kind, RowKind::ToolGroup { .. })));
        assert!(store
            .rows()
            .iter()
            .any(|row| matches!(row.kind, RowKind::TurnSummary { .. })));
        let sync = store.sync_with_prose("s1", &transcript, false);
        assert!(sync.patch.is_some());
        assert!(store
            .rows()
            .iter()
            .any(|row| matches!(row.kind, RowKind::ToolGroup { .. })));
    }

    #[test]
    fn 折叠表记录用户切换且思考与正文分开存储() {
        let mut store = TranscriptStore::new();
        assert!(!store.is_expanded("s", "think:a1"));
        assert!(!store.user_toggled("s", "think:a1"));
        store.toggle_expanded("s", "think:a1");
        assert!(store.is_expanded("s", "think:a1"));
        assert!(store.user_toggled("s", "think:a1"));
        let entry = store.message_collapse("s", "a1").expect("应有消息折叠记录");
        assert_eq!(entry.thinking_open, Some(true));
        assert!(entry.markdown.is_none());

        store.toggle_expanded_with_default("s", "md:a1", true);
        let entry = store.message_collapse("s", "a1").unwrap();
        assert_eq!(entry.markdown.map(|state| state.expanded), Some(false));
        assert!(entry.tools.is_empty());

        store.toggle_expanded_with_default("s", "tool-out:a1", false);
        let entry = store.message_collapse("s", "a1").unwrap();
        assert_eq!(entry.thinking_open, Some(true));
        assert_eq!(entry.markdown.map(|state| state.expanded), Some(false));
        assert_eq!(
            entry.tools.get("tool-out:a1"),
            Some(&CollapseState {
                expanded: true,
                user_toggled: true
            })
        );
    }

    #[test]
    fn default_expanded_state_can_be_overridden() {
        let mut store = TranscriptStore::new();
        assert!(store.is_expanded_with_default("s", "latest-tool", true));
        store.toggle_expanded_with_default("s", "latest-tool", true);
        assert!(!store.is_expanded_with_default("s", "latest-tool", true));
        assert!(!store.is_expanded_with_default("s", "other", false));
    }

    #[test]
    fn 折叠表二十会话按先进先出淘汰且可主动丢弃() {
        let mut store = TranscriptStore::new();
        for index in 0..MAX_COLLAPSE_SESSIONS {
            store.set_collapse(&format!("s{index}"), "tool:t1", true);
        }
        store.set_collapse("s0", "tool:t1", false);
        assert!(!store.is_expanded("s0", "tool:t1"));
        store.set_collapse("s-new", "tool:t1", true);
        assert!(!store.is_expanded("s0", "tool:t1"));
        assert!(store.is_expanded("s-new", "tool:t1"));
        assert!(store.is_expanded("s1", "tool:t1"));

        store.discard_session("s1");
        assert!(!store.is_expanded("s1", "tool:t1"));
        assert!(store.is_expanded("s2", "tool:t1"));
        assert!(store.collapses.len() <= MAX_COLLAPSE_SESSIONS);
    }
}
