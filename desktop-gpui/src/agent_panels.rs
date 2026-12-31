//! 子智能体：右侧详情标签（`AgentDetail`）与居中控制台（`AgentConsole`）。
//!
//! 两者共用一套状态与渲染：快照 `get_subagents`、帧 `subagent_lifecycle` /
//! `subagent_progress` 归并、转录 `get_subagent_messages` 的字节游标增量拉取。
//! 归并规则照 `src/services/omp/transcript.ts` 的 `applySubagents` /
//! `applySubagentFrame` / `subagentTranscriptToMessages`。

use std::collections::BTreeSet;
use std::time::Duration;

use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::component::input::{InputEvent, InputState};
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AnyElement, AppContext, Context, DialogSize, Entity,
    FeedbackKind, InteractiveElement as _, IntoElement, MyButton, MyDialog, MyIcon, MyTone,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription,
    ToastOptions, WeakEntity, Window,
};
use serde_json::{json, Value};

use crate::session_actor::Command;
use crate::task_hud::{AgentEntry, AgentState};
use crate::workbench::{UiEvent, Workbench};

/// 快照最多保留的条目数（与 Vue 侧 `MAX_SUBAGENT_VIEWS` 一致）。
const MAX_VIEWS: usize = 128;
/// 运行中的子智能体转录续拉间隔（Vue 侧 `POLL_INTERVAL_MS`）。
const POLL_MS: u64 = 2500;

/* ---------- 视图模型 ---------- */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubagentStatus {
    Running,
    Completed,
    Failed,
    Aborted,
    Unknown,
}

