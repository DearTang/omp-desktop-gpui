//! 会话文字记录与帧合并。只依赖 serde_json，便于独立于桌面宿主测试。

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TranscriptMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    pub created_at: i64,
    pub tool_name: Option<String>,
    pub tool_status: Option<String>,
    pub is_error: bool,
    #[serde(default)]
    pub thinking: String,
    #[serde(default)]
    pub stop_reason: Option<String>,
    /// 工具调用参数（原样保留 JSON），工具卡片展开时显示。
    #[serde(default)]
    pub tool_args: Option<Value>,
    /// 工具输出文本，截断到 [`TOOL_RESULT_LIMIT`]。
    #[serde(default)]
    pub tool_result: String,
    /// 工具耗时毫秒；未结束为 `None`。
    #[serde(default)]
    pub duration_ms: Option<i64>,
    /// 消息内嵌图片（data URI 或 URL），用于缩略图与放大预览。
    #[serde(default)]
    pub images: Vec<String>,
    /// 完成时刻（message_end / 工具结束）；用于轮次耗时统计。
    #[serde(default)]
    pub completed_at: Option<i64>,
    /// 助手消息仍在流式输出。
    #[serde(default)]
    pub streaming: bool,
    /// 消息被中断 / 中止。
    #[serde(default)]
    pub interrupted: bool,
    /// 本轮 assistant usage 总 token（原样取 omp 上报）。
    #[serde(default)]
    pub usage: Option<i64>,
}

/// 单条工具输出保留上限：超出保留开头并追加一行截断提示。
pub const TOOL_RESULT_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Transcript {
    pub messages: Vec<TranscriptMessage>,
    pub busy: bool,
    pub awaiting_response: bool,
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_error_status: Option<u16>,
    #[serde(default)]
    pub last_failure_at: Option<i64>,
    pub session_id: String,
    pub session_name: String,
    #[serde(default)]
    pub last_stop_reason: Option<String>,
    /// 本会话工具调用改过的文件：(消息 id, 路径, 操作)。
    #[serde(default)]
    pub tool_files: Vec<(String, String, String)>,
    /// 每次变更递增，供界面判断是否真有更新。
    #[serde(default)]
    pub revision: u64,
    /// 自动 / 手动压缩上下文进行中。
    #[serde(default)]
    pub compacting: bool,
    #[serde(default)]
    pub compaction_label: Option<String>,
    /// 自动重试状态。
    #[serde(default)]
    pub retrying: bool,
    #[serde(default)]
    pub retry_attempt: Option<u32>,
    #[serde(default)]
    pub retry_max: Option<u32>,
    #[serde(default)]
    pub retry_reason: Option<String>,
    /// omp 上报的排队消息数。
    #[serde(default)]
    pub queued_count: u32,
    /// 上下文容量（token）。
    #[serde(default)]
    pub context_tokens: Option<u64>,
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub context_percent: Option<f64>,
    /// 当前模型与思考等级（状态条浮层展示）。
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub thinking_level: Option<String>,
    /// 历史整体替换 / 前插的计数，供界面判断行模型是否必须重建。
    #[serde(default, skip)]
    pub structure_epoch: u64,
}

impl Transcript {
    pub fn apply_frame(&mut self, frame: &Value) -> bool {
        let changed = self.apply_frame_inner(frame);
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }

