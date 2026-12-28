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

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SchedulesState {
    #[serde(default)]
    pub tasks: Vec<ScheduleTask>,
    #[serde(default)]
    pub runs: Vec<ScheduleRunRecord>,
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

/// 输出语言注入段；未知值按跟随用户输入处理。
pub fn language_injection_segment(output_language: &str) -> &'static str {
    match output_language {
        "zh" => "【语言要求】请始终使用简体中文回复。",
        "en" => "【语言要求】Always respond in English.",
        _ => "【语言要求】请使用与用户输入相同的语言回复。",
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

pub fn load_schedules(dirs: &AppDirs) -> Result<SchedulesState, String> {
    serde_json::from_value(read_data_or_default(dirs, "schedules")?)
        .map_err(|error| format!("解析定时任务失败：{error}"))
}

pub fn save_schedules(dirs: &AppDirs, state: &SchedulesState) -> Result<(), String> {
    write_data(dirs, "schedules", serde_json::to_value(state).unwrap())
}

pub fn list_schedules(dirs: &AppDirs) -> Result<Vec<ScheduleTask>, String> {
    Ok(load_schedules(dirs)?.tasks)
}

pub fn load_flows(dirs: &AppDirs) -> Result<FlowLibraryState, String> {
    serde_json::from_value(read_data_or_default(dirs, "flow-library")?)
        .map_err(|error| format!("解析流程库失败：{error}"))
}

pub fn save_flows(dirs: &AppDirs, state: &FlowLibraryState) -> Result<(), String> {
    write_data(dirs, "flow-library", serde_json::to_value(state).unwrap())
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
        if ids.len() > 50 {
            ids.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, id) in ids.into_iter().skip(50) {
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
    if count > 0 {
        save_schedules(dirs, &state)?;
    }
    Ok(count)
}

/// 缺失文件按 Web 默认值处理；损坏文件仍为错误。
pub fn default_flows() -> FlowLibraryState {
    serde_json::from_value(default_data("flow-library")).expect("默认流程库格式必须有效")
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
        assert_eq!(
            language_injection_segment("zh"),
            "【语言要求】请始终使用简体中文回复。"
        );
        assert_eq!(
            language_injection_segment("en"),
            "【语言要求】Always respond in English."
        );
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
}