impl SubagentStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "运行中",
            Self::Completed => "已完成",
            Self::Failed => "失败",
            Self::Aborted => "已中止",
            Self::Unknown => "未知",
        }
    }

    pub fn is_running(self) -> bool {
        self == Self::Running
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Aborted)
    }

    fn parse(raw: &str) -> Self {
        match raw {
            "pending" | "started" | "running" | "active" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "aborted" => Self::Aborted,
            _ => Self::Unknown,
        }
    }

    fn tone(self) -> MyTone {
        match self {
            Self::Running => MyTone::Accent,
            Self::Completed => MyTone::Success,
            Self::Failed => MyTone::Danger,
            Self::Aborted => MyTone::Warning,
            Self::Unknown => MyTone::Neutral,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubagentRecentTool {
    pub name: String,
    pub args: Option<String>,
    pub intent: Option<String>,
    pub is_error: Option<bool>,
}

/// `AgentProgress` 的展示子集；omp 每 150ms 下发整份快照。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubagentProgress {
    pub last_intent: Option<String>,
    pub current_tool: Option<String>,
    pub current_tool_args: Option<String>,
    /// 已是时间正序（旧 → 新），渲染按顺序从上到下读。
    pub recent_output: Vec<String>,
    pub model_role: Option<String>,
    pub resolved_model_route: Option<String>,
    pub requests: Option<u64>,
    pub tokens: Option<u64>,
    pub cost: Option<f64>,
    pub tool_count: Option<u64>,
    pub duration_ms: Option<u64>,
    pub recent_tools: Vec<SubagentRecentTool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubagentView {
    pub id: String,
    pub index: i64,
    pub agent: String,
    pub description: Option<String>,
    pub status: SubagentStatus,
    pub task: Option<String>,
    pub assignment: Option<String>,
    pub session_file: Option<String>,
    pub parent_tool_call_id: Option<String>,
    pub detached: Option<bool>,
    pub progress: Option<SubagentProgress>,
    pub error: Option<String>,
    pub last_update: i64,
}

impl Default for SubagentStatus {
    fn default() -> Self {
        Self::Unknown
    }
}

impl SubagentView {
    /// 列表里的第二行：描述优先，其次任务与作业说明。
    pub fn summary(&self) -> &str {
        self.description
            .as_deref()
            .or(self.task.as_deref())
            .or(self.assignment.as_deref())
            .unwrap_or("")
    }

    /// 详情面板的「当前活动」：模型给的意图优先，其次「工具名 + 参数」。
    pub fn activity(&self) -> Option<String> {
        let progress = self.progress.as_ref()?;
        if let Some(intent) = progress
            .last_intent
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            return Some(intent.to_string());
        }
        let tool = progress.current_tool.as_deref()?.trim();
        if tool.is_empty() {
            return None;
        }
        let args = progress
            .current_tool_args
            .as_deref()
            .map(|args| args.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        Some(if args.is_empty() {
            tool.to_string()
        } else {
            format!("{tool} {args}")
        })
    }

    /// 尾窗兜底：omp 侧的自身输出最近几行。
    pub fn tail_output(&self) -> String {
        self.progress
            .as_ref()
            .map(|progress| progress.recent_output.join("\n"))
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
    System,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubagentTool {
    pub id: String,
    pub name: String,
    pub args: String,
    pub output: String,
    pub is_error: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubagentMessage {
    pub id: String,
    pub role: MessageRole,
    pub text: String,
    pub tools: Vec<SubagentTool>,
}

/* ---------- JSON 取值 ---------- */

fn str_at(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        match value.get(*key) {
            Some(Value::String(text)) if !text.is_empty() => return Some(text.clone()),
            Some(Value::Number(number)) => return Some(number.to_string()),
            Some(Value::Bool(flag)) => return Some(flag.to_string()),
            _ => {}
        }
    }
    None
}

fn num_at(value: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        match value.get(*key) {
            Some(Value::Number(number)) => {
                if let Some(int) = number.as_i64() {
                    return Some(int as f64);
                }
                if let Some(float) = number.as_f64() {
                    return Some(float);
                }
            }
            Some(Value::String(text)) => {
                if let Ok(parsed) = text.parse::<f64>() {
                    return Some(parsed);
                }
            }
            _ => {}
        }
    }
    None
}

fn uint_at(value: &Value, keys: &[&str]) -> Option<u64> {
    num_at(value, keys)
        .filter(|number| *number >= 0.0)
        .map(|number| number as u64)
}

fn bool_at(value: &Value, keys: &[&str]) -> Option<bool> {
    keys.iter().find_map(|key| match value.get(*key) {
        Some(Value::Bool(flag)) => Some(*flag),
        _ => None,
    })
}

fn object_at<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|inner| inner.is_object())
}

/// 终态错误/消息：对象形式读嵌套 message/error。
fn text_field(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        match value.get(*key) {
            Some(Value::Object(_)) => {
                if let Some(nested) = str_at(&value[*key], &["message", "error"]) {
                    return Some(nested);
                }
            }
            Some(Value::String(text)) if !text.is_empty() => return Some(text.clone()),
            Some(Value::Number(number)) => return Some(number.to_string()),
            Some(Value::Bool(flag)) => return Some(flag.to_string()),
            _ => {}
        }
    }
    None
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/* ---------- 快照 / 帧归并 ---------- */

fn parse_progress(raw: &Value) -> SubagentProgress {
    let recent_output = raw
        .get("recentOutput")
        .and_then(Value::as_array)
        .map(|lines| {
            lines
                .iter()
                .filter_map(Value::as_str)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // omp 侧 recentOutput 与 recentTools 都是时间倒序，展示要正序。
    let mut recent_output = recent_output;
    recent_output.reverse();
    let mut recent_tools = raw
        .get("recentTools")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let name = str_at(item, &["tool", "name"])?;
                    Some(SubagentRecentTool {
                        name,
                        args: str_at(item, &["args"]),
                        intent: str_at(item, &["intent"]),
                        is_error: bool_at(item, &["isError"]),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    recent_tools.reverse();
    SubagentProgress {
        last_intent: str_at(raw, &["lastIntent"]),
        current_tool: str_at(raw, &["currentTool"]),
        current_tool_args: str_at(raw, &["currentToolArgs"]),
        recent_output,
        model_role: str_at(raw, &["modelRole"]),
        resolved_model_route: str_at(raw, &["resolvedModelRoute"]),
        requests: uint_at(raw, &["requests"]),
        tokens: uint_at(raw, &["tokens"]),
        cost: num_at(raw, &["cost"]),
        tool_count: uint_at(raw, &["toolCount"]),
        duration_ms: uint_at(raw, &["durationMs"]),
        recent_tools,
    }
}

/// 只覆盖帧里真实存在的可选字段（缺省由调用方保留本地已知值）。
fn apply_optional(view: &mut SubagentView, raw: &Value) {
    if let Some(value) = str_at(raw, &["description"]) {
        view.description = Some(value);
    }
    if let Some(value) = str_at(raw, &["task"]) {
        view.task = Some(value);
    }
    if let Some(value) = str_at(raw, &["assignment"]) {
        view.assignment = Some(value);
    }
    if let Some(value) = str_at(raw, &["sessionFile"]) {
        view.session_file = Some(value);
    }
    if let Some(value) =
        str_at(raw, &["parentToolCallId"]).or_else(|| str_at(raw, &["parentToolCallID"]))
    {
        view.parent_tool_call_id = Some(value);
    }
    if let Some(value) = bool_at(raw, &["detached"]) {
        view.detached = Some(value);
    }
    if let Some(value) = text_field(raw, &["error"]).or_else(|| text_field(raw, &["message"])) {
        view.error = Some(value);
    }
}

/// `get_subagents` 单条 / 帧 payload → 视图；缺 id 返回 `None`。
pub fn parse_subagent(raw: &Value, fallback: Option<&SubagentView>) -> Option<SubagentView> {
    if !raw.is_object() {
        return None;
    }
    let progress = object_at(raw, "progress");
    let id =
        str_at(raw, &["id"]).or_else(|| progress.and_then(|progress| str_at(progress, &["id"])))?;
    let index = num_at(raw, &["index"])
        .or_else(|| progress.and_then(|progress| num_at(progress, &["index"])))
        .or_else(|| fallback.map(|item| item.index as f64))
        .unwrap_or(0.0);
    let agent = str_at(raw, &["agent"])
        .or_else(|| progress.and_then(|progress| str_at(progress, &["agent"])))
        .or_else(|| fallback.map(|item| item.agent.clone()))
        .unwrap_or_else(|| "task".to_string());
    let status = str_at(raw, &["status"])
        .or_else(|| progress.and_then(|progress| str_at(progress, &["status"])))
        .map(|raw| SubagentStatus::parse(&raw))
        .or_else(|| fallback.map(|item| item.status))
        .unwrap_or_default();
    let last_update = num_at(raw, &["lastUpdate", "last_update"])
        .or_else(|| progress.and_then(|progress| num_at(progress, &["lastUpdate", "last_update"])))
        .or_else(|| fallback.map(|item| item.last_update as f64))
        .map(|value| value as i64)
        .unwrap_or_else(now_ms);
    let mut view = SubagentView {
        id,
        index: index as i64,
        agent,
        status,
        last_update,
        ..fallback.cloned().unwrap_or_default()
    };
    if let Some(progress) = progress {
        apply_optional(&mut view, progress);
    }
    apply_optional(&mut view, raw);
    // 整对象替换：引擎跑完会清掉 currentTool，按字段合并会留下运行态残留。
    view.progress = progress.map(parse_progress);
    Some(view)
}

fn upsert(list: &mut Vec<SubagentView>, view: SubagentView) {
    if let Some(existing) = list.iter_mut().find(|item| item.id == view.id) {
        *existing = view;
        return;
    }
    list.push(view);
    if list.len() > MAX_VIEWS {
        let excess = list.len() - MAX_VIEWS;
        list.drain(..excess);
    }
}

/// `get_subagents` 响应 → 快照：服务端清单为准，服务端已移除的本地终态项保留。
pub fn merge_snapshot(list: &mut Vec<SubagentView>, raw: &Value) {
    let Some(items) = raw.as_array() else {
        return;
    };
    let previous = list.clone();
    let mut views: Vec<SubagentView> = Vec::new();
    let mut server_ids: BTreeSet<String> = BTreeSet::new();
    for item in items {
        let progress = object_at(item, "progress");
        let raw_id = str_at(item, &["id"])
            .or_else(|| progress.and_then(|progress| str_at(progress, &["id"])));
        let fallback = raw_id
            .as_ref()
            .and_then(|id| previous.iter().find(|view| &view.id == id));
        let Some(view) = parse_subagent(item, fallback) else {
            continue;
        };
        if !server_ids.insert(view.id.clone()) {
            continue;
        }
        upsert(&mut views, view);
    }
    for item in previous {
        if !server_ids.contains(&item.id) && item.status.is_terminal() {
            views.push(item);
        }
    }
    *list = views;
}

/// `subagent_lifecycle` / `subagent_progress` 帧 → 快照归并。
pub fn apply_subagent_frame(list: &mut Vec<SubagentView>, frame: &Value) -> bool {
    let payload = frame.get("payload").or_else(|| frame.get("subagent"));
    let Some(payload) = payload.filter(|value| value.is_object()) else {
        return false;
    };
    let progress = object_at(payload, "progress");
    let payload_id = str_at(payload, &["id"])
        .or_else(|| progress.and_then(|progress| str_at(progress, &["id"])));
    let fallback = payload_id
        .as_ref()
        .and_then(|id| list.iter().find(|view| &view.id == id));
    if let Some(view) = parse_subagent(payload, fallback) {
        upsert(list, view);
        return true;
    }
    // 老协议部分 progress 只带 index：按 index 补描述与关联字段。
    let index = num_at(payload, &["index"])
        .or_else(|| progress.and_then(|progress| num_at(progress, &["index"])));
    let Some(index) = index else {
        return false;
    };
    let Some(existing) = list.iter_mut().find(|view| view.index as f64 == index) else {
        return false;
    };
    if let Some(progress) = progress {
        apply_optional(existing, progress);
    }
    apply_optional(existing, payload);
    existing.last_update = now_ms();
    true
}

/// HUD 状态 → 详情状态。
fn hud_status(state: AgentState) -> SubagentStatus {
    match state {
        AgentState::Running | AgentState::Queued => SubagentStatus::Running,
        AgentState::Done => SubagentStatus::Completed,
        AgentState::Failed => SubagentStatus::Failed,
        AgentState::Cancelled | AgentState::Interrupted => SubagentStatus::Aborted,
        AgentState::Unknown => SubagentStatus::Unknown,
    }
}

/// 把 HUD 累积的条目并入详情清单：只补缺省字段，不覆盖帧/快照带来的进度与状态。
fn merge_hud_agents(list: &mut Vec<SubagentView>, hud: &[AgentEntry]) -> bool {
    let mut changed = false;
    for agent in hud {
        let status = hud_status(agent.state);
        match list.iter_mut().find(|view| view.id == agent.id) {
            Some(view) => {
                if view.session_file.is_none() && agent.session_file.is_some() {
                    view.session_file = agent.session_file.clone();
                    changed = true;
                }
                if view.task.is_none() && agent.task.is_some() {
                    view.task = agent.task.clone();
                    changed = true;
                }
                if view.description.is_none() && !agent.summary.is_empty() {
                    view.description = Some(agent.summary.clone());
                    changed = true;
                }
                if (view.agent.is_empty() || view.agent == "task") && !agent.name.is_empty() {
                    view.agent = agent.name.clone();
                    changed = true;
                }
                let hud_terminal = matches!(
                    status,
                    SubagentStatus::Completed | SubagentStatus::Failed | SubagentStatus::Aborted
                );
                let view_terminal = matches!(
                    view.status,
                    SubagentStatus::Completed | SubagentStatus::Failed | SubagentStatus::Aborted
                );
                if status != SubagentStatus::Unknown
                    && (view.status == SubagentStatus::Unknown
                        || (hud_terminal && !view_terminal))
                {
                    view.status = status;
                    changed = true;
                }
            }
            None => {
                if list.len() >= MAX_VIEWS {
                    // 只跳过新增，已有条目仍要补齐缺省字段。
                    continue;
                }
                list.push(SubagentView {
                    id: agent.id.clone(),
                    agent: if agent.name.is_empty() {
                        "task".to_string()
                    } else {
                        agent.name.clone()
                    },
                    description: (!agent.summary.is_empty()).then(|| agent.summary.clone()),
                    status,
                    task: agent.task.clone(),
                    session_file: agent.session_file.clone(),
                    detached: Some(agent.background),
                    last_update: agent.started_at.unwrap_or_else(now_ms),
                    ..Default::default()
                });
                changed = true;
            }
        }
    }
    changed
}

/* ---------- 转录页 ---------- */

fn tool_id_of(item: &Value) -> String {
    str_at(item, &["toolCallId", "tool_call_id", "id"]).unwrap_or_default()
}

fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|part| str_at(part, &["text", "content"]))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn find_tool<'a>(messages: &'a mut [SubagentMessage], id: &str) -> Option<&'a mut SubagentTool> {
    if id.is_empty() {
        return None;
    }
    messages
        .iter_mut()
        .rev()
        .flat_map(|message| message.tools.iter_mut())
        .find(|tool| tool.id == id)
}

fn apply_parts(message: &mut SubagentMessage, parts: &[Value]) {
    for part in parts {
        match part.get("type").and_then(Value::as_str).unwrap_or_default() {
            "text" => {
                if let Some(text) = str_at(part, &["text", "content"]) {
                    message.text.push_str(&text);
                }
            }
            "toolCall" | "tool_call" | "toolcall" => {
                let id = str_at(part, &["id"]).unwrap_or_default();
                let name = str_at(part, &["name"]).unwrap_or_else(|| "tool".to_string());
                let args = part
                    .get("arguments")
                    .or_else(|| part.get("args"))
                    .map(|value| match value {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default();
                match message.tools.iter_mut().find(|tool| tool.id == id) {
                    Some(tool) => {
                        tool.name = name;
                        tool.args = args;
                    }
                    None => message.tools.push(SubagentTool {
                        id,
                        name,
                        args,
                        output: String::new(),
                        is_error: false,
                    }),
                }
            }
            "toolResult" | "tool_result" => {
                let id = str_at(part, &["id", "toolCallId"]).unwrap_or_default();
                if let Some(tool) = message.tools.iter_mut().find(|tool| tool.id == id) {
                    tool.output = content_text(part.get("content"));
                    tool.is_error = part.get("status").and_then(Value::as_str) == Some("error");
                }
            }
            _ => {}
        }
    }
}

/// `get_subagent_messages.messages` 一页 → 追加到本地转录。
///
/// 后续页的 `toolResult` 只带工具 id，必须回挂到已有工具卡，否则结果静默丢失。
/// 返回是否改动了本地转录。
pub fn transcript_page(raw: &Value, from_byte: u64, messages: &mut Vec<SubagentMessage>) -> bool {
    let Some(items) = raw.as_array() else {
        return false;
    };
    let mut changed = false;
    for (index, item) in items.iter().enumerate() {
        if !item.is_object() {
            continue;
        }
        let role = str_at(item, &["role"]).unwrap_or_default();
        if role == "toolResult" || role == "tool_result" {
            let id = tool_id_of(item);
            let output = content_text(item.get("content"));
            let is_error = bool_at(item, &["isError"]).unwrap_or(false);
            if let Some(tool) = find_tool(messages, &id) {
                if !output.is_empty() {
                    tool.output = output;
                }
                tool.is_error = is_error;
                changed = true;
            }
            continue;
        }
        let fallback_id = format!("sub-{from_byte}-{index}");
        let id = str_at(item, &["id"]).unwrap_or(fallback_id);
        if messages.iter().any(|message| message.id == id) {
            continue;
        }
        if role != "user" && role != "assistant" {
            // 子代理自己的压缩摘要等引擎笔记收成一行系统提示，内部上下文不摊开。
            let text = str_at(item, &["summary", "content", "text"]).unwrap_or_default();
            if text.is_empty() {
                continue;
            }
            messages.push(SubagentMessage {
                id,
                role: MessageRole::System,
                text,
                tools: Vec::new(),
            });
            changed = true;
            continue;
        }
        let mut message = SubagentMessage {
            id,
            role: if role == "user" {
                MessageRole::User
            } else {
                MessageRole::Assistant
            },
            text: String::new(),
            tools: Vec::new(),
        };
        match item.get("content") {
            Some(Value::String(text)) => message.text = text.clone(),
            Some(Value::Array(parts)) => apply_parts(&mut message, parts),
            _ => {}
        }
        messages.push(message);
        changed = true;
    }
    changed
}

/* ---------- 时间文案 ---------- */

pub fn format_clock(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|stamp| {
            stamp
                .with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

pub fn format_relative(ms: i64, now: i64) -> String {
    let seconds = ((now - ms).max(0)) / 1000;
    match seconds {
        0..=9 => "刚刚".to_string(),
        10..=59 => format!("{seconds} 秒前"),
        60..=3599 => format!("{} 分钟前", seconds / 60),
        3600..=86399 => format!("{} 小时前", seconds / 3600),
        _ => format!("{} 天前", seconds / 86400),
    }
}

pub fn format_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds < 60 {
        format!("{seconds} 秒")
    } else if seconds < 3600 {
        format!("{} 分钟", seconds / 60)
    } else {
        format!("{} 小时", seconds / 3600)
    }
}

fn clip(text: &str, max: usize) -> String {
    let mut out = String::new();
    for (count, ch) in text.chars().enumerate() {
        if count >= max {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/* ---------- 共用状态 ---------- */

/// 详情标签与控制台共用的状态机：快照、选中项、转录游标、在途操作。
pub struct AgentCore {
    pub workbench: Entity<Workbench>,
    /// 元素 id 前缀：`agent-detail` / `agent-console`。
    pub prefix: &'static str,
    pub subagents: Vec<SubagentView>,
    pub selected: Option<String>,
    pub messages: Vec<SubagentMessage>,
    pub error: Option<String>,
    pub loading: bool,
    /// 正在执行取消/插话的条目 id。
    pub acting: Option<String>,
    /// 归属会话（`active_id`）：换会话即整体清态。
    session: Option<String>,
    /// 面板是否处于可见态（控制台合上时停轮询）。
    enabled: bool,
    from_byte: u64,
    accepted_file: String,
    /// 拉取代数：切目标/换会话后旧响应直接丢弃。
    generation: u64,
    seq: u64,
    snapshot_seq: u64,
    /// 已响应过的任务 HUD 选中项：变化时切到对应子智能体并拉转录。
    last_focus: Option<String>,
}

impl AgentCore {
    pub fn new(workbench: Entity<Workbench>, prefix: &'static str) -> Self {
        Self {
            workbench,
            prefix,
            subagents: Vec::new(),
            selected: None,
            messages: Vec::new(),
            error: None,
            loading: false,
            acting: None,
            session: None,
            enabled: false,
            from_byte: 0,
            accepted_file: String::new(),
            generation: 0,
            seq: 0,
            snapshot_seq: 0,
            last_focus: None,
        }
    }

    pub fn has_session(&self) -> bool {
        self.session.is_some()
    }

    pub fn selected_view(&self) -> Option<&SubagentView> {
        let id = self.selected.as_deref()?;
        self.subagents.iter().find(|view| view.id == id)
    }

    /// 面板可见性 + 会话同步。返回是否改动了状态（调用方据此 `cx.notify()`）。
    pub fn sync<T: 'static>(&mut self, enabled: bool, cx: &mut Context<T>) -> bool {
        let session = self.workbench.read(cx).active_id.clone();
        let mut changed = false;
        if session != self.session {
            self.session = session;
            self.subagents.clear();
            self.selected = None;
            self.last_focus = None;
            self.reset_transcript();
            changed = true;
        }
        if enabled != self.enabled {
            self.enabled = enabled;
            changed = true;
        }
        if !enabled || self.session.is_none() {
            return changed;
        }
        // 面板可能晚于子智能体运行才创建：先并入 HUD 已累积的当前会话条目。
        let hud_agents = self.hud_agents(cx);
        changed |= merge_hud_agents(&mut self.subagents, &hud_agents);
        if self.snapshot_seq == 0 || changed && self.subagents.is_empty() {
            self.request_snapshot(cx);
        }
        // 任务 HUD 点击条目：聚焦对应子智能体并拉转录。
        let focused = self.workbench.read(cx).focused_hud_agent.clone();
        if focused != self.last_focus {
            self.last_focus = focused;
            if let Some(id) = self.last_focus.clone() {
                changed |= self.select(id, cx);
            }
        }
        if self.selected.is_none() {
            // 进入标签先选第一条，否则右侧永远是空转录。
            if let Some(first) = self.subagents.first() {
                let id = first.id.clone();
                changed |= self.select(id, cx);
            }
        }
        changed
    }

    fn hud_agents<T: 'static>(&self, cx: &mut Context<T>) -> Vec<AgentEntry> {
        let (hud, session) = {
            let wb = self.workbench.read(cx);
            (wb.task_hud.clone(), self.session.clone())
        };
        let (Some(hud), Some(session)) = (hud, session) else {
            return Vec::new();
        };
        hud.read(cx).agents_for(&session).to_vec()
    }

    fn reset_transcript(&mut self) {
        self.generation += 1;
        self.messages.clear();
        self.error = None;
        self.loading = false;
        self.from_byte = 0;
        self.accepted_file.clear();
    }

    fn send(&self, command: &str, params: Value, tag: String, workbench: &Workbench) {
        let Some(task_id) = workbench.active_id.clone() else {
            return;
        };
        workbench.actor.send(Command::Rpc {
            task_id,
            command: command.to_string(),
            params,
            tag,
        });
    }

    pub fn request_snapshot<T: 'static>(&mut self, cx: &mut Context<T>) {
        self.snapshot_seq += 1;
        self.send(
            "get_subagents",
            json!({}),
            format!("{}/snapshot/{}", self.prefix, self.snapshot_seq),
            self.workbench.read(&*cx),
        );
    }

    /// 拉一页转录（字节游标增量）。运行中的条目会在结果回来后续排下一次。
    pub fn pull<T: 'static>(&mut self, cx: &mut Context<T>) {
        let Some(view) = self.selected_view() else {
            return;
        };
        let id = view.id.clone();
        let session_file = view.session_file.clone();
        self.seq += 1;
        self.loading = true;
        let mut params = json!({ "subagentId": id });
        if let Some(file) = session_file {
            params["sessionFile"] = Value::String(file);
        }
        params["fromByte"] = Value::from(self.from_byte);
        self.send(
            "get_subagent_messages",
            params,
            format!("{}/messages/{}", self.prefix, self.seq),
            self.workbench.read(&*cx),
        );
    }

    pub fn select<T: 'static>(&mut self, id: String, cx: &mut Context<T>) -> bool {
        if self.selected.as_deref() == Some(id.as_str()) {
            return false;
        }
        self.selected = Some(id);
        self.reset_transcript();
        self.pull(cx);
        true
    }

    pub fn cancel<T: 'static>(&mut self, cx: &mut Context<T>) {
        let Some(view) = self.selected_view() else {
            return;
        };
        let id = view.id.clone();
        self.acting = Some(id.clone());
        self.send(
            "cancel_subagent",
            json!({ "subagentId": id }),
            format!("{}/cancel", self.prefix),
            self.workbench.read(&*cx),
        );
    }

    pub fn steer<T: 'static>(&mut self, message: String, cx: &mut Context<T>) {
        let Some(view) = self.selected_view() else {
            return;
        };
        let id = view.id.clone();
        self.acting = Some(id.clone());
        self.send(
            "steer_subagent",
            json!({ "subagentId": id, "message": message }),
            format!("{}/steer", self.prefix),
            self.workbench.read(&*cx),
        );
    }

    /// 处理 `UiEvent::RpcResult`；返回是否认领了该结果。
    pub fn on_rpc_result<T: 'static>(
        &mut self,
        command: &str,
        tag: &str,
        result: Result<Value, String>,
        cx: &mut Context<T>,
    ) -> bool {
        let Some(kind) = tag
            .strip_prefix(self.prefix)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            return false;
        };
        if kind == "snapshot" || kind.starts_with("snapshot/") {
            if let Some(seq) = kind
                .strip_prefix("snapshot/")
                .and_then(|rest| rest.parse::<u64>().ok())
            {
                // 切换会话后迟到的旧快照不能混进新会话列表。
                if seq != self.snapshot_seq {
                    return true;
                }
            }
            match result {
                Ok(payload) => {
                    merge_snapshot(&mut self.subagents, &payload["subagents"]);
                    let hud_agents = self.hud_agents(cx);
                    merge_hud_agents(&mut self.subagents, &hud_agents);
                    let stale = self.selected.clone().is_some_and(|selected| {
                        !self.subagents.iter().any(|view| view.id == selected)
                    });
                    if stale {
                        self.selected = None;
                    }
                    if self.selected.is_none() {
                        if let Some(first) = self.subagents.first() {
                            self.select(first.id.clone(), cx);
                        }
                    }
                    self.error = None;
                }
                Err(error) => self.error = Some(format!("拉取子智能体列表失败：{error}")),
            }
            return true;
        }
        if kind.starts_with("messages/") {
            let seq: u64 = kind
                .rsplit('/')
                .next()
                .and_then(|value| value.parse().ok())
                .unwrap_or_default();
            if seq != self.seq {
                return true;
            }
            self.loading = false;
            match result {
                Ok(payload) => self.apply_page(&payload, cx),
                Err(error) => self.error = Some(format!("转录拉取失败：{error}")),
            }
            return true;
        }
        let _ = command;
        if kind == "cancel" {
            self.acting = None;
            match result {
                Ok(payload) => {
                    let cancelled = payload["cancelled"].as_bool().unwrap_or(false);
                    let (text, tone) = if cancelled {
                        ("已取消子智能体", FeedbackKind::Success)
                    } else {
                        ("该子智能体已不在运行", FeedbackKind::Info)
                    };
                    toast(cx, text, tone);
                }
                Err(error) => toast(cx, format!("取消失败：{error}"), FeedbackKind::Error),
            }
            self.request_snapshot(cx);
            return true;
        }
        if kind == "steer" {
            self.acting = None;
            match result {
                Ok(_) => toast(cx, "已发送指示", FeedbackKind::Success),
                Err(error) => {
                    let text = if error.to_lowercase().contains("not running") {
                        "该子智能体已结束，无法再接收指示。".to_string()
                    } else {
                        format!("发送失败：{error}")
                    };
                    toast(cx, text, FeedbackKind::Error);
                    self.request_snapshot(cx);
                }
            }
            return true;
        }
        false
    }

    fn apply_page<T: 'static>(&mut self, payload: &Value, cx: &mut Context<T>) {
        let from_byte = payload["fromByte"].as_u64();
        let next_byte = payload["nextByte"].as_u64();
        let (Some(from_byte), Some(next_byte)) = (from_byte, next_byte) else {
            self.error = Some("转录拉取失败：返回了无效的字节游标".into());
            return;
        };
        if next_byte < from_byte {
            self.error = Some("转录拉取失败：返回了无效的 nextByte".into());
            return;
        }
        if payload["reset"].as_bool().unwrap_or(false) {
            if from_byte != 0 {
                self.error = Some("转录拉取失败：reset 的 fromByte 无效".into());
                return;
            }
            self.messages.clear();
            self.from_byte = 0;
            self.accepted_file.clear();
        } else if from_byte != self.from_byte {
            self.error = Some("转录拉取失败：返回了不匹配的 fromByte".into());
            return;
        }
        if let Some(file) = payload["sessionFile"]
            .as_str()
            .filter(|file| !file.is_empty())
        {
            if !self.accepted_file.is_empty() && self.accepted_file != file {
                self.error = Some("转录文件已变化，需要重新拉取".into());
                return;
            }
            self.accepted_file = file.to_string();
        }
        transcript_page(&payload["messages"], from_byte, &mut self.messages);
        self.from_byte = next_byte;
        self.error = None;
    }

    /// 运行中的条目：2.5s 后再拉一页。代数校验保证切换目标后旧定时器不再发请求。
    fn schedule_poll<T: AgentPanelHost + 'static>(&mut self, cx: &mut Context<T>) {
        if !self.enabled {
            return;
        }
        let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(POLL_MS))
                .await;
            let mut async_cx = cx.clone();
            let _ = weak.update(&mut async_cx, |this, cx| {
                let core = this.core();
                if core.generation != generation || !core.enabled {
                    return;
                }
                core.pull(cx);
            });
        })
        .detach();
    }

    /// 处理 `UiEvent::Frame`；返回是否认领了该帧。
    pub fn on_frame(
        &mut self,
        task_id: &str,
        frame: &Value,
        cx: &mut Context<impl std::marker::Copy>,
    ) -> bool
    where
        Self: Sized,
    {
        let _ = (task_id, frame, cx);
        false
    }
}