    fn apply_frame_inner(&mut self, frame: &Value) -> bool {
        let Some(kind) = frame.get("type").and_then(Value::as_str) else {
            return false;
        };
        match kind {
            "message_start" | "message_update" | "message_end" => {
                return self.apply_message_frame(kind, frame);
            }
            "tool_execution_start" | "tool_execution_update" | "tool_execution_end" => {
                return self.apply_tool_frame(kind, frame);
            }
            "agent_start" => {
                self.busy = true;
                self.awaiting_response = true;
            }
            "agent_end" => {
                self.busy = false;
                self.awaiting_response = false;
                self.clear_streaming();
                if let Some(reason) = string_field(frame, &["stopReason", "stop_reason"]) {
                    self.last_stop_reason = Some(reason.into());
                }
                if frame.get("awaitingAsyncWork").and_then(Value::as_bool) == Some(true)
                    || frame.get("isTerminal").and_then(Value::as_bool) == Some(false)
                {
                    self.awaiting_response = true;
                }
            }
            "session_settled" => {
                self.busy = false;
                self.awaiting_response = false;
                self.clear_streaming();
                if frame.get("isRunning").and_then(Value::as_bool) == Some(true) {
                    self.busy = true;
                }
            }
            "turn_end" => {
                if let Some(reason) = string_field(frame, &["stopReason", "stop_reason"]) {
                    self.last_stop_reason = Some(reason.into());
                }
            }
            "prompt_result" => {
                let ok = frame.get("success").and_then(Value::as_bool) != Some(false)
                    && frame.get("ok").and_then(Value::as_bool) != Some(false);
                if !ok {
                    self.last_error = error_text(frame).or_else(|| Some("发送失败".into()));
                    self.last_error_status = error_status(frame);
                    self.last_failure_at = Some(timestamp(frame).unwrap_or_else(now_ms));
                    self.busy = false;
                    self.awaiting_response = false;
                }
            }
            "queue_update" => {
                let count = frame
                    .get("queuedCount")
                    .or_else(|| frame.get("count"))
                    .and_then(Value::as_u64)
                    .or_else(|| {
                        ["queued", "queue", "pending", "items"]
                            .iter()
                            .find_map(|key| frame.get(*key).and_then(Value::as_array))
                            .map(|items| items.len() as u64)
                    })
                    .unwrap_or(0);
                self.queued_count = count.min(u32::MAX as u64) as u32;
            }
            "auto_retry_start" => {
                self.retrying = true;
                self.retry_attempt = frame
                    .get("attempt")
                    .or_else(|| frame.get("retryCount"))
                    .and_then(Value::as_u64)
                    .map(|value| value.min(u32::MAX as u64) as u32);
                self.retry_max = frame
                    .get("maxAttempts")
                    .or_else(|| frame.get("maxRetries"))
                    .and_then(Value::as_u64)
                    .map(|value| value.min(u32::MAX as u64) as u32);
                self.retry_reason = ["errorMessage", "error", "message", "reason"]
                    .iter()
                    .find_map(|key| frame.get(*key).and_then(Value::as_str))
                    .map(str::to_owned);
                self.busy = true;
                self.awaiting_response = true;
            }
            "auto_retry_end" => {
                self.retrying = false;
                self.retry_attempt = None;
                self.retry_reason = None;
                if frame.get("success").and_then(Value::as_bool) == Some(false) {
                    self.last_error = error_text(frame).or_else(|| Some("自动重试失败".into()));
                    self.last_failure_at = Some(timestamp(frame).unwrap_or_else(now_ms));
                }
            }
            "auto_compaction_start" | "manual_compaction_start" => {
                self.compacting = true;
                self.compaction_label = Some(
                    ["reason", "label"]
                        .iter()
                        .find_map(|key| frame.get(*key).and_then(Value::as_str))
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            if kind == "manual_compaction_start" {
                                "正在压缩上下文".into()
                            } else if frame.get("overflow").and_then(Value::as_bool) == Some(true) {
                                "上下文溢出，正在压缩".into()
                            } else {
                                "正在压缩上下文".into()
                            }
                        }),
                );
            }
            "auto_compaction_end" | "manual_compaction_end" => {
                self.compacting = false;
                self.compaction_label = None;
                if frame.get("error").is_some_and(|value| !value.is_null()) {
                    self.last_error = error_text(frame).or_else(|| Some("压缩上下文失败".into()));
                    self.last_failure_at = Some(timestamp(frame).unwrap_or_else(now_ms));
                }
            }
            "response" => {
                if frame.get("ok").and_then(Value::as_bool) == Some(false) {
                    self.last_error = error_text(frame).or_else(|| Some("请求失败".into()));
                    self.last_error_status = error_status(frame);
                    self.last_failure_at = Some(timestamp(frame).unwrap_or_default());
                } else if frame.get("success").and_then(Value::as_bool) == Some(false) {
                    self.last_error = error_text(frame).or_else(|| Some("请求失败".into()));
                    self.last_error_status = error_status(frame);
                    self.last_failure_at = Some(timestamp(frame).unwrap_or_default());
                }
            }
            "session_info_update" | "model_changed" | "thinking_level_changed" => {
                if kind == "session_info_update" {
                    if let Some(id) = string_field(frame, &["sessionId", "session_id", "id"]) {
                        self.session_id = id.into();
                    }
                    if let Some(name) =
                        string_field(frame, &["sessionName", "session_name", "title"])
                    {
                        self.session_name = name.into();
                    }
                }
                self.apply_state_snapshot(frame);
            }
            "ready" | "notice" | "command_output" => {
                let text = ["message", "text", "output", "notice", "content"]
                    .iter()
                    .find_map(|key| text_value(frame.get(*key)))
                    .unwrap_or_default();
                if !text.is_empty() {
                    self.push_message("system", text, None, timestamp(frame).unwrap_or_default());
                }
            }
            _ => return false,
        }
        true
    }

    fn clear_streaming(&mut self) {
        for message in &mut self.messages {
            if message.streaming {
                message.streaming = false;
                if message.completed_at.is_none() {
                    message.completed_at = Some(now_ms());
                }
            }
        }
    }

    /// 合并 get_state / session_info_update / model_changed 快照里的容量与模型信息。
    pub fn apply_state_snapshot(&mut self, value: &Value) {
        let usage = value
            .get("contextUsage")
            .or_else(|| value.pointer("/stats/contextUsage"))
            .or_else(|| value.get("context"));
        if let Some(usage) = usage {
            self.context_tokens = usage
                .get("tokens")
                .or_else(|| usage.get("used"))
                .or_else(|| usage.get("totalTokens"))
                .and_then(Value::as_u64)
                .or(self.context_tokens);
            self.context_window = usage
                .get("contextWindow")
                .or_else(|| usage.get("window"))
                .or_else(|| usage.get("limit"))
                .and_then(Value::as_u64)
                .or(self.context_window);
            self.context_percent = usage
                .get("percent")
                .or_else(|| usage.get("utilization"))
                .and_then(Value::as_f64)
                .or(self.context_percent);
        }
        if let Some(tokens) = value
            .get("contextTokens")
            .or_else(|| value.get("context_tokens"))
            .and_then(Value::as_u64)
        {
            self.context_tokens = Some(tokens);
        }
        if let Some(window) = value
            .get("contextWindow")
            .or_else(|| value.get("context_window"))
            .and_then(Value::as_u64)
        {
            if window > 0 {
                self.context_window = Some(window);
            }
        }
        if let Some(percent) = value
            .get("contextPercent")
            .or_else(|| value.get("context_percent"))
            .and_then(Value::as_f64)
        {
            self.context_percent = Some(percent);
        }
        let model = value.get("model").and_then(|model| {
            model
                .as_str()
                .map(str::to_owned)
                .or_else(|| {
                    let id = model
                        .get("id")
                        .or_else(|| model.get("modelId"))
                        .and_then(Value::as_str)?;
                    let provider = model.get("provider").and_then(Value::as_str);
                    Some(match provider {
                        Some(provider) if !provider.is_empty() => format!("{provider}/{id}"),
                        _ => id.to_owned(),
                    })
                })
        });
        if let Some(model) = model.or_else(|| {
            value
                .get("modelId")
                .or_else(|| value.get("model_id"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        }) {
            if !model.is_empty() {
                self.model = Some(model);
            }
        }
        if let Some(level) = value
            .get("thinkingLevel")
            .or_else(|| value.get("thinking_level"))
            .or_else(|| value.get("thinking"))
            .and_then(Value::as_str)
        {
            self.thinking_level = Some(level.to_owned());
        }
    }

    pub fn restore_messages(&mut self, messages: &[Value]) {
        self.messages.clear();
        let mut index = 0;
        for raw in messages {
            self.restore_batch(raw, &mut index);
        }
        self.revision = self.revision.wrapping_add(1);
        self.structure_epoch = self.structure_epoch.wrapping_add(1);
    }

    /// 历史分页返回更旧一页时前插；同 id 的新消息保留，避免覆盖已有流式内容。
    pub fn prepend_messages(&mut self, messages: &[Value]) {
        let mut older = Transcript::default();
        let mut index = 0;
        for raw in messages {
            older.restore_batch(raw, &mut index);
        }
        older.messages.retain(|old| {
            !self
                .messages
                .iter()
                .any(|new| new.id == old.id && new.role == old.role)
        });
        older.messages.extend(self.messages.drain(..));
        self.messages = older.messages;
        self.revision = self.revision.wrapping_add(1);
        self.structure_epoch = self.structure_epoch.wrapping_add(1);
    }

    fn restore_batch(&mut self, raw: &Value, index: &mut usize) {
        if let Some(items) = raw
            .get("payload")
            .and_then(|payload| payload.get("messages"))
            .and_then(Value::as_array)
        {
            for item in items {
                self.restore_one(item, index);
            }
        } else {
            self.restore_one(raw, index);
        }
    }

    fn restore_one(&mut self, raw: &Value, index: &mut usize) {
        let kind = raw.get("type").and_then(Value::as_str).unwrap_or_default();
        if matches!(
            kind,
            "tool_execution_start" | "tool_execution_update" | "tool_execution_end"
        ) {
            self.apply_tool_frame(kind, raw);
            *index += 1;
            return;
        }
        let message = raw
            .get("message")
            .filter(|v| v.get("role").is_some())
            .unwrap_or(raw);
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("system");
        let created_at = timestamp(message)
            .or_else(|| timestamp(raw))
            .unwrap_or(*index as i64);
        if matches!(role, "toolResult" | "tool_result") {
            self.attach_tool_result(message, created_at);
            *index += 1;
            return;
        }
        let text = content_text(message.get("content"));
        // 历史中重复的 user/system 帧仍保持原顺序，仅忽略完全相同的相邻重复项。
        if matches!(role, "user" | "system")
            && self
                .messages
                .last()
                .is_some_and(|last| last.role == role && last.text == text)
        {
            *index += 1;
            return;
        }
        let tool = if message_id(message).is_none() {
            string_field(
                message,
                &["toolCallId", "tool_call_id", "toolName", "tool_name"],
            )
        } else {
            None
        };
        let tool_name = string_field(message, &["toolName", "tool_name"]).map(str::to_owned);
        let tool_status = if tool_name.is_some() {
            Some(
                if message.get("isError").and_then(Value::as_bool) == Some(true) {
                    "error"
                } else {
                    "success"
                }
                .into(),
            )
        } else {
            None
        };
        // 工具消息的 text 就是输出正文，先截断一份给 tool_result 再交出所有权。
        let tool_result = truncate_tool_output(&text);
        let stop_reason = string_field(message, &["stopReason", "stop_reason"]).map(str::to_owned);
        let interrupted = message.get("interrupted").and_then(Value::as_bool) == Some(true)
            || matches!(
                stop_reason.as_deref(),
                Some("aborted" | "interrupted" | "cancelled")
            );
        let images = content_images(message.get("content").unwrap_or(&Value::Null));
        let id = tool.map(str::to_owned).unwrap_or_else(|| {
            message_id(message).unwrap_or_else(|| format!("history-{role}-{created_at}-{}", fnv(&text)))
        });
        self.messages.push(TranscriptMessage {
            id,
            role: role.into(),
            text,
            created_at,
            tool_name,
            tool_status,
            is_error: message
                .get("isError")
                .or_else(|| message.get("is_error"))
                .and_then(Value::as_bool)
                == Some(true),
            thinking: thinking_text(message.get("content").unwrap_or(&Value::Null)),
            stop_reason,
            tool_args: message
                .get("input")
                .or_else(|| message.get("arguments"))
                .or_else(|| message.get("args"))
                .cloned(),
            tool_result,
            duration_ms: None,
            images,
            completed_at: Some(created_at),
            streaming: false,
            interrupted,
            usage: usage_tokens(message),
        });
        if role == "assistant" {
            self.restore_tool_calls(message, created_at);
        }
        *index += 1;
    }

    fn restore_tool_calls(&mut self, message: &Value, created_at: i64) {
        let Some(parts) = message.get("content").and_then(Value::as_array) else {
            return;
        };
        for part in parts {
            let kind = part.get("type").and_then(Value::as_str).unwrap_or_default();
            if !matches!(kind, "toolCall" | "tool_call" | "tool_use" | "toolUse") {
                continue;
            }
            let call_id = string_field(part, &["id", "toolCallId", "tool_call_id", "callId"]);
            let name = string_field(part, &["name", "toolName", "tool_name"]);
            let Some(name_value) = name else {
                continue;
            };
            if self.find_tool(call_id, Some(name_value)).is_some() {
                continue;
            }
            self.upsert_tool(
                &serde_json::json!({
                    "toolCallId": call_id,
                    "toolName": name,
                    "input": part.get("arguments").or_else(|| part.get("input")).or_else(|| part.get("args")),
                    "timestamp": created_at,
                }),
                true,
            );
        }
    }

    fn apply_message_frame(&mut self, kind: &str, frame: &Value) -> bool {
        let Some(message) = frame.get("message") else {
            return false;
        };
        let Some(role) = message.get("role").and_then(Value::as_str) else {
            return false;
        };
        let created_at = timestamp(message).or_else(|| timestamp(frame));
        if matches!(role, "toolResult" | "tool_result") {
            self.attach_tool_result(message, created_at.unwrap_or_default());
            return true;
        }
        let id = message_id(message)
            .or_else(|| string_field(frame, &["messageId", "message_id"]).map(str::to_owned));
        let mut target = self.find_message(id.as_deref(), role, created_at);
        if role == "user" {
            let text = content_text(message.get("content"));
            let images = content_images(message.get("content").unwrap_or(&Value::Null));
            if self.messages.last().is_some_and(|last| {
                last.role == "user" && last.text == text && last.images == images
            }) {
                return true;
            }
            if let Some(index) = target {
                self.messages[index].text = text;
                self.messages[index].images = images;
                if let Some(at) = created_at {
                    self.messages[index].created_at = at;
                }
            } else {
                self.messages.push(TranscriptMessage {
                    id: id.unwrap_or_else(|| format!("user-{}", self.messages.len())),
                    role: role.into(),
                    text,
                    created_at: created_at.unwrap_or_default(),
                    tool_name: None,
                    tool_status: None,
                    is_error: false,
                    thinking: String::new(),
                    stop_reason: None,
                    tool_args: None,
                    tool_result: String::new(),
                    duration_ms: None,
                    images,
                    completed_at: None,
                    streaming: false,
                    interrupted: false,
                    usage: None,
                });
            }
            self.awaiting_response = false;
            return true;
        }
        if role == "system" {
            let text = content_text(message.get("content"));
            if let Some(index) = target {
                self.messages[index].text = text;
            } else if !text.is_empty() {
                self.push_message("system", text, None, created_at.unwrap_or_default());
            }
            return true;
        }
        if target.is_none() {
            target = Some(self.push_message(
                "assistant",
                String::new(),
                id.clone(),
                created_at.unwrap_or_default(),
            ));
        }
        let index = target.expect("助手消息已创建");
        let has_content = message.get("content").is_some();
        if has_content {
            // full 协议：content 是累积全文，必须覆盖，不能再次追加。
            self.messages[index].text = content_text(message.get("content"));
            self.messages[index].thinking = thinking_text(message.get("content").unwrap_or(&Value::Null));
            self.messages[index].images = content_images(message.get("content").unwrap_or(&Value::Null));
        } else if let Some(event) = frame
            .get("assistantMessageEvent")
            .or_else(|| frame.get("data"))
        {
            match event
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
            {
                "text_delta" => {
                    let delta = ["delta", "text"]
                        .iter()
                        .find_map(|key| text_value(event.get(*key)))
                        .unwrap_or_default();
                    self.messages[index].text.push_str(&delta);
                }
                "thinking_delta" => {
                    let delta = ["delta", "thinking", "text"]
                        .iter()
                        .find_map(|key| text_value(event.get(*key)))
                        .unwrap_or_default();
                    self.messages[index].thinking.push_str(&delta);
                }
                "toolcall_start" | "toolcall_end" => {
                    let mut frame = frame.clone();
                    if let Some(fields) = event.as_object() {
                        for (key, value) in fields {
                            if !frame
                                .as_object()
                                .is_some_and(|existing| existing.contains_key(key))
                            {
                                frame[key] = value.clone();
                            }
                        }
                    }
                    if let Some(part) = find_tool_call_part(event) {
                        for (key, value) in part.as_object().into_iter().flatten() {
                            frame[key] = value.clone();
                        }
                    }
                    self.upsert_tool(&frame, true);
                }
                // toolcall_delta 是模型生成参数时的增量，不是工具输出；等执行帧或 message_end 补全。
                "toolcall_delta" => {}
                _ => {}
            }
        }
        if let Some(at) = created_at {
            self.messages[index].created_at = at;
        }
        if let Some(reason) = string_field(message, &["stopReason", "stop_reason"])
            .or_else(|| string_field(frame, &["stopReason", "stop_reason"]))
        {
            self.messages[index].stop_reason = Some(reason.to_owned());
        }
        if let Some(usage) = usage_tokens(message).or_else(|| usage_tokens(frame)) {
            self.messages[index].usage = Some(usage);
        }
        let ended = kind == "message_end";
        self.messages[index].streaming = !ended;
        if ended {
            self.messages[index].completed_at =
                timestamp(message).or_else(|| timestamp(frame)).or_else(|| Some(now_ms()));
            let aborted = matches!(
                self.messages[index].stop_reason.as_deref(),
                Some("aborted" | "interrupted" | "cancelled" | "error" | "failed")
            ) || message.get("interrupted").and_then(Value::as_bool) == Some(true);
            if aborted {
                self.messages[index].interrupted = true;
            }
            if role == "assistant" {
                self.restore_tool_calls(message, created_at.unwrap_or_default());
            }
        }
        if !self.messages[index].text.trim().is_empty()
            || !self.messages[index].thinking.trim().is_empty()
            || !self.messages[index].images.is_empty()
        {
            self.awaiting_response = false;
        }
        true
    }

    fn apply_tool_frame(&mut self, kind: &str, frame: &Value) -> bool {
        if kind == "tool_execution_start" {
            self.upsert_tool(frame, true);
            self.awaiting_response = false;
            return true;
        }
        let call_id = string_field(frame, &["toolCallId", "tool_call_id", "id"]);
        let name = string_field(frame, &["toolName", "tool_name", "name"]);
        let index = match self.find_tool(call_id.as_deref(), name.as_deref()) {
            Some(index) => index,
            None => {
                self.upsert_tool(frame, true);
                self.messages.len().saturating_sub(1)
            }
        };
        let tool = &mut self.messages[index];
        if kind == "tool_execution_update" {
            // Tauri 口径：partialResult 优先；没有时只取第一个非空增量源，避免同一段输出拼两遍。
            let mut output = String::new();
            let partial = frame.get("partialResult").map(|result| {
                content_text(result.get("content").or_else(|| result.get("output")).or(Some(result)))
            });
            if let Some(partial) = partial.filter(|text| !text.is_empty()) {
                output = partial;
            } else {
                for key in ["partialOutput", "delta", "chunk", "output"] {
                    if let Some(text) = text_value(frame.get(key)).filter(|text| !text.is_empty()) {
                        output = text;
                        break;
                    }
                }
            }
            if frame
                .get("partialResult")
                .and_then(|result| result.get("content"))
                .is_some()
            {
                tool.text = output;
            } else {
                tool.text.push_str(&output);
            }
            tool.tool_result = truncate_tool_output(&tool.text);
            tool.tool_status = Some("running".into());
            tool.streaming = true;
        } else {
            let payload = ["output", "result"]
                .iter()
                .find_map(|key| frame.get(*key))
                .cloned();
            if let Some(value) = payload {
                let content = value.get("content").cloned().unwrap_or(value.clone());
                let output = content_text(Some(&content));
                if !output.is_empty() {
                    tool.text = output;
                }
                let images = content_images(&content);
                if !images.is_empty() {
                    tool.images = images;
                }
            } else if let Some(text) = text_value(frame.get("output")) {
                if !text.is_empty() {
                    tool.text = text;
                }
            }
            tool.tool_result = truncate_tool_output(&tool.text);
            tool.completed_at = timestamp(frame).or_else(|| Some(now_ms()));
            tool.streaming = false;
            tool.duration_ms = frame
                .get("durationMs")
                .or_else(|| frame.get("duration_ms"))
                .and_then(Value::as_i64)
                .or_else(|| {
                    let end = tool.completed_at?;
                    (tool.created_at > 0).then(|| end - tool.created_at)
                });
            let files = tool_file_edits(tool.tool_name.as_deref(), tool.tool_args.as_ref());
            if !files.is_empty() {
                let id = tool.id.clone();
                for (path, op) in files {
                    if !self
                        .tool_files
                        .iter()
                        .any(|(existing, known, _)| existing == &id && known == &path)
                    {
                        self.tool_files.push((id.clone(), path, op));
                    }
                }
            }
            let success = frame.get("success").and_then(Value::as_bool);
            let is_error = frame
                .get("isError")
                .or_else(|| frame.get("is_error"))
                .and_then(Value::as_bool)
                .or_else(|| success.map(|ok| !ok));
            tool.is_error = is_error.unwrap_or_else(|| {
                matches!(
                    string_field(frame, &["status"]),
                    Some("error" | "failed" | "failure")
                )
            });
            tool.tool_status = Some(if tool.is_error { "error" } else { "success" }.into());
        }
        true
    }

    fn upsert_tool(&mut self, frame: &Value, start: bool) {
        let call_id = string_field(frame, &["toolCallId", "tool_call_id", "id"]);
        let name = string_field(frame, &["toolName", "tool_name", "name"])
            .unwrap_or("tool")
            .to_owned();
        let existing = self.find_tool(call_id.as_deref(), Some(&name));
        let is_new = existing.is_none();
        let index = match existing {
            Some(index) => index,
            None => self.push_message("assistant", String::new(), call_id.map(str::to_owned), 0),
        };
        let tool = &mut self.messages[index];
        tool.tool_name = Some(name);
        tool.tool_status = Some("running".into());
        tool.is_error = false;
        tool.streaming = true;
        if is_new {
            tool.tool_result.clear();
            tool.images.clear();
        }
        if start {
            if let Some(at) = timestamp(frame) {
                tool.created_at = at;
            }
            if is_new {
                tool.text.clear();
            }
            if let Some(args) = ["input", "arguments", "args", "toolInput", "params"]
                .iter()
                .find_map(|key| frame.get(*key).cloned())
                .or_else(|| {
                    frame
                        .get("partialResult")
                        .and_then(|result| result.get("input"))
                        .cloned()
                })
            {
                tool.tool_args = Some(args);
            }
        } else {
            if let Some(text) = frame
                .get("partialResult")
                .map(|result| {
                    content_text(result.get("content").or_else(|| result.get("output")).or(Some(result)))
                })
                .filter(|text| !text.is_empty())
            {
                tool.text = text;
            } else if let Some(delta) = ["delta", "text"]
                .iter()
                .find_map(|key| text_value(frame.get(*key)))
                .filter(|text| !text.is_empty())
            {
                tool.text.push_str(&delta);
            }
            tool.tool_result = truncate_tool_output(&tool.text);
        }
    }

    fn attach_tool_result(&mut self, message: &Value, created_at: i64) {
        let call_id = string_field(message, &["toolCallId", "tool_call_id", "id"]);
        let name = string_field(message, &["toolName", "tool_name", "name"]);
        let Some(index) = self.find_tool(call_id.as_deref(), name.as_deref()) else {
            return;
        };
        let tool = &mut self.messages[index];
        if let Some(content) = message.get("content").or_else(|| message.get("output")) {
            let output = content_text(Some(content));
            if !output.is_empty() {
                tool.text = output;
                tool.tool_result = truncate_tool_output(&tool.text);
            }
            let images = content_images(content);
            if !images.is_empty() {
                tool.images = images;
            }
        }
        if let Some(error) = message
            .get("isError")
            .or_else(|| message.get("is_error"))
            .and_then(Value::as_bool)
        {
            tool.is_error = error;
        }
        tool.tool_status = Some(if tool.is_error { "error" } else { "success" }.into());
        tool.streaming = false;
        tool.completed_at = Some(created_at).filter(|_| created_at > 0).or_else(|| Some(now_ms()));
        if created_at > 0 {
            tool.created_at = created_at;
        }
        tool.tool_result = truncate_tool_output(&tool.text);
        if tool.tool_args.is_none() {
            tool.tool_args = ["input", "arguments", "args"]
                .iter()
                .find_map(|key| message.get(*key).cloned());
        }
        let files = tool_file_edits(tool.tool_name.as_deref(), tool.tool_args.as_ref());
        if !files.is_empty() {
            let id = tool.id.clone();
            for (path, op) in files {
                if !self
                    .tool_files
                    .iter()
                    .any(|(existing, known, _)| existing == &id && known == &path)
                {
                    self.tool_files.push((id.clone(), path, op));
                }
            }
        }
    }

    fn find_message(&self, id: Option<&str>, role: &str, created_at: Option<i64>) -> Option<usize> {
        if let Some(id) = id {
            if let Some(index) = self.messages.iter().rposition(|message| message.id == id) {
                return Some(index);
            }
        }
        if let Some(at) = created_at {
            if let Some(index) = self.messages.iter().rposition(|message| {
                message.role == role && message.created_at == at && message.tool_name.is_none()
            }) {
                return Some(index);
            }
        }
        if role == "assistant" {
            return self.messages.iter().rposition(|message| {
                message.role == "assistant" && message.tool_name.is_none()
            });
        }
        None
    }

    fn find_tool(&self, call_id: Option<&str>, name: Option<&str>) -> Option<usize> {
        if let Some(call_id) = call_id {
            // toolCallId 存在时只允许严格匹配，避免重名工具串线。
            if self.messages.iter().any(|message| message.id == call_id) {
                return self
                    .messages
                    .iter()
                    .rposition(|message| message.id == call_id);
            }
        }
        self.messages.iter().rposition(|message| {
            message.tool_name.is_some()
                && call_id.is_none_or(|call_id| message.id == call_id)
                && name.is_none_or(|name| message.tool_name.as_deref() == Some(name))
        })
    }

    fn push_message(
        &mut self,
        role: &str,
        text: String,
        id: Option<String>,
        created_at: i64,
    ) -> usize {
        let index = self.messages.len();
        self.messages.push(TranscriptMessage {
            id: id.unwrap_or_else(|| format!("{role}-{index}")),
            role: role.into(),
            text,
            created_at,
            tool_name: None,
            tool_status: None,
            is_error: false,
            thinking: String::new(),
            stop_reason: None,
            tool_args: None,
            tool_result: String::new(),
            duration_ms: None,
            images: Vec::new(),
            completed_at: None,
            streaming: false,
            interrupted: false,
            usage: None,
        });
        index
    }
}

fn string_field<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| value.get(*key)?.as_str())
}

