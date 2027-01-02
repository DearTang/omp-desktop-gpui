//! 会话文字记录与帧合并。只依赖 serde_json，便于独立于桌面宿主测试。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

use crate::session_changes::{
    is_file_change_tool, FileChangeTool, MAX_FILE_CHANGE_RECORDS,
};
use crate::turn_stats::compute_turn_summaries;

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
    /// 首个输出 token 等待（TTFT 毫秒，omp `message.ttft`）：decode 窗口 = duration - ttft。
    #[serde(default)]
    pub ttft_ms: Option<i64>,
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
    /// 本轮 assistant 输出 token（速度口径；旧数据可能缺失）。
    #[serde(default)]
    pub output_usage: Option<i64>,
    /// 思考内容块自报耗时（毫秒，omp 19.4.1+）。
    #[serde(default)]
    pub thinking_duration_ms: Option<i64>,
    /// role=command：触发该输出的斜杠命令行（如 `/fast on`）。
    #[serde(default)]
    pub command: Option<String>,
    /// role=system 且来自扩展 custom 消息时的 customType。
    #[serde(default)]
    pub custom_type: Option<String>,
    /// 工具开始时刻（客户端时钟）：首个 tool_execution_start 帧到达即记，重复 start 不覆盖；
    /// 历史恢复条目没有此值。
    #[serde(default)]
    pub started_at: Option<i64>,
    /// 工具结束时刻（毫秒）：实时取 tool_execution_end 到达时刻，历史取 toolResult 消息 timestamp。
    #[serde(default)]
    pub ended_at: Option<i64>,
    /// 工具自身最近一次有动静的时刻（start / update / end 帧到达时刷新）。
    #[serde(default)]
    pub last_activity_at: Option<i64>,
    /// 工具输出的裁剪说明（omp truncation 摘要，或客户端按字符裁剪）。
    #[serde(default)]
    pub truncation: Option<ToolTruncation>,
    /// 浏览器工具结果里的预览信息（url / screenshots），原样保留。
    #[serde(default)]
    pub browser_details: Option<Value>,
    /// 超长输出落盘结果：成功带路径，失败带原因。
    #[serde(default)]
    pub file_output: Option<ToolFileOutput>,
    /// 调用返回时任务仍在后台跑（`details.async.state === "running"`）。
    #[serde(default)]
    pub background_job: bool,
    /// 后台任务标记来自历史恢复（磁盘定格的 running 态，任务可能在会话未挂载期间结束）：
    /// get_state 快照 `hasPendingAsyncWork=false` 时清除；实时帧置位的标记不受影响。
    #[serde(default)]
    pub background_job_restored: bool,
    /// todo 工具的权威阶段快照（omp 19.x：参数只有 `{op, items}`，进度在 `details.phases`）。
    #[serde(default)]
    pub todo_phases: Option<Value>,
    /// role=system 系统行的种类键（notice / ready 行写 "notice"；push_system_line 写入 kind）。
    #[serde(default)]
    pub system_kind: Option<String>,
}

/// 单条工具文本上限（字符）：远大于落盘阈值，只有异常巨大的输出才会被裁；
/// 超限时保留头 192K + 尾 32K（见 [`clamp_tool_text`]）。
pub const TOOL_RESULT_LIMIT: usize = 256 * 1024;
/// 超限后保留的头部字符数（命令 / 参数意图 / 输出开头）。
const TOOL_TEXT_HEAD_CHARS: usize = 192 * 1024;
/// 超限后保留的尾部字符数（结论 / 退出码在输出末尾）。
const TOOL_TEXT_TAIL_CHARS: usize = 32 * 1024;

/// 默认只在内存中保留最近的消息窗口；磁盘会话文件不受影响。
pub const HISTORY_RETAIN_MESSAGES: usize = 400;
/// 保留窗口的文本载荷预算（UTF-8 字节）；工具输出落盘后不计入摘要正文。
pub const TRANSCRIPT_TEXT_BUDGET_BYTES: usize = 8 * 1024 * 1024;

/// 工具输出裁剪说明（omp truncation 摘要），对齐 Tauri `ToolOutputTruncation`。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolTruncation {
    /// 裁剪方向：middle = 中间省略（保留首尾），head/tail = 单侧截断。
    #[serde(default)]
    pub direction: Option<String>,
    /// 按什么裁的：middle / lines / bytes / chars。
    #[serde(default)]
    pub truncated_by: Option<String>,
    /// 原始总行数。
    #[serde(default)]
    pub total_lines: Option<u64>,
    /// 实际输出的行数。
    #[serde(default)]
    pub output_lines: Option<u64>,
    /// 被省略掉的行数。
    #[serde(default)]
    pub elided_lines: Option<u64>,
    /// 被省略掉的字节数。
    #[serde(default)]
    pub elided_bytes: Option<u64>,
    /// 行宽超上限被按列裁掉的行数。
    #[serde(default)]
    pub column_truncated_lines: Option<u64>,
    /// 列宽上限（字符数）。
    #[serde(default)]
    pub column_max: Option<u64>,
    /// 列裁涉及的行范围（omp columnTruncatedRange：{first,last}）。
    #[serde(default)]
    pub column_truncated_range: Option<ColumnRange>,
    /// 输出最小化过滤器改写前后的大小（`Minimized: git 120.4KB → 3.2KB`）。
    #[serde(default)]
    pub minimized: Option<ToolMinimized>,
}

/// 列裁涉及的行范围。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ColumnRange {
    #[serde(default)]
    pub first: Option<u64>,
    #[serde(default)]
    pub last: Option<u64>,
}

/// 输出最小化过滤器改写前后的大小。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolMinimized {
    #[serde(default)]
    pub filter: Option<String>,
    #[serde(default)]
    pub input_bytes: Option<u64>,
    #[serde(default)]
    pub output_bytes: Option<u64>,
}

/// 超长工具输出落盘结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToolFileOutput {
    /// 落盘成功：文件路径、行数与字节数。
    Saved {
        #[serde(default)]
        path: String,
        #[serde(default)]
        lines: Option<u64>,
        #[serde(default)]
        bytes: Option<u64>,
    },
    /// 落盘失败：中文原因；原输出仍留在正文里。
    Failed {
        #[serde(default)]
        reason: String,
    },
}

/// omp 原生队列快照（`get_state.queuedMessages`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NativeQueue {
    #[serde(default)]
    pub steering: Vec<String>,
    #[serde(default)]
    pub follow_up: Vec<String>,
    #[serde(default)]
    pub live_steered: u32,
}

/// 引擎模型预设快照（`get_state.modelPresets`）：预设名与当前生效预设。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPresets {
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub active: Option<String>,
}

/// 自动压缩边界（`get_state.compactionBoundaries`）：触发阈值与后台预演位置（百分比 0–100）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CompactionBoundaries {
    pub threshold_percent: f64,
    #[serde(default)]
    pub speculation_percent: Option<f64>,
}

/// 引擎上报的用量限制状态（`get_state.usageLimit`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsageLimit {
    /// `wrap_up`（收尾宽限）或 `low_priority`（低优先级）。
    pub stage: String,
    #[serde(default)]
    pub resets_at_sec: Option<u64>,
    #[serde(default)]
    pub extra_usage: bool,
    #[serde(default)]
    pub allowance_left_percent: Option<f64>,
}

/// omp 上报的可用斜杠命令（`available_commands_update` 帧）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AvailableCommand {
    /// 命令名，不带前导 `/`（如 `model`）。
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub description: String,
    /// 参数提示（`input.hint`），如 `<on|off|status>`。
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub subcommands: Vec<String>,
    /// 来源：builtin / skill / extension / custom / mcp_prompt / file。
    #[serde(default)]
    pub source: String,
}