fn toast<T: 'static>(cx: &mut Context<T>, message: impl Into<String>, kind: FeedbackKind) {
    my_gpui_kit::services::toast(
        cx,
        message.into(),
        ToastOptions {
            kind: Some(kind),
            ..Default::default()
        },
    );
}

/// 面板宿主：详情与控制台都只持有一个 `AgentCore`，渲染函数据此共用。
pub trait AgentPanelHost: Sized + 'static {
    fn core(&mut self) -> &mut AgentCore;
}

/* ---------- 共用渲染 ---------- */

fn status_dot(
    status: SubagentStatus,
    cx: &impl std::ops::Deref<Target = my_gpui_kit::App>,
) -> AnyElement {
    let p = my_gpui_kit::palette(cx);
    let color = match status {
        SubagentStatus::Running => p.accent,
        SubagentStatus::Completed => p.success,
        SubagentStatus::Failed => p.danger,
        SubagentStatus::Aborted => p.warning,
        SubagentStatus::Unknown => p.text_tertiary,
    };
    div()
        .flex_shrink_0()
        .w(px(8.0))
        .h(px(8.0))
        .mt(px(4.0))
        .rounded(px(4.0))
        .bg(color)
        .into_any_element()
}

/// 左列子智能体清单；点条目切换右侧转录。
pub fn render_subagent_list<H: AgentPanelHost>(
    core: &AgentCore,
    weak: &WeakEntity<H>,
    cx: &Context<H>,
) -> AnyElement {
    let p = my_gpui_kit::palette(cx);
    let now = now_ms();
    if core.subagents.is_empty() {
        return div()
            .p_3()
            .text_sm()
            .text_color(p.text_tertiary)
            .child(if core.has_session() {
                "当前会话还没有子智能体。让 AI 派发任务后这里会实时列出。"
            } else {
                "打开会话后这里显示它的子智能体"
            })
            .into_any_element();
    }
    let mut list = div().flex().flex_col().gap_1();
    for view in &core.subagents {
        let selected = core.selected.as_deref() == Some(view.id.as_str());
        let id = view.id.clone();
        let mut row = div()
            .id(format!("{}-item-{}", core.prefix, view.id))
            .flex()
            .items_start()
            .gap_2()
            .p_2()
            .rounded(px(8.0))
            .border_1()
            .border_color(if selected { p.accent } else { p.border_subtle })
            .bg(if selected {
                p.accent_subtle
            } else {
                p.bg_surface
            })
            .cursor_pointer()
            .on_click({
                let weak = weak.clone();
                move |_, _, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |this, cx| {
                            let workbench = this.core().workbench.clone();
                            this.core().select(id.clone(), cx);
                            // 回写 HUD 高亮，任务面板与详情列表保持同一选中项。
                            workbench.update(cx, |wb, cx| {
                                wb.focused_hud_agent = Some(id.clone());
                                cx.notify();
                            });
                        });
                    }
                }
            })
            .child(status_dot(view.status, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text_primary)
                            .truncate()
                            .child(view.agent.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .truncate()
                            .child(view.summary().to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(view.status.label())
                            .child(format_relative(view.last_update, now)),
                    ),
            );
        if selected {
            row = row.border_color(p.accent);
        }
        list = list.child(row);
    }
    list.into_any_element()
}

