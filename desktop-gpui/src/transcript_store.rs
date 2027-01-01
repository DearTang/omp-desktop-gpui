//! 会话对话行模型：把消息流压成稳定 key 的行，供 ListState 增量 splice。
//!
//! 行只保存消息下标与轻量摘要，正文渲染时回读 Transcript；流式 token 更新
//! 不重建行模型，只在结构变化（新增消息、流式结束、工具状态、历史替换）时重建。
//!
//! 助手正文与紧随其后的工具调用合并为同一行（对齐 Tauri `MessageRow` 把
//! `tools` 挂在 assistant 消息上的结构）；没有正文的思考消息与连续工具调用
//! 一起收进同一组（`ToolGroup`），避免每个思考/工具各占一行。

use std::collections::{HashMap, HashSet, VecDeque};

use omp_core::plan_detect::{compute_plan_cards, PlanCard};
use omp_core::session_transcript::{Transcript, TranscriptMessage};
use omp_core::turn_stats::{compute_turn_summaries, TurnSummary};

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    /// 用户 / 系统 / 命令等非工具消息。
    Message { index: usize },
    /// 助手正文 + 紧随其后的工具调用。
    Assistant {
        message: usize,
        tools: Vec<usize>,
        /// 该消息是计划卡片挂点（计划正文不参与长文折叠）。
        plan_anchor: bool,
        /// 该消息是待确认计划的标题消息（正文分段可批注）。
        plan_annotatable: bool,
        /// 消息仍在流式输出：参与行相等性，流式起止时让该行重新测量高度。
        live: bool,
    },
    /// 没有前置助手正文的连续步骤：思考消息 + 工具调用（例如历史片段只有工具卡）。
    ToolGroup {
        indices: Vec<usize>,
        /// 组内有消息仍在流式输出（同上，用于触发行重测）。
        live: bool,
    },
    TurnSummary { summary: TurnSummary },
    PlanCard { card: PlanCard },
    /// 一轮执行过程的折叠摘要行（点击展开/收起整轮过程）。
    ///
    /// 行模型与展示模式无关；`never` 模式下由视图隐藏该行，不参与折叠。
    TurnFold { fold: TurnFold },
    /// 运行中的状态行（计时起点 + 状态语）。
    RunningStatus { start_at: i64 },
}