/// 工具输出按 [`TOOL_RESULT_LIMIT`] 截断；按字符边界切，避免切坏 UTF-8。
fn truncate_tool_output(text: &str) -> String {
    if text.len() <= TOOL_RESULT_LIMIT {
        return text.to_owned();
    }
    let mut end = TOOL_RESULT_LIMIT;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = text[..end].to_owned();
    out.push_str("\n\n[输出过长，已截断]");
    out
}

/// 从工具名与参数里认出改过的文件：返回 (路径, 操作)。
fn tool_file_edits(name: Option<&str>, args: Option<&Value>) -> Vec<(String, String)> {
    let Some(args) = args else { return Vec::new() };
    let name = name.unwrap_or_default();
    let op = if name.contains("Edit") || name.contains("edit") {
        "edit"
    } else if name.contains("Write") || name.contains("write") {
        "write"
    } else if name.contains("Read") || name.contains("read") {
        "read"
    } else if name.contains("Bash")
        || name.contains("Shell")
        || name.contains("PowerShell")
        || name.contains("shell")
    {
        // 只有删文件类命令才记入变更，普通命令不产文件。
        let command = string_field(args, &["command", "cmd"]).unwrap_or_default();
        if command.contains("rm ")
            || command.contains("rm -")
            || command.contains("del ")
            || command.contains("Remove-Item")
        {
            "delete"
        } else {
            return Vec::new();
        }
    } else {
        return Vec::new();
    };
    let paths: Vec<String> = if let Some(items) = args.get("edits").and_then(Value::as_array) {
        items
            .iter()
            .filter_map(|item| string_field(item, &["file_path", "path", "filePath"]))
            .map(str::to_owned)
            .collect()
    } else {
        ["file_path", "path", "filePath", "notebook_path"]
            .iter()
            .find_map(|key| args.get(*key).and_then(Value::as_str))
            .map(|path| vec![path.to_owned()])
            .unwrap_or_default()
    };
    paths
        .into_iter()
        .map(|path| (path, op.to_owned()))
        .collect()
}