/// 解析命令清单（`available_commands_update.commands` / `get_available_commands.commands`）。
pub fn parse_available_commands(commands: &Value) -> Vec<AvailableCommand> {
    let Some(items) = commands.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item
                .get("name")
                .or_else(|| item.get("command"))
                .and_then(Value::as_str)?
                .trim()
                .trim_start_matches('/');
            if name.is_empty() {
                return None;
            }
            let strings = |key: &str| -> Vec<String> {
                item.get(key)
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            // subcommands 真实帧是对象数组（{ name: "info", ... }），也兼容纯字符串
            let names = |key: &str| -> Vec<String> {
                item.get(key)
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|entry| {
                                entry
                                    .as_str()
                                    .or_else(|| entry.get("name").and_then(Value::as_str))
                            })
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Some(AvailableCommand {
                name: name.to_owned(),
                aliases: strings("aliases"),
                description: item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                hint: item
                    .get("input")
                    .and_then(|input| input.get("hint"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                subcommands: names("subcommands"),
                source: item
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect()
}

/// 已移出内存窗口的历史累计；只保存标量，避免摘要列表本身无限增长。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ArchivedHistoryStats {
    pub duration_ms: i64,
    pub tokens: i64,
    pub output_tokens: i64,
    pub output_duration_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Transcript {
    pub messages: Vec<TranscriptMessage>,
    /// 默认历史窗口已裁剪；全文加载时为 false。
    #[serde(default, skip)]
    pub history_window_trimmed: bool,
    /// 因内存窗口裁剪而移出消息流的历史累计统计。
    #[serde(default, skip)]
    pub archived_stats: ArchivedHistoryStats,
    /// 本次恢复是否允许自动裁剪（全文加载为 false）。
    #[serde(default, skip)]
    pub retain_history_all: bool,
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
    /// 会话文件变更账本：不随消息保留窗口裁剪，只收文件修改工具的轻量终态记录。
    #[serde(default)]
    pub file_changes: Vec<FileChangeTool>,
    /// 文件变更账本每次变化递增，供界面缓存变更清单。
    #[serde(default, skip)]
    pub file_changes_revision: u64,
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
    /// 当前流式助手消息的实时输出 token（来自 partial.usage.output）。
    #[serde(default, skip)]
    pub live_output_tokens: Option<i64>,
    /// 引擎上报的用量限制状态；缺失即无限制。
    #[serde(default)]
    pub usage_limit: Option<UsageLimit>,
    /// 历史恢复被截断时的保留条数与总条数（`historyProgress` 快照）。
    #[serde(default)]
    pub history_retained: Option<u32>,
    #[serde(default)]
    pub history_total: Option<u32>,
    /// 宿主侧历史恢复进度：进行中 / 已加载条数 / 失败原因（与会话快照的 history_* 独立）。
    #[serde(default)]
    pub history_loading: bool,
    #[serde(default)]
    pub history_loaded: Option<u32>,
    #[serde(default)]
    pub history_error: Option<String>,
    /// omp 原生队列快照；键缺失（老版本 omp）为 None，不等于队列为空，显式 null 清空。
    #[serde(default)]
    pub native_queue: Option<NativeQueue>,
    /// 自动重试退避到期时刻（毫秒 epoch）：auto_retry_start 写入，agent_start / auto_retry_end 清空。
    #[serde(default)]
    pub retry_deadline: Option<i64>,
    /// 顾问追赶中：advisor_catchup_start 置位，agent / 工具开始、会话静默或 advisor_catchup_end 清除。
    #[serde(default)]
    pub advisor_catchup: bool,
    /// 会话内仍在后台运行的工具数（全部 background_job 工具计数）。
    #[serde(default)]
    pub background_jobs: u32,
    /// get_state 快照的 `hasPendingAsyncWork`：None = 快照未到；Some(false) 清掉历史恢复的后台任务标记。
    #[serde(default)]
    pub has_pending_async_work: Option<bool>,
    /// 最近一条 extension_error 帧的 message。
    #[serde(default)]
    pub last_extension_error: Option<String>,
    /// 会话恢复阶段（idle / recovering / failed），由宿主经 [`Transcript::set_recovery_phase`] 写入。
    #[serde(default)]
    pub recovery_phase: Option<String>,
    /// 重试请求是否在途（退避结束到 auto_retry_end 之间）。
    #[serde(default)]
    pub retry_in_flight: bool,
    /// 最近一条「仅记录」的帧类型（advisor_yielded / ttsr_triggered 等）。
    #[serde(default)]
    pub last_frame_kind: Option<String>,
    /// 当前模型与思考等级（状态条浮层展示）。
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub thinking_level: Option<String>,
    /// 会话上报的可用思考档位（`get_state.thinkingLevels`）；空表示尚未知。
    #[serde(default)]
    pub thinking_levels: Vec<String>,
    /// 引擎模型预设（`get_state.modelPresets`）；None = 老版本未上报或显式清空。
    #[serde(default)]
    pub model_presets: Option<ModelPresets>,
    /// 引擎计划模式开关（`get_state.planModeEnabled`）。
    #[serde(default)]
    pub plan_mode_enabled: bool,
    /// 自动压缩边界（`get_state.compactionBoundaries`）；None = 未开启或窗口未知。
    #[serde(default)]
    pub compaction_boundaries: Option<CompactionBoundaries>,
    /// 历史整体替换 / 前插的计数，供界面判断行模型是否必须重建。
    #[serde(default, skip)]
    pub structure_epoch: u64,
    /// 本会话可用的斜杠命令（`available_commands_update` 帧）。
    #[serde(default)]
    pub available_commands: Vec<AvailableCommand>,
    /// 会话级权威待办（get_state.todoPhases / todo_updated / todo 工具结果）：
    /// None = 尚未收到权威快照（界面回退转录推导）；Some(空) = 引擎已清空。
    #[serde(default, skip)]
    pub todo_state: Option<Vec<TodoPhase>>,
    /// 待办快照后连续变更工具（omp MUTATING_TOOLS 口径）而待办未更新的次数。
    #[serde(default, skip)]
    pub todo_mutations_since_touch: u32,
    /// 待办快照可能已过期（长时间未更新或引擎发出 mid-run 提醒）。
    #[serde(default, skip)]
    pub todo_stale: bool,
}

impl Transcript {
    pub fn apply_frame(&mut self, frame: &Value) -> bool {
        let changed = self.apply_frame_inner(frame);
        if changed {
            // 只有工具帧或快照可能改变后台任务标记，避免流式消息每帧全量扫描消息列表。
            let kind = frame.get("type").and_then(Value::as_str).unwrap_or_default();
            let affects_background = kind.starts_with("tool_execution_")
                || frame.get("hasPendingAsyncWork").is_some()
                || frame.get("has_pending_async_work").is_some();
            if affects_background {
                self.background_jobs = self.count_background_jobs();
            }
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
                let changed = self.apply_message_frame(kind, frame);
                // 流式期间只在旧轮次结束、新轮次用户消息落定后裁一次。
                if changed && matches!(kind, "message_start" | "message_end") {
                    let new_user = frame
                        .pointer("/message/role")
                        .and_then(Value::as_str)
                        == Some("user");
                    if new_user && !self.busy && !self.awaiting_response && !self.retrying {
                        self.begin_user_turn();
                    }
                }
                return changed;
            }
            "tool_execution_start" | "tool_execution_update" | "tool_execution_end" => {
                return self.apply_tool_frame(kind, frame);
            }
            "agent_start" => {
                self.busy = true;
                self.awaiting_response = true;
                // 新回合开始 = 退避已结束、请求在途：撤掉倒计时与顾问等待占位。
                self.retry_deadline = None;
                self.advisor_catchup = false;
                // 上一轮的失败状态不延续到本回合。
                self.last_error = None;
                self.last_error_status = None;
                self.last_failure_at = None;
                self.last_stop_reason = None;
            }
            "agent_end" => {
                self.busy = false;
                // 对齐 Tauri：任何 agent_end 都算本轮已回应。后台异步作业续跑会再发
                // agent_start，留着 awaiting_response 会让会话一直判忙、待发队列不出队。
                self.awaiting_response = false;
                self.clear_streaming();
                if let Some(reason) = string_field(frame, &["stopReason", "stop_reason"]) {
                    self.last_stop_reason = Some(reason.into());
                }
                let awaiting_async_field = frame.get("awaitingAsyncWork").and_then(Value::as_bool);
                if let Some(pending) = awaiting_async_field {
                    self.set_pending_async_work(pending);
                }
                let awaiting_async = awaiting_async_field == Some(true)
                    || frame.get("isTerminal").and_then(Value::as_bool) == Some(false);
                if !awaiting_async {
                    self.advisor_catchup = false;
                }
            }
            "session_settled" => {
                self.busy = false;
                self.awaiting_response = false;
                self.clear_streaming();
                if let Some(pending) = frame.get("hasPendingAsyncWork").and_then(Value::as_bool) {
                    self.set_pending_async_work(pending);
                }
                if frame.get("isRunning").and_then(Value::as_bool) == Some(true) {
                    self.busy = true;
                } else {
                    // 整个 session 静默才是最终兜底：顾问不会再有产出。
                    self.advisor_catchup = false;
                }
            }
            "turn_end" => {
                if let Some(reason) = string_field(frame, &["stopReason", "stop_reason"]) {
                    self.last_stop_reason = Some(reason.into());
                }
            }
            "prompt_result" => {
                // sessionSettled=false：agent 已让出但后台任务还会唤醒后续回合（与 hasPendingAsyncWork 相反）。
                if let Some(settled) = frame.get("sessionSettled").and_then(Value::as_bool) {
                    self.set_pending_async_work(!settled);
                }
                let ok = frame.get("success").and_then(Value::as_bool) != Some(false)
                    && frame.get("ok").and_then(Value::as_bool) != Some(false)
                    && frame.get("status").and_then(Value::as_str) != Some("error");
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
                // 到期时刻交给界面做实时倒计时：优先引擎给的 retryDeadline，缺省按 delayMs 换算。
                let delay_ms = frame
                    .get("delayMs")
                    .or_else(|| frame.get("delay_ms"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .max(0);
                self.retry_deadline = Some(
                    frame
                        .get("retryDeadline")
                        .or_else(|| frame.get("retry_deadline"))
                        .and_then(|value| {
                            value
                                .as_i64()
                                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
                        })
                        .unwrap_or_else(|| now_ms() + delay_ms),
                );
                self.busy = true;
                self.awaiting_response = true;
            }
            "auto_retry_end" => {
                self.retrying = false;
                self.retry_attempt = None;
                self.retry_reason = None;
                self.retry_deadline = None;
                match frame.get("success").and_then(Value::as_bool) {
                    Some(false) => {
                        self.last_error = error_text(frame).or_else(|| Some("自动重试失败".into()));
                        self.last_failure_at = Some(timestamp(frame).unwrap_or_else(now_ms));
                    }
                    Some(true) => {
                        // 重试成功：清掉退避前失败帧留下的错误，本轮恢复正常收尾。
                        self.last_error = None;
                        self.last_error_status = None;
                        self.last_failure_at = None;
                    }
                    None => {}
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
            "available_commands_update" => {
                if let Some(commands) = frame.get("commands") {
                    self.available_commands = parse_available_commands(commands);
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
            "advisor_catchup_start" => {
                self.advisor_catchup = true;
                self.last_frame_kind = Some(kind.into());
            }
            "advisor_catchup_end" => {
                self.advisor_catchup = false;
                self.last_frame_kind = Some(kind.into());
            }
            "extension_error" => {
                let message = ["error", "message", "content"]
                    .iter()
                    .find_map(|key| match frame.get(*key)? {
                        Value::String(text) => Some(text.clone()),
                        value @ Value::Object(_) => error_text(value),
                        _ => None,
                    })
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| "扩展执行出错".into());
                self.last_extension_error = Some(message.clone());
                // 与 Tauri 同批刷新失败三件套：扩展错误没有结构化错误码，置 0。
                self.last_error = Some(message);
                self.last_error_status = Some(0);
                self.last_failure_at = Some(timestamp(frame).unwrap_or_else(now_ms));
                self.last_frame_kind = Some(kind.into());
            }
            "advisor_yielded"
            | "ttsr_triggered"
            | "config_warnings_changed"
            | "retry_fallback_applied"
            | "retry_fallback_succeeded" => {
                // 仅记录帧类型，不再静默丢弃；界面文案由展示层发布。
                self.last_frame_kind = Some(kind.into());
            }
            "ready" | "notice" => {
                let text = ["message", "text", "output", "notice", "content"]
                    .iter()
                    .find_map(|key| text_value(frame.get(*key)))
                    .unwrap_or_default();
                if !text.is_empty() {
                    let index =
                        self.push_message("system", text, None, timestamp(frame).unwrap_or_default());
                    self.messages[index].system_kind = Some("notice".into());
                }
            }
            "command_output" => {
                let text = ["message", "text", "output", "notice", "content"]
                    .iter()
                    .find_map(|key| text_value(frame.get(*key)))
                    .unwrap_or_default();
                if !text.is_empty() {
                    let command = self
                        .messages
                        .iter()
                        .rev()
                        .find(|message| message.role == "user")
                        .and_then(|message| slash_line_of(&message.text));
                    let at = timestamp(frame).unwrap_or_else(now_ms);
                    let index = self.push_message("command", text, None, at);
                    self.messages[index].command = command;
                    self.awaiting_response = false;
                }
            }
            "custom_message" => {
                if string_field(frame, &["customType", "custom_type"]) == Some("skill-prompt") {
                    let Some(text) = skill_prompt_text(frame) else {
                        // 自动加载 / 非用户请求的技能注入：不进转录。
                        return false;
                    };
                    let id = string_field(frame, &["id"]).map(str::to_owned);
                    self.push_skill_prompt_user(text, id, timestamp(frame).unwrap_or_else(now_ms));
                    return true;
                }
                if string_field(frame, &["customType", "custom_type"]) == Some("mid-run-todo-nudge") {
                    // omp 的待办提醒：模型长时间没更新待办，标记快照可能过期（不入转录）。
                    self.todo_stale = self
                        .todo_state
                        .as_ref()
                        .is_some_and(|phases| !phases.is_empty());
                    return false;
                }
                if frame.get("display").and_then(Value::as_bool) == Some(false) {
                    return false;
                }
                let text = ["content", "text", "summary"]
                    .iter()
                    .find_map(|key| text_value(frame.get(*key)))
                    .unwrap_or_default();
                let custom_type = string_field(frame, &["customType", "custom_type"])
                    .map(str::to_owned);
                if text.trim().is_empty() {
                    return false;
                }
                let id = string_field(frame, &["id"]).map(str::to_owned);
                if let Some(existing) = id
                    .as_deref()
                    .and_then(|id| self.messages.iter().position(|message| message.id == id))
                {
                    self.messages[existing].text = text;
                    self.messages[existing].custom_type = custom_type;
                } else {
                    let index =
                        self.push_message("system", text, id, timestamp(frame).unwrap_or_else(now_ms));
                    self.messages[index].custom_type = custom_type;
                }
            }
            "todo_updated" => {
                let Some(phases) = frame.get("phases") else {
                    return false;
                };
                let changed = self.apply_todo_snapshot(phases);
                return changed || self.clear_todo_stale();
            }
            "todo_auto_clear" => {
                // omp 判定计划作废并清空：权威空状态，界面不再回退显示旧转录快照。
                let changed = self.todo_state.as_ref() != Some(&Vec::new());
                self.todo_state = Some(Vec::new());
                self.last_frame_kind = Some(kind.into());
                return changed || self.clear_todo_stale();
            }
            _ => return false,
        }
        true
    }

    /// 应用权威待办快照（`get_state.todoPhases` / `todo_updated.phases`）：
    /// 数组才生效（空数组 = 引擎已清空）；键缺失由调用方跳过，不覆盖现值。
    pub fn apply_todo_snapshot(&mut self, value: &Value) -> bool {
        let Some(phases) = value.as_array() else {
            return false;
        };
        let parsed = parse_todo_phase_snapshot(phases);
        if self.todo_state.as_ref() == Some(&parsed) {
            return false;
        }
        self.todo_state = Some(parsed);
        self.bump_revision();
        true
    }

    /// 待办快照已更新：清掉过期标记与变更计数；返回是否有变化。
    pub fn clear_todo_stale(&mut self) -> bool {
        self.todo_mutations_since_touch = 0;
        if !self.todo_stale {
            return false;
        }
        self.todo_stale = false;
        true
    }

    /// 连续变更工具推进而待办未更新：达到阈值标记可能过期（对齐 omp nudge 阈值 12）。
    fn note_todo_mutation(&mut self) {
        if self
            .todo_state
            .as_ref()
            .is_none_or(|phases| phases.is_empty())
        {
            return;
        }
        self.todo_mutations_since_touch += 1;
        if self.todo_mutations_since_touch >= TODO_STALE_MUTATION_THRESHOLD {
            self.todo_stale = true;
        }
    }

    /// 会话恢复阶段（idle / recovering / failed）；有变化时递增 revision 并返回 true。
    pub fn set_recovery_phase(&mut self, phase: Option<&str>) -> bool {
        let next = phase.map(str::to_owned);
        if self.recovery_phase == next {
            return false;
        }
        self.recovery_phase = next;
        self.bump_revision();
        true
    }

    /// 重试请求是否在途（退避结束到 auto_retry_end 之间）；有变化时递增 revision 并返回 true。
    pub fn set_retry_in_flight(&mut self, in_flight: bool) -> bool {
        if self.retry_in_flight == in_flight {
            return false;
        }
        self.retry_in_flight = in_flight;
        self.bump_revision();
        true
    }

    /// 切模型等用户动作打断等待中的重试：清掉重试与运行态位，避免界面停在重试等待。
    pub fn clear_retry(&mut self) {
        self.retrying = false;
        self.retry_attempt = None;
        self.retry_reason = None;
        self.retry_deadline = None;
        self.retry_in_flight = false;
        self.busy = false;
        self.awaiting_response = false;
        self.bump_revision();
    }

    /// 历史恢复进度：loading 切换，loaded / total 只在给出时覆盖；有变化时递增 revision 并返回 true。
    pub fn set_history_progress(
        &mut self,
        loading: bool,
        loaded: Option<u32>,
        total: Option<u32>,
    ) -> bool {
        let before = (self.history_loading, self.history_loaded, self.history_total);
        self.history_loading = loading;
        if loaded.is_some() {
            self.history_loaded = loaded;
        }
        if total.is_some() {
            self.history_total = total;
        }
        let changed = before != (self.history_loading, self.history_loaded, self.history_total);
        if changed {
            self.bump_revision();
        }
        changed
    }

    /// 历史恢复失败原因（None 清除）；有变化时递增 revision 并返回 true。
    pub fn set_history_error(&mut self, error: Option<String>) -> bool {
        if self.history_error == error {
            return false;
        }
        self.history_error = error;
        self.bump_revision();
        true
    }

    /// 追加一行 role=system 的系统提示并标记 kind；最后一条已是同 kind 且同文本时不重复追加。
    /// 有追加时递增 revision 并返回 true。
    pub fn push_system_line(&mut self, kind: &str, text: impl Into<String>) -> bool {
        let text = text.into();
        if self.messages.last().is_some_and(|last| {
            last.role == "system" && last.system_kind.as_deref() == Some(kind) && last.text == text
        }) {
            return false;
        }
        let index = self.push_message("system", text, None, now_ms());
        self.messages[index].system_kind = Some(kind.to_owned());
        self.bump_revision();
        true
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// 历史恢复出的后台任务标记记为 restored：快照已说没有在途工作时任务早已结束，直接不置位
    /// （对齐 Tauri 历史 toolResult 恢复条件「快照未到或仍有在途工作」）。
    fn mark_restored(tool: &mut TranscriptMessage, snapshot_pending: Option<bool>) {
        if !tool.background_job {
            tool.background_job_restored = false;
            return;
        }
        if snapshot_pending == Some(false) {
            tool.background_job = false;
            tool.background_job_restored = false;
            return;
        }
        tool.background_job_restored = true;
    }

    /// 引擎权威在途状态（get_state 快照或实时帧携带）：false 时清掉陈旧的历史恢复标记。
    fn set_pending_async_work(&mut self, pending: bool) {
        self.has_pending_async_work = Some(pending);
        if !pending && self.clear_restored_background_jobs() {
            self.background_jobs = self.count_background_jobs();
        }
    }

    /// 快照确认已无在途工作：清掉历史恢复的后台任务标记（实时帧置位的仍由终态 update 帧清）。
    fn clear_restored_background_jobs(&mut self) -> bool {
        let mut changed = false;
        for tool in &mut self.messages {
            if tool.background_job && tool.background_job_restored {
                tool.background_job = false;
                tool.background_job_restored = false;
                changed = true;
            }
        }
        changed
    }

    /// 会话内仍在后台运行的工具数。
    fn count_background_jobs(&self) -> u32 {
        self.messages
            .iter()
            .filter(|message| message.background_job)
            .count()
            .min(u32::MAX as usize) as u32
    }

    /// 回合被打断时把仍 running 的工具收口为 error：中止后 end 帧可能不再到达，卡片不能永远转圈。
    /// 正常收尾不走这里——工具执行帧可以晚于 assistant message_end 到达（对齐 Tauri：
    /// assistant message_end 只收 streaming / completedAt，终态只由 end 帧 / toolResult 分支落）。
    fn close_running_tools(&mut self) {
        let now = now_ms();
        for tool in &mut self.messages {
            if tool.tool_name.is_none() || tool.tool_status.as_deref() != Some("running") {
                continue;
            }
            tool.tool_status = Some("error".into());
            tool.is_error = true;
            tool.streaming = false;
            tool.completed_at = Some(now);
            tool.ended_at = Some(now);
            tool.last_activity_at = Some(now);
            if tool.duration_ms.is_none() {
                tool.duration_ms = tool.started_at.map(|start| now - start);
            }
            record_file_change(
                &mut self.file_changes,
                &mut self.file_changes_revision,
                tool,
            );
        }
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
        if let Some(limit) = value.get("usageLimit").or_else(|| value.get("usage_limit")) {
            self.usage_limit = parse_usage_limit(limit);
        }
        if let Some(history) = value
            .get("historyProgress")
            .or_else(|| value.get("history_progress"))
        {
            let clamp = |raw: Option<u64>| raw.map(|v| v.min(u64::from(u32::MAX)) as u32);
            self.history_retained = clamp(
                history
                    .get("retained")
                    .or_else(|| history.get("loaded"))
                    .and_then(Value::as_u64),
            );
            self.history_total = clamp(history.get("total").and_then(Value::as_u64));
        }
        // omp 原生队列条目：键缺失 = 老版本 omp 不带，保持 None（不等于队列为空）；显式 null 清空。
        match value
            .get("queuedMessages")
            .or_else(|| value.get("queued_messages"))
        {
            Some(queued) if queued.is_object() => {
                self.native_queue = Some(NativeQueue {
                    steering: strings_of(queued.get("steering")),
                    follow_up: strings_of(
                        queued
                            .get("followUp")
                            .or_else(|| queued.get("follow_up")),
                    ),
                    live_steered: queued
                        .get("liveSteered")
                        .or_else(|| queued.get("live_steered"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .min(u64::from(u32::MAX)) as u32,
                });
            }
            Some(Value::Null) => self.native_queue = None,
            _ => {}
        }
        // 会话已静默：顾问追赶不会再有产出。
        if value.get("isSettled").and_then(Value::as_bool) == Some(true)
            || value.get("isStreaming").and_then(Value::as_bool) == Some(false)
        {
            self.advisor_catchup = false;
        }
        // 后台任务在途标记：快照说没有在途工作时，历史恢复的「仍在运行」标记已陈旧，清掉。
        if let Some(pending) = value
            .get("hasPendingAsyncWork")
            .or_else(|| value.get("has_pending_async_work"))
            .and_then(Value::as_bool)
        {
            self.set_pending_async_work(pending);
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
        if let Some(levels) = value
            .get("thinkingLevels")
            .or_else(|| value.get("thinking_levels"))
            .and_then(Value::as_array)
        {
            self.thinking_levels = levels
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
        // 键缺失保持旧值（老版本不带这些字段）；显式 null 清空。
        if let Some(presets) = value
            .get("modelPresets")
            .or_else(|| value.get("model_presets"))
        {
            match presets {
                Value::Object(_) => {
                    self.model_presets = Some(ModelPresets {
                        names: strings_of(presets.get("names")),
                        active: presets
                            .get("active")
                            .and_then(Value::as_str)
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned),
                    });
                }
                Value::Null => self.model_presets = None,
                _ => {}
            }
        }
        if let Some(enabled) = value
            .get("planModeEnabled")
            .or_else(|| value.get("plan_mode_enabled"))
            .and_then(Value::as_bool)
        {
            self.plan_mode_enabled = enabled;
        }
        if let Some(boundaries) = value
            .get("compactionBoundaries")
            .or_else(|| value.get("compaction_boundaries"))
        {
            self.compaction_boundaries = if boundaries.is_null() {
                None
            } else {
                boundaries
                    .get("thresholdPercent")
                    .or_else(|| boundaries.get("threshold_percent"))
                    .and_then(Value::as_f64)
                    .map(|threshold_percent| CompactionBoundaries {
                        threshold_percent,
                        speculation_percent: boundaries
                            .get("speculationPercent")
                            .or_else(|| boundaries.get("speculation_percent"))
                            .and_then(Value::as_f64),
                    })
            };
        }
    }

    pub fn restore_messages(&mut self, messages: &[Value]) {
        self.messages.clear();
        self.messages.shrink_to_fit();
        self.archived_stats = ArchivedHistoryStats::default();
        self.history_window_trimmed = false;
        self.file_changes.clear();
        self.file_changes_revision = self.file_changes_revision.wrapping_add(1);
        let mut index = 0;
        let mut seen = HashSet::new();
        for raw in messages {
            self.restore_batch(raw, &mut index, &mut seen);
        }
        self.background_jobs = self.count_background_jobs();
        self.revision = self.revision.wrapping_add(1);
        self.structure_epoch = self.structure_epoch.wrapping_add(1);
    }

    /// 历史分页按从旧到新返回：后续页追加到尾部，跨页工具结果可直接挂回上一页的工具卡。
    pub fn append_messages(&mut self, messages: &[Value]) {
        self.append_messages_with_policy(messages, !self.retain_history_all);
    }

    /// 新用户轮次落定后裁剪旧窗口；供宿主在发送新消息时调用。
    pub fn begin_user_turn(&mut self) {
        if !self.busy && !self.awaiting_response && !self.retrying {
            self.trim_history_window();
        }
    }

    /// 分页追加后按整轮裁剪内存窗口；返回实际保留条数。
    pub fn append_messages_with_policy(
        &mut self,
        messages: &[Value],
        trim: bool,
    ) -> usize {
        let mut index = self.messages.len();
        let mut seen: HashSet<String> = self.messages.iter().map(|m| m.id.clone()).collect();
        for raw in messages {
            self.restore_batch(raw, &mut index, &mut seen);
        }
        self.background_jobs = self.count_background_jobs();
        self.revision = self.revision.wrapping_add(1);
        self.structure_epoch = self.structure_epoch.wrapping_add(1);
        if trim {
            self.trim_history_window();
        }
        self.messages.len()
    }

    /// 只在历史恢复/新用户轮次开始时调用；运行中的最后轮次始终保留。
    /// 返回本次移出的消息条数；移出完整轮次并累计其统计。
    pub fn trim_history_window(&mut self) -> usize {
        if self.retain_history_all {
            return 0;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_millis() as i64)
            .unwrap_or(0);
        let count = self.messages.len();
        let over_count = count > HISTORY_RETAIN_MESSAGES;
        let mut prefix_bytes = Vec::with_capacity(count + 1);
        let mut total_bytes = 0usize;
        prefix_bytes.push(0);
        for message in &self.messages {
            total_bytes = total_bytes.saturating_add(history_message_bytes(message));
            prefix_bytes.push(total_bytes);
        }
        if !over_count && total_bytes <= TRANSCRIPT_TEXT_BUDGET_BYTES {
            return 0;
        }

        let first_user = self.messages.iter().position(|message| message.role == "user");
        let Some(first_user) = first_user else {
            return 0;
        };
        let last_user = self
            .messages
            .iter()
            .rposition(|message| message.role == "user")
            .unwrap_or(first_user);
        if last_user == first_user {
            return 0;
        }
        // 条数超限：取不超过「总数-400」的最后一个 user 边界，尽量多留历史；
        // 找不到可用边界时不裁，不能退回 last_user 一次丢掉窗口外全部历史。
        // 字节超限：再向前裁到 80% 水位；最后一轮永远保留。
        let mut cut = if over_count {
            let target = count.saturating_sub(HISTORY_RETAIN_MESSAGES);
            let mut boundary = None;
            for candidate in first_user + 1..last_user {
                if self.messages[candidate].role == "user" && candidate <= target {
                    boundary = Some(candidate);
                }
            }
            boundary
        } else {
            (first_user + 1..=last_user)
                .find(|&candidate| self.messages[candidate].role == "user")
        };
        if let Some(current) = cut {
            if total_bytes > TRANSCRIPT_TEXT_BUDGET_BYTES {
                let target_bytes = TRANSCRIPT_TEXT_BUDGET_BYTES / 5 * 4;
                for candidate in current..last_user {
                    if self.messages[candidate].role == "user"
                        && total_bytes - prefix_bytes[candidate] <= target_bytes
                    {
                        cut = Some(candidate);
                        break;
                    }
                }
            }
        }
        let Some(cut) = cut else {
            return 0;
        };
        if cut <= first_user {
            return 0;
        }

        for turn in compute_turn_summaries(&self.messages[..cut], now, false) {
            self.archived_stats.duration_ms = self
                .archived_stats
                .duration_ms
                .saturating_add(turn.duration_ms);
            self.archived_stats.tokens = self
                .archived_stats
                .tokens
                .saturating_add(turn.tokens.unwrap_or(0));
            self.archived_stats.output_tokens = self
                .archived_stats
                .output_tokens
                .saturating_add(turn.output_tokens.unwrap_or(0));
            self.archived_stats.output_duration_ms = self
                .archived_stats
                .output_duration_ms
                .saturating_add(turn.output_duration_ms);
        }
        // 新 Vec 只保留窗口容量，避免 drain 后旧容量继续持有历史峰值。
        self.messages = self.messages.split_off(cut);
        self.messages.shrink_to_fit();
        self.background_jobs = self.count_background_jobs();
        self.history_window_trimmed = true;
        self.revision = self.revision.wrapping_add(1);
        self.structure_epoch = self.structure_epoch.wrapping_add(1);
        cut
    }

    fn restore_batch(&mut self, raw: &Value, index: &mut usize, seen: &mut HashSet<String>) {
        if let Some(items) = raw
            .get("payload")
            .and_then(|payload| payload.get("messages"))
            .and_then(Value::as_array)
        {
            for item in items {
                self.restore_one(item, index, seen);
            }
        } else {
            self.restore_one(raw, index, seen);
        }
    }

    fn restore_one(&mut self, raw: &Value, index: &mut usize, seen: &mut HashSet<String>) {
        let kind = raw.get("type").and_then(Value::as_str).unwrap_or_default();
        if matches!(
            kind,
            "tool_execution_start" | "tool_execution_update" | "tool_execution_end"
        ) {
            self.apply_tool_frame(kind, raw);
            // 历史条目没有客户端时钟锚点：起始 / 活动时刻保持 None，结束时刻取帧 timestamp。
            let call_id = string_field(raw, &["toolCallId", "tool_call_id", "id"]);
            let name = string_field(raw, &["toolName", "tool_name", "name"]);
            let found = self.find_tool(call_id, name);
            let pending = self.has_pending_async_work;
            if let Some(tool) = found.map(|index| &mut self.messages[index]) {
                tool.started_at = None;
                tool.last_activity_at = None;
                tool.ended_at = (kind == "tool_execution_end")
                    .then(|| timestamp(raw))
                    .flatten();
                Self::mark_restored(tool, pending);
            }
            *index += 1;
            return;
        }
        let message = raw
            .get("message")
            .filter(|v| v.get("role").is_some())
            .unwrap_or(raw);
        // skill-prompt 的 content 是整份 SKILL.md，不是系统提示；还原成用户提问或隐藏。
        let skill_custom = string_field(message, &["customType", "custom_type"])
            .or_else(|| string_field(raw, &["customType", "custom_type"]))
            == Some("skill-prompt");
        if skill_custom {
            if let Some(text) = skill_prompt_text(message).or_else(|| skill_prompt_text(raw)) {
                let created_at = timestamp(message)
                    .or_else(|| timestamp(raw))
                    .unwrap_or(*index as i64);
                let id = message_id(message).or_else(|| message_id(raw));
                self.push_skill_prompt_user(text, id, created_at);
            }
            *index += 1;
            return;
        }
        let raw_role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("system");
        // custom 条目的 display:false 是 omp 的可见性约定：只进模型上下文，不进转录。
        // 磁盘 custom_message 没有 role，必须同时识别 entry 形态，否则历史恢复会把内部注入重新显示出来。
        let display = message
            .get("display")
            .or_else(|| raw.get("display"))
            .and_then(Value::as_bool);
        if display == Some(false) && (raw_role == "custom" || kind == "custom_message") {
            *index += 1;
            return;
        }
        let engine_note = matches!(
            raw_role,
            "custom" | "compactionSummary" | "branchSummary" | "hookMessage"
        );
        let role = if engine_note { "system" } else { raw_role };
        let created_at = timestamp(message)
            .or_else(|| timestamp(raw))
            .unwrap_or(*index as i64);
        if matches!(role, "toolResult" | "tool_result") {
            self.attach_tool_result(message, created_at);
            // 历史 toolResult：结束时刻取消息 timestamp，没有客户端时钟锚点。
            let call_id = string_field(message, &["toolCallId", "tool_call_id", "id"]);
            let name = string_field(message, &["toolName", "tool_name", "name"]);
            let found = self.find_tool(call_id, name);
            let pending = self.has_pending_async_work;
            if let Some(tool) = found.map(|index| &mut self.messages[index]) {
                tool.started_at = None;
                tool.last_activity_at = None;
                tool.ended_at = timestamp(message).or_else(|| timestamp(raw));
                Self::mark_restored(tool, pending);
            }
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
        let custom_type = string_field(message, &["customType", "custom_type"])
            .map(str::to_owned)
            .or_else(|| engine_note.then(|| raw_role.to_owned()));
        let command = string_field(message, &["command"]).map(str::to_owned);
        let thinking_duration_ms = thinking_duration_ms(message.get("content").unwrap_or(&Value::Null));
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
        let clamp = clamp_tool_text(&text);
        let tool_result = clamp
            .as_ref()
            .map(|(clamped, _)| clamped.clone())
            .unwrap_or_else(|| text.clone());
        let truncation = tool_name
            .as_ref()
            .and(clamp.map(|(_, elided_bytes)| chars_truncation(elided_bytes)));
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
        // 分页重叠时同一消息可能再带回一次：按 id 去重（无 id 的合成 id 含 role/时间/正文指纹）。
        if !seen.insert(id.clone()) {
            *index += 1;
            return;
        }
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
            duration_ms: message
                .get("duration")
                .and_then(Value::as_f64)
                .map(|value| value.round() as i64),
            ttft_ms: ttft_ms(message),
            images,
            completed_at: Some(created_at),
            streaming: false,
            interrupted,
            usage: usage_tokens(message),
            output_usage: usage_output_tokens(message),
            thinking_duration_ms,
            command,
            custom_type,
            started_at: None,
            ended_at: None,
            last_activity_at: None,
            truncation,
            browser_details: None,
            file_output: None,
            background_job: false,
            background_job_restored: false,
            todo_phases: None,
            system_kind: None,
        });
        if role == "assistant" {
            // 历史 toolCall 块恢复出的工具卡同样没有客户端时钟锚点。
            let before = self.messages.len();
            self.restore_tool_calls(message, created_at);
            for tool in &mut self.messages[before..] {
                tool.started_at = None;
                tool.last_activity_at = None;
            }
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
            );
            // 历史 toolCall 块按成功终态记入变更账本；后续 toolResult 若为错误会覆盖。
            if let Some(index) = self.find_tool(call_id.as_deref(), Some(name_value)) {
                let mut snapshot_tool = self.messages[index].clone();
                snapshot_tool.tool_status = Some("success".into());
                snapshot_tool.completed_at = Some(created_at);
                record_file_change(
                    &mut self.file_changes,
                    &mut self.file_changes_revision,
                    &snapshot_tool,
                );
            }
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
        if matches!(
            role,
            "custom" | "compactionSummary" | "branchSummary" | "hookMessage"
        ) {
            if role == "custom"
                && string_field(message, &["customType", "custom_type"]) == Some("skill-prompt")
            {
                if kind == "message_end" {
                    if let Some(text) = skill_prompt_text(message) {
                        let id = message_id(message).or_else(|| {
                            string_field(frame, &["messageId", "message_id"]).map(str::to_owned)
                        });
                        self.push_skill_prompt_user(text, id, created_at.unwrap_or_else(now_ms));
                    }
                }
                return true;
            }
            if kind != "message_end" {
                return true;
            }
            if role == "custom" && message.get("display").and_then(Value::as_bool) == Some(false) {
                return true;
            }
            let text = content_text(message.get("content"));
            if text.trim().is_empty() {
                return true;
            }
            let custom_type = string_field(message, &["customType", "custom_type"])
                .map(str::to_owned)
                .or_else(|| Some(role.to_owned()));
            let id = message_id(message)
                .or_else(|| string_field(frame, &["messageId", "message_id"]).map(str::to_owned));
            if let Some(existing) = id
                .as_deref()
                .and_then(|id| self.messages.iter().position(|message| message.id == id))
            {
                self.messages[existing].text = text;
                self.messages[existing].custom_type = custom_type;
                return true;
            }
            let index =
                self.push_message("system", text, id, created_at.unwrap_or_else(now_ms));
            self.messages[index].custom_type = custom_type;
            return true;
        }
        let id = message_id(message)
            .or_else(|| string_field(frame, &["messageId", "message_id"]).map(str::to_owned));
        let mut target = self.find_message(id.as_deref(), role, created_at);
        if role == "user" {
            let text = content_text(message.get("content"));
            let images = content_images(message.get("content").unwrap_or(&Value::Null));
            if let Some(last) = self.messages.last_mut().filter(|last| {
                last.role == "user"
                    && last.text == text
                    && (last.images == images || same_image_rewrite(&last.images, &images))
            }) {
                // 同一次发送的 start(data: base64) → end(blob:sha256) 帧：文本相同，
                // 只把图片引用原位刷新，不能追加成两条用户消息。
                last.images = images;
                if let Some(at) = created_at {
                    last.created_at = at;
                }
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
                    ttft_ms: None,
                    images,
                    completed_at: None,
                    streaming: false,
                    interrupted: false,
                    usage: None,
                    output_usage: None,
                    thinking_duration_ms: None,
                    command: None,
                    custom_type: None,
                    started_at: None,
                    ended_at: None,
                    last_activity_at: None,
                    truncation: None,
                    browser_details: None,
                    file_output: None,
                    background_job: false,
                    background_job_restored: false,
                    todo_phases: None,
                    system_kind: None,
                });
            }
            self.awaiting_response = false;
            return true;
        }
        if role == "system" {
            let text = content_text(message.get("content"));
            let custom_type = string_field(message, &["customType", "custom_type"]).map(str::to_owned);
            if let Some(index) = target {
                self.messages[index].text = text;
                if custom_type.is_some() {
                    self.messages[index].custom_type = custom_type;
                }
            } else if !text.is_empty() {
                let index = self.push_message(
                    "system",
                    text,
                    id.clone(),
                    created_at.unwrap_or_default(),
                );
                self.messages[index].custom_type = custom_type;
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
        let Some(index) = target else {
            return false;
        };
        let has_content = message.get("content").is_some();
        if kind == "message_start" && role == "assistant" {
            self.live_output_tokens = None;
        }
        if let Some(partial) = frame
            .pointer("/assistantMessageEvent/partial")
            .or_else(|| frame.pointer("/partial"))
        {
            if let Some(output) = usage_output_tokens(partial) {
                self.live_output_tokens = Some(output.max(0));
            }
        }
        if has_content {
            // full 协议：content 是累积全文，必须覆盖，不能再次追加。
            let content = message.get("content").unwrap_or(&Value::Null);
            self.messages[index].text = content_text(message.get("content"));
            self.messages[index].thinking = thinking_text(content);
            self.messages[index].thinking_duration_ms = thinking_duration_ms(content);
            self.messages[index].images = content_images(content);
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
                    self.upsert_tool(&frame);
                }
                // toolcall_delta 是模型生成参数时的增量，不是工具输出；等执行帧或 message_end 补全。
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
        if let Some(output) = usage_output_tokens(message).or_else(|| usage_output_tokens(frame)) {
            self.messages[index].output_usage = Some(output);
        }
        if let Some(ttft) = ttft_ms(message) {
            self.messages[index].ttft_ms = Some(ttft);
        }
        let ended = kind == "message_end";
        self.messages[index].streaming = !ended;
        if ended {
            // 完成时刻取 omp 在 message_end 打的完成时间戳；缺失才退回本机到达时刻。
            // 用 timestamp（请求开始时刻）会让 duration_ms 恒为 0。
            self.messages[index].completed_at = completed_timestamp(message)
                .or_else(|| completed_timestamp(frame))
                .or_else(|| Some(now_ms()));
            if role == "assistant" {
                if self.messages[index].duration_ms.is_none() {
                    if let Some(duration) = message.get("duration").and_then(Value::as_f64) {
                        if duration > 0.0 {
                            self.messages[index].duration_ms = Some(duration.round() as i64);
                        }
                    }
                }
                if self.messages[index].duration_ms.is_none() {
                    let created = self.messages[index].created_at;
                    let completed = self.messages[index].completed_at.unwrap_or(created);
                    if created > 0 && completed >= created {
                        self.messages[index].duration_ms = Some(completed - created);
                    }
                }
                self.live_output_tokens = None;
            }
            let aborted = matches!(
                self.messages[index].stop_reason.as_deref(),
                Some("aborted" | "interrupted" | "cancelled" | "error" | "failed")
            ) || message.get("interrupted").and_then(Value::as_bool) == Some(true);
            if aborted {
                self.messages[index].interrupted = true;
            }
            if role == "assistant" {
                if self.messages[index]
                    .stop_reason
                    .as_deref()
                    .is_some_and(is_failure_stop_reason)
                {
                    let detail = ["errorMessage", "error"].iter().find_map(|key| {
                        message
                            .get(*key)
                            .or_else(|| frame.get(*key))
                            .and_then(|value| match value {
                                Value::String(text) => Some(text.trim().to_owned()),
                                Value::Object(_) => error_text(value),
                                _ => None,
                            })
                            .filter(|text| !text.is_empty())
                    });
                    let reason = self.messages[index].stop_reason.clone().unwrap_or_default();
                    self.last_error =
                        Some(detail.unwrap_or_else(|| format!("模型请求失败（{reason}）")));
                    self.last_error_status =
                        error_status(message).or_else(|| error_status(frame));
                    self.last_failure_at = Some(timestamp(message).unwrap_or_else(now_ms));
                }
                self.restore_tool_calls(message, created_at.unwrap_or_default());
                if self.messages[index].interrupted {
                    self.close_running_tools();
                }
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
        // end 帧里抓出的权威 todo 快照：等 tool 借用结束后再同步会话级状态。
        let mut pending_todo_snapshot: Option<Value> = None;
        if kind == "tool_execution_start" {
            self.upsert_tool(frame);
            self.awaiting_response = false;
            // 工具卡片已经可见 = 有产出了，撤掉顾问等待占位。
            self.advisor_catchup = false;
            return true;
        }
        let call_id = string_field(frame, &["toolCallId", "tool_call_id", "id"]);
        let name = string_field(frame, &["toolName", "tool_name", "name"]);
        let index = match self.find_tool(call_id.as_deref(), name.as_deref()) {
            Some(index) => index,
            None => {
                self.upsert_tool(frame);
                self.messages.len().saturating_sub(1)
            }
        };
        let now = now_ms();
        let tool = &mut self.messages[index];
        tool.last_activity_at = Some(now);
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
            clamp_tool_text_into(tool);
            // 后台任务结束走同一 toolCallId 的 update 帧（partialResult.details.async 终态）→ 撤标记；
            // 终态不在这里改：结束帧之后迟到的 update 不能把工具翻回 running。
            // 耗时补到真实交付时刻：结束帧里的 duration 只到转后台那一刻。
            let partial = frame.get("partialResult");
            let was_background = tool.background_job;
            apply_background_job_state(tool, partial.and_then(|partial| partial.get("details")));
            if was_background && !tool.background_job {
                let end = timestamp(frame).unwrap_or(now);
                // started_at 是客户端时钟（now_ms），帧 timestamp 来自子进程；时钟偏差时退回帧时间锚点。
                let start = tool
                    .started_at
                    .filter(|start| *start > 0 && *start <= end)
                    .unwrap_or(tool.created_at);
                if start > 0 && end >= start {
                    tool.completed_at = Some(end);
                    tool.duration_ms = Some(end - start);
                }
            }
        } else {
            let payload = ["output", "result"]
                .iter()
                .find_map(|key| frame.get(*key))
                .cloned();
            if let Some(value) = payload.as_ref() {
                let content = value
                    .get("content")
                    .cloned()
                    .unwrap_or_else(|| value.clone());
                let output = content_text(Some(&content));
                if !output.is_empty() {
                    tool.text = output;
                } else if !content_images(&content).is_empty() {
                    // 终态是纯图片时清掉流式期间累积的半截文本。
                    tool.text.clear();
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
            // 裁剪说明 / 后台任务态 / 浏览器信息都在 result.details（老帧放帧顶层）。
            let details = frame
                .pointer("/result/details")
                .or_else(|| payload.as_ref().and_then(|value| value.get("details")))
                .or_else(|| frame.get("details"));
            tool.truncation = parse_tool_truncation(details.unwrap_or(&Value::Null));
            clamp_tool_text_into(tool);
            let sources = [payload.as_ref().unwrap_or(&Value::Null), frame];
            tool.browser_details = parse_browser_details(tool.tool_name.as_deref(), details, &sources);
            tool.file_output = frame.get("fileOutput").and_then(parse_file_output);
            apply_background_job_state(tool, details);
            tool.todo_phases = todo_phases_of(details);
            let todo_tool_frame = is_todo_tool(tool.tool_name.as_deref());
            if todo_tool_frame {
                pending_todo_snapshot = tool.todo_phases.clone();
            }
            tool.completed_at = timestamp(frame).or_else(|| Some(now));
            tool.streaming = false;
            tool.ended_at = Some(now);
            tool.last_activity_at = Some(now);
            // 耗时口径：帧 timestamp 差 > 引擎 durationMs > 客户端时钟 ended_at − started_at > completed_at − created_at。
            tool.duration_ms = timestamp(frame)
                .filter(|_| tool.created_at > 0)
                .map(|end| end - tool.created_at)
                .filter(|diff| *diff >= 0)
                .or_else(|| {
                    frame
                        .get("durationMs")
                        .or_else(|| frame.get("duration_ms"))
                        .or_else(|| frame.get("duration"))
                        .and_then(Value::as_i64)
                })
                .or_else(|| {
                    tool.ended_at
                        .zip(tool.started_at)
                        .map(|(end, start)| end - start)
                })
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
            // 终态优先级：success 布尔 > isError 布尔 > status 文本（error / success）> unknown。
            let status = tool_terminal_status(
                frame.get("success").and_then(Value::as_bool),
                frame
                    .get("isError")
                    .or_else(|| frame.get("is_error"))
                    .and_then(Value::as_bool),
                string_field(frame, &["status"]),
            );
            tool.is_error = status == "error";
            tool.tool_status = Some(status.into());
            record_file_change(
                &mut self.file_changes,
                &mut self.file_changes_revision,
                tool,
            );
            let frame_tool_name = string_field(frame, &["toolName", "tool_name", "name"]);
            drop(tool);
            // 原生 todo 工具结果即权威阶段快照：同步会话级状态，无需等 get_state 回包。
            if todo_tool_frame {
                if let Some(phases) = pending_todo_snapshot {
                    self.apply_todo_snapshot(&phases);
                }
                self.clear_todo_stale();
            } else if is_mutating_tool(frame_tool_name) && status != "error" {
                self.note_todo_mutation();
            }
        }
        true
    }

    /// 工具起始帧（执行 start / 模型 toolcall 事件 / 历史 toolCall 块）落卡：新卡插入、旧卡回到 running。
    fn upsert_tool(&mut self, frame: &Value) {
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
        let now = now_ms();
        if tool.created_at <= 0 {
            tool.created_at = timestamp(frame).unwrap_or(now);
        }
        // 起始时刻只记第一次（重复 start 不覆盖，保证已运行时长单调）。
        tool.started_at.get_or_insert(now);
        tool.last_activity_at = Some(now);
        if is_new {
            tool.text.clear();
            tool.tool_result.clear();
            tool.images.clear();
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
    }

    fn attach_tool_result(&mut self, message: &Value, created_at: i64) {
        let call_id = string_field(message, &["toolCallId", "tool_call_id", "id"]);
        let name = string_field(message, &["toolName", "tool_name", "name"]);
        let Some(index) = self.find_tool(call_id.as_deref(), name.as_deref()) else {
            return;
        };
        let details = message.get("details");
        let tool = &mut self.messages[index];
        if let Some(content) = message.get("content").or_else(|| message.get("output")) {
            let output = content_text(Some(content));
            if !output.is_empty() {
                tool.text = output;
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
        if created_at > 0 && tool.created_at <= 0 {
            tool.created_at = created_at;
        }
        // 结束时刻：实时取 toolResult 消息 timestamp（缺省取到达时刻）；历史条目随后由 restore_one 改写。
        tool.ended_at = Some(created_at).filter(|_| created_at > 0).or_else(|| Some(now_ms()));
        tool.last_activity_at = Some(now_ms());
        tool.truncation = parse_tool_truncation(details.unwrap_or(&Value::Null));
        clamp_tool_text_into(tool);
        tool.browser_details = parse_browser_details(tool.tool_name.as_deref(), details, &[message]);
        tool.file_output = message.get("fileOutput").and_then(parse_file_output);
        // toolResult 消息帧也带 details：工具执行可能没等到 tool_execution_end 就先来了结果。
        apply_background_job_state(tool, details);
        tool.todo_phases = todo_phases_of(details);
        if tool.duration_ms.is_none() {
            if let (Some(end), start) = (tool.completed_at, tool.created_at) {
                if start > 0 && end >= start {
                    tool.duration_ms = Some(end - start);
                }
            }
        }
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
        record_file_change(
            &mut self.file_changes,
            &mut self.file_changes_revision,
            tool,
        );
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
            // 只复用仍在流式输出中的 assistant；已结束的轮次不能被新回答覆盖。
            return self.messages.iter().rposition(|message| {
                message.role == "assistant" && message.tool_name.is_none() && message.streaming
            });
        }
        None
    }

    fn find_tool(&self, call_id: Option<&str>, name: Option<&str>) -> Option<usize> {
        if let Some(call_id) = call_id {
            // toolCallId 存在时只允许严格匹配，避免重名工具串线。
            return self
                .messages
                .iter()
                .rposition(|message| message.id == call_id);
        }
        self.messages.iter().rposition(|message| {
            message.tool_name.is_some()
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
            ttft_ms: None,
            images: Vec::new(),
            completed_at: None,
            streaming: false,
            interrupted: false,
            usage: None,
            output_usage: None,
            thinking_duration_ms: None,
            command: None,
            custom_type: None,
            started_at: None,
            ended_at: None,
            last_activity_at: None,
            truncation: None,
            browser_details: None,
            file_output: None,
            background_job: false,
            background_job_restored: false,
            todo_phases: None,
            system_kind: None,
        });
        index
    }

    /// `/skill:<名> <参数>` 在 omp 里是 custom 消息，正文是整份 SKILL.md；
    /// 用户提问在 `details.prompt/args`，这里还原成普通用户消息。
    fn push_skill_prompt_user(
        &mut self,
        text: String,
        id: Option<String>,
        created_at: i64,
    ) -> usize {
        if let Some(id) = id.as_deref() {
            if let Some(index) = self.messages.iter().rposition(|message| message.id == id) {
                self.messages[index].text = text;
                return index;
            }
        } else if self
            .messages
            .last()
            .is_some_and(|last| last.role == "user" && last.text == text)
        {
            return self.messages.len() - 1;
        }
        let index = self.push_message("user", text, id, created_at);
        self.awaiting_response = false;
        index
    }
}

fn string_field<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| value.get(*key)?.as_str())
}

/// omp 把用户 `/skill:<名> <参数>` 记成 `customType:"skill-prompt"` 的 custom 消息：
/// 正文是整份 SKILL.md + `User: <参数>`，真正的提问在 `details.prompt/args`。
/// 与 Tauri `skillPromptText` 同规则：prompt → `/skill:名 参数` → `/skill:名`；
/// 自动加载的技能（display:false 且无 attribution）返回 None。
pub fn skill_prompt_text(raw: &Value) -> Option<String> {
    if string_field(raw, &["customType", "custom_type"]) != Some("skill-prompt") {
        return None;
    }
    let details = raw.get("details")?;
    let name = details
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if name.is_empty() {
        return None;
    }
    let args = details
        .get("args")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let prompt = details
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let text = if !prompt.is_empty() {
        prompt.to_owned()
    } else if !args.is_empty() {
        format!("/skill:{name} {args}")
    } else {
        format!("/skill:{name}")
    };
    if raw.get("attribution").and_then(Value::as_str) == Some("user") {
        return Some(text);
    }
    let display = raw.get("display").and_then(Value::as_bool);
    if raw.get("attribution").and_then(Value::as_str).is_none()
        && display != Some(false)
        && (!args.is_empty() || !prompt.is_empty())
    {
        return Some(text);
    }
    None
}

/// 把工具文本收进 [`TOOL_RESULT_LIMIT`]：未超限返回 `None`；超限返回
/// 「头 192K + 标记 + 尾 32K」与被裁掉的中间字节数。按字符边界切，避免切坏 UTF-8。
pub fn clamp_tool_text(text: &str) -> Option<(String, u64)> {
    // 字节数不超限则字符数必然不超限，免去逐字符计数。
    if text.len() <= TOOL_RESULT_LIMIT {
        return None;
    }
    let count = text.chars().count();
    if count <= TOOL_RESULT_LIMIT {
        return None;
    }
    let head: String = text.chars().take(TOOL_TEXT_HEAD_CHARS).collect();
    let tail: String = text.chars().skip(count - TOOL_TEXT_TAIL_CHARS).collect();
    let elided_bytes = (text.len() - head.len() - tail.len()) as u64;
    Some((
        format!("{head}\n… [已截断：原文 {count} 字符，仅保留首尾] …\n{tail}"),
        elided_bytes,
    ))
}

/// 客户端按字符裁剪的说明（引擎自己的裁剪说明优先于它）。
fn chars_truncation(elided_bytes: u64) -> ToolTruncation {
    ToolTruncation {
        direction: Some("middle".into()),
        truncated_by: Some("chars".into()),
        elided_bytes: Some(elided_bytes),
        ..Default::default()
    }
}

/// 把工具文本收进上限，同步 `tool_result` 与裁剪说明（引擎裁剪说明优先）。
fn clamp_tool_text_into(tool: &mut TranscriptMessage) {
    if let Some((clamped, elided_bytes)) = clamp_tool_text(&tool.text) {
        tool.text = clamped;
        let engine_truncation = tool
            .truncation
            .as_ref()
            .is_some_and(|truncation| truncation.truncated_by.as_deref() != Some("chars"));
        if !engine_truncation {
            tool.truncation = Some(chars_truncation(elided_bytes));
        }
    }
    tool.tool_result = tool.text.clone();
}

/// 工具终态：success 布尔 > isError 布尔 > status 文本（error / success）> unknown。
fn tool_terminal_status(
    success: Option<bool>,
    is_error: Option<bool>,
    status: Option<&str>,
) -> &'static str {
    if let Some(ok) = success {
        return if ok { "success" } else { "error" };
    }
    if let Some(err) = is_error {
        return if err { "error" } else { "success" };
    }
    match status {
        Some("error") => "error",
        Some("success") => "success",
        _ => "unknown",
    }
}

/// 按工具结果 details 置位 / 清除后台任务标记：`details.async.state` 为 running 置位，
/// completed / failed / cancelled 清除，其余不动（实时帧与历史恢复同一判据）。
fn apply_background_job_state(tool: &mut TranscriptMessage, details: Option<&Value>) {
    let Some(state) = details
        .and_then(|details| details.pointer("/async/state"))
        .and_then(Value::as_str)
    else {
        return;
    };
    match state {
        "running" => {
            tool.background_job = true;
            tool.background_job_restored = false;
        }
        "completed" | "failed" | "cancelled" => {
            tool.background_job = false;
            tool.background_job_restored = false;
        }
        _ => {}
    }
}

/// 待办快照可能过期前允许的连续变更工具次数（对齐 omp nudge 阈值 12）。
const TODO_STALE_MUTATION_THRESHOLD: u32 = 12;

/// 一条待办任务（`todoPhases` 快照条目；`blocked` 状态已废弃，读入时归一为 `pending`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoTask {
    pub content: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub blocker: Option<String>,
}

/// 一个待办阶段分组（`get_state.todoPhases` 条目）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoPhase {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tasks: Vec<TodoTask>,
}

/// todo 类工具的精确名单（对齐 Tauri isTodoFrame）。
pub fn is_todo_tool(name: Option<&str>) -> bool {
    matches!(
        name,
        Some("todo" | "todos" | "todowrite" | "todo_write" | "tasks")
    )
}

/// omp 口径的会变更工作区的工具（todo-tracker MUTATING_TOOLS）：用于待办过期计数。
pub fn is_mutating_tool(name: Option<&str>) -> bool {
    matches!(name, Some("bash" | "eval" | "edit" | "write" | "ast_edit"))
}

/// `todoPhases` 数组 → 结构化快照：非法条目跳过，`blocked` 归一为 `pending`（对齐 omp withoutBlocked）。
fn parse_todo_phase_snapshot(phases: &[Value]) -> Vec<TodoPhase> {
    phases
        .iter()
        .filter_map(|phase| {
            let name = phase
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let tasks = phase
                .get("tasks")
                .and_then(Value::as_array)
                .map(|tasks| {
                    tasks
                        .iter()
                        .filter_map(|task| {
                            let content = task.get("content").and_then(Value::as_str)?;
                            let status = task
                                .get("status")
                                .and_then(Value::as_str)
                                .unwrap_or("pending");
                            Some(TodoTask {
                                content: content.to_owned(),
                                status: if status == "blocked" {
                                    "pending".into()
                                } else {
                                    status.to_owned()
                                },
                                blocker: task
                                    .get("blocker")
                                    .and_then(Value::as_str)
                                    .filter(|text| !text.is_empty())
                                    .map(str::to_owned),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(TodoPhase { name, tasks })
        })
        .collect()
}

/// `details.phases`（todo 工具的阶段快照）原样取出；不是数组就当没有。
fn todo_phases_of(details: Option<&Value>) -> Option<Value> {
    details
        .and_then(|details| details.get("phases"))
        .filter(|phases| phases.is_array())
        .cloned()
}

/// `tool_execution_end.result.details` → 裁剪说明（对齐 Tauri `parseToolTruncation`）。
///
/// 判据是「键在」而非 `truncated: true`：omp 的摘要对象本身不带 truncated 字段。
/// `meta.truncation`（中间省略 / 单侧截断）与 `meta.limits.columnTruncated`（按列裁）可同时存在，都保留。
pub fn parse_tool_truncation(details: &Value) -> Option<ToolTruncation> {
    let meta = details.get("meta")?;
    let mut truncation = ToolTruncation::default();
    let mut found = false;
    if let Some(source) = meta.get("truncation").filter(|value| value.is_object()) {
        found = true;
        truncation.direction = json_str(source, &["direction"]);
        truncation.truncated_by = json_str(source, &["truncatedBy"]);
        truncation.total_lines = json_num(source, &["totalLines"]);
        truncation.output_lines = json_num(source, &["outputLines"]);
        truncation.elided_lines = json_num(source, &["elidedLines"]);
        truncation.elided_bytes = json_num(source, &["elidedBytes"]);
    }
    if let Some(column) = meta
        .pointer("/limits/columnTruncated")
        .filter(|value| value.is_object())
    {
        found = true;
        truncation.column_max = json_num(column, &["maxColumn"]);
        // 行数不在 columnTruncated 里：omp 把它放在 details 顶层，两处都试。
        truncation.column_truncated_lines =
            json_num(details, &["columnTruncatedLines"])
                .or_else(|| json_num(column, &["columnTruncatedLines"]));
        if let Some(range) = column.get("lines").filter(|value| value.is_object()) {
            truncation.column_truncated_range = Some(ColumnRange {
                first: json_num(range, &["first"]),
                last: json_num(range, &["last"]),
            });
        }
    }
    if let Some(minimized) = meta.get("minimized").filter(|value| value.is_object()) {
        found = true;
        truncation.minimized = Some(ToolMinimized {
            filter: json_str(minimized, &["filter"]),
            input_bytes: json_num(minimized, &["inputBytes"]),
            output_bytes: json_num(minimized, &["outputBytes"]),
        });
    }
    found.then_some(truncation)
}

/// 帧 / 历史消息上的 `fileOutput`：`{path, lines, bytes}` 为落盘成功，`{failed}` 为失败。
fn parse_file_output(value: &Value) -> Option<ToolFileOutput> {
    if let Some(reason) = value.get("failed") {
        let reason = text_value(Some(reason)).unwrap_or_else(|| "保存失败".into());
        return Some(ToolFileOutput::Failed { reason });
    }
    let path = value
        .get("path")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())?
        .to_owned();
    Some(ToolFileOutput::Saved {
        path,
        lines: value.get("lines").and_then(Value::as_u64),
        bytes: value.get("bytes").and_then(Value::as_u64),
    })
}

/// 工具结果里的浏览器信息：优先原样保留 `browserDetails` 对象（result / 帧顶层 / details），
/// 否则只对 browser / eval 工具从 details 取 url / screenshots（其他工具的 url 不画成预览入口）。
fn parse_browser_details(
    tool_name: Option<&str>,
    details: Option<&Value>,
    sources: &[&Value],
) -> Option<Value> {
    let raw = sources
        .iter()
        .copied()
        .chain(details)
        .find_map(|value| {
            value
                .get("browserDetails")
                .or_else(|| value.get("browser_details"))
        })
        .filter(|value| value.is_object())
        .cloned();
    if raw.is_some() {
        return raw;
    }
    let name = tool_name?.to_ascii_lowercase();
    if name != "browser" && name != "eval" {
        return None;
    }
    let details = details?;
    let mut view = serde_json::Map::new();
    if let Some(url) = details
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
    {
        view.insert("url".into(), Value::String(url.to_owned()));
    }
    if let Some(screenshots) = details
        .get("screenshots")
        .filter(|value| value.is_array())
    {
        view.insert("screenshots".into(), screenshots.clone());
    }
    (!view.is_empty()).then_some(Value::Object(view))
}

/// 按键序取第一个非负整数。
fn json_num(value: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| value.get(*key))
        .and_then(Value::as_u64)
}

/// 按键序取第一个非空字符串。
fn json_str(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| value.get(*key))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// 帧内字符串数组 → Vec<String>（忽略空串与非字符串项）。
fn strings_of(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str())
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// 记录文件修改工具的终态快照；同一调用 id 覆盖，账本按上限裁剪。
fn record_file_change(
    ledger: &mut Vec<FileChangeTool>,
    revision: &mut u64,
    tool: &TranscriptMessage,
) {
    let Some(name) = tool.tool_name.as_deref() else {
        return;
    };
    if !is_file_change_tool(name) {
        return;
    }
    let status = tool.tool_status.as_deref().unwrap_or_default();
    if status.is_empty() || status == "running" {
        return;
    }
    upsert_file_change(
        ledger,
        revision,
        FileChangeTool {
            id: tool.id.clone(),
            name: name.to_owned(),
            args: tool.tool_args.clone(),
            status: status.to_owned(),
            started_at: tool.created_at,
            ended_at: tool.completed_at,
        },
    );
}

fn upsert_file_change(ledger: &mut Vec<FileChangeTool>, revision: &mut u64, snapshot: FileChangeTool) {
    if let Some(existing) = ledger.iter_mut().find(|item| item.id == snapshot.id) {
        if *existing != snapshot {
            *existing = snapshot;
            *revision = revision.wrapping_add(1);
        }
        return;
    }
    ledger.push(snapshot);
    if ledger.len() > MAX_FILE_CHANGE_RECORDS {
        ledger.remove(0);
    }
    *revision = revision.wrapping_add(1);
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

fn history_message_bytes(message: &TranscriptMessage) -> usize {
    message.text.len()
        + message.thinking.len()
        + message.tool_result.len()
        + message.tool_name.as_deref().map(str::len).unwrap_or(0)
        + message.tool_args.as_ref().map(|args| args.to_string().len()).unwrap_or(0)
        + message.images.iter().map(String::len).sum::<usize>()
        + message.browser_details.as_ref().map(|value| value.to_string().len()).unwrap_or(0)
        + message.todo_phases.as_ref().map(|value| value.to_string().len()).unwrap_or(0)
}

fn thinking_duration_ms(content: &Value) -> Option<i64> {
    let parts = content.as_array()?;
    let mut total: Option<i64> = None;
    for part in parts {
        if part.get("type").and_then(Value::as_str) != Some("thinking") {
            continue;
        }
        let Some(duration) = part
            .get("duration")
            .or_else(|| part.get("durationMs"))
            .and_then(Value::as_i64)
            .filter(|value| *value >= 0)
        else {
            continue;
        };
        total = Some(total.unwrap_or(0).saturating_add(duration));
    }
    total
}

fn slash_line_of(prompt: &str) -> Option<String> {
    let line = prompt.trim().lines().next().unwrap_or_default();
    line.starts_with('/').then(|| line.to_owned())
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

/// 消息完成时刻：`completedAt` / `completed_at`（ISO 字符串或毫秒数）。
fn completed_timestamp(value: &Value) -> Option<i64> {
    let value = value
        .get("completedAt")
        .or_else(|| value.get("completed_at"))?;
    if let Some(number) = value.as_i64() {
        return Some(number);
    }
    if let Some(text) = value.as_str() {
        if let Ok(number) = text.parse::<i64>() {
            return Some(number);
        }
        return iso_timestamp_ms(text);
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

/// 同一次发送的用户消息可能从 base64 图片帧刷新成 blob:sha256 引用帧（只允许这一个方向：
/// 反向会把下一条同文本带图新消息误判成上一条的刷新，导致新消息被吞掉）。
fn same_image_rewrite(before: &[String], after: &[String]) -> bool {
    !before.is_empty()
        && before.len() == after.len()
        && before.iter().zip(after).all(|(old, new)| {
            old == new || (old.starts_with("data:") && new.starts_with("blob:"))
        })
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
                                .or_else(|| source.get("mimeType"))
                                .and_then(Value::as_str)
                                .unwrap_or("image/png");
                            images.push(format!("data:{media};base64,{data}"));
                        }
                    } else if let Some(url) = object
                        .get("url")
                        .or_else(|| object.get("data"))
                        .or_else(|| object.get("src"))
                        .and_then(Value::as_str)
                    {
                        if url.starts_with("data:") || url.starts_with("http") || url.starts_with("blob:") {
                            images.push(url.to_owned());
                        } else {
                            // omp 会话文件里图片是 `{type:"image", mimeType, data}`：
                            // data 可能是纯 base64，mimeType 缺省按 image/png。
                            let mime = object
                                .get("mimeType")
                                .or_else(|| object.get("media_type"))
                                .or_else(|| object.get("mediaType"))
                                .or_else(|| object.get("mime"))
                                .and_then(Value::as_str)
                                .unwrap_or("image/png");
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

fn parse_usage_limit(value: &Value) -> Option<UsageLimit> {
    let stage = value.get("stage").and_then(Value::as_str)?;
    let resets_at_sec = value
        .get("resetsAtSec")
        .or_else(|| value.get("resets_at_sec"))
        .and_then(Value::as_u64);
    let extra_usage = value
        .get("extraUsage")
        .or_else(|| value.get("extra_usage"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let allowance_left_percent = value
        .get("allowanceLeftPercent")
        .or_else(|| value.get("allowance_left_percent"))
        .and_then(Value::as_f64);
    match stage {
        "wrap_up" => Some(UsageLimit {
            stage: stage.into(),
            resets_at_sec,
            extra_usage,
            allowance_left_percent,
        }),
        // 低优先级必须带有效的重置时间，否则视为无法识别。
        "low_priority" if resets_at_sec.is_some_and(|sec| sec > 0) => Some(UsageLimit {
            stage: stage.into(),
            resets_at_sec,
            extra_usage,
            allowance_left_percent,
        }),
        _ => None,
    }
}

fn usage_object(value: &Value) -> &Value {
    value
        .get("usage")
        .or_else(|| value.pointer("/message/usage"))
        .or_else(|| value.pointer("/stats/usage"))
        .unwrap_or(value)
}

fn usage_tokens(value: &Value) -> Option<i64> {
    let usage = usage_object(value);
    let number = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| usage.get(*key).and_then(Value::as_i64))
    };
    let input = number(&["input", "inputTokens", "input_tokens", "promptTokens", "prompt_tokens"])
        .unwrap_or(0)
        .max(0);
    let output = number(&[
        "output",
        "outputTokens",
        "output_tokens",
        "completionTokens",
        "completion_tokens",
    ])
    .unwrap_or(0)
    .max(0);
    let cache_read = number(&["cacheRead", "cache_read", "cacheReadTokens", "cache_read_tokens"])
        .unwrap_or(0)
        .max(0);
    let cache_write = number(&["cacheWrite", "cache_write", "cacheWriteTokens", "cache_write_tokens"])
        .unwrap_or(0)
        .max(0);
    let summed = input
        .saturating_add(output)
        .saturating_add(cache_read)
        .saturating_add(cache_write);
    let reported = number(&["totalTokens", "total_tokens", "total"]);
    match reported {
        Some(total) if total > 0 || summed > 0 => Some(total.max(summed)),
        _ if summed > 0 => Some(summed),
        _ => number(&["tokens"]),
    }
}

/// 首个输出 token 等待（TTFT 毫秒）；缺失返回 None。
fn ttft_ms(value: &Value) -> Option<i64> {
    value
        .get("ttft")
        .or_else(|| value.get("ttftMs"))
        .or_else(|| value.get("ttft_ms"))
        .and_then(Value::as_f64)
        .map(|ms| ms.round() as i64)
        .filter(|ms| *ms >= 0)
}

/// 输出侧 token（与引擎 `tokensPerSecond` 同口径）；缺失时返回 None，不拿总用量冒充。
fn usage_output_tokens(value: &Value) -> Option<i64> {
    let usage = usage_object(value);
    [
        "output",
        "outputTokens",
        "output_tokens",
        "completionTokens",
        "completion_tokens",
    ]
    .iter()
    .find_map(|key| usage.get(*key).and_then(Value::as_i64))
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

/// 助手消息以错误收尾的 stopReason（error / failed 等；aborted / interrupted / cancelled 不算）。
pub fn is_failure_stop_reason(reason: &str) -> bool {
    let lower = reason.trim().to_ascii_lowercase();
    lower.contains("error") || lower.contains("fail")
}

fn error_text(frame: &Value) -> Option<String> {
    ["finalError", "error", "message", "detail"].into_iter().find_map(|key| {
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
    fn available_commands_update_replaces_session_commands() {
        let mut transcript = Transcript::default();
        assert!(transcript.apply_frame(&json!({
            "type":"available_commands_update",
            "commands":[
                {"name":"/model","aliases":["mdl"],"description":"切换模型","input":{"hint":"<name>"},"source":"builtin"},
                {"command":"deploy","description":"deploy app","subcommands":["prod","staging"],"source":"skill"},
                {"name":""}
            ]
        })));
        assert_eq!(transcript.available_commands.len(), 2);
        let model = &transcript.available_commands[0];
        assert_eq!(model.name, "model");
        assert_eq!(model.aliases, vec!["mdl"]);
        assert_eq!(model.hint, "<name>");
        assert_eq!(model.source, "builtin");
        let deploy = &transcript.available_commands[1];
        assert_eq!(deploy.name, "deploy");
        assert_eq!(deploy.subcommands, vec!["prod", "staging"]);
        assert!(transcript.apply_frame(&json!({
            "type":"available_commands_update",
            "commands":[]
        })));
        assert!(transcript.available_commands.is_empty());
    }

    #[test]
    fn history_window_trims_complete_old_turns_and_releases_capacity() {
        let mut transcript = Transcript::default();
        let mut raw = Vec::new();
        for turn in 0..201 {
            raw.push(json!({
                "role": "user", "id": format!("u{turn}"), "content": format!("问题 {turn}"),
                "timestamp": turn * 1000
            }));
            raw.push(json!({
                "role": "assistant", "id": format!("a{turn}"), "content": format!("回答 {turn}"),
                "timestamp": turn * 1000 + 100,
                "usage": {"total": 10}, "duration": 50
            }));
        }
        transcript.restore_messages(&raw);
        transcript.messages.reserve(1000);
        let removed = transcript.trim_history_window();
        assert_eq!(removed, 2);
        assert_eq!(transcript.messages.len(), HISTORY_RETAIN_MESSAGES);
        assert_eq!(transcript.messages.first().unwrap().id, "u1");
        assert_eq!(transcript.messages.first().unwrap().role, "user");
        assert_eq!(transcript.messages.last().unwrap().id, "a200");
        assert!(transcript.history_window_trimmed);
        assert_eq!(transcript.messages.capacity(), HISTORY_RETAIN_MESSAGES);
        assert_eq!(transcript.archived_stats.tokens, 10);
        assert!(transcript.archived_stats.duration_ms > 0);
    }

    #[test]
    fn history_window_odd_count_keeps_history_instead_of_collapsing_to_last_message() {
        let mut transcript = Transcript::default();
        let mut raw = Vec::new();
        for turn in 0..200 {
            raw.push(json!({"role": "user", "id": format!("u{turn}"), "content": "问"}));
            raw.push(json!({"role": "assistant", "id": format!("a{turn}"), "content": "答"}));
        }
        // 窗口 400 条后再落定一条新用户消息：401 条（奇数），target=1 处没有 user 边界；
        // 不能退回到 last_user 把 400 条历史整段裁掉。
        raw.push(json!({"role": "user", "id": "u200", "content": "新问题"}));
        transcript.restore_messages(&raw);
        assert_eq!(transcript.messages.len(), 401);
        let removed = transcript.trim_history_window();
        assert_eq!(removed, 0, "没有合适的 user 边界时不应硬裁");
        assert_eq!(transcript.messages.len(), 401);
        assert_eq!(transcript.messages.first().unwrap().id, "u0");
        assert!(!transcript.history_window_trimmed);

        // 下一条助手消息到齐（402 条）后按整轮裁到 400 条。
        transcript.messages.push(TranscriptMessage {
            id: "a200".into(),
            role: "assistant".into(),
            text: "回答".into(),
            ..Default::default()
        });
        assert_eq!(transcript.trim_history_window(), 2);
        assert_eq!(transcript.messages.len(), HISTORY_RETAIN_MESSAGES);
        assert_eq!(transcript.messages.first().unwrap().id, "u1");
    }

    #[test]
    fn history_window_text_budget_trims_to_watermark_without_splitting_turns() {
        let mut transcript = Transcript::default();
        let mut raw = Vec::new();
        for turn in 0..4 {
            raw.push(json!({
                "role": "user", "id": format!("u{turn}"), "content": "问",
                "timestamp": turn * 1000
            }));
            raw.push(json!({
                "role": "assistant", "id": format!("a{turn}"),
                "content": "x".repeat(TRANSCRIPT_TEXT_BUDGET_BYTES / 3),
                "timestamp": turn * 1000 + 100
            }));
        }
        transcript.restore_messages(&raw);
        let removed = transcript.trim_history_window();
        assert_eq!(removed, 4);
        assert_eq!(transcript.messages.len(), 4);
        assert_eq!(transcript.messages.first().unwrap().id, "u2");
        assert_eq!(transcript.messages[0].role, "user");
    }

    #[test]
    fn history_window_keeps_single_oversized_or_running_turn() {
        let mut transcript = Transcript::default();
        let raw = vec![
            json!({"role": "user", "id": "u1", "content": "问题"}),
            json!({"role": "assistant", "id": "a1", "content": "x".repeat(TRANSCRIPT_TEXT_BUDGET_BYTES + 1)}),
        ];
        transcript.restore_messages(&raw);
        assert_eq!(transcript.trim_history_window(), 0);
        assert_eq!(transcript.messages.len(), 2);
        assert!(!transcript.history_window_trimmed);

        transcript.restore_messages(&raw);
        transcript.busy = true;
        transcript.messages[1].streaming = true;
        assert_eq!(transcript.trim_history_window(), 0);
        assert_eq!(transcript.messages.len(), 2);

        transcript.restore_messages(&raw);
        transcript.retain_history_all = true;
        assert_eq!(transcript.trim_history_window(), 0);
        assert_eq!(transcript.messages.len(), 2);
    }

    #[test]
    fn history_window_new_user_message_trims_only_after_idle() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[
            json!({"role":"user","id":"u1","content":"第一问"}),
            json!({"role":"assistant","id":"a1","content":"第一答"}),
        ]);
        transcript.busy = true;
        transcript.awaiting_response = true;
        transcript.apply_frame(&json!({
            "type":"message_end", "message":{"role":"user","id":"u2","content":"第二问"}
        }));
        assert_eq!(transcript.messages.len(), 3, "运行中不裁剪");
        transcript.apply_frame(&json!({"type": "agent_end"}));
        transcript.apply_frame(&json!({
            "type":"message_end", "message":{"role":"user","id":"u3","content":"第三问"}
        }));
        assert_eq!(transcript.messages.len(), 4);
    }

    #[test]
    fn new_assistant_turn_appends_after_finished_turn() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"role":"user","content":"第一问","timestamp":1000}
        }));
        transcript.apply_frame(&assistant("第一答"));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"role":"assistant","content":"第一答","timestamp":1100}
        }));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"role":"user","content":"第二问","timestamp":2000}
        }));
        transcript.apply_frame(&assistant("第二答"));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"role":"assistant","content":"第二答","timestamp":2100}
        }));
        let rows: Vec<_> = transcript
            .messages
            .iter()
            .map(|message| (message.role.as_str(), message.text.as_str()))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("user", "第一问"),
                ("assistant", "第一答"),
                ("user", "第二问"),
                ("assistant", "第二答"),
            ]
        );
    }

    #[test]
    fn history_skill_prompt_restores_as_user_question() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[json!({
            "type":"custom_message",
            "id":"c1",
            "customType":"skill-prompt",
            "display":true,
            "attribution":"user",
            "timestamp":"2026-12-30T01:14:34.000Z",
            "content":"[IMPORTANT: User invoked the \"review\" skill; follow its instructions. Full skill below.]\n# 整份技能正文\nUser: 帮我发布",
            "details":{"name":"review","prompt":"帮我发布","args":"帮我发布"}
        })]);
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(transcript.messages[0].role, "user");
        assert_eq!(transcript.messages[0].text, "帮我发布");
        assert_eq!(transcript.messages[0].id, "c1");
    }

    #[test]
    fn history_auto_loaded_skill_prompt_stays_hidden() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[json!({
            "type":"custom_message",
            "id":"c2",
            "customType":"skill-prompt",
            "display":false,
            "content":"[IMPORTANT: User invoked the \"auto\" skill; follow its instructions. Full skill below.]\n# 整份技能正文\nUser: ",
            "details":{"name":"auto"}
        })]);
        assert!(transcript.messages.is_empty());
    }

    #[test]
    fn history_display_false_custom_message_stays_hidden() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[json!({
            "type":"custom_message",
            "id":"hidden-memory",
            "customType":"mem0-recall",
            "display":false,
            "content":"internal memory injection"
        })]);
        assert!(transcript.messages.is_empty());
    }

    #[test]
    fn live_skill_prompt_becomes_user_message_only_on_end() {
        let mut transcript = Transcript::default();
        let message = json!({
            "id":"s1",
            "role":"custom",
            "customType":"skill-prompt",
            "display":true,
            "attribution":"user",
            "content":"[IMPORTANT: User invoked the \"review\" skill; follow its instructions. Full skill below.]\n# 整份技能正文\nUser: 检查",
            "details":{"name":"review","prompt":"/skill:review 检查","args":"检查"}
        });
        assert!(transcript.apply_frame(&json!({"type":"message_start","message":message})));
        assert!(transcript.messages.is_empty());
        assert!(transcript.apply_frame(&json!({"type":"message_update","message":message})));
        assert!(transcript.messages.is_empty());
        assert!(transcript.apply_frame(&json!({"type":"message_end","message":message})));
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(transcript.messages[0].role, "user");
        assert_eq!(transcript.messages[0].text, "/skill:review 检查");
    }

    #[test]
    fn custom_message_skill_prompt_frame_renders_as_user_question() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"custom_message",
            "id":"x1",
            "customType":"skill-prompt",
            "attribution":"user",
            "content":"[IMPORTANT: User invoked the \"deploy\" skill; follow its instructions. Full skill below.]\n# 整份技能正文\nUser: q",
            "details":{"name":"deploy","args":"生产"}
        }));
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(transcript.messages[0].role, "user");
        assert_eq!(transcript.messages[0].text, "/skill:deploy 生产");
    }

    #[test]
    fn skill_prompt_text_falls_back_to_name_and_args() {
        let args_only = json!({"customType":"skill-prompt","attribution":"user","details":{"name":"deploy","args":" 生产 "}});
        assert_eq!(
            skill_prompt_text(&args_only).as_deref(),
            Some("/skill:deploy 生产")
        );
        let bare = json!({"customType":"skill-prompt","attribution":"user","details":{"name":"deploy"}});
        assert_eq!(skill_prompt_text(&bare).as_deref(), Some("/skill:deploy"));
        let autoload = json!({"customType":"skill-prompt","display":false,"details":{"name":"deploy","args":"x"}});
        assert_eq!(skill_prompt_text(&autoload), None);
        let other = json!({"customType":"mem0-recall","details":{"name":"deploy"}});
        assert_eq!(skill_prompt_text(&other), None);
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
    fn images_keep_blob_refs_and_mime_type() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"role":"user","content":[
                {"type":"text","text":"看图"},
                {"type":"image","mimeType":"image/png","data":"blob:sha256:abc123"},
                {"type":"image","mimeType":"image/jpeg","data":"AQID"}
            ]}
        }));
        assert_eq!(transcript.messages[0].text, "看图[图片][图片]");
        assert_eq!(
            transcript.messages[0].images,
            vec!["blob:sha256:abc123", "data:image/jpeg;base64,AQID"]
        );
    }

    #[test]
    fn user_image_blob_rewrite_reuses_streaming_row() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"message_start",
            "message":{"role":"user","content":[{"type":"image","mimeType":"image/png","data":"AQID"}]}
        }));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"role":"user","content":[{"type":"image","mimeType":"image/png","data":"blob:sha256:abc"}]}
        }));
        assert_eq!(transcript.messages.len(), 1);
        assert_eq!(transcript.messages[0].images, vec!["blob:sha256:abc"]);
    }

    #[test]
    fn repeated_same_text_image_messages_are_not_merged() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"message_start",
            "message":{"role":"user","content":[{"type":"text","text":"看图"},{"type":"image","mimeType":"image/png","data":"AQID"}]}
        }));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"role":"user","content":[{"type":"text","text":"看图"},{"type":"image","mimeType":"image/png","data":"blob:sha256:aaa"}]}
        }));
        transcript.apply_frame(&json!({
            "type":"message_start",
            "message":{"role":"user","content":[{"type":"text","text":"看图"},{"type":"image","mimeType":"image/png","data":"BAUG"}]}
        }));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"role":"user","content":[{"type":"text","text":"看图"},{"type":"image","mimeType":"image/png","data":"blob:sha256:bbb"}]}
        }));
        assert_eq!(transcript.messages.len(), 2);
        assert_eq!(transcript.messages[0].images, vec!["blob:sha256:aaa"]);
        assert_eq!(transcript.messages[1].images, vec!["blob:sha256:bbb"]);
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
    fn yielded_agent_end_clears_awaiting_response() {
        let mut transcript = Transcript::default();
        for frame in [
            json!({"type":"agent_end","isTerminal":false}),
            json!({"type":"agent_end","awaitingAsyncWork":true}),
        ] {
            transcript.apply_frame(&json!({"type":"agent_start"}));
            assert!(transcript.busy && transcript.awaiting_response);
            transcript.apply_frame(&frame);
            assert!(
                !transcript.busy && !transcript.awaiting_response,
                "yielded 帧不能把会话留在等待回应状态: {frame}"
            );
        }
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
    fn newer_history_pages_append_in_order_and_attach_cross_page_tools() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[
            json!({"role":"user","id":"q1","content":"问题"}),
            json!({"role":"assistant","id":"a1","content":[
                {"type":"text","text":"开始"},
                {"type":"toolCall","id":"call-1","name":"bash","arguments":{"command":"ls"}}
            ]}),
        ]);
        transcript.append_messages(&[
            json!({"role":"toolResult","toolCallId":"call-1","content":"ok","timestamp":2}),
            json!({"role":"assistant","id":"a2","content":"结果"}),
        ]);
        assert_eq!(
            transcript
                .messages
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            ["q1", "a1", "call-1", "a2"]
        );
        assert_eq!(transcript.messages[2].tool_status.as_deref(), Some("success"));
        assert_eq!(transcript.messages[2].text, "ok");
        assert_eq!(transcript.messages[3].text, "结果");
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
    fn history_restore_reads_duration_and_ttft() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[json!({
            "role": "assistant",
            "id": "a1",
            "content": [{"type": "text", "text": "hi"}],
            "timestamp": 1_000,
            "duration": 2_400.6,
            "ttft": 900.2,
            "usage": {"output": 120}
        })]);
        let message = &transcript.messages[0];
        assert_eq!(message.duration_ms, Some(2_401));
        assert_eq!(message.ttft_ms, Some(900));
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
        let long = "中".repeat(TOOL_RESULT_LIMIT + 1);
        transcript.apply_frame(&json!({
            "type": "tool_execution_end",
            "toolCallId": "call-2",
            "output": long,
            "success": true
        }));
        let result = &transcript.messages[0].tool_result;
        // 超限裁成头 192K + 标记 + 尾 32K：字符数回到上限内，且不切坏 UTF-8。
        assert!(result.chars().count() < TOOL_RESULT_LIMIT);
        assert!(result.starts_with("中中中") && result.ends_with("中中中"));
        assert!(result.contains("… [已截断：原文 262145 字符，仅保留首尾] …"));
        assert_eq!(transcript.messages[0].text, *result);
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
    fn file_change_ledger_records_terminal_snapshots_and_updates_status() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type": "tool_execution_start",
            "toolCallId": "c1",
            "toolName": "edit",
            "input": {"input": "@@:begin\n@@:open src/a.rs\n@@:rep\n-a\n+b"},
            "timestamp": 100
        }));
        assert!(transcript.file_changes.is_empty(), "running 不入账");
        transcript.apply_frame(&json!({
            "type": "tool_execution_end",
            "toolCallId": "c1",
            "output": "ok",
            "success": true,
            "timestamp": 200
        }));
        assert_eq!(transcript.file_changes.len(), 1);
        assert_eq!(transcript.file_changes[0].name, "edit");
        assert_eq!(transcript.file_changes[0].status, "success");
        assert_eq!(transcript.file_changes[0].started_at, 100);
        assert_eq!(transcript.file_changes[0].ended_at, Some(200));
        assert!(transcript.file_changes_revision > 0);

        // 历史 toolCall 先按成功入账，随后 toolResult 的错误终态覆盖同一调用。
        transcript.restore_messages(&[
            json!({"role":"assistant","content":[{"type":"toolCall","id":"c2","name":"write","arguments":{"file_path":"src/b.rs"}}],"timestamp":300}),
            json!({"role":"toolResult","toolCallId":"c2","content":"failed","isError":true,"timestamp":400}),
        ]);
        let record = transcript
            .file_changes
            .iter()
            .find(|item| item.id == "c2")
            .expect("历史文件修改工具应入账");
        assert_eq!(record.status, "error");
        assert_eq!(record.ended_at, Some(400));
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
    fn state_snapshot_parses_usage_limit_and_history_progress() {
        let mut transcript = Transcript::default();
        transcript.apply_state_snapshot(&json!({
            "usageLimit": {"stage": "wrap_up", "resetsAtSec": 1700000000u64, "extraUsage": true},
            "historyProgress": {"retained": 120, "total": 400}
        }));
        let limit = transcript.usage_limit.clone().expect("收尾宽限应被解析");
        assert_eq!(limit.stage, "wrap_up");
        assert_eq!(limit.resets_at_sec, Some(1700000000));
        assert!(limit.extra_usage);
        assert_eq!(transcript.history_retained, Some(120));
        assert_eq!(transcript.history_total, Some(400));

        // 低优先级缺重置时间 / 未知阶段 → 不识别；显式 null 清空限制。
        transcript.apply_state_snapshot(&json!({"usageLimit": {"stage": "low_priority"}}));
        assert!(transcript.usage_limit.is_none());
        transcript.apply_state_snapshot(&json!({"usageLimit": {"stage": "low_priority", "resetsAtSec": 0}}));
        assert!(transcript.usage_limit.is_none());
        transcript.apply_state_snapshot(&json!({"usageLimit": {"stage": "low_priority", "resetsAtSec": 99}}));
        assert_eq!(
            transcript.usage_limit.as_ref().and_then(|limit| limit.resets_at_sec),
            Some(99)
        );
        transcript.apply_state_snapshot(&json!({"usageLimit": {"stage": "mystery"}}));
        assert!(transcript.usage_limit.is_none());
        transcript.apply_state_snapshot(&json!({"usageLimit": null}));
        assert!(transcript.usage_limit.is_none());
    }

    #[test]
    fn state_snapshot_parses_model_presets_plan_mode_and_compaction_boundaries() {
        let mut transcript = Transcript::default();
        transcript.apply_state_snapshot(&json!({
            "modelPresets": {"names": ["快速", "深度"], "active": "快速"},
            "planModeEnabled": true,
            "compactionBoundaries": {"thresholdPercent": 80.5, "speculationPercent": 65.0}
        }));
        let presets = transcript.model_presets.clone().expect("预设应被解析");
        assert_eq!(presets.names, vec!["快速".to_string(), "深度".to_string()]);
        assert_eq!(presets.active.as_deref(), Some("快速"));
        assert!(transcript.plan_mode_enabled);
        let boundaries = transcript.compaction_boundaries.expect("压缩边界应被解析");
        assert_eq!(boundaries.threshold_percent, 80.5);
        assert_eq!(boundaries.speculation_percent, Some(65.0));

        // 键缺失保持旧值；显式 null 清空边界/预设；active=null 表示未启用预设。
        transcript.apply_state_snapshot(&json!({"model": "m"}));
        assert!(transcript.model_presets.is_some());
        assert!(transcript.plan_mode_enabled);
        assert!(transcript.compaction_boundaries.is_some());
        transcript.apply_state_snapshot(&json!({
            "modelPresets": {"names": ["深度"], "active": null},
            "planModeEnabled": false,
            "compactionBoundaries": null
        }));
        let presets = transcript.model_presets.expect("预设快照仍在");
        assert_eq!(presets.names, vec!["深度".to_string()]);
        assert_eq!(presets.active, None);
        assert!(!transcript.plan_mode_enabled);
        assert!(transcript.compaction_boundaries.is_none());
    }

    #[test]
    fn message_update_reads_partial_live_output_tokens() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type": "message_update",
            "message": {"role": "assistant"},
            "assistantMessageEvent": {
                "type": "text_delta",
                "delta": "hi",
                "partial": {"usage": {"output": 12}}
            }
        }));
        assert_eq!(transcript.live_output_tokens, Some(12));
        // 真实合流帧的 message 带全量 content：partial 里的输出 token 同样要读。
        let mut full = Transcript::default();
        full.apply_frame(&json!({
            "type": "message_update",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "hi"}]},
            "assistantMessageEvent": {
                "type": "text_delta",
                "delta": "hi",
                "partial": {"usage": {"output": 12}}
            }
        }));
        assert_eq!(full.live_output_tokens, Some(12));
        // message_end 落定 output_usage 后清空实时读数。
        full.apply_frame(&json!({
            "type": "message_end",
            "message": {"role": "assistant", "usage": {"output": 12}}
        }));
        assert_eq!(full.messages[0].output_usage, Some(12));
        assert!(full.live_output_tokens.is_none());
        // 新请求 message_start 重新起算；缺失时保持无数据，不造 0。
        let mut fresh = Transcript::default();
        fresh.apply_frame(&json!({
            "type": "message_update",
            "message": {"role": "assistant"},
            "assistantMessageEvent": {"type": "text_delta", "delta": "x"}
        }));
        assert!(fresh.live_output_tokens.is_none());
    }

    #[test]
    fn notices_and_unknown_frames_are_safe() {
        let mut transcript = Transcript::default();
        assert!(transcript.apply_frame(&json!({"type":"notice","message":"hello"})));
        assert!(transcript.apply_frame(&json!({"type":"command_output","output":"done"})));
        assert!(!transcript.apply_frame(&json!({"type":"future_frame"})));
        assert_eq!(transcript.messages.len(), 2);
        assert_eq!(transcript.messages[0].role, "system");
        assert_eq!(transcript.messages[1].role, "command");
    }

    #[test]
    fn thinking_duration_and_slash_command_are_captured() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type": "message_end",
            "message": {
                "id": "a1",
                "role": "assistant",
                "content": [
                    {"type": "thinking", "thinking": "想一想", "duration": 1200},
                    {"type": "thinking", "thinking": "再想想", "duration": 300},
                    {"type": "text", "text": "答复"}
                ]
            }
        }));
        assert_eq!(transcript.messages[0].thinking_duration_ms, Some(1500));
        transcript.apply_frame(&json!({
            "type": "message_end",
            "message": {"id": "u1", "role": "user", "content": "/fast on"}
        }));
        transcript.apply_frame(&json!({
            "type": "command_output",
            "output": "fast mode on"
        }));
        let command = transcript.messages.last().unwrap();
        assert_eq!(command.role, "command");
        assert_eq!(command.command.as_deref(), Some("/fast on"));
    }

    fn tool_start(call_id: &str) -> Value {
        json!({"type":"tool_execution_start","toolCallId":call_id,"toolName":"bash"})
    }

    #[test]
    fn 重复start不覆盖started_at且start_update_end刷新last_activity() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"tool_execution_start","toolCallId":"c1","toolName":"bash","timestamp":1_000
        }));
        let first_started = transcript.messages[0].started_at.expect("start 帧应记起始时刻");
        std::thread::sleep(std::time::Duration::from_millis(5));
        transcript.apply_frame(&tool_start("c1"));
        assert_eq!(
            transcript.messages[0].started_at,
            Some(first_started),
            "重复 start 不覆盖起始时刻"
        );
        let after_dup = transcript.messages[0].last_activity_at.unwrap();
        assert!(after_dup > first_started);
        std::thread::sleep(std::time::Duration::from_millis(5));
        transcript.apply_frame(&json!({"type":"tool_execution_update","toolCallId":"c1","delta":"x"}));
        let after_update = transcript.messages[0].last_activity_at.unwrap();
        assert!(after_update > after_dup);
        std::thread::sleep(std::time::Duration::from_millis(5));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c1","output":"ok"}));
        let tool = &transcript.messages[0];
        assert!(tool.ended_at.unwrap() > after_update);
        assert_eq!(tool.last_activity_at, tool.ended_at);
    }

    #[test]
    fn message_end打断时把仍running的工具收口为error_正常收尾不动工具状态() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c1"));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"id":"a1","role":"assistant","content":"部分回答","stopReason":"aborted"}
        }));
        let tool = &transcript.messages[0];
        assert_eq!(tool.tool_status.as_deref(), Some("error"));
        assert!(tool.is_error && !tool.streaming);
        assert!(tool.ended_at.is_some() && tool.completed_at.is_some());
        transcript.apply_frame(&tool_start("c1b"));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"id":"a1b","role":"assistant","content":"部分回答","interrupted":true}
        }));
        let flagged = transcript
            .messages
            .iter()
            .find(|message| message.id == "c1b")
            .expect("c1b 工具卡应保留");
        assert_eq!(
            flagged.tool_status.as_deref(),
            Some("error"),
            "interrupted 标记同样触发收口"
        );

        // 正常收尾：工具执行帧可以晚于 assistant message_end 到达，卡片保持运行中直到 end 帧
        //（对齐 Tauri：assistant message_end 只收 streaming / completedAt）。
        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c2"));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"id":"a2","role":"assistant","content":"回答"}
        }));
        let running = &transcript.messages[0];
        assert_eq!(running.tool_status.as_deref(), Some("running"));
        assert!(running.streaming && !running.is_error);
        assert!(running.ended_at.is_none(), "正常 message_end 不给工具写结束时刻");
        transcript.apply_frame(&json!({"type":"tool_execution_update","toolCallId":"c2","delta":"半截"}));
        assert_eq!(
            transcript.messages[0].tool_status.as_deref(),
            Some("running"),
            "message_end 之后的 update 仍在运行"
        );
        assert_eq!(transcript.messages[0].text, "半截");
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c2","output":"done","success":true}));
        assert_eq!(transcript.messages[0].tool_status.as_deref(), Some("success"));
        assert!(transcript.messages[0].ended_at.is_some());

        // 已终态的工具不受打断收口影响。
        transcript.apply_frame(&tool_start("c3"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c3","output":"done","success":true}));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{"id":"a3","role":"assistant","content":"再答","stopReason":"aborted"}
        }));
        let finished = transcript
            .messages
            .iter()
            .find(|message| message.id == "c3")
            .expect("c3 工具卡应保留");
        assert_eq!(finished.tool_status.as_deref(), Some("success"));
        assert!(!finished.is_error && finished.ended_at.is_some());
    }

    #[test]
    fn 终态优先级success布尔大于is_error字段大于status文本() {
        let cases = [
            (json!({"success": true, "isError": true, "status": "error"}), "success", false),
            (json!({"success": false}), "error", true),
            (json!({"isError": true, "status": "success"}), "error", true),
            (json!({"isError": false}), "success", false),
            (json!({"status": "error"}), "error", true),
            (json!({"status": "success"}), "success", false),
            (json!({"status": "failed"}), "unknown", false),
            (json!({}), "unknown", false),
        ];
        for (fields, status, is_error) in cases {
            let mut transcript = Transcript::default();
            transcript.apply_frame(&tool_start("c1"));
            let mut end = json!({"type":"tool_execution_end","toolCallId":"c1","output":"x"});
            for (key, value) in fields.as_object().unwrap() {
                end[key.as_str()] = value.clone();
            }
            transcript.apply_frame(&end);
            assert_eq!(transcript.messages[0].tool_status.as_deref(), Some(status), "帧={fields}");
            assert_eq!(transcript.messages[0].is_error, is_error, "帧={fields}");
        }
    }

    #[test]
    fn duration优先帧timestamp差再回退duration_ms与客户端时钟() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c1"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c1","output":"ok","durationMs": 7}));
        assert_eq!(transcript.messages[0].duration_ms, Some(7), "无帧 timestamp 时取引擎 durationMs");

        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","timestamp":1_000}));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c1","output":"ok","timestamp":1_500}));
        assert_eq!(transcript.messages[0].duration_ms, Some(500), "帧 timestamp 差优先");

        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c2"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c2","output":"ok"}));
        let duration = transcript.messages[0].duration_ms.expect("回退客户端时钟 ended_at − started_at");
        assert!(duration >= 0);
    }

    #[test]
    fn clamp保留头192k尾32k并写truncation() {
        let long = format!(
            "{}{}{}",
            "头".repeat(TOOL_TEXT_HEAD_CHARS),
            "中".repeat(40 * 1024),
            "尾".repeat(TOOL_TEXT_TAIL_CHARS)
        );
        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c1"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c1","output": long,"success":true}));
        let tool = &transcript.messages[0];
        let result = &tool.tool_result;
        assert_eq!(tool.text, *result);
        assert!(result.starts_with(&"头".repeat(64)));
        assert!(result.ends_with(&"尾".repeat(64)));
        assert!(result.contains("… [已截断：原文 "), "应带裁剪标记");
        assert!(result.chars().count() < TOOL_RESULT_LIMIT);
        // 被裁掉的是中间 40K 个「中」（每个 3 字节）
        assert_eq!(
            tool.truncation,
            Some(ToolTruncation {
                direction: Some("middle".into()),
                truncated_by: Some("chars".into()),
                elided_bytes: Some(40 * 1024 * 3),
                ..Default::default()
            })
        );

        // 未超限不裁、不写说明
        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c2"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c2","output":"短输出","success":true}));
        assert_eq!(transcript.messages[0].tool_result, "短输出");
        assert!(transcript.messages[0].truncation.is_none());

        // 引擎裁剪说明优先于客户端按字符裁剪
        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c3"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c3","success":true,"result":{
            "content": long,
            "details": {"meta": {"truncation": {"direction": "middle", "truncatedBy": "lines", "elidedLines": 7709}}}
        }}));
        assert_eq!(
            transcript.messages[0].truncation,
            Some(ToolTruncation {
                direction: Some("middle".into()),
                truncated_by: Some("lines".into()),
                elided_lines: Some(7709),
                ..Default::default()
            })
        );
    }

    #[test]
    fn auto_retry写入到期时刻且agent_start与auto_retry_end清空() {
        let mut transcript = Transcript::default();
        let before = now_ms();
        transcript.apply_frame(&json!({"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":1500}));
        let deadline = transcript.retry_deadline.expect("退避期应有到期时刻");
        assert!(deadline >= before + 1500 && deadline <= now_ms() + 1500);
        transcript.apply_frame(&json!({"type":"auto_retry_start","attempt":2,"maxAttempts":3,"retryDeadline":123456789}));
        assert_eq!(transcript.retry_deadline, Some(123_456_789), "优先引擎给的 retryDeadline");
        transcript.apply_frame(&json!({"type":"agent_start"}));
        assert_eq!(transcript.retry_deadline, None, "新回合开始撤销倒计时");
        transcript.apply_frame(&json!({"type":"auto_retry_start","delayMs":0}));
        assert!(transcript.retry_deadline.is_some());
        transcript.apply_frame(&json!({"type":"auto_retry_end","success":true}));
        assert_eq!(transcript.retry_deadline, None);
    }

    #[test]
    fn clear_retry清掉退避与在途状态() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":1500}));
        transcript.set_retry_in_flight(true);
        transcript.clear_retry();
        assert!(!transcript.retrying);
        assert!(!transcript.retry_in_flight);
        assert!(transcript.retry_deadline.is_none());
        assert!(transcript.retry_attempt.is_none());
        assert!(!transcript.busy);
        assert!(!transcript.awaiting_response);
    }

    #[test]
    fn advisor_catchup随start切换并被agent与工具开始清除() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"advisor_catchup_start","advisors":["a"]}));
        assert!(transcript.advisor_catchup);
        assert_eq!(transcript.last_frame_kind.as_deref(), Some("advisor_catchup_start"));
        transcript.apply_frame(&json!({"type":"agent_start"}));
        assert!(!transcript.advisor_catchup, "agent 开始后撤掉顾问等待");
        transcript.apply_frame(&json!({"type":"advisor_catchup_start"}));
        assert!(transcript.advisor_catchup);
        transcript.apply_frame(&tool_start("c1"));
        assert!(!transcript.advisor_catchup, "工具卡片出现即有产出");
        transcript.apply_frame(&json!({"type":"advisor_catchup_start"}));
        transcript.apply_frame(&json!({"type":"advisor_catchup_end"}));
        assert!(!transcript.advisor_catchup);
        assert_eq!(transcript.last_frame_kind.as_deref(), Some("advisor_catchup_end"));
        // 会话快照说已静默：同样清除
        transcript.apply_frame(&json!({"type":"advisor_catchup_start"}));
        transcript.apply_state_snapshot(&json!({"isSettled": true}));
        assert!(!transcript.advisor_catchup);
    }

    #[test]
    fn extension_error记录最近错误与帧类型() {
        let mut transcript = Transcript::default();
        assert!(transcript.apply_frame(&json!({"type":"extension_error","message":"脚本超时"})));
        assert_eq!(transcript.last_extension_error.as_deref(), Some("脚本超时"));
        assert_eq!(transcript.last_error.as_deref(), Some("脚本超时"));
        assert_eq!(transcript.last_error_status, Some(0));
        assert!(transcript.last_failure_at.is_some());
        assert_eq!(transcript.last_frame_kind.as_deref(), Some("extension_error"));
        transcript.apply_frame(&json!({"type":"extension_error"}));
        assert_eq!(transcript.last_extension_error.as_deref(), Some("扩展执行出错"), "缺文案时给默认提示");
        transcript.apply_frame(&json!({"type":"extension_error","error":{"message":"对象形态"}}));
        assert_eq!(transcript.last_extension_error.as_deref(), Some("对象形态"));
    }

    #[test]
    fn 仅记录的新帧类型返回true并记帧类型() {
        let mut transcript = Transcript::default();
        for kind in [
            "advisor_yielded",
            "ttsr_triggered",
            "config_warnings_changed",
            "todo_auto_clear",
            "retry_fallback_applied",
            "retry_fallback_succeeded",
            "advisor_catchup_start",
            "advisor_catchup_end",
        ] {
            let revision = transcript.revision;
            assert!(transcript.apply_frame(&json!({"type": kind})), "{kind} 不应被静默丢弃");
            assert_eq!(transcript.last_frame_kind.as_deref(), Some(kind));
            assert!(transcript.revision > revision, "{kind} 应递增 revision");
        }
        assert!(transcript.messages.is_empty(), "仅记录帧不产生消息行");
    }

    #[test]
    fn push_system_line去重并递增revision() {
        let mut transcript = Transcript::default();
        assert!(transcript.push_system_line("retry", "正在重试"));
        assert!(!transcript.push_system_line("retry", "正在重试"), "同 kind 同文本不重复");
        assert!(transcript.push_system_line("retry", "再次重试"));
        assert!(transcript.push_system_line("recover", "正在重试"), "不同 kind 不算重复");
        assert_eq!(transcript.messages.len(), 3);
        assert!(transcript
            .messages
            .iter()
            .all(|m| m.role == "system" && m.system_kind.is_some()));
        assert_eq!(transcript.messages[2].system_kind.as_deref(), Some("recover"));
        let revision = transcript.revision;
        transcript.apply_frame(&json!({"type":"command_output","output":"done"}));
        assert!(transcript.push_system_line("retry", "正在重试"), "中间隔了别的行后允许再次追加");
        assert!(transcript.revision > revision);
    }

    #[test]
    fn notice与ready系统行标记kind() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"notice","message":"hello"}));
        transcript.apply_frame(&json!({"type":"ready","message":"就绪"}));
        assert_eq!(transcript.messages.len(), 2);
        assert!(transcript
            .messages
            .iter()
            .all(|m| m.system_kind.as_deref() == Some("notice")));
    }

    #[test]
    fn parse_tool_truncation识别三种形态() {
        let middle = parse_tool_truncation(&json!({"meta":{"truncation":{
            "direction":"middle","truncatedBy":"lines","totalLines":8709,"outputLines":1001,
            "elidedLines":7709,"elidedBytes":310000
        }}}));
        assert_eq!(
            middle,
            Some(ToolTruncation {
                direction: Some("middle".into()),
                truncated_by: Some("lines".into()),
                total_lines: Some(8709),
                output_lines: Some(1001),
                elided_lines: Some(7709),
                elided_bytes: Some(310000),
                ..Default::default()
            })
        );

        let column = parse_tool_truncation(&json!({"columnTruncatedLines": 3,"meta":{"limits":{"columnTruncated":{
            "maxColumn": 2000, "lines": {"first": 12, "last": 400}
        }}}}));
        assert_eq!(
            column,
            Some(ToolTruncation {
                column_max: Some(2000),
                column_truncated_lines: Some(3),
                column_truncated_range: Some(ColumnRange {
                    first: Some(12),
                    last: Some(400)
                }),
                ..Default::default()
            })
        );

        let minimized = parse_tool_truncation(&json!({"meta":{"minimized":{
            "filter":"git","inputBytes":123000,"outputBytes":3200
        }}}));
        assert_eq!(
            minimized,
            Some(ToolTruncation {
                minimized: Some(ToolMinimized {
                    filter: Some("git".into()),
                    input_bytes: Some(123000),
                    output_bytes: Some(3200)
                }),
                ..Default::default()
            })
        );

        // 同时存在都保留；没有 meta 不是裁剪说明（不看 truncated:true）
        let both = parse_tool_truncation(&json!({"meta":{"truncation":{"direction":"tail"},"minimized":{"filter":"git"}}}));
        assert_eq!(both.as_ref().and_then(|t| t.direction.as_deref()), Some("tail"));
        assert!(both.unwrap().minimized.is_some());
        assert!(parse_tool_truncation(&json!({"truncated": true})).is_none());
        assert!(parse_tool_truncation(&Value::Null).is_none());
    }

    #[test]
    fn background_job按async状态置位与清除() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c1"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c1","success":true,"result":{
            "content": [{"type":"text","text":"started"}],
            "details": {"async": {"state": "running", "jobId": "j1"}}
        }}));
        assert!(transcript.messages[0].background_job);
        assert_eq!(transcript.background_jobs, 1);
        // 同一 toolCallId 的 update 帧带终态 → 清除，且不把已终态的工具翻回 running
        transcript.apply_frame(&json!({"type":"tool_execution_update","toolCallId":"c1","partialResult":{
            "details": {"async": {"state": "completed"}}
        }}));
        assert!(!transcript.messages[0].background_job);
        assert_eq!(transcript.background_jobs, 0);
        assert_eq!(transcript.messages[0].tool_status.as_deref(), Some("success"));
        // settled 之外的状态不动
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c2","success":true,"result":{
            "content": "bg", "details": {"async": {"state": "running"}}
        }}));
        assert_eq!(transcript.background_jobs, 1);

        // 历史恢复：toolResult 的 details.async.state=running 同样置位，时刻只取消息 timestamp
        let mut history = Transcript::default();
        history.restore_messages(&[
            json!({"role":"assistant","content":[{"type":"toolCall","id":"h1","name":"bash"}],"timestamp":1000}),
            json!({"role":"toolResult","toolCallId":"h1","content":"bg","details":{"async":{"state":"running"}},"timestamp":2000}),
        ]);
        let tool = history.messages.iter().find(|m| m.id == "h1").expect("历史工具卡");
        assert!(tool.background_job);
        assert_eq!(history.background_jobs, 1);
        assert_eq!(tool.ended_at, Some(2000));
        assert_eq!(tool.started_at, None, "历史条目没有起始时刻");
        assert_eq!(tool.last_activity_at, None);
    }

    #[test]
    fn background_job终态update补记真实耗时() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"tool_execution_start","toolCallId":"c1","toolName":"bash","timestamp":1_000
        }));
        transcript.apply_frame(&json!({
            "type":"tool_execution_end","toolCallId":"c1","success":true,"timestamp":61_000,
            "result":{"content":"bg","details":{"async":{"state":"running","jobId":"j1"}}}
        }));
        assert_eq!(transcript.messages[0].duration_ms, Some(60_000));
        assert!(transcript.messages[0].background_job, "end 帧后应标记后台运行");
        // 后台任务完成：终态 update 帧撤标记，并把耗时补到交付时刻。
        transcript.apply_frame(&json!({
            "type":"tool_execution_update","toolCallId":"c1","timestamp":97_000,
            "partialResult":{"details":{"async":{"state":"completed"}}}
        }));
        assert_eq!(transcript.messages[0].tool_status.as_deref(), Some("success"));
        assert_eq!(transcript.messages[0].completed_at, Some(97_000));
        assert_eq!(transcript.messages[0].duration_ms, Some(96_000));
        assert_eq!(transcript.background_jobs, 0);
    }

    #[test]
    fn todo工具结果保留details_phases快照() {
        // 实时：tool_execution_end 的 result.details.phases
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"tool_execution_start","toolCallId":"todo-live","toolName":"todo"
        }));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"todo-live","toolName":"todo","success":true,"result":{
            "content": [{"type":"text","text":"ok"}],
            "details": {"op":"init","phases":[{"name":"Tasks","tasks":[{"content":"a","status":"in_progress"}]}]}
        }}));
        assert_eq!(
            transcript.messages[0].todo_phases.as_ref().and_then(|p| p.get(0)).and_then(|p| p.get("name")).and_then(Value::as_str),
            Some("Tasks")
        );
        // 历史：toolResult message 的 details.phases
        let mut history = Transcript::default();
        history.restore_messages(&[
            json!({"role":"assistant","content":[{"type":"toolCall","id":"h1","name":"todo"}],"timestamp":1000}),
            json!({"role":"toolResult","toolCallId":"h1","content":"ok","details":{"op":"view","phases":[{"name":"Tasks","tasks":[{"content":"a","status":"completed"}]}]},"timestamp":2000}),
        ]);
        let tool = history.messages.iter().find(|m| m.id == "h1").expect("历史工具卡");
        assert_eq!(
            tool.todo_phases.as_ref().and_then(|p| p.get(0)).and_then(|p| p.get("tasks")).and_then(Value::as_array).map(|t| t.len()),
            Some(1)
        );
    }

    #[test]
    fn todo_updated帧写入会话级权威待办() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"todo_updated",
            "phases":[{"name":"阶段0","tasks":[{"content":"a","status":"in_progress"},{"content":"b","status":"pending"}]}]
        }));
        assert_eq!(transcript.todo_state.as_ref().map(|p| p.len()), Some(1));
        assert_eq!(
            transcript
                .todo_state
                .as_ref()
                .and_then(|p| p.first())
                .map(|p| p.tasks.len()),
            Some(2)
        );
        // 相同快照不递增 revision。
        let revision = transcript.revision;
        transcript.apply_frame(&json!({
            "type":"todo_updated",
            "phases":[{"name":"阶段0","tasks":[{"content":"a","status":"in_progress"},{"content":"b","status":"pending"}]}]
        }));
        assert_eq!(transcript.revision, revision);
        // blocked 归一为 pending。
        transcript.apply_frame(&json!({
            "type":"todo_updated",
            "phases":[{"name":"P","tasks":[{"content":"c","status":"blocked"}]}]
        }));
        assert_eq!(
            transcript
                .todo_state
                .as_ref()
                .and_then(|p| p.first())
                .and_then(|p| p.tasks.first())
                .map(|t| t.status.as_str()),
            Some("pending")
        );
    }

    #[test]
    fn todo_auto_clear帧清空会话级待办() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"todo_updated",
            "phases":[{"name":"P","tasks":[{"content":"a","status":"pending"}]}]
        }));
        transcript.apply_frame(&json!({"type":"todo_auto_clear"}));
        assert_eq!(transcript.todo_state, Some(Vec::new()));
    }

    #[test]
    fn todo工具终态同步会话级快照并清过期标记() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type":"tool_execution_start","toolCallId":"t1","toolName":"todo"
        }));
        transcript.apply_frame(&json!({
            "type":"tool_execution_end","toolCallId":"t1","toolName":"todo","success":true,
            "result":{"details":{"op":"done","phases":[{"name":"P","tasks":[{"content":"a","status":"completed"}]}]}}
        }));
        assert_eq!(
            transcript
                .todo_state
                .as_ref()
                .and_then(|p| p.first())
                .and_then(|p| p.tasks.first())
                .map(|t| t.status.as_str()),
            Some("completed")
        );
        // 非 todo 变更工具推进计数：达到阈值标记过期。
        for i in 0..12 {
            transcript.apply_frame(&json!({
                "type":"tool_execution_start","toolCallId":format!("b{i}"),"toolName":"bash"
            }));
            transcript.apply_frame(&json!({
                "type":"tool_execution_end","toolCallId":format!("b{i}"),"toolName":"bash","success":true
            }));
        }
        assert!(transcript.todo_stale);
    }

    #[test]
    fn 待办权威快照接口接受数组并拒绝其他值() {
        let mut transcript = Transcript::default();
        assert!(transcript.apply_todo_snapshot(&json!([
            {"name":"P","tasks":[{"content":"a","status":"completed"}]}
        ])));
        assert_eq!(transcript.todo_state.as_ref().map(|p| p.len()), Some(1));
        assert!(!transcript.apply_todo_snapshot(&json!({"x":1})));
    }

    #[test]
    fn 历史后台任务标记在快照确认无在途工作后清除() {
        // 先恢复历史、后到快照：快照说仍有在途工作 → 保留；说没有 → 任务早已结束，清掉
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[
            json!({"role":"assistant","content":[{"type":"toolCall","id":"h1","name":"bash"}],"timestamp":1000}),
            json!({"role":"toolResult","toolCallId":"h1","content":"bg","details":{"async":{"state":"running"}},"timestamp":2000}),
        ]);
        let tool = transcript.messages.iter().find(|m| m.id == "h1").unwrap();
        assert!(tool.background_job && tool.background_job_restored);
        transcript.apply_state_snapshot(&json!({"hasPendingAsyncWork": true}));
        assert!(transcript.messages[1].background_job);
        assert_eq!(transcript.background_jobs, 1);
        transcript.apply_state_snapshot(&json!({"hasPendingAsyncWork": false}));
        assert!(!transcript.messages[1].background_job);
        assert_eq!(transcript.background_jobs, 0);

        // 实时帧置位的标记不受快照影响，仍由终态 update 帧清
        transcript.apply_frame(&tool_start("live"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"live","success":true,"result":{
            "content": "bg", "details": {"async": {"state": "running"}}
        }}));
        assert!(transcript.messages[2].background_job && !transcript.messages[2].background_job_restored);
        transcript.apply_state_snapshot(&json!({"hasPendingAsyncWork": false}));
        assert!(transcript.messages[2].background_job);
        assert_eq!(transcript.background_jobs, 1);

        // 先到快照（无在途工作）再恢复历史：陈旧的 running 态直接不置位
        let mut snapshot_first = Transcript::default();
        snapshot_first.apply_state_snapshot(&json!({"hasPendingAsyncWork": false}));
        snapshot_first.restore_messages(&[
            json!({"role":"assistant","content":[{"type":"toolCall","id":"h1","name":"bash"}],"timestamp":1000}),
            json!({"role":"toolResult","toolCallId":"h1","content":"bg","details":{"async":{"state":"running"}},"timestamp":2000}),
        ]);
        assert!(!snapshot_first.messages[1].background_job);
        assert_eq!(snapshot_first.background_jobs, 0);
    }

    #[test]
    fn 历史后台任务标记在实时帧确认无在途工作后清除() {
        for frame in [
            json!({"type":"session_settled","hasPendingAsyncWork":false}),
            json!({"type":"agent_end","awaitingAsyncWork":false}),
            json!({"type":"prompt_result","success":true,"sessionSettled":true}),
        ] {
            let mut transcript = Transcript::default();
            transcript.restore_messages(&[
                json!({"role":"assistant","content":[{"type":"toolCall","id":"h1","name":"bash"}],"timestamp":1000}),
                json!({"role":"toolResult","toolCallId":"h1","content":"bg","details":{"async":{"state":"running"}},"timestamp":2000}),
            ]);
            assert_eq!(transcript.background_jobs, 1);
            transcript.apply_frame(&frame);
            assert_eq!(transcript.background_jobs, 0, "帧应清除陈旧历史标记: {frame}");
            assert_eq!(transcript.has_pending_async_work, Some(false));
        }
    }

    #[test]
    fn file_output解析为落盘结果() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&tool_start("c1"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c1","success":true,
            "output":"[输出过长（30 行，4500 字节），完整内容已保存：G:/tmp/a.txt]",
            "fileOutput": {"path":"G:/tmp/a.txt","lines":30,"bytes":4500}
        }));
        assert_eq!(
            transcript.messages[0].file_output,
            Some(ToolFileOutput::Saved {
                path: "G:/tmp/a.txt".into(),
                lines: Some(30),
                bytes: Some(4500)
            })
        );
        transcript.apply_frame(&tool_start("c2"));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"c2","success":true,
            "output":"原输出", "fileOutput": {"failed":"创建工具输出目录失败：拒绝访问"}
        }));
        assert_eq!(
            transcript.messages[1].file_output,
            Some(ToolFileOutput::Failed {
                reason: "创建工具输出目录失败：拒绝访问".into()
            })
        );
        assert_eq!(transcript.messages[1].tool_result, "原输出", "落盘失败时原输出保留");

        // 历史 toolResult 同样解析
        let mut history = Transcript::default();
        history.restore_messages(&[
            json!({"role":"assistant","content":[{"type":"toolCall","id":"h1","name":"read"}],"timestamp":1000}),
            json!({"role":"toolResult","toolCallId":"h1","content":"摘要","fileOutput":{"path":"x.txt","lines":3,"bytes":9},"timestamp":2000}),
        ]);
        assert_eq!(
            history.messages[1].file_output,
            Some(ToolFileOutput::Saved {
                path: "x.txt".into(),
                lines: Some(3),
                bytes: Some(9)
            })
        );
    }

    #[test]
    fn 浏览器信息原样保留并回退details_url() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"tool_execution_start","toolCallId":"b1","toolName":"browser"}));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"b1","success":true,"result":{
            "details": {"url": "https://example.com", "screenshots": [{"dest": "a.png"}]}
        }}));
        assert_eq!(
            transcript.messages[0].browser_details,
            Some(json!({"url":"https://example.com","screenshots":[{"dest":"a.png"}]}))
        );
        transcript.apply_frame(&json!({"type":"tool_execution_start","toolCallId":"b2","toolName":"eval"}));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"b2","success":true,"result":{
            "content": "ok", "browserDetails": {"url": "https://example.org"}
        }}));
        assert_eq!(
            transcript.messages[1].browser_details,
            Some(json!({"url":"https://example.org"}))
        );
        // 非浏览器工具的 details.url 不画成预览入口
        transcript.apply_frame(&json!({"type":"tool_execution_start","toolCallId":"r1","toolName":"read"}));
        transcript.apply_frame(&json!({"type":"tool_execution_end","toolCallId":"r1","success":true,"result":{
            "content": "ok", "details": {"url": "https://example.net"}
        }}));
        assert_eq!(transcript.messages[2].browser_details, None);
    }

    #[test]
    fn message_end_reads_completed_at_and_computes_duration() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type": "message_start",
            "message": {
                "id": "a1", "role": "assistant", "content": "",
                "timestamp": "2026-12-31T10:00:00.000Z"
            }
        }));
        transcript.apply_frame(&json!({
            "type": "message_end",
            "message": {
                "id": "a1", "role": "assistant", "content": "回答",
                "timestamp": "2026-12-31T10:00:00.000Z",
                "completedAt": "2026-12-31T10:00:02.500Z"
            }
        }));
        let message = &transcript.messages[0];
        let start = iso_timestamp_ms("2026-12-31T10:00:00.000Z").unwrap();
        let end = iso_timestamp_ms("2026-12-31T10:00:02.500Z").unwrap();
        assert_eq!(message.created_at, start);
        assert_eq!(message.completed_at, Some(end));
        assert_eq!(message.duration_ms, Some(2_500), "完成时刻不能退化成开始时刻");
    }

    #[test]
    fn message_end_parses_ttft_and_engine_duration() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({
            "type": "message_end",
            "message": {
                "id": "a2", "role": "assistant", "content": "回答",
                "timestamp": 1_000,
                "completedAt": 6_000,
                "duration": 4_800.4,
                "ttft": 1_250.6,
                "usage": {"output": 300}
            }
        }));
        let message = &transcript.messages[0];
        assert_eq!(message.duration_ms, Some(4_800), "优先引擎 duration");
        assert_eq!(message.ttft_ms, Some(1_251), "TTFT 用于 decode 窗口");
    }

    #[test]
    fn append_messages_deduplicates_overlapping_history_pages() {
        let mut transcript = Transcript::default();
        transcript.restore_messages(&[
            json!({"role": "user", "id": "q1", "content": "问题"}),
            json!({"role": "assistant", "id": "a1", "content": "答"}),
        ]);
        transcript.append_messages(&[
            json!({"role": "user", "id": "q1", "content": "问题"}),
            json!({"role": "assistant", "id": "a2", "content": "新"}),
        ]);
        assert_eq!(
            transcript
                .messages
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            ["q1", "a1", "a2"]
        );
    }

    #[test]
    fn native_queue对象置some键缺失保持none显式null清空() {
        let mut transcript = Transcript::default();
        transcript.apply_state_snapshot(&json!({"sessionId": "s1"}));
        assert_eq!(transcript.native_queue, None, "老版本 omp 不带 queuedMessages");
        transcript.apply_state_snapshot(&json!({"queuedMessages": {
            "steering": ["先看这个", "", 3], "followUp": ["然后"], "liveSteered": 2
        }}));
        assert_eq!(
            transcript.native_queue,
            Some(NativeQueue {
                steering: vec!["先看这个".into()],
                follow_up: vec!["然后".into()],
                live_steered: 2
            })
        );
        transcript.apply_state_snapshot(&json!({"queuedMessages": {}}));
        assert_eq!(transcript.native_queue, Some(NativeQueue::default()), "对象存在即表示队列为空");
        transcript.apply_state_snapshot(&json!({"queuedMessages": null}));
        assert_eq!(transcript.native_queue, None, "显式 null 清空");
    }

    #[test]
    fn history进度与错误setter只在实际变化时递增revision() {
        let mut transcript = Transcript::default();
        let revision = transcript.revision;
        assert!(transcript.set_history_progress(true, Some(10), Some(400)));
        assert!(transcript.history_loading);
        assert_eq!((transcript.history_loaded, transcript.history_total), (Some(10), Some(400)));
        assert!(!transcript.set_history_progress(true, None, None), "无变化不递增");
        assert_eq!(transcript.revision, revision + 1);
        assert!(transcript.set_history_progress(false, Some(400), None));
        assert!(!transcript.history_loading);
        assert_eq!((transcript.history_loaded, transcript.history_total), (Some(400), Some(400)));
        assert!(transcript.set_history_error(Some("读取历史失败".into())));
        assert_eq!(transcript.history_error.as_deref(), Some("读取历史失败"));
        assert!(!transcript.set_history_error(Some("读取历史失败".into())));
        assert!(transcript.set_history_error(None));
        assert!(transcript.history_error.is_none());
        assert!(transcript.set_recovery_phase(Some("recovering")));
        assert_eq!(transcript.recovery_phase.as_deref(), Some("recovering"));
        assert!(!transcript.set_recovery_phase(Some("recovering")));
        assert!(transcript.set_recovery_phase(None));
        assert!(transcript.set_retry_in_flight(true));
        assert!(!transcript.set_retry_in_flight(true));
        assert!(transcript.set_retry_in_flight(false));
    }

    #[test]
    fn available_commands_subcommands_accept_object_entries() {
        // 真实 available_commands_update 的 subcommands 是对象数组（{ name: "info" }）
        let commands = parse_available_commands(&json!([
            {"name": "ops", "subcommands": [{"name": "info", "description": "查看"}, "restart"]}
        ]));
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].subcommands, vec!["info", "restart"]);
    }

    #[test]
    fn message_end错误收尾写入失败状态且新回合清空() {
        let mut transcript = Transcript::default();
        transcript.apply_frame(&json!({"type":"turn_end","stopReason":"error"}));
        transcript.apply_frame(&json!({
            "type":"message_end",
            "message":{
                "id":"a1","role":"assistant","content":"",
                "stopReason":"error","errorMessage":"429 频率限制","status":429,
                "timestamp":1700000000000_i64
            }
        }));
        assert_eq!(transcript.last_error.as_deref(), Some("429 频率限制"));
        assert_eq!(transcript.last_error_status, Some(429));
        assert_eq!(transcript.last_failure_at, Some(1700000000000));
        assert!(is_failure_stop_reason("error"));
        assert!(!is_failure_stop_reason("aborted"));

        transcript.apply_frame(&json!({
            "type":"auto_retry_end","success":false,"finalError":"429 频率限制"
        }));
        assert_eq!(transcript.last_error.as_deref(), Some("429 频率限制"));

        transcript.apply_frame(&json!({"type":"agent_start"}));
        assert!(transcript.last_error.is_none(), "新回合清掉上一轮错误");
        assert!(transcript.last_error_status.is_none());
        assert!(transcript.last_failure_at.is_none());
        assert!(transcript.last_stop_reason.is_none());
    }
}