/// 一轮执行过程的折叠信息：摘要行显示用。
#[derive(Clone, Debug, PartialEq)]
pub struct TurnFold {
    /// 折叠键（`fold:<question_id>`）。
    pub key: String,
    /// 该轮是否仍在进行（运行中默认展开，完成后默认折叠）。
    pub running: bool,
    /// 该轮以失败收尾（摘要行红色「异常」）。
    pub failed: bool,
    /// 该轮起始时刻（毫秒时间戳），运行中耗时实时计算。
    pub start_at: i64,
    /// 完成后的耗时（毫秒）。
    pub duration_ms: i64,
    /// 思考次数（thinking 非空的消息数）。
    pub thinking_count: usize,
    /// 工具调用次数。
    pub tool_count: usize,
    /// 本轮 assistant usage 之和（底部状态行显示）。
    pub tokens: Option<i64>,
    /// 会话级后台任务数（只挂在最后一轮）。
    pub background_jobs: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldRole {
    /// 过程行：折叠时整行隐藏。
    Process,
    /// 最终回答行：折叠时隐藏思考与工具，只留正文。
    Final,
}

/// 行所属轮次的折叠角色。
#[derive(Clone, Debug, PartialEq)]
pub struct RowFold {
    pub key: String,
    pub running: bool,
    pub role: FoldRole,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptRow {
    pub key: String,
    pub kind: RowKind,
    /// 所属轮次的执行过程折叠角色；None 表示不参与折叠。
    pub fold: Option<RowFold>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowPatch {
    pub start: usize,
    pub removed: usize,
    pub inserted: usize,
    /// 从 `start` 起连续 N 行身份不变、仅内容变化，重测而不是 splice。
    pub remeasure_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct StoreSync {
    /// 切换会话或需要整体重建（ListState::reset）。
    pub reset: bool,
    pub patch: Option<RowPatch>,
    pub changed: bool,
    /// 行首消息 ID 是否变化（历史窗口头部裁剪），供视图保留稳定行锚点。
    pub head_trimmed: bool,
}

const INTERNAL_CUSTOM_TYPES: &[&str] = &[
    "irc:incoming",
    "async-result",
    "async-notify",
    "mem0-recall",
    "mid-run-todo-nudge",
    "tool-command-mount-notice",
    "eval-state-context",
    "lsp-late-diagnostic",
    "mcp-instructions-notice",
    "tool-call-loop-redirect",
    "eval-prelude-guide",
    "xdev-mount-notice",
    "eval-prelude-notice",
    "todo-error-reminder",
    "resolve-reminder",
    "image-attachment-description",
    "goal-mode-context",
    "interrupted-thinking",
    "idle-compaction-marker",
    "thinking-loop-redirect",
    "skill-notice",
];

const INTERNAL_ENVELOPES: &[(&str, &str)] = &[
    ("<irc", "</irc>"),
    ("<system-notice", "</system-notice>"),
    ("<system-reminder", "</system-reminder>"),
    ("<system-interrupt", "</system-interrupt>"),
    ("<goal_context", "</goal_context>"),
    ("<instruction", "</instruction>"),
];

fn has_internal_envelope(text: &str, open: &str, close: &str) -> bool {
    let text = text.trim();
    let Some(rest) = text.strip_prefix(open) else {
        return false;
    };
    rest.chars()
        .next()
        .is_some_and(|ch| ch == '>' || ch.is_whitespace())
        && text.ends_with(close)
}

fn is_internal_wrapped_message(message: &TranscriptMessage) -> bool {
    if message
        .custom_type
        .as_deref()
        .is_some_and(|custom_type| INTERNAL_CUSTOM_TYPES.contains(&custom_type))
    {
        return true;
    }
    if message.role == "user" {
        return false;
    }
    let is_envelope = |text: &str| {
        INTERNAL_ENVELOPES
            .iter()
            .any(|(open, close)| has_internal_envelope(text, open, close))
    };
    is_envelope(&message.text) || is_envelope(&message.tool_result)
}

#[derive(Clone, Debug, PartialEq)]
struct MessageSig {
    id: String,
    role: String,
    hidden: bool,
    /// 是否归类为“步骤”（无正文助手/工具）。正文从空变非空会翻转它，必须触发行结构重建。
    step: bool,
    streaming: bool,
    interrupted: bool,
    tool_status: Option<String>,
    stop_reason: Option<String>,
    completed_at: Option<i64>,
    tool_name: Option<String>,
    usage: Option<i64>,
    output_usage: Option<i64>,
    background_job: bool,
    /// 思考正文是否为空：变化要重建行模型，折叠摘要的「思考 N 次」才会在流式期间刷新。
    has_thinking: bool,
}

impl MessageSig {
    fn from(message: &TranscriptMessage) -> Self {
        Self {
            id: message.id.clone(),
            role: message.role.clone(),
            hidden: is_internal_wrapped_message(message),
            step: is_step_message(message),
            streaming: message.streaming,
            interrupted: message.interrupted,
            tool_status: message.tool_status.clone(),
            stop_reason: message.stop_reason.clone(),
            completed_at: message.completed_at,
            tool_name: message.tool_name.clone(),
            usage: message.usage,
            output_usage: message.output_usage,
            background_job: message.background_job,
            has_thinking: !message.thinking.trim().is_empty(),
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
    background_jobs: u32,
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
            background_jobs: transcript.background_jobs,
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
    output_tokens: i64,
    output_duration_ms: i64,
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
    /// 详情块「收起/展开」覆盖；未手动切换的思考/工具块按它决定默认态。
    forced_expanded: HashMap<String, bool>,
    /// 全局详情切换后强制展开轮次外壳（用户仍可单独折叠某一轮）。
    forced_fold_expanded: HashMap<String, bool>,
    /// 设置里的「详情默认状态」：未手动切换且无会话级强制时，为详情块提供默认展开值。
    details_default_expanded: bool,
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
            forced_fold_expanded: HashMap::new(),
            details_default_expanded: false,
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

    pub fn total_output_tokens(&self) -> i64 {
        self.totals.output_tokens
    }

    pub fn total_output_duration_ms(&self) -> i64 {
        self.totals.output_duration_ms
    }

    /// 某个轮次折叠键对应的行区间 `[摘要行, 最后一个过程/最终回答行)`，用于只重测这一段。
    pub fn fold_row_range(&self, key: &str) -> Option<(usize, usize)> {
        let mut start = None;
        let mut end = 0;
        for (index, row) in self.rows.iter().enumerate() {
            let part = matches!(&row.kind, RowKind::TurnFold { fold } if fold.key == key)
                || row.fold.as_ref().is_some_and(|fold| fold.key == key);
            if part {
                start.get_or_insert(index);
                end = index + 1;
            }
        }
        start.map(|start| (start, end))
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
                    head_trimmed: false,
                };
            }
            // 头尾同时变化（裁剪旧轮次又追加新轮次）时 diff 会退化为整段替换，
            // 仍必须以首行 key 是否变化判断头部裁剪，供视图恢复阅读锚点。
            let head_trimmed = old_rows.first().map(|row| row.key.as_str())
                != self.rows.first().map(|row| row.key.as_str());
            let patch = diff_rows(&old_rows, &self.rows);
            return StoreSync {
                reset: false,
                patch,
                changed: true,
                head_trimmed,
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
                removed: 0,
                inserted: 0,
                remeasure_count: 1,
            }),
            changed: true,
            head_trimmed: false,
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
        if key.starts_with("fold:") {
            return self.forced_fold_expanded.get(session).copied().unwrap_or(default);
        }
        // 助手正文折叠属于内容阅读态，不跟随「收起详情」开关。
        if key.starts_with("md:") {
            return default;
        }
        match self.forced_expanded.get(session).copied() {
            Some(forced) => forced,
            None => default || self.details_default_expanded,
        }
    }

    /// 设置「详情默认状态」偏好；返回是否发生变化。
    pub fn set_details_default_expanded(&mut self, value: bool) -> bool {
        let changed = self.details_default_expanded != value;
        self.details_default_expanded = value;
        changed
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

    /// 设置轮次外壳强制展开；None 恢复 ProcessDisplay 自动规则。
    pub fn set_force_fold_expanded(&mut self, session: &str, value: Option<bool>) -> bool {
        let changed = self.forced_fold_expanded.get(session).copied() != value;
        match value {
            Some(value) => {
                self.forced_fold_expanded.insert(session.to_owned(), value);
            }
            None => {
                self.forced_fold_expanded.remove(session);
            }
        }
        changed
    }

    /// 当前会话详情块是否展开：会话级强制优先，否则跟随设置里的默认状态。
    pub fn details_expanded(&self) -> bool {
        self.forced_expanded
            .get(&self.session)
            .copied()
            .unwrap_or(self.details_default_expanded)
    }

    /// 全局详情切换前清掉思考/工具块的手动例外，保留正文折叠状态。
    pub fn clear_detail_collapses(&mut self, session: &str) {
        let Some(entries) = self.collapses.get_mut(session) else {
            return;
        };
        for entry in entries.values_mut() {
            entry.thinking_open = None;
            entry.tools.clear();
        }
        entries.retain(|_, entry| {
            entry.thinking_open.is_some() || entry.markdown.is_some() || !entry.tools.is_empty()
        });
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
    /// 消息窗口裁剪后移除已不在转录中的折叠状态，避免状态表反向增长。
    pub fn prune_collapses(&mut self, session: &str, messages: &[TranscriptMessage]) {
        let Some(entries) = self.collapses.get_mut(session) else {
            return;
        };
        let retained: HashSet<&str> = messages.iter().map(|message| message.id.as_str()).collect();
        entries.retain(|id, _| retained.contains(id.as_str()));
    }

    pub fn discard_session(&mut self, session: &str) {
        self.collapses.remove(session);
        self.collapse_order.retain(|item| item != session);
        self.forced_expanded.remove(session);
        self.forced_fold_expanded.remove(session);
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
        RowKind::TurnSummary { .. }
        | RowKind::PlanCard { .. }
        | RowKind::TurnFold { .. }
        | RowKind::RunningStatus { .. } => false,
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
    let removed = old.len() - prefix - suffix;
    let inserted = new.len() - prefix - suffix;
    let same_replaced_rows = removed > 0
        && removed == inserted
        && old[prefix..prefix + removed]
            .iter()
            .zip(&new[prefix..prefix + inserted])
            .all(|(old, new)| old.key == new.key);
    Some(RowPatch {
        start: prefix,
        removed: if same_replaced_rows { 0 } else { removed },
        inserted: if same_replaced_rows { 0 } else { inserted },
        remeasure_count: if same_replaced_rows { removed } else { 0 },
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
    let mut totals = Totals {
        duration_ms: transcript.archived_stats.duration_ms,
        tokens: transcript.archived_stats.tokens,
        output_tokens: transcript.archived_stats.output_tokens,
        output_duration_ms: transcript.archived_stats.output_duration_ms,
        ..Totals::default()
    };
    for summary in &summaries {
        totals.duration_ms += summary.duration_ms;
        totals.tokens += summary.tokens.unwrap_or(0);
        totals.output_tokens += summary.output_tokens.unwrap_or(0);
        totals.output_duration_ms += summary.output_duration_ms;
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
    let mut plan_anchors: HashSet<usize> = HashSet::new();
    let mut plan_annotatable_ids: HashSet<String> = HashSet::new();
    for card in compute_plan_cards(messages, live) {
        if card.pending {
            plan_annotatable_ids.insert(card.plan_id.clone());
        }
        if let Some(index) = id_to_index.get(card.anchor_id.as_str()) {
            plan_anchors.insert(*index);
            extras.entry(*index).or_default().push(RowKind::PlanCard {
                card: card.clone(),
            });
        }
    }

    let mut rows = Vec::with_capacity(messages.len() + extras.len() + 1);
    let mut index = 0;
    while index < messages.len() {
        if is_step_message(&messages[index]) {
            let start = index;
            let mut indices = Vec::new();
            while index < messages.len() && is_step_message(&messages[index]) {
                if !is_internal_wrapped_message(&messages[index]) {
                    indices.push(index);
                }
                index += 1;
            }
            if !prose_only && !indices.is_empty() {
                let first = &messages[indices[0]];
                let live = indices.iter().any(|index| messages[*index].streaming);
                rows.push(TranscriptRow {
                    key: format!("tools:{}", first.id),
                    kind: RowKind::ToolGroup { indices, live },
                    fold: None,
                });
            }
            for at in start..index {
                if let Some(items) = extras.remove(&at) {
                    for kind in items {
                        rows.push(extra_row(kind, messages));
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
            let tools: Vec<usize> = (tool_start..index)
                .filter(|tool_index| !is_internal_wrapped_message(&messages[*tool_index]))
                .collect();
            let message = &messages[message_index];
            if !is_internal_wrapped_message(message) {
                rows.push(TranscriptRow {
                    key: format!("msg:{}", message.id),
                    kind: RowKind::Assistant {
                        message: message_index,
                        tools: if prose_only { Vec::new() } else { tools },
                        plan_anchor: plan_anchors.contains(&message_index),
                        plan_annotatable: plan_annotatable_ids.contains(message.id.as_str()),
                        live: message.streaming,
                    },
                    fold: None,
                });
            }
            for at in message_index..index {
                if let Some(items) = extras.remove(&at) {
                    for kind in items {
                        rows.push(extra_row(kind, messages));
                    }
                }
            }
            continue;
        }
        let message = &messages[index];
        if !is_internal_wrapped_message(message) {
            rows.push(TranscriptRow {
                key: format!("msg:{}", message.id),
                kind: RowKind::Message { index },
                fold: None,
            });
        }
        if let Some(items) = extras.remove(&index) {
            for kind in items {
                rows.push(extra_row(kind, messages));
            }
        }
        index += 1;
    }
    apply_turn_folds(&mut rows, messages, &summaries, live);
    // 每轮只有一条状态行：轮末已有 TurnFold/TurnSummary 时不再追加独立行，
    // 避免运行间隙里多出一行再收回造成列表上下跳。
    let has_turn_status_row = matches!(
        rows.last().map(|row| &row.kind),
        Some(RowKind::TurnFold { .. } | RowKind::TurnSummary { .. })
    );
    if !has_turn_status_row && live {
        let start_at = summaries
            .last()
            .map(|summary| summary.start_at)
            .filter(|start_at| *start_at > 0)
            .or_else(|| {
                messages
                    .last()
                    .map(|message| message.created_at)
                    .filter(|start_at| *start_at > 0)
            })
            .unwrap_or(0);
        rows.push(TranscriptRow {
            key: "running-status".into(),
            kind: RowKind::RunningStatus { start_at },
            fold: None,
        });
    }
    (rows, totals)
}

/// 按用户消息切轮次：每轮末只放一行状态行（运行中显示活动，完成后显示耗时/次数/Tokens）。
///
/// 有过程且可折叠的轮次用 `TurnFold` 承载折叠键；其余轮次用同样单行样式的
/// `TurnSummary`。过程行折叠时隐藏、最终回答常显，点击状态行展开/收起。
fn apply_turn_folds(
    rows: &mut Vec<TranscriptRow>,
    messages: &[TranscriptMessage],
    summaries: &[TurnSummary],
    session_live: bool,
) {
    let summary_by_question: HashMap<&str, &TurnSummary> = summaries
        .iter()
        .map(|summary| (summary.question_id.as_str(), summary))
        .collect();
    let mut user_rows: Vec<(usize, usize)> = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        if let RowKind::Message { index } = &row.kind {
            if messages
                .get(*index)
                .is_some_and(|message| message.role == "user")
            {
                user_rows.push((row_index, *index));
            }
        }
    }
    // 从后往前插入状态行，前面的行下标不受影响。
    for turn_index in (0..user_rows.len()).rev() {
        let (user_row, user_message_index) = user_rows[turn_index];
        let start = user_row + 1;
        let end = user_rows
            .get(turn_index + 1)
            .map(|(next_row, _)| *next_row)
            .unwrap_or(rows.len());
        if start >= end {
            continue;
        }
        let question = &messages[user_message_index];
        let Some(summary) = summary_by_question.get(question.id.as_str()).copied() else {
            continue;
        };
        // 会话仍在运行时，最后一轮视为进行中：消息 streaming/tool_status 在工具间隙
        // 会瞬时为 false，直接跟随它会让整轮过程在运行中反复自动收起/展开。
        // 会话空闲（真正完成）后 running 变回 false，按「回答完成后折叠」收起。
        let running = summary.running || (session_live && turn_index + 1 == user_rows.len());
        let final_row = rows[start..end]
            .iter()
            .rposition(|row| matches!(&row.kind, RowKind::Assistant { tools, .. } if tools.is_empty()))
            .map(|offset| start + offset);
        let process_rows: Vec<usize> = rows[start..end]
            .iter()
            .enumerate()
            .filter_map(|(offset, row)| match &row.kind {
                RowKind::ToolGroup { .. } | RowKind::Assistant { .. } => Some(start + offset),
                _ => None,
            })
            .filter(|row_index| Some(*row_index) != final_row)
            .collect();
        let turn_end_message = messages[user_message_index + 1..]
            .iter()
            .position(|message| message.role == "user")
            .map(|offset| user_message_index + 1 + offset)
            .unwrap_or(messages.len());
        let turn_messages = &messages[user_message_index + 1..turn_end_message];
        let thinking_count = turn_messages
            .iter()
            .filter(|message| {
                !is_internal_wrapped_message(message) && !message.thinking.trim().is_empty()
            })
            .count();
        let tool_count = turn_messages
            .iter()
            .filter(|message| {
                !is_internal_wrapped_message(message) && message.tool_name.is_some()
            })
            .count();
        let foldable = !process_rows.is_empty() && (final_row.is_some() || running);
        if foldable {
            let key = format!("fold:{}", question.id);
            for row_index in &process_rows {
                rows[*row_index].fold = Some(RowFold {
                    key: key.clone(),
                    running,
                    role: FoldRole::Process,
                });
            }
            if let Some(final_row) = final_row {
                rows[final_row].fold = Some(RowFold {
                    key: key.clone(),
                    running,
                    role: FoldRole::Final,
                });
            }
            rows.insert(
                end,
                TranscriptRow {
                    key: key.clone(),
                    kind: RowKind::TurnFold {
                        fold: TurnFold {
                            key,
                            running,
                            failed: summary.failed,
                            start_at: summary.start_at,
                            duration_ms: summary.duration_ms,
                            thinking_count,
                            tool_count,
                            tokens: summary.tokens,
                            background_jobs: summary.background_jobs,
                        },
                    },
                    fold: None,
                },
            );
        } else {
            rows.insert(
                end,
                TranscriptRow {
                    key: format!("turn:{}", summary.anchor_id),
                    kind: RowKind::TurnSummary {
                        summary: summary.clone(),
                    },
                    fold: None,
                },
            );
        }
    }
}

/// 无正文的助手消息（思考/空回包）与工具调用都属于「步骤」：连续出现时收进同一组。
fn is_step_message(message: &TranscriptMessage) -> bool {
    message.tool_name.is_some()
        || (message.role == "assistant"
            && message.text.trim().is_empty()
            && message.images.is_empty())
}

fn extra_row(kind: RowKind, messages: &[TranscriptMessage]) -> TranscriptRow {
    let key = match &kind {
        RowKind::TurnSummary { summary } => format!("turn:{}", summary.anchor_id),
        RowKind::PlanCard { card } => format!("plan:{}:{}", card.anchor_id, card.plan_id),
        RowKind::Message { index } | RowKind::Assistant { message: index, .. } => messages
            .get(*index)
            .map_or_else(|| format!("msg:{index}"), |message| format!("msg:{}", message.id)),
        RowKind::ToolGroup { indices, .. } => indices
            .first()
            .and_then(|index| messages.get(*index))
            .map_or_else(|| "tools:unknown".into(), |message| format!("tools:{}", message.id)),
        RowKind::TurnFold { fold } => fold.key.clone(),
        RowKind::RunningStatus { .. } => "running-status".into(),
    };
    TranscriptRow {
        key,
        kind,
        fold: None,
    }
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
    fn internal_wrapped_messages_are_hidden_from_rows() {
        let mut transcript = Transcript::default();
        let mut irc = message("irc-1", "system", "<irc>\nIncoming IRC message from agent `34600`:\ninternal\n</irc>");
        irc.custom_type = Some("irc:incoming".into());
        let mut irc_tool = message("irc-tool", "tool", "<irc>\nIncoming RPC message from agent '34600':\ninternal\n</irc>");
        irc_tool.tool_name = Some("wait".into());
        irc_tool.tool_status = Some("success".into());
        let mut memory = message("memory-1", "system", "internal memory injection");
        memory.custom_type = Some("mem0-recall".into());
        transcript.messages = vec![
            irc,
            irc_tool,
            memory,
            message("notice-1", "system", "<system-notice id=\"mcp-instructions\">internal</system-notice>"),
            message("reminder-1", "system", "<system-reminder>internal</system-reminder>"),
            message("interrupt-1", "system", "<system-interrupt reason=\"loop\">internal</system-interrupt>"),
            message("goal-1", "system", "<goal_context>internal</goal_context>"),
            message("instruction-1", "system", "<instruction>internal</instruction>"),
        ];

        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert!(store.rows().is_empty(), "内部包装消息不应生成会话行");
    }

    #[test]
    fn internal_irc_tool_is_hidden_from_assistant_row() {
        let mut transcript = Transcript::default();
        let mut hidden_tool = message("irc-tool-2", "tool", "<irc>\nIncoming IRC message from agent `34600`:\ninternal\n</irc>");
        hidden_tool.tool_name = Some("wait".into());
        hidden_tool.tool_status = Some("success".into());
        transcript.messages = vec![message("a1", "assistant", "visible answer"), hidden_tool];

        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert_eq!(store.rows().len(), 1);
        match &store.rows()[0].kind {
            RowKind::Assistant { tools, .. } => assert!(tools.is_empty()),
            other => panic!("expected assistant row, got {other:?}"),
        }
    }

    #[test]
    fn ordinary_system_and_tool_messages_stay_visible() {
        let mut transcript = Transcript::default();
        let mut tool = message("tool-1", "tool", "ordinary output");
        tool.tool_name = Some("bash".into());
        tool.tool_status = Some("success".into());
        transcript.messages = vec![message("sys-1", "system", "ordinary notice"), tool];

        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert_eq!(store.rows().len(), 2);
        assert!(matches!(store.rows()[0].kind, RowKind::Message { index: 0 }));
        assert!(matches!(store.rows()[1].kind, RowKind::ToolGroup { .. }));
    }

    #[test]
    fn user_text_and_visible_custom_messages_stay_visible() {
        let mut transcript = Transcript::default();
        let mut workflow = message("workflow-1", "system", "workflow output");
        workflow.custom_type = Some("workflow-result".into());
        let mut daemon = message("daemon-1", "system", "Supervised process api exited without an exit code.");
        daemon.custom_type = Some("launch-completion".into());
        transcript.messages = vec![
            message("user-1", "user", "<system-notice>用户粘贴的文本</system-notice>"),
            workflow,
            daemon,
        ];

        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        for index in 0..3 {
            assert!(
                store.rows().iter().any(|row| row_contains(row, index)),
                "可见消息 {index} 不应被过滤"
            );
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
        let assistant_index = kinds
            .iter()
            .position(|kind| matches!(kind, RowKind::Assistant { message: 1, .. }))
            .expect("过程助手行");
        match &kinds[assistant_index] {
            RowKind::Assistant { message, tools, .. } => {
                assert_eq!(*message, 1);
                assert_eq!(tools, &vec![2, 3]);
            }
            _ => unreachable!(),
        }
        let final_index = kinds
            .iter()
            .position(|kind| matches!(kind, RowKind::Assistant { message: 4, .. }))
            .expect("最终回答行");
        let fold_index = kinds
            .iter()
            .position(|kind| matches!(kind, RowKind::TurnFold { .. }))
            .expect("轮末状态行");
        assert_eq!(fold_index, kinds.len() - 1, "状态行位于每轮最底部");
        match &kinds[fold_index] {
            RowKind::TurnFold { fold } => {
                assert_eq!(fold.key, "fold:u1");
                assert!(!fold.running);
                assert_eq!(fold.tool_count, 2);
            }
            _ => unreachable!(),
        }
        assert_eq!(
            store.rows()[assistant_index].fold.as_ref().map(|fold| fold.role),
            Some(FoldRole::Process)
        );
        assert_eq!(
            store.rows()[final_index].fold.as_ref().map(|fold| fold.role),
            Some(FoldRole::Final)
        );
        assert_eq!(
            store.fold_row_range("fold:u1"),
            Some((assistant_index, store.rows().len()))
        );
        assert!(!kinds.iter().any(|kind| matches!(kind, RowKind::TurnSummary { .. })));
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
    fn 无正文思考与相邻工具调用合并为同一组() {
        let mut transcript = Transcript::default();
        let mut think = message("think-1", "assistant", "");
        think.thinking = "先看下代码".into();
        let mut t1 = message("t1", "tool", "");
        t1.tool_name = Some("read".into());
        t1.tool_status = Some("done".into());
        let mut think2 = message("think-2", "assistant", "");
        think2.thinking = "再看下测试".into();
        let answer = message("a1", "assistant", "结论");
        transcript.messages = vec![think, t1, think2, answer];

        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        let kinds: Vec<_> = store.rows().iter().map(|row| row.kind.clone()).collect();
        match &kinds[0] {
            RowKind::ToolGroup { indices, .. } => assert_eq!(indices, &vec![0, 1, 2]),
            other => panic!("expected step group, got {other:?}"),
        }
        assert!(matches!(kinds[1], RowKind::Assistant { message: 3, .. }));
    }

    #[test]
    fn 多轮提问只保留最后一轮小结条() {
        let mut transcript = Transcript::default();
        let mut u1 = message("u1", "user", "问一");
        u1.created_at = 0;
        let mut a1 = message("a1", "assistant", "答一");
        a1.created_at = 100;
        a1.completed_at = Some(200);
        a1.usage = Some(10);
        let mut u2 = message("u2", "user", "问二");
        u2.created_at = 1_000;
        let mut a2 = message("a2", "assistant", "答二");
        a2.created_at = 1_100;
        a2.completed_at = Some(1_500);
        a2.usage = Some(20);
        transcript.messages = vec![u1, a1, u2, a2];
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        let summaries: Vec<_> = store
            .rows()
            .iter()
            .filter_map(|row| match &row.kind {
                RowKind::TurnSummary { summary } => Some(summary),
                _ => None,
            })
            .collect();
        assert_eq!(summaries.len(), 2, "每轮各一条单行状态摘要");
        assert_eq!(summaries[0].anchor_id, "a1");
        assert_eq!(summaries[0].tokens, Some(10));
        assert_eq!(summaries[1].anchor_id, "a2");
        assert_eq!(summaries[1].tokens, Some(20));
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
        assert_eq!(keys[0], "msg:u1");
        assert_eq!(keys[1], "tools:t1");
        assert_eq!(keys[2], "msg:a1");
        assert_eq!(keys[3], "fold:u1");
        assert!(matches!(store.rows()[1].kind, RowKind::ToolGroup { .. }));
    }

    #[test]
    fn content_update_remeasures_only_last_message_row() {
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
        assert_eq!(
            patch,
            RowPatch {
                start: rows,
                removed: 0,
                inserted: 0,
                remeasure_count: 1,
            }
        );
        assert!(!sync.reset);
    }

    #[test]
    fn tool_group_growth_remeasures_instead_of_resetting_anchor() {
        let mut transcript = Transcript::default();
        let user = message("u1", "user", "问");
        let mut tool = message("t1", "tool", "");
        tool.tool_name = Some("read".into());
        tool.tool_status = Some("running".into());
        transcript.messages = vec![user, tool];
        transcript.busy = true;
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        let mut next_tool = message("t2", "tool", "");
        next_tool.tool_name = Some("read".into());
        next_tool.tool_status = Some("running".into());
        transcript.messages.push(next_tool);
        transcript.revision += 1;
        let patch = store.sync("s1", &transcript).patch.unwrap();
        assert_eq!(
            patch,
            RowPatch {
                start: 1,
                removed: 0,
                inserted: 0,
                remeasure_count: 2,
            }
        );
    }

    #[test]
    fn head_trim_keeps_stable_keys_and_archived_totals() {
        let base = 1_700_000_000_000i64;
        let mut transcript = Transcript::default();
        transcript.retain_history_all = true;
        let mut raw = Vec::new();
        for turn in 0..201 {
            raw.push(serde_json::json!({
                "role":"user","id":format!("u{turn}"),"content":format!("问题 {turn}"),
                "timestamp":base + turn * 1000
            }));
            raw.push(serde_json::json!({
                "role":"assistant","id":format!("a{turn}"),"content":format!("回答 {turn}"),
                "timestamp":base + turn * 1000 + 100,"usage":{"total":10}
            }));
        }
        transcript.restore_messages(&raw);
        transcript.retain_history_all = false;
        assert_eq!(transcript.messages.len(), 402);
        assert_eq!(transcript.trim_history_window(), 2, "只按完整轮次裁掉最旧一轮");

        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        let tokens = store.total_tokens();
        let duration = store.total_duration_ms(0);
        assert!(tokens > 0, "助手 usage 应计入会话累计");
        let keys = store.rows().iter().map(|row| row.key.clone()).collect::<Vec<_>>();
        assert!(keys.iter().all(|key| !key.contains(":0:")));
        assert!(keys.contains(&"msg:u2".into()));

        for turn in 201..211 {
            transcript
                .messages
                .push(omp_core::session_transcript::TranscriptMessage {
                    id: format!("u{turn}"),
                    role: "user".into(),
                    text: "新问题".into(),
                    created_at: base + turn * 1000,
                    ..Default::default()
                });
            transcript
                .messages
                .push(omp_core::session_transcript::TranscriptMessage {
                    id: format!("a{turn}"),
                    role: "assistant".into(),
                    text: "新回答".into(),
                    created_at: base + turn * 1000 + 100,
                    completed_at: Some(base + turn * 1000 + 200),
                    usage: Some(10),
                    ..Default::default()
                });
        }
        transcript.revision += 1;
        transcript.structure_epoch += 1;
        store.sync("s1", &transcript);
        let tokens_before_trim = store.total_tokens();
        let duration_before_trim = store.total_duration_ms(0);
        assert_eq!(tokens_before_trim, tokens + 100, "新增 10 轮应计入累计");
        assert!(transcript.trim_history_window() > 0, "追加后应再次按整轮裁剪");
        transcript.revision += 1;
        transcript.structure_epoch += 1;
        store.sync("s1", &transcript);
        assert!(!store.rows().iter().any(|row| row.key == "msg:u2"));
        assert!(store.rows().iter().any(|row| row.key == "msg:u22"));
        // 被裁轮次的耗时与 token 计入 archived_stats，会话累计不缩水。
        assert_eq!(store.total_tokens(), tokens_before_trim, "裁剪前后 token 累计不应变化");
        assert_eq!(store.total_duration_ms(0), duration_before_trim, "裁剪前后耗时累计不应变化");
        assert!(duration_before_trim > duration, "新增轮次应计入耗时累计");
    }

    #[test]
    fn details_default_expands_only_when_not_forced_and_respects_block_default() {
        let mut store = TranscriptStore::new();
        store.sync("s1", &Transcript::default());
        assert!(!store.details_expanded(), "默认偏好为收起");
        // 未设置展开偏好时，显式默认 true（运行中思考 / 完全不折叠）仍然展开。
        assert!(store.is_expanded_with_default("s1", "think:t1", true));
        assert!(!store.is_expanded_with_default("s1", "think:t1", false));

        assert!(store.set_details_default_expanded(true));
        assert!(!store.set_details_default_expanded(true), "重复设置不算变化");
        assert!(store.details_expanded());
        // 显式默认 true（运行中思考/工具组）不受详情默认收起偏好压制。
        assert!(store.is_expanded_with_default("s1", "think:t1", true));
        assert!(store.is_expanded_with_default("s1", "group:g1", true));
        // 会话级强制（全部收起）优先于设置偏好。
        store.set_force_expanded("s1", Some(false));
        assert!(!store.is_expanded_with_default("s1", "think:t1", false));
        assert!(!store.is_expanded_with_default("s1", "group:g1", false));
        assert!(!store.details_expanded());
        // 正文折叠与轮次外壳不受详情默认状态影响。
        store.set_force_expanded("s1", None);
        assert!(!store.is_expanded_with_default("s1", "md:m1", false));
        assert!(!store.is_expanded_with_default("s1", "fold:q1", false));
    }

    #[test]
    fn details_force_skips_turn_folds_and_markdown_and_clears_manual_details() {
        let mut store = TranscriptStore::new();
        store.sync("s1", &Transcript::default());
        assert!(store.set_force_expanded("s1", Some(false)));
        assert!(!store.is_expanded_with_default("s1", "think:t1", true));
        assert!(!store.is_expanded_with_default("s1", "group:g1", true));
        assert!(!store.is_expanded_with_default("s1", "tool:t1", true));
        // 助手正文折叠不属于详情开关作用域。
        assert!(store.is_expanded_with_default("s1", "md:m1", true));
        // 未手动触发全局切换时，轮次外壳仍走 ProcessDisplay 默认。
        assert!(store.is_expanded_with_default("s1", "fold:q1", true));

        assert!(store.set_force_fold_expanded("s1", Some(true)));
        assert!(store.is_expanded_with_default("s1", "fold:q1", false));
        store.set_collapse("s1", "fold:q1", false);
        assert!(!store.is_expanded_with_default("s1", "fold:q1", true));
        store.set_collapse("s1", "md:m1", true);
        store.set_collapse("s1", "think:t1", true);

        store.clear_detail_collapses("s1");
        assert!(!store.is_expanded_with_default("s1", "think:t1", true));
        assert!(store.is_expanded_with_default("s1", "fold:q1", true));
        // 正文折叠的手动状态保留。
        assert!(store.is_expanded_with_default("s1", "md:m1", false));
    }

    #[test]
    fn running_status_row_appears_while_awaiting() {
        let mut transcript = Transcript::default();
        transcript.messages = vec![message("u1", "user", "hi")];
        transcript.awaiting_response = true;
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert!(matches!(
            store.rows().last().unwrap().kind,
            RowKind::RunningStatus { .. }
        ));
        transcript.awaiting_response = false;
        transcript.revision += 1;
        let sync = store.sync("s1", &transcript);
        assert!(sync.patch.is_some());
        assert!(!matches!(
            store.rows().last().unwrap().kind,
            RowKind::RunningStatus { .. }
        ));
    }

    #[test]
    fn turn_status_row_is_the_only_running_row() {
        let mut transcript = Transcript::default();
        let mut user = message("u1", "user", "问");
        user.created_at = 1_000;
        let mut reply = message("a1", "assistant", "答");
        reply.created_at = 1_100;
        reply.completed_at = Some(1_200);
        transcript.messages = vec![user, reply];
        transcript.awaiting_response = true;
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert!(matches!(
            store.rows().last().unwrap().kind,
            RowKind::TurnSummary { .. }
        ));
        assert!(!store
            .rows()
            .iter()
            .any(|row| matches!(row.kind, RowKind::RunningStatus { .. })));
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
    fn 运行中工具间隙最后一轮不自动收起() {
        let mut transcript = Transcript::default();
        transcript.busy = true;
        let mut user = message("u1", "user", "问");
        user.created_at = 1_000;
        let mut tool = message("t1", "tool", "");
        tool.tool_name = Some("read".into());
        tool.tool_status = Some("success".into());
        tool.created_at = 1_100;
        let mut reply = message("a1", "assistant", "答");
        reply.created_at = 1_200;
        reply.completed_at = Some(1_300);
        transcript.messages = vec![user, tool, reply];
        let fold_running = |store: &TranscriptStore| {
            store
                .rows()
                .iter()
                .find_map(|row| match &row.kind {
                    RowKind::TurnFold { fold } => Some(fold.running),
                    _ => None,
                })
                .expect("有过程的轮次应生成折叠摘要行")
        };
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert!(
            fold_running(&store),
            "会话运行中即使工具间隙无 streaming/running 消息，最后一轮也应保持运行中不收起"
        );

        transcript.busy = false;
        transcript.revision += 1;
        store.sync("s1", &transcript);
        assert!(!fold_running(&store), "会话空闲后轮次完成，按默认收起");
    }

    #[test]
    fn running_turn_fold_header_and_status_row() {
        let mut transcript = Transcript::default();
        transcript.busy = true;
        let mut user = message("u1", "user", "问");
        user.created_at = 1_000;
        let mut think = message("think-1", "assistant", "");
        think.thinking = "先想一想".into();
        think.streaming = true;
        think.created_at = 1_100;
        transcript.messages = vec![user, think];
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        let fold = store
            .rows()
            .iter()
            .find_map(|row| match &row.kind {
                RowKind::TurnFold { fold } => Some(fold.clone()),
                _ => None,
            })
            .expect("运行中轮次应有折叠摘要行");
        assert!(fold.running);
        assert_eq!(fold.thinking_count, 1);
        assert!(
            matches!(store.rows().last().unwrap().kind, RowKind::TurnFold { .. }),
            "运行中轮次只有一条状态行，位于轮末"
        );
        assert!(!store
            .rows()
            .iter()
            .any(|row| matches!(row.kind, RowKind::RunningStatus { .. })));
        let process = store
            .rows()
            .iter()
            .find(|row| matches!(row.kind, RowKind::ToolGroup { .. }))
            .expect("思考步骤组");
        assert_eq!(process.fold.as_ref().map(|fold| fold.role), Some(FoldRole::Process));
    }

    #[test]
    fn thinking_count_refreshes_when_thinking_streams_in() {
        let mut transcript = Transcript::default();
        transcript.busy = true;
        let mut user = message("u1", "user", "问");
        user.created_at = 1_000;
        let mut think = message("think-1", "assistant", "");
        think.streaming = true;
        think.created_at = 1_100;
        transcript.messages = vec![user, think];
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        let fold_count = |store: &TranscriptStore| {
            store
                .rows()
                .iter()
                .find_map(|row| match &row.kind {
                    RowKind::TurnFold { fold } => Some(fold.thinking_count),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(fold_count(&store), 0);
        transcript.messages[1].thinking = "先想清楚".into();
        transcript.revision += 1;
        store.sync("s1", &transcript);
        assert_eq!(fold_count(&store), 1, "思考开始输出后折叠摘要计数要跟上");
    }

    #[test]
    fn streaming_assistant_text_switches_step_row_to_message_row() {
        let mut transcript = Transcript::default();
        transcript.busy = true;
        let mut user = message("u1", "user", "问");
        user.created_at = 1_000;
        let mut assistant = message("a1", "assistant", "");
        assistant.streaming = true;
        assistant.created_at = 1_100;
        transcript.messages = vec![user, assistant];
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert!(
            store
                .rows()
                .iter()
                .any(|row| matches!(&row.kind, RowKind::ToolGroup { .. })),
            "空文本流式助手先归为步骤组"
        );
        assert!(
            !store
                .rows()
                .iter()
                .any(|row| matches!(&row.kind, RowKind::Assistant { message: 1, .. })),
            "正文出现前不应生成助手消息行"
        );

        transcript.revision += 1;
        let text = "正文到了".to_string();
        transcript.messages[1].text = text;
        store.sync("s1", &transcript);
        assert!(
            store
                .rows()
                .iter()
                .any(|row| matches!(&row.kind, RowKind::Assistant { message: 1, .. })),
            "正文出现后必须重建为可见助手消息行"
        );
    }

    #[test]
    fn completed_turn_without_final_answer_is_not_folded() {
        let mut transcript = Transcript::default();
        let mut user = message("u1", "user", "问");
        user.created_at = 0;
        let mut assistant = message("a1", "assistant", "我先查一下");
        assistant.created_at = 100;
        let mut tool = message("t1", "tool", "");
        tool.tool_name = Some("read".into());
        tool.tool_status = Some("done".into());
        tool.created_at = 200;
        transcript.messages = vec![user, assistant, tool];
        let mut store = TranscriptStore::new();
        store.sync("s1", &transcript);
        assert!(
            !store
                .rows()
                .iter()
                .any(|row| matches!(row.kind, RowKind::TurnFold { .. })),
            "最后一条 Assistant 挂着工具调用时不算最终回答，不应折叠"
        );
        assert!(store.rows().iter().all(|row| row.fold.is_none()));
    }

    #[test]
    fn prose_only_skips_turn_folds() {
        let mut transcript = Transcript::default();
        let mut user = message("u1", "user", "问");
        user.created_at = 0;
        let mut think = message("think-1", "assistant", "");
        think.thinking = "先看下代码".into();
        let mut tool = message("t1", "tool", "");
        tool.tool_name = Some("read".into());
        tool.tool_status = Some("done".into());
        let mut answer = message("a1", "assistant", "结论");
        answer.created_at = 500;
        transcript.messages = vec![user, think, tool, answer];
        let mut store = TranscriptStore::new();
        store.sync_with_prose("s1", &transcript, true);
        assert!(
            !store
                .rows()
                .iter()
                .any(|row| matches!(row.kind, RowKind::TurnFold { .. })),
            "只看对话不插入折叠摘要行"
        );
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