fn message_id(message: &Value) -> Option<String> {
    string_field(message, &["id", "messageId", "message_id"]).map(str::to_owned)
}

fn error_status(value: &Value) -> Option<u16> {
    ["status", "statusCode", "status_code", "errorStatus"]
        .iter()
        .find_map(|key| value.get(*key))
        .or_else(|| value.get("error").and_then(|error| error.get("status")))
        .and_then(|value| match value {
            Value::Number(number) => number.as_u64().and_then(|value| u16::try_from(value).ok()),
            Value::String(text) => text.trim().parse::<u16>().ok(),
            _ => None,
        })
}

fn thinking_text(content: &Value) -> String {
    let Some(parts) = content.as_array() else {
        return String::new();
    };
    parts
        .iter()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("thinking"))
        .map(|part| {
            part.get("thinking")
                .or_else(|| part.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default()
        })
        .collect()
}

fn timestamp(value: &Value) -> Option<i64> {
    if let Some(value) = value
        .get("timestamp")
        .or_else(|| value.get("created_at"))
        .or_else(|| value.get("createdAt"))
    {
        if let Some(number) = value.as_i64() {
            return Some(number);
        }
        if let Some(text) = value.as_str() {
            if let Ok(number) = text.parse::<i64>() {
                return Some(number);
            }
            return iso_timestamp_ms(text);
        }
    }
    None
}