fn render_tool(tool: &SubagentTool, cx: &Context<impl Sized>) -> AnyElement {
    let p = my_gpui_kit::palette(cx);
    let color = if tool.is_error {
        p.danger
    } else {
        p.text_secondary
    };
    let args = flatten(&tool.args);
    let mut card = div()
        .flex()
        .flex_col()
        .gap_1()
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .bg(p.bg_elevated)
        .text_xs()
        .text_color(color)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    MyIcon::new(if tool.is_error {
                        "CircleClose"
                    } else {
                        "Tools"
                    })
                    .size(px(crate::ui_metrics::icon::TINY)),
                )
                .child(div().flex_shrink_0().child(tool.name.clone()))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(p.text_tertiary)
                        .child(clip(&args, 120)),
                ),
        );
    let output = tool.output.trim();
    if !output.is_empty() {
        card = card.child(
            div()
                .text_color(if tool.is_error {
                    p.danger
                } else {
                    p.text_tertiary
                })
                .child(clip(output, 400)),
        );
    }
    card.into_any_element()
}

/// 右侧转录：消息流 + 运行中条目的取消/插话入口。
pub fn render_transcript<H: AgentSteerInput>(
    core: &AgentCore,
    weak: &WeakEntity<H>,
    steer_input: Option<&Entity<InputState>>,
    cx: &Context<H>,
) -> AnyElement {
    let p = my_gpui_kit::palette(cx);
    let prefix = core.prefix;
    let Some(view) = core.selected_view().cloned() else {
        return div()
            .p_3()
            .text_sm()
            .text_color(p.text_tertiary)
            .child("选择左侧条目查看转录")
            .into_any_element();
    };
    let running = view.status.is_running();
    let acting = core.acting.clone();
    let busy = acting.is_some();
    let mut head = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .text_color(p.text_primary)
                .child(view.agent.clone()),
        )
        .child(
            my_gpui_kit::MyTag::new(view.status.label())
                .tone(view.status.tone())
                .outline(),
        )
        .child(
            MyButton::new(format!("{prefix}-reload"))
                .label("刷新")
                .small()
                .disabled(core.loading)
                .on_click({
                    let weak = weak.clone();
                    move |_, cx| {
                        if let Some(entity) = weak.upgrade() {
                            entity.update(cx, |this, cx| this.core().pull(cx));
                        }
                    }
                }),
        );
    if running {
        head = head.child(
            MyButton::new(format!("{prefix}-cancel"))
                .label("取消")
                .small()
                .danger()
                .outline()
                .disabled(busy)
                .on_click({
                    let weak = weak.clone();
                    let id = view.id.clone();
                    move |_, cx| {
                        let Some(entity) = weak.upgrade() else {
                            return;
                        };
                        let weak = entity.downgrade();
                        let id = id.clone();
                        my_gpui_kit::services::confirm_dialog(
                            cx,
                            my_gpui_kit::ConfirmDialogOptions {
                                title: "取消子智能体".into(),
                                message: "确认取消这个子智能体？它正在执行的工作将被硬中止。"
                                    .into(),
                                danger: true,
                                ..Default::default()
                            },
                            move |_, cx| {
                                if let Some(entity) = weak.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.core().selected = Some(id.clone());
                                        this.core().cancel(cx);
                                    });
                                }
                            },
                        );
                    }
                }),
        );
    }

    let mut usage: Vec<String> = Vec::new();
    if let Some(progress) = view.progress.as_ref() {
        if let Some(route) = progress
            .resolved_model_route
            .clone()
            .or_else(|| progress.model_role.clone())
        {
            usage.push(route);
        }
        if let Some(tokens) = progress.tokens.filter(|value| *value > 0) {
            usage.push(format!(
                "{} tokens",
                omp_core::turn_stats::format_token_count(tokens as i64)
            ));
        }
        if let Some(cost) = progress.cost.filter(|value| *value > 0.0) {
            usage.push(format!("${cost:.4}"));
        }
        if let Some(requests) = progress.requests.filter(|value| *value > 0) {
            usage.push(format!("{requests} 次请求"));
        }
        if let Some(tools) = progress.tool_count.filter(|value| *value > 0) {
            usage.push(format!("{tools} 次工具调用"));
        }
        if let Some(duration) = progress.duration_ms.filter(|value| *value > 0) {
            usage.push(format_duration(duration));
        }
    }

    let mut body = div().flex().flex_col().gap_2().p_2();
    let prompt = view
        .task
        .as_deref()
        .or(view.assignment.as_deref())
        .or(view.description.as_deref())
        .map(str::trim)
        .filter(|text| !text.is_empty());
    if let Some(prompt) = prompt {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .bg(p.bg_elevated)
                .child(div().text_xs().text_color(p.text_tertiary).child("任务"))
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(prompt.to_string()),
                ),
        );
    }
    if let Some(activity) = view.activity() {
        body = body.child(
            div()
                .text_xs()
                .text_color(p.accent)
                .truncate()
                .child(activity),
        );
    }
    if !usage.is_empty() {
        body = body.child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(usage.join(" · ")),
        );
    }
    if let Some(error) = core.error.clone() {
        body = body.child(div().text_xs().text_color(p.danger).child(error));
    }
    if core.messages.is_empty() {
        let tail = view.tail_output();
        if !tail.trim().is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(if core.loading { "正在拉取转录…" } else { "输出" }),
                    )
                    .child(div().text_xs().text_color(p.text_secondary).child(tail)),
            );
        } else {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if core.loading {
                        "正在拉取转录…"
                    } else {
                        "该子智能体还没有可读的转录"
                    }),
            );
        }
    }
    for message in &core.messages {
        body = body.child(match message.role {
            MessageRole::User => div()
                .flex()
                .gap_2()
                .text_sm()
                .text_color(p.text_primary)
                .child(div().text_color(p.text_tertiary).child(">"))
                .child(div().min_w_0().child(message.text.clone()))
                .into_any_element(),
            MessageRole::System => div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(message.text.clone())
                .into_any_element(),
            MessageRole::Assistant => {
                let mut block = div().flex().flex_col().gap_1();
                if !message.text.is_empty() {
                    block = block.child(
                        my_gpui_kit::ext::Markdown::new(
                            format!("{prefix}-md-{}", message.id),
                            message.text.clone(),
                        )
                        .selectable(true),
                    );
                }
                for tool in &message.tools {
                    block = block.child(render_tool(tool, cx));
                }
                block.into_any_element()
            }
        });
    }

    let mut column = div().flex().flex_col().gap_2().flex_1().min_w_0();
    if let Some(input) = steer_input.filter(|_| running) {
        let value = input.read(cx).value().to_string();
        let disabled = busy || value.trim().is_empty();
        let input_id = input.entity_id();
        column =
            column.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(
                        my_gpui_kit::MyInput::new(input).size(my_gpui_kit::ControlSize::Small),
                    ))
                    .child(
                        MyButton::new(format!("{prefix}-steer"))
                            .label("发送")
                            .small()
                            .primary()
                            .disabled(disabled)
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    if let Some(entity) = weak.upgrade() {
                                        let input = input_id;
                                        entity.update(cx, |this, cx| {
                                            let Some(steer) = this.steer_input() else {
                                                return;
                                            };
                                            let message = steer.read(cx).value().to_string();
                                            if message.trim().is_empty() {
                                                return;
                                            }
                                            this.core().steer(message, cx);
                                        });
                                        // 发送即清空：失败时 toast 会说明，草稿不必留着让人重发两遍。
                                        let _ = input;
                                    }
                                }
                            }),
                    ),
            );
    }
    column = column.child(div().flex_1().min_h_0().overflow_y_scrollbar().child(body));
    div()
        .flex()
        .flex_col()
        .gap_2()
        .flex_1()
        .min_w_0()
        .child(head)
        .child(column)
        .into_any_element()
}

