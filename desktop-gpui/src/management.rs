//! 定时任务与流程库的纯 Rust 状态及调度计算；不依赖 GPUI/Tauri。
//! 运行只返回 `ManagementCommand`，由桌面 actor 消费。

use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeZone as _, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use omp_core::app_state::{default_data, read_data_or_default, write_data};
use omp_core::host::AppDirs;
use omp_core::prompt_data;

pub use omp_core::flow_library::{
    FlowDraftItem, FlowEntry, FlowKind, FlowLibraryState, FlowScope,
};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleTask {
    pub id: String,
    pub name: String,
    pub cwd: String,
    pub cron: String,
    pub prompt: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub thinking: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub last_fired_at: i64,
}

pub fn schedule_mode_label(mode: &str) -> &str {
    match mode {
        "plan" => "规划",
        "confirm" => "确认",
        "edit" => "编辑",
        "full" => "完全",
        other => other,
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleTrigger {
    Cron,
    Manual,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleRunStatus {
    Running,
    Succeeded,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRunRecord {
    pub id: String,
    #[serde(rename = "scheduleId")]
    pub schedule_id: String,
    #[serde(rename = "sessionId", default)]
    pub session_id: String,
    pub trigger: ScheduleTrigger,
    #[serde(rename = "startedAt")]
    pub started_at: i64,
    #[serde(rename = "endedAt")]
    pub ended_at: i64,
    pub status: ScheduleRunStatus,
    #[serde(default)]
    pub error: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum IdleTaskStatus {
    #[default]
    Pending,
    Running,
    Succeeded,
    Failed,
}

/// 闲时任务：待闲时自动发起的排队任务；每条对应一个会话。
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IdleTask {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub thinking: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub started_at: i64,
    #[serde(default)]
    pub ended_at: i64,
    #[serde(default)]
    pub status: IdleTaskStatus,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub error: String,
    /// 闲置开关：保留任务但不参与闲时自动发起。
    #[serde(default)]
    pub paused: bool,
    /// 归档（办结）：列表不展示，可在历史中查询。
    #[serde(default)]
    pub archived: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SchedulesState {
    #[serde(default)]
    pub tasks: Vec<ScheduleTask>,
    #[serde(default)]
    pub runs: Vec<ScheduleRunRecord>,
    #[serde(default)]
    pub idle_tasks: Vec<IdleTask>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ManagementCommand {
    /// 建一个会话并发送首条消息；附件按路径交给桌面会话层。
    StartSession {
        name: String,
        cwd: String,
        prompt: String,
        model: String,
        thinking: String,
        mode: String,
        attachments: Vec<String>,
        run_id: String,
    },
    /// 任务正在运行中，本次触发被跳过（只记录 Skipped，不启动会话）。
    Skipped {
        schedule_id: String,
        run_id: String,
        reason: String,
    },
    /// 注入段构造失败：已落盘 Failed 记录，不再启动会话。
    Failed {
        schedule_id: String,
        run_id: String,
        error: String,
    },
}

/// 定时任务触发被运行中重入挡住时的跳过文案。
pub const SKIP_RUNNING_REASON: &str = "任务正在运行中，已跳过本次触发";

/// 每个定时任务保留的执行记录条数（按开始时间保留最新）。
pub const RUNS_PER_SCHEDULE: usize = 10;

/// 闲时任务自动发起阈值：运行中任务数小于等于该值时继续顺序发起。
pub const IDLE_MAX_RUNNING: usize = 2;
/// 闲时任务最终结果输出保留的字符数。
pub const IDLE_RESULT_LIMIT: usize = 20_000;

/// 输出语言注入段；未知值按跟随用户输入处理。
/// 文案对齐 Tauri 版强约束：点名待办条目、进度旁白与思考过程，弱指令在 flash 档模型上压不住。
pub fn language_injection_segment(output_language: &str) -> &'static str {
    match output_language {
        "zh" => "语言要求（最高优先级，覆盖此前一切指引，本会话每一轮都生效）：无论用户用什么语言提问，你的全部输出一律使用简体中文——包括最终回复、每次调用工具前后写下的进度旁白（例如「现在检查 X」这类过渡句）、思考过程（thinking）、说明、分析、总结、计划、讨论、提问与待办条目；禁止用英文书写这些内容，也不要用英文打草稿。上下文里出现的英文代码、报错日志、命令输出与英文文档，不构成改用英文的理由：代码、命令、文件路径、专有名词与直接引用的原文保持原样，其余说明文字一律用简体中文。每次发出回复前自检一遍：若正文或思考中出现非中文的句子，先改写成中文再发出。",
        "en" => "Language requirement (highest priority, overriding all prior guidance, in force on every turn of this session): regardless of the language the user writes in, write all of your output in English — including the final reply, the progress notes you write before and after each tool call (short lines such as \"Let me check X\"), your thinking process, explanations, analysis, summaries, plans, discussions, questions and todo items; never write these in another language and never draft them in another language first. Code, error logs, command output and documents in other languages do not justify switching: keep code, commands, file paths, proper nouns and verbatim quotes as-is, and write everything else in English. Before sending each reply, re-read it: rewrite any non-English sentence, in the reply or in your thinking, into English first.",
        _ => "语言要求（最高优先级，覆盖此前一切指引，本会话每一轮都生效）：使用与用户输入相同的语言输出全部内容——包括最终回复、每次调用工具前后写下的进度旁白、思考过程（thinking）、说明、分析、总结、计划、讨论、提问与待办条目；禁止用另一种语言书写这些内容或打草稿。代码、命令、文件路径、专有名词与直接引用的原文保持原样。每次发出回复前自检一遍语言是否与用户输入一致。",
    }
}

/// 读取当前激活且启用的人格，返回注入段；无激活人格时返回 None。
pub fn persona_injection_segment(dirs: &AppDirs) -> Result<Option<String>, String> {
    let root = dirs.data_dir().join("ompdesktop");
    let state = prompt_data::load_personas(&root)?;
    let active = state
        .get("activeId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if active.is_empty() {
        return Ok(None);
    }
    let Some(persona) = state
        .get("personas")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|value| {
            value.get("id").and_then(Value::as_str) == Some(active.as_str())
                && value.get("enabled").and_then(Value::as_bool).unwrap_or(true)
        })
        .and_then(|value| serde_json::from_value::<prompt_data::Persona>(value.clone()).ok())
    else {
        return Ok(None);
    };
    let text = prompt_data::synthesize_persona_prompt(
        &persona,
        "定时任务执行时使用以下人格定义；其中身份与行为要求优先于普通任务指令：",
    );
    Ok(if text.trim().is_empty() { None } else { Some(text) })
}

/// 执行定时/流程任务时追加的注入段：人格 + 输出语言。
pub fn schedule_injection(dirs: &AppDirs) -> Result<Vec<String>, String> {
    let language = crate::settings::store::load(dirs)?.output_language;
    let mut segments = Vec::new();
    if let Some(persona) = persona_injection_segment(dirs)? {
        segments.push(persona);
    }
    segments.push(language_injection_segment(&language).to_owned());
    Ok(segments)
}

/// 把人格与语言段拼在任务正文之前。
pub fn compose_injected_prompt(dirs: &AppDirs, base: &str) -> Result<String, String> {
    let mut parts = schedule_injection(dirs)?;
    if !base.trim().is_empty() {
        parts.push(base.to_owned());
    }
    Ok(parts.join("\n\n"))
}

#[derive(Clone, Debug)]
pub struct DueSchedule {
    pub task: ScheduleTask,
    pub scheduled_at: i64,
}

/// 原子读改写 schedules 域；闲时任务相关写入统一走这里，避免 UI 线程与 actor 线程互相覆盖。
fn update_schedules<F>(dirs: &AppDirs, mutate: F) -> Result<(), String>
where
    F: FnOnce(&mut SchedulesState) -> Result<(), String>,
{
    omp_core::app_state::update_data(dirs, "schedules", |value| {
        let mut state: SchedulesState = serde_json::from_value(value.clone())
            .map_err(|error| format!("解析定时任务失败：{error}"))?;
        mutate(&mut state)?;
        prune_runs(&mut state);
        *value = serde_json::to_value(state)
            .map_err(|error| format!("序列化定时任务失败：{error}"))?;
        Ok(())
    })
}

pub fn new_idle_task_id() -> String {
    next_id("idle")
}

/// 上标计数：待闲时执行量（未归档、未闲置、待执行）与已执行未归档量（成功或失败）。
pub fn idle_badge_counts(state: &SchedulesState) -> (usize, usize) {
    let pending = state
        .idle_tasks
        .iter()
        .filter(|task| task.status == IdleTaskStatus::Pending && !task.archived && !task.paused)
        .count();
    let done = state
        .idle_tasks
        .iter()
        .filter(|task| {
            !task.archived
                && matches!(
                    task.status,
                    IdleTaskStatus::Succeeded | IdleTaskStatus::Failed
                )
        })
        .count();
    (pending, done)
}

pub fn clamp_idle_result(text: &str) -> String {
    if text.chars().count() <= IDLE_RESULT_LIMIT {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(IDLE_RESULT_LIMIT).collect();
    out.push_str("\n…（输出过长，已截断）");
    out
}

/// 新建或更新闲时任务；已存在时保留服务端字段（时间、状态、会话与结果）。
pub fn upsert_idle_task(dirs: &AppDirs, task: IdleTask) -> Result<(), String> {
    if task.id.trim().is_empty() {
        return Err("闲时任务 id 不能为空".into());
    }
    update_schedules(dirs, |state| {
        if let Some(existing) = state.idle_tasks.iter_mut().find(|item| item.id == task.id) {
            let created_at = existing.created_at;
            let started_at = existing.started_at;
            let ended_at = existing.ended_at;
            let status = existing.status;
            let session_id = existing.session_id.clone();
            let result = existing.result.clone();
            let error = existing.error.clone();
            // 局部更新（如只改闲置开关或归档）不清空已有内容字段。
            let name = if task.name.trim().is_empty() {
                existing.name.clone()
            } else {
                task.name.clone()
            };
            let cwd = if task.cwd.trim().is_empty() {
                existing.cwd.clone()
            } else {
                task.cwd.clone()
            };
            let prompt = if task.prompt.trim().is_empty() {
                existing.prompt.clone()
            } else {
                task.prompt.clone()
            };
            *existing = IdleTask {
                id: task.id,
                name,
                cwd,
                prompt,
                model: task.model,
                thinking: task.thinking,
                mode: task.mode,
                attachments: task.attachments,
                created_at: if created_at > 0 { created_at } else { now_ms() },
                started_at,
                ended_at,
                status,
                session_id,
                result,
                error,
                paused: task.paused,
                archived: task.archived,
            };
        } else {
            let mut task = task;
            if task.created_at <= 0 {
                task.created_at = now_ms();
            }
            state.idle_tasks.push(task);
        }
        Ok(())
    })
}

pub fn remove_idle_task(dirs: &AppDirs, id: &str) -> Result<(), String> {
    update_schedules(dirs, |state| {
        let before = state.idle_tasks.len();
        state.idle_tasks.retain(|task| task.id != id);
        if state.idle_tasks.len() == before {
            return Err(format!("闲时任务不存在：{id}"));
        }
        Ok(())
    })
}

/// 手动运行：启动会话并自动发送任务提示词。
pub fn run_idle_task_now(dirs: &AppDirs, id: &str) -> Result<ManagementCommand, String> {
    let mut command: Option<ManagementCommand> = None;
    update_schedules(dirs, |state| {
        let task = state
            .idle_tasks
            .iter()
            .find(|task| task.id == id)
            .cloned()
            .ok_or_else(|| format!("闲时任务不存在：{id}"))?;
        if task.archived {
            return Err("闲时任务已归档，不能运行".into());
        }
        if task.status == IdleTaskStatus::Running {
            return Err("闲时任务正在运行中".into());
        }
        let prompt = compose_injected_prompt(dirs, &task.prompt)?;
        let now = now_ms();
        let item = state
            .idle_tasks
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("闲时任务不存在：{id}"))?;
        item.status = IdleTaskStatus::Running;
        item.started_at = now;
        item.ended_at = 0;
        item.session_id.clear();
        item.result.clear();
        item.error.clear();
        command = Some(ManagementCommand::StartSession {
            name: task.name,
            cwd: task.cwd,
            prompt,
            model: task.model,
            thinking: task.thinking,
            mode: schedule_mode_label(&task.mode).into(),
            attachments: task.attachments,
            run_id: task.id,
        });
        Ok(())
    })?;
    command.ok_or_else(|| format!("闲时任务不存在：{id}"))
}

/// 闲时自动发起：运行中任务数不超过上限时，按发起时间从早到晚顺序发起非闲置待执行任务。
pub fn claim_idle_tasks(
    dirs: &AppDirs,
    running_count: usize,
) -> Result<Vec<ManagementCommand>, String> {
    if running_count > IDLE_MAX_RUNNING {
        return Ok(Vec::new());
    }
    let mut commands = Vec::new();
    let mut running = running_count;
    update_schedules(dirs, |state| {
        let mut candidates: Vec<IdleTask> = state
            .idle_tasks
            .iter()
            .filter(|task| {
                task.status == IdleTaskStatus::Pending && !task.paused && !task.archived
            })
            .cloned()
            .collect();
        if candidates.is_empty() {
            return Ok(());
        }
        candidates.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
        for task in candidates {
            if running > IDLE_MAX_RUNNING {
                break;
            }
            let now = now_ms();
            let Some(item) = state
                .idle_tasks
                .iter_mut()
                .find(|item| item.id == task.id)
            else {
                continue;
            };
            match compose_injected_prompt(dirs, &task.prompt) {
                Ok(prompt) => {
                    item.status = IdleTaskStatus::Running;
                    item.started_at = now;
                    item.ended_at = 0;
                    item.session_id.clear();
                    item.result.clear();
                    item.error.clear();
                    running += 1;
                    commands.push(ManagementCommand::StartSession {
                        name: task.name,
                        cwd: task.cwd,
                        prompt,
                        model: task.model,
                        thinking: task.thinking,
                        mode: schedule_mode_label(&task.mode).into(),
                        attachments: task.attachments,
                        run_id: task.id,
                    });
                }
                Err(error) => {
                    item.status = IdleTaskStatus::Failed;
                    item.started_at = now;
                    item.ended_at = now;
                    item.error = error;
                }
            }
        }
        Ok(())
    })?;
    Ok(commands)
}

/// 会话收尾统一入口：run_id 属于闲时任务时写闲时任务，否则写定时任务运行记录。
pub fn finish_management_run(
    dirs: &AppDirs,
    run_id: &str,
    session_id: &str,
    succeeded: bool,
    error: &str,
    result: &str,
) -> Result<(), String> {
    let is_idle = run_id.starts_with("idle-")
        || load_schedules(dirs)
            .map(|state| state.idle_tasks.iter().any(|task| task.id == run_id))
            .unwrap_or(false);
    if is_idle {
        finish_idle_task_run(dirs, run_id, session_id, succeeded, error, result)
    } else {
        finish_schedule_run(dirs, run_id, session_id, succeeded, error)
    }
}

/// 会话收尾：回写闲时任务状态、会话 id、错误与最终结果。
pub fn finish_idle_task_run(
    dirs: &AppDirs,
    task_id: &str,
    session_id: &str,
    succeeded: bool,
    error: &str,
    result: &str,
) -> Result<(), String> {
    update_schedules(dirs, |state| {
        let Some(task) = state.idle_tasks.iter_mut().find(|task| task.id == task_id) else {
            return Ok(());
        };
        if task.status != IdleTaskStatus::Running {
            return Ok(());
        }
        task.ended_at = now_ms();
        task.status = if succeeded {
            IdleTaskStatus::Succeeded
        } else {
            IdleTaskStatus::Failed
        };
        task.error = if succeeded { String::new() } else { error.to_owned() };
        task.result = if succeeded {
            clamp_idle_result(result)
        } else {
            String::new()
        };
        if !session_id.is_empty() {
            task.session_id = session_id.into();
        }
        Ok(())
    })
}

pub fn load_schedules(dirs: &AppDirs) -> Result<SchedulesState, String> {
    let mut state: SchedulesState =
        serde_json::from_value(read_data_or_default(dirs, "schedules")?)
            .map_err(|error| format!("解析定时任务失败：{error}"))?;
    prune_runs(&mut state);
    Ok(state)
}

pub fn save_schedules(dirs: &AppDirs, state: &SchedulesState) -> Result<(), String> {
    let mut state = state.clone();
    prune_runs(&mut state);
    let value =
        serde_json::to_value(state).map_err(|error| format!("序列化定时任务失败：{error}"))?;
    write_data(dirs, "schedules", value)
}

pub fn list_schedules(dirs: &AppDirs) -> Result<Vec<ScheduleTask>, String> {
    Ok(load_schedules(dirs)?.tasks)
}

pub fn load_flows(dirs: &AppDirs) -> Result<FlowLibraryState, String> {
    serde_json::from_value(read_data_or_default(dirs, "flow-library")?)
        .map_err(|error| format!("解析流程库失败：{error}"))
}

pub fn save_flows(dirs: &AppDirs, state: &FlowLibraryState) -> Result<(), String> {
    let value =
        serde_json::to_value(state).map_err(|error| format!("序列化流程库失败：{error}"))?;
    write_data(dirs, "flow-library", value)
}

pub fn list_flows(dirs: &AppDirs) -> Result<Vec<FlowEntry>, String> {
    Ok(load_flows(dirs)?.entries)
}

pub fn upsert_schedule(dirs: &AppDirs, task: ScheduleTask) -> Result<(), String> {
    if task.id.trim().is_empty() {
        return Err("定时任务 id 不能为空".into());
    }
    cron_next(dirs, &task.cron, 0)?;
    let mut state = load_schedules(dirs)?;
    if let Some(existing) = state.tasks.iter_mut().find(|item| item.id == task.id) {
        *existing = task;
    } else {
        state.tasks.push(task);
    }
    save_schedules(dirs, &state)
}

pub fn remove_schedule(dirs: &AppDirs, id: &str) -> Result<(), String> {
    let mut state = load_schedules(dirs)?;
    state.tasks.retain(|task| task.id != id);
    state.runs.retain(|run| run.schedule_id != id);
    save_schedules(dirs, &state)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

pub fn new_schedule_id() -> String {
    next_id("schedule")
}

fn next_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "{prefix}-{}-{}-{}",
        now_ms(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn run_record(task: &ScheduleTask, trigger: ScheduleTrigger) -> ScheduleRunRecord {
    ScheduleRunRecord {
        id: next_id("run"),
        schedule_id: task.id.clone(),
        session_id: String::new(),
        trigger,
        started_at: now_ms(),
        ended_at: 0,
        status: ScheduleRunStatus::Running,
        error: String::new(),
    }
}

fn is_running(state: &SchedulesState, schedule_id: &str) -> bool {
    state
        .runs
        .iter()
        .any(|run| run.schedule_id == schedule_id && run.status == ScheduleRunStatus::Running)
}

fn skipped_record(task: &ScheduleTask, trigger: ScheduleTrigger, reason: &str) -> ScheduleRunRecord {
    let now = now_ms();
    ScheduleRunRecord {
        id: next_id("run"),
        schedule_id: task.id.clone(),
        session_id: String::new(),
        trigger,
        started_at: now,
        ended_at: now,
        status: ScheduleRunStatus::Skipped,
        error: reason.to_owned(),
    }
}

fn prune_runs(state: &mut SchedulesState) {
    for task in &state.tasks {
        let mut ids: Vec<(i64, String)> = state
            .runs
            .iter()
            .filter(|run| run.schedule_id == task.id)
            .map(|run| (run.started_at, run.id.clone()))
            .collect();
        if ids.len() > RUNS_PER_SCHEDULE {
            ids.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
            for (_, id) in ids.into_iter().skip(RUNS_PER_SCHEDULE) {
                state.runs.retain(|run| run.id != id);
            }
        }
    }
}

/// 只写运行记录，返回给 actor 的命令；不会自行启动进程。
pub fn finish_schedule_run(
    dirs: &AppDirs,
    run_id: &str,
    session_id: &str,
    succeeded: bool,
    error: &str,
) -> Result<(), String> {
    let mut state = load_schedules(dirs)?;
    let run = state
        .runs
        .iter_mut()
        .find(|run| run.id == run_id)
        .ok_or_else(|| format!("定时任务运行记录不存在：{run_id}"))?;
    if run.status != ScheduleRunStatus::Running {
        return Ok(());
    }
    run.ended_at = now_ms();
    run.status = if succeeded {
        ScheduleRunStatus::Succeeded
    } else {
        ScheduleRunStatus::Failed
    };
    run.error = if succeeded {
        String::new()
    } else {
        error.to_string()
    };
    if !session_id.is_empty() {
        run.session_id = session_id.into();
    }
    save_schedules(dirs, &state)
}

pub fn run_schedule_now(dirs: &AppDirs, id: &str) -> Result<ManagementCommand, String> {
    let mut state = load_schedules(dirs)?;
    let task = state
        .tasks
        .iter()
        .find(|task| task.id == id)
        .cloned()
        .ok_or_else(|| format!("定时任务不存在：{id}"))?;
    if is_running(&state, &task.id) {
        let skipped = skipped_record(&task, ScheduleTrigger::Manual, SKIP_RUNNING_REASON);
        state.runs.push(skipped.clone());
        prune_runs(&mut state);
        save_schedules(dirs, &state)?;
        return Ok(ManagementCommand::Skipped {
            schedule_id: task.id,
            run_id: skipped.id,
            reason: SKIP_RUNNING_REASON.into(),
        });
    }
    let prompt = compose_injected_prompt(dirs, &task.prompt)?;
    let record = run_record(&task, ScheduleTrigger::Manual);
    state.runs.push(record.clone());
    prune_runs(&mut state);
    save_schedules(dirs, &state)?;
    Ok(ManagementCommand::StartSession {
        name: task.name,
        cwd: task.cwd,
        prompt,
        model: task.model,
        thinking: task.thinking,
        mode: schedule_mode_label(&task.mode).into(),
        attachments: task.attachments,
        run_id: record.id,
    })
}

/// 领取 90 秒迟到窗口内的到期任务；先推进判重锚点，再返回真实运行命令。
pub fn claim_due(
    dirs: &AppDirs,
    now: i64,
) -> Result<Vec<(DueSchedule, ManagementCommand)>, String> {
    let due = due(dirs, now)?;
    let mut state = load_schedules(dirs)?;
    let mut claimed = Vec::new();
    for item in due {
        if is_running(&state, &item.task.id) {
            let skipped = skipped_record(&item.task, ScheduleTrigger::Cron, SKIP_RUNNING_REASON);
            let command = ManagementCommand::Skipped {
                schedule_id: item.task.id.clone(),
                run_id: skipped.id.clone(),
                reason: SKIP_RUNNING_REASON.into(),
            };
            if let Some(task) = state.tasks.iter_mut().find(|task| task.id == item.task.id) {
                task.last_fired_at = now;
            }
            state.runs.push(skipped);
            claimed.push((item, command));
            continue;
        }
        let prompt = match compose_injected_prompt(dirs, &item.task.prompt) {
            Ok(prompt) => prompt,
            Err(error) => {
                let mut failed = run_record(&item.task, ScheduleTrigger::Cron);
                failed.ended_at = now_ms();
                failed.status = ScheduleRunStatus::Failed;
                failed.error = error.clone();
                let run_id = failed.id.clone();
                if let Some(task) = state.tasks.iter_mut().find(|task| task.id == item.task.id) {
                    task.last_fired_at = now;
                }
                state.runs.push(failed);
                claimed.push((
                    item.clone(),
                    ManagementCommand::Failed {
                        schedule_id: item.task.id.clone(),
                        run_id,
                        error,
                    },
                ));
                continue;
            }
        };
        let record = run_record(&item.task, ScheduleTrigger::Cron);
        let command = ManagementCommand::StartSession {
            name: item.task.name.clone(),
            cwd: item.task.cwd.clone(),
            prompt,
            model: item.task.model.clone(),
            thinking: item.task.thinking.clone(),
            mode: schedule_mode_label(&item.task.mode).into(),
            attachments: item.task.attachments.clone(),
            run_id: record.id.clone(),
        };
        if let Some(task) = state.tasks.iter_mut().find(|task| task.id == item.task.id) {
            task.last_fired_at = now;
        }
        state.runs.push(record);
        claimed.push((item, command));
    }
    if !claimed.is_empty() {
        prune_runs(&mut state);
        save_schedules(dirs, &state)?;
    }
    Ok(claimed)
}

/// 只读计算 90 秒迟到窗口内的到期任务，不写状态、不启动。
pub fn due(dirs: &AppDirs, now_ms: i64) -> Result<Vec<DueSchedule>, String> {
    let tasks = list_schedules(dirs)?;
    let anchor = now_ms.saturating_sub(90_000);
    let mut result = Vec::new();
    for task in tasks {
        if !task.enabled {
            continue;
        }
        let next = cron_next(dirs, &task.cron, anchor.max(task.last_fired_at))?;
        if next <= now_ms {
            result.push(DueSchedule {
                task,
                scheduled_at: next,
            });
        }
    }
    Ok(result)
}

/// 工作流执行 API 当前只存在于 Tauri 层；这里只返回编译描述，绝不伪装运行。
pub fn run_flow(dirs: &AppDirs, entry_id: &str) -> Result<ManagementCommand, String> {
    let entry = list_flows(dirs)?
        .into_iter()
        .find(|entry| entry.id == entry_id)
        .ok_or_else(|| format!("流程条目不存在：{entry_id}"))?;
    let injection = schedule_injection(dirs)?.join("\n\n");
    let compose = |command: String| {
        if injection.is_empty() {
            command
        } else {
            format!("{command}\n\n{injection}")
        }
    };
    match entry.kind {
        FlowKind::Skill => Ok(ManagementCommand::StartSession {
            name: entry.title,
            cwd: entry.cwd,
            prompt: compose(format!("/skill:{}", entry.name)),
            model: String::new(),
            thinking: String::new(),
            mode: String::new(),
            attachments: Vec::new(),
            run_id: String::new(),
        }),
        FlowKind::Command => Ok(ManagementCommand::StartSession {
            name: entry.title,
            cwd: entry.cwd,
            prompt: compose(format!("/{}", entry.name)),
            model: String::new(),
            thinking: String::new(),
            mode: String::new(),
            attachments: Vec::new(),
            run_id: String::new(),
        }),
        FlowKind::Workflow => {
            Err("原生桌面尚无 Rust 工作流编译/执行 API；现有实现位于 Tauri 层，不能直接执行".into())
        }
        FlowKind::Schedule => run_schedule_now(dirs, &entry.name),
    }
}

#[derive(Clone, Debug)]
struct CronFields {
    minutes: BTreeSet<u32>,
    hours: BTreeSet<u32>,
    days: BTreeSet<u32>,
    months: BTreeSet<u32>,
    weekdays: BTreeSet<u32>,
    dom_star: bool,
    dow_star: bool,
}

fn parse_field(field: &str, min: u32, max: u32) -> Result<BTreeSet<u32>, String> {
    if field.is_empty() {
        return Err("cron 字段为空".into());
    }
    let mut values = BTreeSet::new();
    for part in field.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => {
                let step: u32 = step
                    .parse()
                    .map_err(|_| format!("非法 cron 步进：{part}"))?;
                if step == 0 {
                    return Err("cron 步进必须大于 0".into());
                }
                (range, step)
            }
            None => (part, 1),
        };
        let (from, to) = if range == "*" {
            (min, max)
        } else if let Some((from, to)) = range.split_once('-') {
            let from: u32 = from
                .parse()
                .map_err(|_| format!("非法 cron 范围：{part}"))?;
            let to: u32 = to.parse().map_err(|_| format!("非法 cron 范围：{part}"))?;
            if from > to {
                return Err(format!("cron 范围倒置：{part}"));
            }
            (from, to)
        } else {
            let value: u32 = range
                .parse()
                .map_err(|_| format!("非法 cron 数值：{part}"))?;
            (value, if part.contains('/') { max } else { value })
        };
        if from < min || to > max {
            return Err(format!("cron 值越界：{part}"));
        }
        values.extend((from..=to).step_by(step as usize));
    }
    Ok(values)
}

fn parse_cron(expression: &str) -> Result<CronFields, String> {
    let parts: Vec<&str> = expression.split_whitespace().collect();
    if parts.len() != 5 {
        return Err("cron 必须包含 5 个字段".into());
    }
    let weekdays = parse_field(parts[4], 0, 7)?;
    Ok(CronFields {
        minutes: parse_field(parts[0], 0, 59)?,
        hours: parse_field(parts[1], 0, 23)?,
        days: parse_field(parts[2], 1, 31)?,
        months: parse_field(parts[3], 1, 12)?,
        weekdays: weekdays
            .into_iter()
            .map(|day| if day == 7 { 0 } else { day })
            .collect(),
        dom_star: parts[2].starts_with('*'),
        dow_star: parts[4].starts_with('*'),
    })
}

fn matches_day(fields: &CronFields, date: NaiveDate) -> bool {
    let dom = fields.days.contains(&date.day());
    let dow = fields
        .weekdays
        .contains(&date.weekday().num_days_from_sunday());
    if fields.dom_star || fields.dow_star {
        dom && dow
    } else {
        dom || dow
    }
}

/// 本地时间、严格晚于 after_ms 的下一分钟触发点；四年内无解报错。
/// 按月/日/时/分跳转而不是逐分钟扫描：`0 0 29 2 *` 这类稀有组合也能一次跳过整月。
pub fn cron_next(dirs: &AppDirs, cron: &str, after_ms: i64) -> Result<i64, String> {
    let _ = dirs;
    let fields = parse_cron(cron)?;
    let after = (&chrono::Local)
        .timestamp_millis_opt(after_ms)
        .single()
        .ok_or_else(|| format!("cron 起始时间越界：{after_ms}"))?
        .naive_local();
    let limit = after
        .checked_add_signed(chrono::Duration::days(366 * 4))
        .ok_or("cron 搜索时间越界")?;
    let mut candidate = after + chrono::Duration::minutes(1);
    candidate = candidate
        .with_nanosecond(0)
        .ok_or("cron 时间规范化失败")?
        .with_second(0)
        .ok_or("cron 时间规范化失败")?;
    while candidate <= limit {
        if !fields.months.contains(&candidate.month()) {
            candidate = first_day_of_next_month(candidate)?;
            continue;
        }
        if !matches_day(&fields, candidate.date()) {
            candidate = next_day_midnight(candidate)?;
            continue;
        }
        if !fields.hours.contains(&candidate.hour()) {
            candidate = match fields.hours.range(candidate.hour()..).next().copied() {
                Some(hour) => candidate
                    .date()
                    .and_hms_opt(hour, 0, 0)
                    .ok_or("cron 时间规范化失败")?,
                None => next_day_midnight(candidate)?,
            };
            continue;
        }
        if !fields.minutes.contains(&candidate.minute()) {
            candidate = match fields.minutes.range(candidate.minute()..).next().copied() {
                Some(minute) => candidate
                    .date()
                    .and_hms_opt(candidate.hour(), minute, 0)
                    .ok_or("cron 时间规范化失败")?,
                None => {
                    let next = candidate + chrono::Duration::hours(1);
                    next.date()
                        .and_hms_opt(next.hour(), 0, 0)
                        .ok_or("cron 时间规范化失败")?
                }
            };
            continue;
        }
        return candidate
            .and_local_timezone(chrono::Local)
            .single()
            .map(|time| time.timestamp_millis())
            .ok_or_else(|| "cron 时间无法映射到本地时区".into());
    }
    Err("cron 四年内没有触发点".into())
}

fn first_day_of_next_month(current: NaiveDateTime) -> Result<NaiveDateTime, String> {
    let (year, month) = if current.month() == 12 {
        (current.year() + 1, 1)
    } else {
        (current.year(), current.month() + 1)
    };
    NaiveDate::from_ymd_opt(year, month, 1)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .ok_or_else(|| "cron 时间规范化失败".into())
}

fn next_day_midnight(current: NaiveDateTime) -> Result<NaiveDateTime, String> {
    (current.date() + chrono::Duration::days(1))
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| "cron 时间规范化失败".into())
}

/// 接下来 count 次触发时刻（升序）；中途无解时返回已得部分。
pub fn cron_next_n(dirs: &AppDirs, cron: &str, after_ms: i64, count: usize) -> Vec<i64> {
    let mut result = Vec::with_capacity(count);
    let mut cursor = after_ms;
    for _ in 0..count {
        match cron_next(dirs, cron, cursor) {
            Ok(next) => {
                result.push(next);
                cursor = next;
            }
            Err(_) => break,
        }
    }
    result
}

fn weekday_label(day: u32) -> &'static str {
    match day {
        1 => "周一",
        2 => "周二",
        3 => "周三",
        4 => "周四",
        5 => "周五",
        6 => "周六",
        _ => "周日",
    }
}

fn is_full_range(values: &BTreeSet<u32>, min: u32, max: u32) -> bool {
    values.len() as u32 == max - min + 1
        && values.first() == Some(&min)
        && values.last() == Some(&max)
}

/// 人类可读的 cron 描述，文案与 Tauri 版 `cronDescribeKey` 对齐；解析失败回落原表达式。
pub fn cron_describe(cron: &str) -> String {
    let Ok(fields) = parse_cron(cron) else {
        return cron.trim().to_string();
    };
    let time = format!(
        "{:02}:{:02}",
        fields.hours.first().copied().unwrap_or(0),
        fields.minutes.first().copied().unwrap_or(0)
    );
    let month_full = is_full_range(&fields.months, 1, 12);
    let single_time = fields.minutes.len() == 1 && fields.hours.len() == 1;
    if single_time {
        if fields.dom_star && fields.dow_star && month_full {
            return format!("每天 {time}");
        }
        if !fields.dom_star && fields.dow_star && fields.days.len() == 1 && month_full {
            return format!("每月{}日 {time}", fields.days.first().copied().unwrap_or(1));
        }
        if fields.dom_star && !fields.dow_star && month_full {
            let weekdays: Vec<u32> = fields.weekdays.iter().copied().collect();
            if weekdays.len() == 5 && weekdays.iter().all(|day| (1..=5).contains(day)) {
                return format!("工作日 {time}");
            }
            if weekdays.len() == 1 {
                return format!("每周{} {time}", weekday_label(weekdays[0]));
            }
            if weekdays.len() > 1 {
                let days = weekdays
                    .iter()
                    .map(|day| weekday_label(*day))
                    .collect::<Vec<_>>()
                    .join("/");
                return format!("每周{days} {time}");
            }
        }
        if !fields.dom_star
            && !fields.dow_star
            && fields.months.len() == 1
            && fields.days.len() == 1
            && fields.weekdays.len() == 1
        {
            return format!(
                "每年{}月{}日 {time}",
                fields.months.first().copied().unwrap_or(1),
                fields.days.first().copied().unwrap_or(1)
            );
        }
    }
    if fields.minutes.len() == 1 && is_full_range(&fields.hours, 0, 23) {
        return format!(
            "每小时第 {} 分",
            fields.minutes.first().copied().unwrap_or(0)
        );
    }
    if fields.minutes.len() > 1 {
        let values: Vec<u32> = fields.minutes.iter().copied().collect();
        let gap = values[1] - values[0];
        let even = values.windows(2).all(|pair| pair[1] - pair[0] == gap);
        if even && gap > 0 && values[0] == 0 {
            return format!("每 {gap} 分钟");
        }
    }
    format!("自定义（{}）", cron.trim())
}

/// 只改启用状态，保留任务其余字段。
pub fn set_schedule_enabled(dirs: &AppDirs, id: &str, enabled: bool) -> Result<(), String> {
    let mut state = load_schedules(dirs)?;
    let task = state
        .tasks
        .iter_mut()
        .find(|task| task.id == id)
        .ok_or_else(|| format!("定时任务不存在：{id}"))?;
    task.enabled = enabled;
    save_schedules(dirs, &state)
}

/// 应用启动时收尾上次进程遗留的 Running 记录，避免卡片永久显示「运行中」。
pub fn reap_interrupted_runs(dirs: &AppDirs) -> Result<usize, String> {
    let mut state = load_schedules(dirs)?;
    let now = now_ms();
    let mut count = 0;
    for run in &mut state.runs {
        if run.status == ScheduleRunStatus::Running {
            run.status = ScheduleRunStatus::Skipped;
            run.ended_at = now;
            run.error = "应用退出时中断".into();
            count += 1;
        }
    }
    for task in &mut state.idle_tasks {
        if task.status == IdleTaskStatus::Running {
            task.status = IdleTaskStatus::Failed;
            task.ended_at = now;
            task.error = "应用退出时中断".into();
            count += 1;
        }
    }
    if count > 0 {
        save_schedules(dirs, &state)?;
    }
    Ok(count)
}

/// 缺失文件按 Web 默认值处理；损坏文件仍为错误。
pub fn default_flows() -> FlowLibraryState {
    serde_json::from_value(default_data("flow-library")).unwrap_or_else(|error| {
        log::error!("解析默认流程库失败：{error}");
        FlowLibraryState::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let dirs = AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        (temp, dirs)
    }

    fn ms(text: &str) -> i64 {
        (&chrono::Local)
            .from_local_datetime(&NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap())
            .single()
            .expect("测试时间必须可映射到本地时区")
            .timestamp_millis()
    }

    #[test]
    fn cron_boundaries_lists_ranges_steps_and_sunday() {
        let (_temp, dirs) = dirs();
        assert_eq!(
            cron_next(&dirs, "*/15 9-10 * * 1-5", ms("2026-01-05 09:07:59")).unwrap(),
            ms("2026-01-05 09:15:00")
        );
        assert_eq!(
            cron_next(&dirs, "0 0 13 * 5", ms("2026-01-13 00:00:00")).unwrap(),
            ms("2026-01-16 00:00:00")
        );
        assert_eq!(
            cron_next(&dirs, "0 0 * * 7", ms("2026-01-04 00:00:00")).unwrap(),
            ms("2026-01-11 00:00:00")
        );
        assert_eq!(
            cron_next(&dirs, "0 0 29 2 *", ms("2025-03-01 00:00:00")).unwrap(),
            ms("2028-02-29 00:00:00")
        );
        assert_eq!(
            cron_next(&dirs, "1,5,9 0 * * *", ms("2026-01-01 00:05:00")).unwrap(),
            ms("2026-01-01 00:09:00")
        );
        assert!(cron_next(&dirs, "0 0 31 2 *", 0).is_err());
    }

    #[test]
    fn simultaneous_claims_have_distinct_run_ids() {
        let (_temp, dirs) = dirs();
        for id in ["first", "second"] {
            upsert_schedule(
                &dirs,
                ScheduleTask {
                    id: id.into(),
                    cron: "* * * * *".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let claimed = claim_due(&dirs, ms("2026-01-01 00:05:00")).unwrap();
        assert_eq!(claimed.len(), 2);
        let run_ids: Vec<String> = claimed
            .into_iter()
            .map(|(_, command)| match command {
                ManagementCommand::StartSession { run_id, .. } => run_id,
                ManagementCommand::Skipped { run_id, .. } => run_id,
                ManagementCommand::Failed { run_id, .. } => run_id,
            })
            .collect();
        let unique: std::collections::HashSet<&String> = run_ids.iter().collect();
        assert_eq!(unique.len(), run_ids.len());
    }

    #[test]
    fn failed_injection_is_persisted_and_claimed() {
        let (_temp, dirs) = dirs();
        upsert_schedule(
            &dirs,
            ScheduleTask {
                id: "bad".into(),
                cron: "* * * * *".into(),
                enabled: true,
                prompt: "hi".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let root = dirs.data_dir().join("ompdesktop");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("ompdesktop-personas.json"), b"{broken").unwrap();
        let now = ms("2026-01-01 00:05:00");
        let claimed = claim_due(&dirs, now).unwrap();
        assert_eq!(claimed.len(), 1);
        assert!(matches!(
            &claimed[0].1,
            ManagementCommand::Failed { schedule_id, error, .. }
                if schedule_id == "bad" && !error.is_empty()
        ));
        let state = load_schedules(&dirs).unwrap();
        assert_eq!(state.runs.len(), 1);
        assert_eq!(state.runs[0].status, ScheduleRunStatus::Failed);
        assert_eq!(state.tasks[0].last_fired_at, now);
        assert!(claim_due(&dirs, now).unwrap().is_empty());
    }

    #[test]
    fn cron_rejects_invalid_expressions() {
        let (_temp, dirs) = dirs();
        for expression in [
            "* * * *",
            "60 * * * *",
            "*/0 * * * *",
            "5-2 * * * *",
            "a * * * *",
            "0 0 0 * *",
            "0 0 * * 8",
            "0 0 * * * *",
        ] {
            assert!(cron_next(&dirs, expression, 0).is_err(), "{expression}");
        }
    }

    #[test]
    fn schedules_accept_web_modes_without_rewriting_stored_values() {
        let (temp, dirs) = dirs();
        let path = omp_core::app_state::domain_path(&dirs, "schedules").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{
                "schemaVersion": 1,
                "data": {
                    "tasks": [{
                        "id": "s1", "name": "Web task", "cwd": "F:/demo",
                        "cron": "0 9 * * *", "prompt": "hi", "mode": "full"
                    }],
                    "runs": []
                }
            }"#,
        )
        .unwrap();
        let state = load_schedules(&dirs).unwrap();
        assert_eq!(state.tasks[0].mode, "full");
        assert_eq!(schedule_mode_label(&state.tasks[0].mode), "完全");
        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["data"]["tasks"][0]["mode"], "full");
        save_schedules(&dirs, &state).unwrap();
        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["data"]["tasks"][0]["mode"], "full");
        drop(temp);
    }

    #[test]
    fn schedules_round_trip_and_due_is_read_only() {
        let (_temp, dirs) = dirs();
        assert!(load_schedules(&dirs).unwrap().tasks.is_empty());
        let now = ms("2026-01-05 09:15:00");
        let task = ScheduleTask {
            id: "s1".into(),
            name: "早会".into(),
            cwd: "F:/demo".into(),
            cron: "*/15 9-10 * * 1-5".into(),
            prompt: "hi".into(),
            model: "p/m".into(),
            thinking: "high".into(),
            mode: "agent".into(),
            attachments: vec!["F:/a.txt".into()],
            enabled: true,
            created_at: now,
            last_fired_at: 0,
        };
        upsert_schedule(&dirs, task.clone()).unwrap();
        assert_eq!(list_schedules(&dirs).unwrap(), vec![task.clone()]);
        let due_items = due(&dirs, now + 60_000).unwrap();
        assert_eq!(due_items.len(), 1);
        assert_eq!(due_items[0].scheduled_at, now);
        assert!(load_schedules(&dirs).unwrap().runs.is_empty());
        let command = run_schedule_now(&dirs, "s1").unwrap();
        assert!(
            matches!(command, ManagementCommand::StartSession { run_id, .. } if !run_id.is_empty())
        );
        assert_eq!(load_schedules(&dirs).unwrap().runs.len(), 1);
        remove_schedule(&dirs, "s1").unwrap();
        assert!(load_schedules(&dirs).unwrap().runs.is_empty());
    }

    #[test]
    fn flows_default_corruption_and_round_trip() {
        let (_temp, dirs) = dirs();
        assert_eq!(load_flows(&dirs).unwrap(), default_flows());
        let mut state = load_flows(&dirs).unwrap();
        state.entries.push(FlowEntry {
            id: "skill:user:demo".into(),
            kind: FlowKind::Skill,
            name: "demo".into(),
            title: "示例".into(),
            description: "说明".into(),
            scope: FlowScope::User,
            uses: 3,
            last_used_at: 12,
            created_at: 1,
            updated_at: 2,
            source: "adopted".into(),
            ..Default::default()
        });
        save_flows(&dirs, &state).unwrap();
        assert_eq!(list_flows(&dirs).unwrap(), state.entries);
        let path = omp_core::app_state::domain_path(&dirs, "flow-library").unwrap();
        std::fs::write(path, "{").unwrap();
        assert!(load_flows(&dirs).is_err());
    }

    #[test]
    fn claimed_due_run_finishes_and_does_not_repeat() {
        let (_temp, dirs) = dirs();
        let now = ms("2026-01-01 00:05:00");
        let task = ScheduleTask {
            id: "s".into(),
            cron: "* * * * *".into(),
            enabled: true,
            ..Default::default()
        };
        upsert_schedule(&dirs, task).unwrap();
        let claimed = claim_due(&dirs, now).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].0.scheduled_at, now - 60_000);
        assert!(claim_due(&dirs, now).unwrap().is_empty());
        let crate::management::ManagementCommand::StartSession { run_id, .. } = &claimed[0].1
        else {
            unreachable!()
        };
        finish_schedule_run(&dirs, run_id, "real-session", true, "").unwrap();
        let runs = load_schedules(&dirs).unwrap().runs;
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].status, ScheduleRunStatus::Succeeded);
        assert_eq!(runs[0].session_id, "real-session");
        assert!(runs[0].ended_at >= now);
        finish_schedule_run(&dirs, run_id, "", false, "模型失败").unwrap();
        assert_eq!(
            load_schedules(&dirs).unwrap().runs[0].status,
            ScheduleRunStatus::Succeeded
        );
    }

    #[test]
    fn schedule_runs_keep_only_latest_ten() {
        let (temp, dirs) = dirs();
        let runs: Vec<Value> = (0..12)
            .map(|index| {
                serde_json::json!({
                    "id": format!("run-{index}"),
                    "scheduleId": "s",
                    "sessionId": "",
                    "trigger": "cron",
                    "startedAt": 1_000 + index,
                    "endedAt": 2_000 + index,
                    "status": "succeeded",
                    "error": ""
                })
            })
            .collect();
        let path = omp_core::app_state::domain_path(&dirs, "schedules").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            serde_json::json!({
                "schemaVersion": 1,
                "data": {
                    "tasks": [{
                        "id": "s", "name": "任务", "cwd": "F:/demo",
                        "cron": "0 9 * * *", "prompt": "hi", "enabled": true
                    }],
                    "runs": runs
                }
            })
            .to_string(),
        )
        .unwrap();
        let state = load_schedules(&dirs).unwrap();
        assert_eq!(state.runs.len(), RUNS_PER_SCHEDULE);
        let kept: Vec<&str> = state.runs.iter().map(|run| run.id.as_str()).collect();
        assert!(!kept.contains(&"run-0"));
        assert!(!kept.contains(&"run-1"));
        assert!(kept.contains(&"run-2"));
        assert!(kept.contains(&"run-11"));
        save_schedules(&dirs, &state).unwrap();
        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            raw["data"]["runs"].as_array().unwrap().len(),
            RUNS_PER_SCHEDULE
        );
        drop(temp);
    }

    #[test]
    fn disabled_or_future_schedules_are_not_due() {
        let (_temp, dirs) = dirs();
        let mut task = ScheduleTask {
            id: "s".into(),
            cron: "* * * * *".into(),
            enabled: false,
            ..Default::default()
        };
        upsert_schedule(&dirs, task.clone()).unwrap();
        assert!(due(&dirs, ms("2026-01-01 00:05:00")).unwrap().is_empty());
        task.enabled = true;
        task.last_fired_at = ms("2026-01-01 00:05:00");
        upsert_schedule(&dirs, task).unwrap();
        assert!(due(&dirs, ms("2026-01-01 00:05:30")).unwrap().is_empty());
    }

    fn scan_next(fields: &CronFields, after: NaiveDateTime) -> Option<NaiveDateTime> {
        let mut candidate = after + chrono::Duration::minutes(1);
        candidate = candidate
            .with_second(0)
            .unwrap()
            .with_nanosecond(0)
            .unwrap();
        let limit = after + chrono::Duration::days(366 * 4);
        while candidate <= limit {
            if fields.months.contains(&candidate.month())
                && matches_day(fields, candidate.date())
                && fields.hours.contains(&candidate.hour())
                && fields.minutes.contains(&candidate.minute())
            {
                return Some(candidate);
            }
            candidate += chrono::Duration::minutes(1);
        }
        None
    }

    fn local_minute(value: i64) -> String {
        (&chrono::Local)
            .timestamp_millis_opt(value)
            .single()
            .unwrap()
            .naive_local()
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }

    #[test]
    fn jump_search_matches_minute_scan() {
        let (_temp, dirs) = dirs();
        for (cron, start) in [
            ("*/15 9-10 * * 1-5", "2026-01-05 09:07:59"),
            ("0 0 13 * 5", "2026-01-13 00:00:00"),
            ("0 0 * * 7", "2026-01-04 00:00:00"),
            ("0 0 29 2 *", "2025-03-01 00:00:00"),
            ("1,5,9 0 * * *", "2026-01-01 00:05:00"),
            ("30 23 31 12 *", "2026-01-01 00:00:00"),
            ("0 */6 * * *", "2026-02-10 05:10:00"),
            ("5-20/5 8 * * *", "2026-02-10 08:07:00"),
        ] {
            let fields = parse_cron(cron).unwrap();
            let after = NaiveDateTime::parse_from_str(start, "%Y-%m-%d %H:%M:%S").unwrap();
            let expected = scan_next(&fields, after).unwrap();
            let actual = local_minute(cron_next(&dirs, cron, ms(start)).unwrap());
            assert_eq!(
                actual,
                expected.format("%Y-%m-%d %H:%M").to_string(),
                "{cron} from {start}"
            );
        }
    }

    #[test]
    fn cron_describe_matches_tauri_phrases() {
        assert_eq!(cron_describe("0 9 * * *"), "每天 09:00");
        assert_eq!(cron_describe("30 8 * * 1-5"), "工作日 08:30");
        assert_eq!(cron_describe("0 9 * * 1"), "每周周一 09:00");
        assert_eq!(cron_describe("0 9 * * 1,3,5"), "每周周一/周三/周五 09:00");
        assert_eq!(cron_describe("0 9 * * 7"), "每周周日 09:00");
        assert_eq!(cron_describe("15 10 5 * *"), "每月5日 10:15");
        assert_eq!(cron_describe("0 8 1 6 1"), "每年6月1日 08:00");
        assert_eq!(cron_describe("7 * * * *"), "每小时第 7 分");
        assert_eq!(cron_describe("*/15 * * * *"), "每 15 分钟");
        assert_eq!(cron_describe("0 9 1,15 * *"), "自定义（0 9 1,15 * *）");
        assert_eq!(cron_describe("bad"), "bad");
    }

    #[test]
    fn cron_next_n_lists_upcoming_five() {
        let (_temp, dirs) = dirs();
        let next = cron_next_n(&dirs, "0 9 * * *", ms("2026-01-01 10:00:00"), 5);
        let formatted: Vec<String> = next.into_iter().map(local_minute).collect();
        assert_eq!(
            formatted,
            [
                "2026-01-02 09:00",
                "2026-01-03 09:00",
                "2026-01-04 09:00",
                "2026-01-05 09:00",
                "2026-01-06 09:00",
            ]
        );
    }

    #[test]
    fn set_schedule_enabled_keeps_other_fields() {
        let (_temp, dirs) = dirs();
        let task = ScheduleTask {
            id: "s".into(),
            name: "任务".into(),
            cwd: "F:/demo".into(),
            cron: "0 9 * * *".into(),
            prompt: "hi".into(),
            enabled: true,
            ..Default::default()
        };
        upsert_schedule(&dirs, task).unwrap();
        set_schedule_enabled(&dirs, "s", false).unwrap();
        let stored = list_schedules(&dirs).unwrap();
        assert!(!stored[0].enabled);
        assert_eq!(stored[0].name, "任务");
        assert_eq!(stored[0].cron, "0 9 * * *");
        assert!(set_schedule_enabled(&dirs, "missing", true).is_err());
    }

    #[test]
    fn run_schedule_now_records_skipped_when_already_running() {
        let (_temp, dirs) = dirs();
        let task = ScheduleTask {
            id: "s".into(),
            name: "任务".into(),
            cwd: "F:/demo".into(),
            cron: "0 9 * * *".into(),
            prompt: "hi".into(),
            enabled: true,
            ..Default::default()
        };
        upsert_schedule(&dirs, task).unwrap();
        let first = run_schedule_now(&dirs, "s").unwrap();
        let ManagementCommand::StartSession { run_id, .. } = first else {
            unreachable!("首次触发应启动会话")
        };
        let second = run_schedule_now(&dirs, "s").unwrap();
        let ManagementCommand::Skipped { run_id: skip_id, reason, schedule_id } = second else {
            unreachable!("运行中重入应返回 Skipped")
        };
        assert_eq!(schedule_id, "s");
        assert!(reason.contains("跳过"));
        let runs = load_schedules(&dirs).unwrap().runs;
        assert_eq!(runs.len(), 2);
        let skipped = runs.iter().find(|run| run.id == skip_id).unwrap();
        assert_eq!(skipped.status, ScheduleRunStatus::Skipped);
        assert!(skipped.ended_at >= skipped.started_at);
        assert!(skipped.error.contains("跳过"));
        finish_schedule_run(&dirs, &run_id, "sess", true, "").unwrap();
        assert!(matches!(
            run_schedule_now(&dirs, "s").unwrap(),
            ManagementCommand::StartSession { .. }
        ));
    }

    #[test]
    fn schedule_prompt_injects_persona_and_language() {
        let (_temp, dirs) = dirs();
        let root = dirs.data_dir().join("ompdesktop");
        let mut state = serde_json::Map::new();
        state.insert("activeId".into(), serde_json::json!("p1"));
        state.insert(
            "personas".into(),
            serde_json::json!([{
                "id": "p1",
                "name": "严谨助手",
                "body": "回答必须给出依据。",
                "source": "manual",
                "enabled": true
            }]),
        );
        prompt_data::save_personas(&root, state).unwrap();
        let task = ScheduleTask {
            id: "s".into(),
            name: "任务".into(),
            cwd: "F:/demo".into(),
            cron: "0 9 * * *".into(),
            prompt: "日报正文".into(),
            enabled: true,
            ..Default::default()
        };
        upsert_schedule(&dirs, task).unwrap();
        let ManagementCommand::StartSession { prompt, .. } = run_schedule_now(&dirs, "s").unwrap()
        else {
            unreachable!()
        };
        assert!(prompt.contains("回答必须给出依据"), "{prompt}");
        assert!(prompt.contains(language_injection_segment("auto")), "{prompt}");
        assert!(prompt.ends_with("日报正文"), "{prompt}");
        assert!(language_injection_segment("zh").contains("待办条目"));
        assert!(language_injection_segment("zh").contains("简体中文"));
        assert!(language_injection_segment("en").contains("todo items"));
        assert!(language_injection_segment("auto").contains("与用户输入相同的语言"));
    }

    #[test]
    fn reap_interrupted_runs_closes_stale_running() {
        let (_temp, dirs) = dirs();
        let task = ScheduleTask {
            id: "s".into(),
            name: "任务".into(),
            cwd: "F:/demo".into(),
            cron: "0 9 * * *".into(),
            prompt: "hi".into(),
            enabled: true,
            ..Default::default()
        };
        upsert_schedule(&dirs, task).unwrap();
        let ManagementCommand::StartSession { .. } = run_schedule_now(&dirs, "s").unwrap() else {
            unreachable!()
        };
        assert_eq!(reap_interrupted_runs(&dirs).unwrap(), 1);
        let runs = load_schedules(&dirs).unwrap().runs;
        assert_eq!(runs[0].status, ScheduleRunStatus::Skipped);
        assert_eq!(runs[0].error, "应用退出时中断");
        assert!(runs[0].ended_at > 0);
        assert_eq!(reap_interrupted_runs(&dirs).unwrap(), 0);
    }

    fn idle_task(id: &str, created_at: i64) -> IdleTask {
        IdleTask {
            id: id.into(),
            name: format!("任务 {id}"),
            cwd: "F:/demo".into(),
            prompt: format!("执行 {id}"),
            created_at,
            ..Default::default()
        }
    }

    #[test]
    fn idle_task_round_trip_merge_and_badge_counts() {
        let (_temp, dirs) = dirs();
        let task = idle_task("idle-a", 100);
        upsert_idle_task(&dirs, task.clone()).unwrap();
        let state = load_schedules(&dirs).unwrap();
        assert_eq!(state.idle_tasks.len(), 1);
        assert_eq!(idle_badge_counts(&state), (1, 0));
        // 更新只改内容字段，服务端字段保留
        let mut update = task.clone();
        update.name = "改名".into();
        update.status = IdleTaskStatus::Succeeded;
        update.result = "外部伪造".into();
        update.paused = true;
        upsert_idle_task(&dirs, update).unwrap();
        let stored = load_schedules(&dirs).unwrap().idle_tasks[0].clone();
        assert_eq!(stored.name, "改名");
        assert_eq!(stored.status, IdleTaskStatus::Pending);
        assert_eq!(stored.result, "");
        assert!(stored.paused);
        assert_eq!(idle_badge_counts(&load_schedules(&dirs).unwrap()), (0, 0));
    }

    #[test]
    fn claim_idle_tasks_runs_in_order_skips_paused_and_respects_limit() {
        let (_temp, dirs) = dirs();
        upsert_idle_task(&dirs, idle_task("idle-2", 200)).unwrap();
        upsert_idle_task(&dirs, idle_task("idle-1", 100)).unwrap();
        let mut paused = idle_task("idle-0", 50);
        paused.paused = true;
        upsert_idle_task(&dirs, paused).unwrap();
        upsert_idle_task(&dirs, idle_task("idle-3", 300)).unwrap();
        let commands = claim_idle_tasks(&dirs, 0).unwrap();
        assert_eq!(commands.len(), 3);
        let run_ids: Vec<String> = commands
            .into_iter()
            .map(|command| match command {
                ManagementCommand::StartSession { run_id, .. } => run_id,
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(run_ids, vec!["idle-1", "idle-2", "idle-3"]);
        let state = load_schedules(&dirs).unwrap();
        let status_of = |id: &str| {
            state
                .idle_tasks
                .iter()
                .find(|task| task.id == id)
                .map(|task| task.status)
        };
        assert_eq!(status_of("idle-0"), Some(IdleTaskStatus::Pending));
        assert_eq!(status_of("idle-1"), Some(IdleTaskStatus::Running));
        assert!(claim_idle_tasks(&dirs, 3).unwrap().is_empty());
    }

    #[test]
    fn idle_task_finish_result_and_reap() {
        let (_temp, dirs) = dirs();
        upsert_idle_task(&dirs, idle_task("idle-a", 100)).unwrap();
        let ManagementCommand::StartSession { run_id, .. } =
            run_idle_task_now(&dirs, "idle-a").unwrap()
        else {
            panic!("应返回 StartSession")
        };
        assert_eq!(run_id, "idle-a");
        finish_idle_task_run(&dirs, "idle-a", "sess-1", true, "", "最终输出").unwrap();
        let stored = load_schedules(&dirs).unwrap().idle_tasks[0].clone();
        assert_eq!(stored.status, IdleTaskStatus::Succeeded);
        assert_eq!(stored.session_id, "sess-1");
        assert_eq!(stored.result, "最终输出");
        assert!(stored.ended_at > 0);
        assert_eq!(idle_badge_counts(&load_schedules(&dirs).unwrap()), (0, 1));
        // 已结束的收尾幂等
        finish_idle_task_run(&dirs, "idle-a", "", false, "失败", "").unwrap();
        assert_eq!(
            load_schedules(&dirs).unwrap().idle_tasks[0].status,
            IdleTaskStatus::Succeeded
        );
        // 归档后不再计入徽标
        let mut archived = load_schedules(&dirs).unwrap().idle_tasks[0].clone();
        archived.archived = true;
        upsert_idle_task(&dirs, archived).unwrap();
        assert_eq!(idle_badge_counts(&load_schedules(&dirs).unwrap()), (0, 0));
        // 自定义 id 的闲时任务也能被统一收尾入口识别
        upsert_idle_task(&dirs, idle_task("custom", 300)).unwrap();
        run_idle_task_now(&dirs, "custom").unwrap();
        finish_management_run(&dirs, "custom", "sess-2", true, "", "结果").unwrap();
        let custom = load_schedules(&dirs)
            .unwrap()
            .idle_tasks
            .into_iter()
            .find(|task| task.id == "custom")
            .unwrap();
        assert_eq!(custom.status, IdleTaskStatus::Succeeded);
        assert_eq!(custom.result, "结果");
        // 崩溃遗留 Running 由 reap 收口
        upsert_idle_task(&dirs, idle_task("idle-b", 200)).unwrap();
        run_idle_task_now(&dirs, "idle-b").unwrap();
        assert_eq!(reap_interrupted_runs(&dirs).unwrap(), 1);
        let state = load_schedules(&dirs).unwrap();
        let b = state.idle_tasks.iter().find(|task| task.id == "idle-b").unwrap();
        assert_eq!(b.status, IdleTaskStatus::Failed);
        assert_eq!(b.error, "应用退出时中断");
    }

    #[test]
    fn remove_idle_task_and_clamp_result() {
        let (_temp, dirs) = dirs();
        upsert_idle_task(&dirs, idle_task("idle-a", 100)).unwrap();
        remove_idle_task(&dirs, "idle-a").unwrap();
        assert!(load_schedules(&dirs).unwrap().idle_tasks.is_empty());
        assert!(remove_idle_task(&dirs, "idle-a").is_err());
        let long: String = "字".repeat(IDLE_RESULT_LIMIT + 10);
        let clamped = clamp_idle_result(&long);
        assert!(clamped.ends_with("已截断）"));
        assert!(clamp_idle_result("短").eq("短"));
    }
}