// omp 的 timestamp 是 ISO-8601 UTC；这里仅做无额外依赖的毫秒换算。
fn iso_timestamp_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10), Some(b'T' | b't'))
    {
        return None;
    }
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let year = number(0..4)?;
    let month = number(5..7)?;
    let day = number(8..10)?;
    let hour = number(11..13)?;
    let minute = number(14..16)?;
    let second = number(17..19)?;
    let millis = if bytes.get(19) == Some(&b'.') {
        let end = bytes[20..]
            .iter()
            .position(|b| !b.is_ascii_digit())
            .map(|n| n + 20)
            .unwrap_or(bytes.len());
        let digits = text.get(20..end.min(23))?;
        digits.parse::<i64>().ok()? * 10_i64.pow(3 - digits.len() as u32)
    } else {
        0
    };
    let leap = (year - 1969) % 4 == 0 && ((year - 1901) % 100 != 0 || (year - 1601) % 400 == 0);
    let mut days = (year - 1970) * 365 + (year - 1969) / 4 - (year - 1901) / 100
        + (year - 1601) / 400
        - if year > 1970 && leap { 1 } else { 0 };
    let month_days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&month)
        || day < 1
        || day > month_days[month as usize - 1]
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    days += month_days[..month as usize - 1].iter().sum::<i64>() + day - 1;
    Some((days * 86_400 + hour * 3600 + minute * 60 + second) * 1000 + millis)
}

fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts.iter().map(part_text).collect(),
        Some(Value::Object(object)) => object
            .get("content")
            .map(|value| content_text(Some(value)))
            .unwrap_or_else(|| {
                object
                    .get("output")
                    .map(|value| content_text(Some(value)))
                    .unwrap_or_default()
            }),
        _ => String::new(),
    }
}

fn content_images(content: &Value) -> Vec<String> {
    let mut images = Vec::new();
    collect_images(content, &mut images);
    images
}

fn collect_images(content: &Value, images: &mut Vec<String>) {
    match content {
        Value::Array(parts) => {
            for part in parts {
                collect_images(part, images);
            }
        }
        Value::Object(object) => {
            if let Some(inner) = object.get("content") {
                collect_images(inner, images);
            }
            let kind = object.get("type").and_then(Value::as_str).unwrap_or_default();
            match kind {
                "image" => {
                    if let Some(source) = object.get("source") {
                        if let Some(url) = source.get("url").and_then(Value::as_str) {
                            images.push(url.to_owned());
                        } else if let Some(data) = source.get("data").and_then(Value::as_str) {
                            let media = source
                                .get("media_type")
                                .or_else(|| source.get("mediaType"))
                                .and_then(Value::as_str)
                                .unwrap_or("image/png");
                            images.push(format!("data:{media};base64,{data}"));
                        }
                    } else if let Some(url) = object
                        .get("url")
                        .or_else(|| object.get("data"))
                        .and_then(Value::as_str)
                    {
                        if url.starts_with("data:") || url.starts_with("http") {
                            images.push(url.to_owned());
                        } else if let Some(mime) = object
                            .get("media_type")
                            .or_else(|| object.get("mediaType"))
                            .and_then(Value::as_str)
                        {
                            images.push(format!("data:{mime};base64,{url}"));
                        }
                    }
                }
                "image_url" => {
                    let url = object
                        .get("image_url")
                        .and_then(|value| value.get("url").or(Some(value)))
                        .or_else(|| object.get("url"));
                    if let Some(url) = url.and_then(Value::as_str) {
                        images.push(url.to_owned());
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn usage_tokens(value: &Value) -> Option<i64> {
    let usage = value
        .get("usage")
        .or_else(|| value.pointer("/message/usage"))
        .or_else(|| value.pointer("/stats/usage"));
    let usage = usage.unwrap_or(value);
    if let Some(total) = usage
        .get("totalTokens")
        .or_else(|| usage.get("total_tokens"))
        .or_else(|| usage.get("total"))
        .and_then(Value::as_i64)
    {
        return Some(total);
    }
    let number = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| usage.get(*key).and_then(Value::as_i64))
    };
    let input = number(&["input", "inputTokens", "input_tokens", "promptTokens", "prompt_tokens"]);
    let output = number(&[
        "output",
        "outputTokens",
        "output_tokens",
        "completionTokens",
        "completion_tokens",
    ]);
    match (input, output) {
        (Some(input), Some(output)) => Some(input + output),
        (Some(input), None) => Some(input),
        (None, Some(output)) => Some(output),
        (None, None) => number(&["tokens"]),
    }
}

fn find_tool_call_part(event: &Value) -> Option<&Value> {
    let is_call = |part: &&Value| {
        matches!(
            part.get("type").and_then(Value::as_str),
            Some("toolCall" | "tool_call" | "tool_use" | "toolUse")
        )
    };
    if let Some(parts) = event
        .pointer("/partial/content")
        .and_then(Value::as_array)
    {
        if let Some(part) = parts.iter().find(is_call) {
            return Some(part);
        }
    }
    for key in ["toolCall", "tool_call", "part", "partial"] {
        if let Some(part) = event.get(key) {
            if is_call(&part) {
                return Some(part);
            }
            if let Some(parts) = part.get("content").and_then(Value::as_array) {
                if let Some(found) = parts.iter().find(is_call) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn fnv(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

fn part_text(part: &Value) -> String {
    if let Some(text) = part.as_str() {
        return text.into();
    }
    match part.get("type").and_then(Value::as_str) {
        // thinking 单独走 thinking 字段；正文不再拼入思考内容。
        Some("thinking") => String::new(),
        Some("image" | "image_url") => "[图片]".into(),
        _ => part
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
    }
}

fn text_value(value: Option<&Value>) -> Option<String> {
    let value = value?;
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(_) | Value::Object(_) => {
            let text = content_text(Some(value));
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

fn error_text(frame: &Value) -> Option<String> {
    ["error", "message", "detail"].into_iter().find_map(|key| {
        let value = frame.get(key)?;
        if let Some(text) = value.as_str() {
            return Some(text.into());
        }
        content_text(value.get("message").or(Some(value))).into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn assistant(text: &str) -> Value {
        json!({"type":"message_update","message":{"role":"assistant","content":[{"type":"text","text":text}]}})
    }

    #[test]
    fn full_content_replaces_instead_of_appending() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&assistant("hello"));
        transcript.apply_frame(&assistant("hello world"));
        transcript.apply_frame(
            &json!({"type":"message_end","message":{"role":"assistant","content":"hello world"}}),
        );
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(transcript.messages[0].text, "hello world");
    }

    #[test]
    fn full_content_joins_thinking_text_and_image_placeholder() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"message_update","message":{"id":"m1","role":"assistant","content":[
            {"type":"thinking","thinking":"consider"},{"type":"text","text":"answer"},{"type":"image"}
        ]}}));
        assert_eq!(transcript.messages[0].text, "answer[图片]");
        assert_eq!(transcript.messages[0].thinking, "consider");
    }

    #[test]
    fn legacy_deltas_append() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"message_update","message":{"role":"assistant"},"assistantMessageEvent":{"type":"thinking_delta","delta":"h"}}));
        transcript.apply_frame(&json!({"type":"message_update","message":{"role":"assistant"},"assistantMessageEvent":{"type":"text_delta","delta":"i"}}));
        assert_eq!(transcript.messages[0].text, "i");
        assert_eq!(transcript.messages[0].thinking, "h");
    }

    #[test]
    fn user_and_assistant_stay_on_separate_rows() {
        let mut transcript = Transcript::default();
        for text in ["question", "question"] {
            transcript.apply_frame(
                &json!({"type":"message_end","message":{"role":"user","content":text}}),
            );
        }
        transcript.apply_frame(&assistant("answer"));
        assert_eq!(
            transcript
                .messages
                .iter()
                .map(|m| m.role.as_str())
                .collect::<Vec<_>>(),
            ["user", "assistant"]
        );
        assert_eq!(transcript.messages[0].text, "question");
    }

    #[test]
    fn tool_start_update_and_end_close_status() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(
            &json!({"type":"tool_execution_start","toolCallId":"c1","toolName":"bash"}),
        );
        transcript.apply_frame(&json!({"type":"tool_execution_update","toolCallId":"c1","partialResult":{"content":[{"type":"text","text":"a"}]},"delta":"b"}));
        assert_eq!(transcript.messages[0].text, "a");
        transcript.apply_frame(&json!({"type":"tool_execution_update","toolCallId":"c1","delta":"b"}));
        assert_eq!(transcript.messages[0].text, "ab");
        transcript.apply_frame(
            &json!({"type":"tool_execution_end","toolCallId":"c1","output":"ok","success":true}),
        );
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(
            transcript.messages[0].tool_status.as_deref(),
            Some("success")
        );
        assert!(!transcript.messages[0].is_error);
    }

    #[test]
    fn tool_result_attaches_without_assistant_row() {
        let mut transcript = Transcript::default();
        transcript
            .apply_frame(&json!({"type":"tool_execution_start","id":"old","toolName":"bash"}));
        transcript.apply_frame(&json!({"type":"message_end","message":{"role":"toolResult","toolCallId":"old","content":"failed","isError":true}}));
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(transcript.messages[0].text, "failed");
        assert_eq!(transcript.messages[0].tool_status.as_deref(), Some("error"));
        assert!(transcript.messages[0].is_error);
    }

    #[test]
    fn agent_start_and_end_update_state() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"agent_start"}));
        assert!(transcript.busy && transcript.awaiting_response);
        transcript.apply_frame(&json!({"type":"agent_end"}));
        assert!(!transcript.busy);
    }

    #[test]
    fn failed_response_and_session_info_are_retained() {
        let mut transcript = Transcript::default();
        assert!(transcript.apply_frame(
            &json!({"type":"session_info_update","sessionId":"s1","sessionName":"测试"})
        ));
        transcript.apply_frame(&json!({"type":"response","ok":false,"error":"boom"}));
        assert_eq!(transcript.session_id, "s1");
        assert_eq!(transcript.session_name, "测试");
        assert_eq!(transcript.last_error.as_deref(), Some("boom"));
    }

    #[test]
    fn older_history_pages_prepend_without_losing_new_messages() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[json!({"role":"user","id":"new","content":"new"})]);
        transcript.prepend_messages(&[
            json!({"role":"user","id":"old-2","content":"older"}),
            json!({"role":"assistant","id":"same","content":"old"}),
        ]);
        assert_eq!(
            transcript
                .messages
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            ["old-2", "same", "new"]
        );
        assert_eq!(transcript.messages[1].text, "old");
        assert_eq!(transcript.messages[2].text, "new");
    }

    #[test]
    fn history_restores_tool_frames_as_tool_cards() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[
            json!({"type":"tool_execution_start","toolCallId":"c1","toolName":"bash"}),
            json!({"type":"tool_execution_update","toolCallId":"c1","partialOutput":"ok"}),
            json!({"type":"tool_execution_end","toolCallId":"c1","success":true}),
        ]);
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(
            transcript.messages[0].tool_status.as_deref(),
            Some("success")
        );
        assert_eq!(transcript.messages[0].text, "ok");
    }

    #[test]
    fn history_restore_accepts_envelope_and_preserves_order() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[
            json!({"role":"user","content":"q"}),
            json!({"role":"assistant","content":[{"type":"text","text":"a"}]}),
            json!({"role":"toolResult","toolName":"bash","content":"done","isError":false}),
            json!({"role":"system","content":"notice"}),
        ]);
        assert_eq!(
            transcript
                .messages
                .iter()
                .map(|m| m.role.as_str())
                .collect::<Vec<_>>(),
            ["user", "assistant", "system"]
        );
        assert_eq!(transcript.messages[0].text, "q");
        assert_eq!(transcript.messages[1].text, "a");
        transcript.restore_messages(&[json!({"payload":{"messages":[{"message":{"role":"user","content":"restored"},"timestamp":42}]}})]);
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(transcript.messages[0].text, "restored");
        assert_eq!(transcript.messages[0].created_at, 42);
    }

    #[test]
    fn tool_frames_keep_args_output_duration_and_files() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type": "tool_execution_start",
            "toolCallId": "call-1",
            "toolName": "Edit",
            "input": {"file_path": "src/main.rs", "old_string": "a", "new_string": "b"},
            "timestamp": 1_000
        }));
        assert_eq!(
            transcript.messages[0].tool_args.as_ref().unwrap()["file_path"],
            json!("src/main.rs")
        );
        transcript.apply_frame(&json!({
            "type": "tool_execution_end",
            "toolCallId": "call-1",
            "output": "edited",
            "success": true,
            "timestamp": 1_500
        }));
        let message = &transcript.messages[0];
        assert_eq!(message.tool_status.as_deref(), Some("success"));
        assert_eq!(message.tool_result, "edited");
        assert_eq!(message.duration_ms, Some(500));
        assert_eq!(
            transcript.tool_files,
            vec![(
                "call-1".to_string(),
                "src/main.rs".to_string(),
                "edit".to_string()
            )]
        );
    }

    #[test]
    fn tool_output_is_truncated_and_utf8_safe() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type": "tool_execution_start",
            "toolCallId": "call-2",
            "toolName": "Bash",
            "input": {"command": "rm -rf dist"}
        }));
        let long = "中".repeat(TOOL_RESULT_LIMIT);
        transcript.apply_frame(&json!({
            "type": "tool_execution_end",
            "toolCallId": "call-2",
            "output": long,
            "success": true
        }));
        let result = &transcript.messages[0].tool_result;
        assert!(result.len() < TOOL_RESULT_LIMIT + 64);
        assert!(result.ends_with("[输出过长，已截断]"));
        // 删除类命令没有结构化路径参数，会话变更列表只认带路径的调用。
        assert!(transcript.tool_files.is_empty());
    }

    #[test]
    fn tool_messages_without_new_fields_still_deserialize() {
        let legacy = json!({"id":"a","role":"assistant","text":"hi","created_at":0,
            "tool_name":null,"tool_status":null,"is_error":false});
        let message: TranscriptMessage = serde_json::from_value(legacy).unwrap();
        assert!(message.tool_args.is_none());
        assert!(message.tool_result.is_empty());
        assert!(message.duration_ms.is_none());
    }

    #[test]
    fn read_only_tools_are_not_recorded_as_changes() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type": "tool_execution_start",
            "toolCallId": "call-3",
            "toolName": "Bash",
            "input": {"command": "cargo test"}
        }));
        transcript.apply_frame(&json!({
            "type": "tool_execution_end",
            "toolCallId": "call-3",
            "output": "ok",
            "success": true
        }));
        assert!(transcript.tool_files.is_empty());
    }

    #[test]
    fn notices_and_unknown_frames_are_safe() {
        let mut transcript = Transcript::default();
        assert!(transcript.apply_frame(&json!({"type":"notice","message":"hello"})));
        assert!(transcript.apply_frame(&json!({"type":"command_output","output":"done"})));
        assert!(!transcript.apply_frame(&json!({"type":"future_frame"})));
        assert_eq!(transcript.messages.len(), 2);
        assert_eq!(transcript.messages[0].role, "system");
    }
}