/// 宿主需要提供插话输入框，渲染函数才能把值读出来。
pub trait AgentSteerInput: AgentPanelHost {
    fn steer_input(&mut self) -> Option<Entity<InputState>>;
}

/* ---------- 右侧详情标签 ---------- */

pub struct AgentDetail {
    core: AgentCore,
    steer: Option<Entity<InputState>>,
    _sub: Subscription,
}

impl AgentDetail {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this: &mut Self, _, event: &UiEvent, cx| {
            this.on_event(event, cx);
        });
        Self {
            core: AgentCore::new(workbench, "agent-detail"),
            steer: None,
            _sub: sub,
        }
    }

    fn on_event(&mut self, event: &UiEvent, cx: &mut Context<Self>) {
        match event {
            UiEvent::RpcResult {
                command,
                tag,
                result,
                ..
            } => {
                let command = command.clone();
                let tag = tag.clone();
                let result = result.clone();
                if self.core.on_rpc_result(&command, &tag, result, cx) {
                    cx.notify();
                }
            }
            UiEvent::Frame { frame, task_id, .. } => {
                if self.core.session.as_deref() != Some(task_id.as_str()) {
                    return;
                }
                let frame = frame.clone();
                if apply_subagent_frame(&mut self.core.subagents, &frame) {
                    cx.notify();
                }
            }
            _ => {}
        }
    }
}

impl AgentPanelHost for AgentDetail {
    fn core(&mut self) -> &mut AgentCore {
        &mut self.core
    }
}

impl AgentSteerInput for AgentDetail {
    fn steer_input(&mut self) -> Option<Entity<InputState>> {
        self.steer.clone()
    }
}

impl Render for AgentDetail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let steer = window.use_keyed_state("agent-detail-steer", cx, |window, cx| {
            InputState::new(window, cx)
        });
        self.steer = Some(steer.clone());
        let _ = self.core.sync(true, cx);
        let weak = cx.weak_entity();
        let body = if !self.core.has_session() {
            div()
                .p_3()
                .text_sm()
                .text_color(p.text_tertiary)
                .child("打开会话后这里显示它的子智能体")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(MyIcon::new("Robot").size(px(crate::ui_metrics::icon::INLINE)).color(p.accent))
                        .child(div().text_sm().child("子智能体"))
                        .child(div().flex_1())
                        .child(
                            MyButton::new("agent-detail-refresh")
                                .label("刷新")
                                .small()
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| {
                                        if let Some(entity) = weak.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.core.request_snapshot(cx)
                                            });
                                        }
                                    }
                                }),
                        ),
                )
                .child(
                    div()
                        .id("agent-detail-list")
                        .max_h(px(220.0))
                        .overflow_y_scrollbar()
                        .child(render_subagent_list(&self.core, &weak, cx)),
                )
                .child(
                    div()
                        .id("agent-detail-transcript")
                        .flex_1()
                        .min_h_0()
                        .child(render_transcript(&self.core, &weak, Some(&steer), cx)),
                )
                .into_any_element()
        };
        div()
            .id("agent-detail-root")
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .size_full()
            .min_h_0()
            .bg(p.bg_surface)
            .text_color(p.text_primary)
            .child(body)
    }
}

/* ---------- 居中控制台 ---------- */

pub struct AgentConsole {
    core: AgentCore,
    steer: Option<Entity<InputState>>,
    _sub: Subscription,
}

impl AgentConsole {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this: &mut Self, _, event: &UiEvent, cx| {
            this.on_event(event, cx);
        });
        Self {
            core: AgentCore::new(workbench, "agent-console"),
            steer: None,
            _sub: sub,
        }
    }

    fn on_event(&mut self, event: &UiEvent, cx: &mut Context<Self>) {
        match event {
            UiEvent::RpcResult {
                command,
                tag,
                result,
                ..
            } => {
                let command = command.clone();
                let tag = tag.clone();
                let result = result.clone();
                if self.core.on_rpc_result(&command, &tag, result, cx) {
                    cx.notify();
                }
            }
            UiEvent::Frame { frame, task_id, .. } => {
                if self.core.session.as_deref() != Some(task_id.as_str()) {
                    return;
                }
                let frame = frame.clone();
                if apply_subagent_frame(&mut self.core.subagents, &frame) {
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.core.workbench.update(cx, |wb, cx| {
            wb.agent_console_open = false;
            cx.notify();
        });
    }
}

impl AgentPanelHost for AgentConsole {
    fn core(&mut self) -> &mut AgentCore {
        &mut self.core
    }
}

impl AgentSteerInput for AgentConsole {
    fn steer_input(&mut self) -> Option<Entity<InputState>> {
        self.steer.clone()
    }
}

impl Render for AgentConsole {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let open = self.core.workbench.read(cx).agent_console_open;
        if !open {
            return MyDialog::new("agent-console-dialog", "子智能体")
                .open(false)
                .into_any_element();
        }
        let steer = window.use_keyed_state("agent-console-steer", cx, |window, cx| {
            InputState::new(window, cx)
        });
        if self.steer.as_ref().map(Entity::entity_id) != Some(steer.entity_id()) {
            self.steer = Some(steer.clone());
            let input = steer.clone();
            cx.subscribe(&input, |this, _, _: &InputEvent, cx| {
                // 输入变化影响「发送」按钮可用态。
                cx.notify();
                let _ = this;
            });
        }
        let _ = self.core.sync(true, cx);
        let weak = cx.weak_entity();
        let close = cx.weak_entity();
        let body = if !self.core.has_session() {
            div()
                .p_4()
                .text_sm()
                .text_color(p.text_tertiary)
                .child("打开会话后这里显示它的子智能体")
                .into_any_element()
        } else {
            div()
                .flex()
                .gap_3()
                .h(px(440.0))
                .min_h_0()
                .child(
                    div()
                        .id("agent-console-list")
                        .w(px(240.0))
                        .flex_shrink_0()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .child(render_subagent_list(&self.core, &weak, cx)),
                )
                .child(
                    div()
                        .id("agent-console-transcript")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(render_transcript(&self.core, &weak, Some(&steer), cx)),
                )
                .into_any_element()
        };
        MyDialog::new("agent-console-dialog", "子智能体")
            .open(true)
            .size(DialogSize::Lg)
            .hide_footer(true)
            .on_close(move |_, cx| {
                if let Some(entity) = close.upgrade() {
                    entity.update(cx, |this, cx| this.close(cx));
                }
            })
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(id: &str, status: SubagentStatus) -> SubagentView {
        SubagentView {
            id: id.into(),
            status,
            ..Default::default()
        }
    }

    #[test]
    fn snapshot_keeps_local_terminal_entries_and_drops_unknown_running_ones() {
        let mut list = vec![
            view("a", SubagentStatus::Completed),
            view("b", SubagentStatus::Running),
        ];
        merge_snapshot(
            &mut list,
            &json!([
                { "id": "b", "status": "started", "agent": "scout" },
                { "id": "c", "status": "completed", "agent": "reviewer" }
            ]),
        );
        let ids: Vec<_> = list.iter().map(|view| view.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "c", "a"]);
        assert_eq!(list[0].status, SubagentStatus::Running);
        assert_eq!(list[0].agent, "scout");
    }

    #[test]
    fn progress_frame_replaces_progress_and_clears_it_on_terminal_frame() {
        let mut list = vec![SubagentView {
            id: "a".into(),
            index: 0,
            agent: "scout".into(),
            status: SubagentStatus::Running,
            session_file: Some("s.jsonl".into()),
            ..Default::default()
        }];
        assert!(apply_subagent_frame(
            &mut list,
            &json!({
                "type": "subagent_progress",
                "payload": { "id": "a", "progress": { "currentTool": "read", "recentOutput": ["新", "旧"] } }
            })
        ));
        let progress = list[0].progress.clone().unwrap();
        assert_eq!(progress.current_tool.as_deref(), Some("read"));
        // omp 侧是倒序，视图要正序。
        assert_eq!(progress.recent_output, vec!["旧", "新"]);
        assert_eq!(list[0].session_file.as_deref(), Some("s.jsonl"));

        assert!(apply_subagent_frame(
            &mut list,
            &json!({ "type": "subagent_lifecycle", "payload": { "id": "a", "status": "completed" } })
        ));
        assert_eq!(list[0].status, SubagentStatus::Completed);
        assert!(list[0].progress.is_none());
    }

    #[test]
    fn index_only_progress_updates_the_matching_entry() {
        let mut list = vec![SubagentView {
            id: "a".into(),
            index: 3,
            ..Default::default()
        }];
        assert!(apply_subagent_frame(
            &mut list,
            &json!({ "type": "subagent_progress", "payload": { "index": 3, "task": "摸清布局" } })
        ));
        assert_eq!(list[0].task.as_deref(), Some("摸清布局"));
        assert!(!apply_subagent_frame(
            &mut list,
            &json!({ "type": "subagent_progress", "payload": { "index": 9 } })
        ));
    }

    #[test]
    fn transcript_page_reattaches_tool_results_to_earlier_cards() {
        let mut messages = Vec::new();
        assert!(transcript_page(
            &json!([{
                "role": "assistant",
                "content": [
                    { "type": "text", "text": "先读文件" },
                    { "type": "toolCall", "id": "t1", "name": "read", "arguments": { "path": "a.rs" } }
                ]
            }]),
            0,
            &mut messages,
        ));
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text, "先读文件");
        assert_eq!(messages[0].tools[0].name, "read");

        // 结果落在下一页：只有工具 id，必须回挂到已有卡片。
        transcript_page(
            &json!([{ "role": "toolResult", "toolCallId": "t1", "isError": true, "content": [{ "type": "text", "text": "权限不足" }] }]),
            128,
            &mut messages,
        );
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].tools[0].output, "权限不足");
        assert!(messages[0].tools[0].is_error);

        // 重复页按 id 去重。
        transcript_page(
            &json!([{ "role": "user", "id": "u1", "content": "hi" }]),
            256,
            &mut messages,
        );
        transcript_page(
            &json!([{ "role": "user", "id": "u1", "content": "hi" }]),
            256,
            &mut messages,
        );
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].role, MessageRole::User);
    }

    #[test]
    fn hud_agents_fill_missing_fields_and_seed_finished_entries() {
        let mut list = vec![SubagentView {
            id: "a".into(),
            index: 0,
            agent: "scout".into(),
            status: SubagentStatus::Running,
            ..Default::default()
        }];
        let hud = vec![
            AgentEntry {
                id: "a".into(),
                name: "scout".into(),
                state: AgentState::Running,
                summary: "扫描布局".into(),
                from_snapshot: false,
                background: true,
                started_at: Some(1_000),
                duration_ms: None,
                task: Some("完整任务说明".into()),
                session_file: Some("s.jsonl".into()),
            },
            AgentEntry {
                id: "b".into(),
                name: "reviewer".into(),
                state: AgentState::Done,
                summary: "复核改动".into(),
                from_snapshot: false,
                background: false,
                started_at: Some(2_000),
                duration_ms: Some(3_000),
                task: Some("复核全部改动".into()),
                session_file: Some("t.jsonl".into()),
            },
        ];
        assert!(merge_hud_agents(&mut list, &hud));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].task.as_deref(), Some("完整任务说明"));
        assert_eq!(list[0].session_file.as_deref(), Some("s.jsonl"));
        assert_eq!(list[0].description.as_deref(), Some("扫描布局"));
        assert_eq!(list[0].status, SubagentStatus::Running);
        assert_eq!(list[1].status, SubagentStatus::Completed);
        assert_eq!(list[1].task.as_deref(), Some("复核全部改动"));
        assert_eq!(list[1].session_file.as_deref(), Some("t.jsonl"));
        // 二次合并无变化，不触发无意义重绘。
        assert!(!merge_hud_agents(&mut list, &hud));
    }

    #[test]
    fn relative_time_and_clip_stay_short() {
        assert_eq!(format_relative(1_000, 5_000), "刚刚");
        assert_eq!(format_relative(0, 120_000), "2 分钟前");
        assert_eq!(format_relative(0, 7_200_000), "2 小时前");
        assert_eq!(clip("abcdef", 3), "abc…");
        assert_eq!(clip("ab", 3), "ab");
    }
}
