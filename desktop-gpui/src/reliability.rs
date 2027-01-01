use crate::settings::reliability::{
    AutoSwitchData, AutoSwitchKind, AutoSwitchLog, AutoSwitchRule, FallbackChainEntry,
    FallbackMode, FallbackWindow, ReliabilitySettings,
};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use omp_core::regex::Regex;
use omp_core::session_transcript::TranscriptMessage;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default)]
pub struct RetryPolicy;

impl RetryPolicy {
    pub fn normalize_error_codes(codes: Vec<u16>) -> Vec<u16> {
        codes
            .into_iter()
            .filter(|code| (100..=599).contains(code))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn normalize_block_rules(rules: Vec<String>) -> Vec<String> {
        rules
            .into_iter()
            .map(|rule| rule.trim().to_lowercase())
            .filter(|rule| !rule.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn match_block_rule(text: &str, rule: &str) -> bool {
        let rule = rule.trim();
        if rule.is_empty() {
            return false;
        }
        if rule.starts_with('/') {
            let Some(end) = rule[1..].rfind('/') else {
                return false;
            };
            let end = end + 1;
            let flags = &rule[end + 1..];
            if flags.chars().any(|flag| !matches!(flag, 'i' | 'g' | 'y')) {
                return false;
            }
            let pattern = format!("(?i){}", &rule[1..end]);
            return Regex::new(&pattern).is_ok_and(|regex| regex.is_match(text));
        }
        text.to_lowercase().contains(&rule.to_lowercase())
    }

    pub fn should_retry(code: u16, codes: &[u16]) -> bool {
        (100..=599).contains(&code) && codes.contains(&code)
    }

    pub fn clamp_attempts(attempts: u32) -> u32 {
        attempts.clamp(1, 5)
    }

    pub fn clamp_interval(seconds: u64) -> u64 {
        seconds.clamp(1, 10)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmptyTurnVerdict {
    Resume(String),
    Ignore,
}

pub fn empty_turn_verdict(messages: &[TranscriptMessage]) -> EmptyTurnVerdict {
    detect_empty_turn(messages)
        .map(EmptyTurnVerdict::Resume)
        .unwrap_or(EmptyTurnVerdict::Ignore)
}

pub fn detect_empty_turn(messages: &[TranscriptMessage]) -> Option<String> {
    let user_index = messages
        .iter()
        .rposition(|message| message.role == "user")?;
    let turn = &messages[user_index + 1..];
    let mut saw_assistant = false;
    let mut saw_thinking = false;
    let mut last_stop_reason = None;
    for message in turn {
        match message.role.as_str() {
            "assistant" => {
                saw_assistant = true;
                if message.tool_name.is_some()
                    || message.tool_status.is_some()
                    || !message.text.trim().is_empty()
                {
                    return None;
                }
                saw_thinking |= !message.thinking.trim().is_empty();
                if let Some(reason) = message.stop_reason.as_deref() {
                    last_stop_reason = Some(reason);
                }
            }
            "tool" | "toolResult" | "tool_result" => return None,
            _ => {}
        }
    }
    let stop_reason = last_stop_reason.unwrap_or_default().to_lowercase();
    if saw_assistant
        && saw_thinking
        && !["error", "fail", "abort"]
            .iter()
            .any(|word| stop_reason.contains(word))
    {
        Some(messages[user_index].id.clone())
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FallbackCandidate {
    pub selector: String,
    pub provider: String,
    pub id: String,
    pub available: bool,
    pub unavailable_windows: Vec<FallbackWindow>,
}

impl FallbackCandidate {
    pub fn new(
        selector: impl Into<String>,
        provider: impl Into<String>,
        id: impl Into<String>,
        unavailable_windows: Vec<FallbackWindow>,
    ) -> Self {
        let selector = selector.into();
        Self {
            provider: provider.into(),
            id: id.into(),
            selector,
            available: true,
            unavailable_windows,
        }
    }

    pub fn is_available(&self) -> bool {
        self.available
    }
}

pub fn selector_matches(selector: &str, candidate: &str) -> bool {
    let selector = selector.trim().to_lowercase();
    let candidate = candidate.trim().to_lowercase();
    if selector.is_empty() || candidate.is_empty() {
        return false;
    }
    if selector == candidate {
        return true;
    }
    candidate
        .split_once('/')
        .is_some_and(|(provider, id)| selector == id || selector == format!("{provider}/{id}"))
}

fn days_match(date: NaiveDate, days: &[u8], sunday: u8) -> bool {
    if days.is_empty() {
        return true;
    }
    let mut day = (date.weekday().number_from_sunday() as u8 + 6) % 7;
    if sunday == 7 && day == 0 {
        day = 7;
    }
    days.contains(&day)
}

pub fn is_time_in_window(now: NaiveDateTime, window: &FallbackWindow) -> bool {
    let (Ok(start), Ok(end)) = (
        NaiveTime::parse_from_str(&window.start, "%H:%M"),
        NaiveTime::parse_from_str(&window.end, "%H:%M"),
    ) else {
        return false;
    };
    if start == end {
        return false;
    }
    let time = now.time();
    let in_time = if start < end {
        time >= start && time < end
    } else {
        time >= start || time < end
    };
    let today_matches = days_match(now.date(), &window.days, 0);
    if start < end {
        return in_time && today_matches;
    }
    if time >= start {
        today_matches
    } else {
        days_match(now.date().pred_opt().unwrap_or(now.date()), &window.days, 0)
    }
}

pub fn is_local_time_in_window(
    now: chrono::DateTime<chrono::Local>,
    window: &FallbackWindow,
) -> bool {
    is_time_in_window(now.naive_local(), window)
}

pub fn select_fallback_candidate<'a>(
    mode: FallbackMode,
    current: &str,
    available: &'a [FallbackCandidate],
    stats: &BTreeMap<String, (u64, i64)>,
    chain: &[FallbackChainEntry],
    tried: &BTreeSet<String>,
    now: NaiveDateTime,
) -> Option<&'a FallbackCandidate> {
    available
        .iter()
        .filter(|candidate| {
            candidate.available
                && !selector_matches(current, &candidate.selector)
                && !tried
                    .iter()
                    .any(|selector| selector_matches(selector, &candidate.selector))
                && !candidate
                    .unavailable_windows
                    .iter()
                    .any(|window| is_time_in_window(now, window))
                && match mode {
                    FallbackMode::Preference => stats
                        .keys()
                        .any(|selector| selector_matches(selector, &candidate.selector)),
                    FallbackMode::Custom => chain_index(chain, &candidate.selector).is_some(),
                }
        })
        .min_by(|left, right| match mode {
            FallbackMode::Preference => preference_key(right, stats)
                .cmp(&preference_key(left, stats))
                .then_with(|| left.selector.cmp(&right.selector)),
            FallbackMode::Custom => chain_index(chain, &left.selector)
                .cmp(&chain_index(chain, &right.selector))
                .then_with(|| left.selector.cmp(&right.selector)),
        })
}

fn preference_key(
    candidate: &FallbackCandidate,
    stats: &BTreeMap<String, (u64, i64)>,
) -> (u64, i64) {
    stats
        .get(&candidate.selector)
        .or_else(|| stats.get(&candidate.id))
        .copied()
        .unwrap_or((u64::MAX, i64::MAX))
}

fn chain_index(chain: &[FallbackChainEntry], selector: &str) -> Option<usize> {
    chain
        .iter()
        .position(|entry| selector_matches(&entry.selector, selector))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReliabilityAction {
    ScheduleRetry,
    RetryNow,
    CancelRetry,
    NudgeEmptyTurn { turn_key: String },
    SwitchModel { selector: String },
    ScheduleRecovery,
    ProbeRecovery { original: String },
    Notice { text: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRetry {
    pub due_at: i64,
    pub generation: u64,
    pub attempt: u32,
    pub max_attempts: u32,
    pub code: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryState {
    pub original: String,
    pub next_at: i64,
    pub generation: u64,
}

#[derive(Clone, Debug, Default)]
pub struct RetryState {
    pub attempts: u32,
    pub generation: u64,
    pub handled_failure_at: Option<i64>,
    pub tried_models: BTreeSet<String>,
    pub pending_retry: Option<PendingRetry>,
    pub fallback_recovery: Option<RecoveryState>,
    pub empty_turn_attempts: u32,
    pub handled_turn_key: Option<String>,
}

impl RetryState {
    pub fn on_empty_turn(&mut self, turn_key: &str, enabled: bool) -> Vec<ReliabilityAction> {
        if !enabled
            || self.empty_turn_attempts >= 1
            || self.handled_turn_key.as_deref() == Some(turn_key)
        {
            return Vec::new();
        }
        self.empty_turn_attempts += 1;
        self.handled_turn_key = Some(turn_key.to_owned());
        vec![ReliabilityAction::NudgeEmptyTurn {
            turn_key: turn_key.to_owned(),
        }]
    }

    pub fn on_turn_finished(
        &mut self,
        failed: bool,
        terminal: bool,
        error_code: u16,
        error_text: &str,
        failure_at: i64,
        current_model: &str,
        available_models: &[FallbackCandidate],
        now: i64,
        settings: &ReliabilitySettings,
    ) -> Vec<ReliabilityAction> {
        let _ = error_text;
        if !terminal {
            return Vec::new();
        }
        if !failed {
            self.reset_budget();
            return Vec::new();
        }
        if self.handled_failure_at == Some(failure_at) {
            return Vec::new();
        }
        self.handled_failure_at = Some(failure_at);
        if !self.tried_models.is_empty() {
            return Vec::new();
        }
        let notice = ReliabilityAction::Notice {
            text: format!(
                "请求失败（错误码 {error_code}），已重试 {}/{} 次",
                self.attempts,
                RetryPolicy::clamp_attempts(settings.retry_max_attempts)
            ),
        };
        let blocked = RetryPolicy::normalize_block_rules(settings.retry_block_rules.clone())
            .iter()
            .any(|rule| RetryPolicy::match_block_rule(error_text, rule));
        let retry_match = RetryPolicy::should_retry(
            error_code,
            &RetryPolicy::normalize_error_codes(settings.retry_error_codes.clone()),
        );
        let network_error = error_code == 0 && is_network_error(error_text);
        if blocked {
            if settings.retry_enabled && settings.model_fallback_enabled {
                let mut actions =
                    self.fallback_actions(current_model, available_models, now, settings);
                actions.insert(0, notice);
                return actions;
            }
            return Vec::new();
        }
        if !settings.retry_enabled {
            return Vec::new();
        }
        if !retry_match {
            if network_error && settings.model_fallback_enabled {
                let mut actions =
                    self.fallback_actions(current_model, available_models, now, settings);
                actions.insert(0, notice);
                return actions;
            }
            return Vec::new();
        }
        if self.attempts >= RetryPolicy::clamp_attempts(settings.retry_max_attempts) {
            let mut actions = self.fallback_actions(current_model, available_models, now, settings);
            actions.insert(0, notice);
            return actions;
        }
        self.attempts += 1;
        self.pending_retry = None;
        self.pending_retry = Some(PendingRetry {
            due_at:
                now.saturating_add(
                    RetryPolicy::clamp_interval(settings.retry_interval_seconds) as i64
                ),
            generation: self.generation,
            attempt: self.attempts,
            max_attempts: RetryPolicy::clamp_attempts(settings.retry_max_attempts),
            code: error_code,
        });
        vec![notice, ReliabilityAction::ScheduleRetry]
    }

    pub fn fallback_actions(
        &mut self,
        current_model: &str,
        available_models: &[FallbackCandidate],
        now: i64,
        settings: &ReliabilitySettings,
    ) -> Vec<ReliabilityAction> {
        if !settings.model_fallback_enabled {
            return Vec::new();
        }
        let chain = if settings.model_fallback_mode == FallbackMode::Custom {
            settings.custom_fallback_chain.as_slice()
        } else {
            &[]
        };
        let candidates: Vec<_> = available_models
            .iter()
            .filter(|candidate| {
                settings.model_fallback_mode != FallbackMode::Custom
                    || chain
                        .iter()
                        .any(|entry| selector_matches(&entry.selector, &candidate.selector))
            })
            .cloned()
            .collect();
        let Some(candidate) = select_fallback_candidate(
            settings.model_fallback_mode,
            current_model,
            &candidates,
            &settings.model_choice_stats,
            chain,
            &self.tried_models,
            local_time_at(now),
        ) else {
            return Vec::new();
        };
        self.tried_models.insert(candidate.selector.clone());
        self.pending_retry = None;
        self.attempts = 0;
        vec![ReliabilityAction::SwitchModel {
            selector: candidate.selector.clone(),
        }]
    }

    pub fn schedule_recovery(
        &mut self,
        original: &str,
        now: i64,
        settings: &ReliabilitySettings,
    ) -> Vec<ReliabilityAction> {
        if !settings.model_fallback_enabled
            || !settings.auto_retry_recover_original
            || original.trim().is_empty()
        {
            return Vec::new();
        }
        self.fallback_recovery = Some(RecoveryState {
            original: original.to_owned(),
            next_at: now.saturating_add(180),
            generation: self.generation,
        });
        vec![ReliabilityAction::ScheduleRecovery]
    }

    pub fn tick(
        &mut self,
        now: i64,
        running: bool,
        settings: &ReliabilitySettings,
    ) -> Vec<ReliabilityAction> {
        let mut actions = Vec::new();
        if !settings.retry_enabled {
            self.pending_retry = None;
        }
        if let Some(pending) = self.pending_retry.take() {
            if pending.generation == self.generation {
                if pending.due_at <= now {
                    actions.push(ReliabilityAction::RetryNow);
                } else {
                    self.pending_retry = Some(pending);
                }
            }
        }
        if let Some(recovery) = self.fallback_recovery.take() {
            if !settings.model_fallback_enabled {
                return actions;
            }
            if recovery.generation != self.generation {
                return actions;
            }
            if recovery.next_at > now {
                self.fallback_recovery = Some(recovery);
            } else {
                let _ = running;
                actions.push(ReliabilityAction::ProbeRecovery {
                    original: recovery.original,
                });
            }
        }
        if !settings.retry_enabled {
            self.pending_retry = None;
        }
        actions
    }

    pub fn cancel_for_user(&mut self) {
        self.generation += 1;
        self.clear_runtime();
        self.attempts = 0;
        self.tried_models.clear();
        self.empty_turn_attempts = 0;
    }

    pub fn new_turn(&mut self) {
        self.cancel_for_user();
    }

    pub fn model_switched(&mut self) {
        self.tried_models.clear();
        self.pending_retry = None;
    }

    pub fn settings_disabled(&mut self, settings: &ReliabilitySettings) {
        self.generation += 1;
        self.pending_retry = None;
        if !settings.retry_enabled {
            self.attempts = 0;
        }
        if !settings.model_fallback_enabled {
            self.fallback_recovery = None;
            self.tried_models.clear();
        }
    }

    fn clear_runtime(&mut self) {
        self.pending_retry = None;
        self.fallback_recovery = None;
        self.handled_failure_at = None;
    }

    fn reset_budget(&mut self) {
        self.attempts = 0;
        self.pending_retry = None;
        self.tried_models.clear();
        self.empty_turn_attempts = 0;
        self.handled_turn_key = None;
    }
}

fn is_network_error(text: &str) -> bool {
    let text = text.to_lowercase();
    ["network", "fetch", "connection", "timeout", "econn", "dns"]
        .iter()
        .any(|word| text.contains(word))
}

fn local_time_at(timestamp: i64) -> NaiveDateTime {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|time| time.with_timezone(&chrono::Local).naive_local())
        .unwrap_or_else(|| {
            NaiveDate::from_ymd_opt(1970, 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
        })
}

pub fn due_rules(data: &AutoSwitchData, now: NaiveDateTime, app_started: bool) -> Vec<String> {
    let today = now.date().format("%Y-%m-%d").to_string();
    data.rules
        .iter()
        .filter(|rule| {
            rule.enabled
                && match rule.kind {
                    AutoSwitchKind::AppStart => app_started,
                    AutoSwitchKind::QuotaDrain => false,
                    AutoSwitchKind::Schedule => {
                        data.last_fired
                            .get(&rule.id)
                            .is_none_or(|date| date != &today)
                            && rule.time == now.format("%H:%M").to_string()
                            && days_match(now.date(), &rule.weekdays, 7)
                    }
                }
        })
        .map(|rule| rule.id.clone())
        .collect()
}

pub fn trigger_quota(provider: &str) -> Vec<String> {
    if provider.trim().is_empty() {
        Vec::new()
    } else {
        vec![provider.trim().to_owned()]
    }
}

#[derive(Clone, Debug)]
pub struct AutoSwitchSession {
    pub id: String,
    pub current_model: String,
    pub running: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoSwitchPlan {
    pub live_switches: Vec<(String, String)>,
    pub pending_models: BTreeMap<String, String>,
    pub log: Option<AutoSwitchLog>,
}

pub fn apply_rule(
    rule: &AutoSwitchRule,
    trigger: &str,
    sessions: &[AutoSwitchSession],
    now: i64,
) -> AutoSwitchPlan {
    let mut plan = AutoSwitchPlan::default();
    if !rule.enabled || rule.to_selector.trim().is_empty() {
        return plan;
    }
    let mut matched = 0u32;
    for session in sessions {
        let source_matches = rule.from_selector.trim().is_empty()
            || session.current_model.trim().is_empty()
            || selector_matches(&rule.from_selector, &session.current_model);
        if !source_matches || selector_matches(&rule.to_selector, &session.current_model) {
            continue;
        }
        matched += 1;
        if session.running {
            plan.live_switches
                .push((session.id.clone(), rule.to_selector.clone()));
        } else {
            plan.pending_models
                .insert(session.id.clone(), rule.to_selector.clone());
        }
    }
    if matched > 0 {
        plan.log = Some(AutoSwitchLog {
            at: now,
            rule: rule.name.clone(),
            trigger: trigger.to_owned(),
            from: rule.from_selector.clone(),
            to: rule.to_selector.clone(),
            sessions: matched,
        });
    }
    plan
}

/// 空回合每个 user 回合最多自动催促次数。
pub const EMPTY_TURN_RESUME_LIMIT: u32 = 1;
/// 桌面重试发出 `/retry` 后等待引擎真正起回合的上限。
pub const TURN_START_TIMEOUT_MS: u64 = 10_000;
/// 会话恢复：首次响应超时。
pub const FIRST_RESPONSE_TIMEOUT_MS: u64 = 180_000;
/// 会话恢复：回合停滞超时。
pub const TURN_STALL_TIMEOUT_MS: u64 = 900_000;
/// 会话恢复：等待中止生效的上限。
pub const RECOVERY_ABORT_TIMEOUT_MS: u64 = 10_000;
/// 会话恢复：检查间隔。
pub const RECOVERY_CHECK_INTERVAL_MS: u64 = 15_000;
/// 会话恢复：最多尝试次数。
pub const MAX_RECOVERY_ATTEMPTS: u32 = 2;

/// 桌面层是否接管引擎重试：开关开启且错误码在清单里时独占；远程/镜像会话不接管。
pub fn desktop_owns_engine_retry(retry_enabled: bool, code: u16, codes: &[u16], remote: bool) -> bool {
    retry_enabled && !remote && RetryPolicy::should_retry(code, codes)
}

pub fn engine_retry_waiting(attempt: u32, max_attempts: u32, seconds: u64) -> String {
    let attempt = if attempt == 0 { "?".to_string() } else { attempt.to_string() };
    let total = if max_attempts == 0 {
        "?".to_string()
    } else {
        max_attempts.to_string()
    };
    format!("请求失败，{seconds} 秒后自动重试（第 {attempt}/{total} 次）")
}

/// 引擎 `auto_retry_end` 的三态文案：success 缺失报中性，false 时仅前缀匹配取消。
pub fn engine_retry_end(success: Option<bool>, final_error: &str) -> Option<String> {
    match success {
        Some(true) => Some("引擎自动重试成功，本轮继续".into()),
        Some(false) => {
            let detail = final_error.trim();
            if detail.to_lowercase().starts_with("retry canceled")
                || detail.to_lowercase().starts_with("retry cancelled")
            {
                Some("已取消引擎的自动重试".into())
            } else if detail.is_empty() {
                Some("引擎自动重试失败，本轮已结束".into())
            } else {
                Some(format!("引擎自动重试失败：{detail}"))
            }
        }
        None => Some("引擎自动重试结束".into()),
    }
}

pub fn engine_compact_start(idle: bool) -> &'static str {
    if idle {
        "空闲冷恢复，引擎正在自动压缩上下文…"
    } else {
        "上下文接近上限，引擎正在自动压缩…"
    }
}

/// 压缩结束帧：顺序 aborted → skipped（errorMessage 作说明）→ errorMessage 失败 → done。
pub fn compact_end(prefixed: &str, aborted: bool, skipped: bool, error: &str) -> String {
    let detail = error.trim();
    if aborted {
        format!("{prefixed}已中断")
    } else if skipped {
        if detail.is_empty() {
            if prefixed.starts_with("引擎") {
                "引擎检查后无需压缩".into()
            } else {
                "无需压缩".into()
            }
        } else if prefixed.starts_with("引擎") {
            format!("引擎检查后无需压缩：{detail}")
        } else {
            format!("无需压缩：{detail}")
        }
    } else if !detail.is_empty() {
        format!("{prefixed}失败：{detail}")
    } else if prefixed.starts_with("引擎") {
        "引擎上下文压缩完成".into()
    } else {
        "上下文压缩完成".into()
    }
}

pub fn manual_compact_start(mode: Option<&str>) -> String {
    match mode.map(str::trim).filter(|mode| !mode.is_empty()) {
        Some(mode) => format!("正在压缩上下文（{mode}）…"),
        None => "正在压缩上下文…".into(),
    }
}

pub fn retry_fallback_applied_text(from: &str, to: &str, role: &str, reason: &str) -> Option<String> {
    let to = to.trim();
    if to.is_empty() {
        return None;
    }
    let origin = if from.trim().is_empty() { to } else { from.trim() };
    let role = role.trim();
    let reason = reason.trim();
    Some(if !role.is_empty() {
        if !reason.is_empty() {
            format!("模型降级：{origin} → {to}（{role}）· {reason}")
        } else {
            format!("模型降级：{origin} → {to}（{role}）")
        }
    } else {
        format!("模型降级：{origin} → {to}")
    })
}

pub fn retry_fallback_succeeded_text(model: &str) -> Option<String> {
    let model = model.trim();
    (!model.is_empty()).then(|| format!("降级模型已接管本轮：{model}"))
}

pub fn auto_retry_scheduled(attempt: u32, total: u32, seconds: u64, code: u16) -> String {
    format!("请求失败（错误码 {code}），{seconds} 秒后自动重试（第 {attempt}/{total} 次）")
}

pub fn auto_retry_blocked(rule: &str, code: u16) -> String {
    format!("命中不重试规则「{rule}」，本轮失败不再重试（HTTP {code}）")
}

pub fn auto_retry_exhausted(n: u32) -> String {
    format!("自动重试已达上限（{n} 次），请稍后手动重试或检查模型服务")
}

pub fn auto_retry_failed(detail: &str) -> String {
    let detail = detail.trim();
    if detail.is_empty() {
        "自动重试失败".into()
    } else {
        format!("自动重试失败：{detail}")
    }
}

pub fn auto_retry_fallback_switched(from: &str, to: &str, n: u32) -> String {
    format!("模型降级：{from} → {to}（备用模型第 {n} 个），重试次数重新从第 1 次计")
}

pub fn auto_retry_fallback_failed(detail: &str) -> String {
    let detail = detail.trim();
    if detail.is_empty() {
        "自动重试失败".into()
    } else {
        format!("自动降级切换模型失败：{detail}")
    }
}

pub fn auto_retry_fallback_exhausted(n: usize) -> String {
    format!("自动降级已到偏好列表最后一个模型（已尝试 {n} 个模型）")
}

pub fn empty_turn_resume(n: u32, max: u32) -> String {
    format!("本轮模型只输出了思考，没有正文和工具调用，已自动发送「继续」（{n}/{max}）。")
}

pub fn empty_turn_gave_up(n: u32) -> String {
    format!("模型连续只输出思考、没有正文；已自动催促 {n} 次后停止。建议压缩上下文或换模型再试。")
}

pub fn auto_recovery_started(kind: &str, attempt: u32, max: u32) -> String {
    format!("检测到回合{kind}，正在自动恢复（{attempt}/{max}）。")
}

pub fn auto_recovery_in_progress(attempt: u32) -> String {
    format!("正在自动恢复会话（第 {attempt} 次）…")
}

pub fn auto_recovery_done_text() -> &'static str {
    "会话已自动恢复，正在继续执行。"
}

pub fn auto_recovery_failed_text() -> &'static str {
    "自动恢复失败，请手动重开会话后再继续。"
}

pub fn auto_switched(rule: &str, model: &str) -> String {
    format!("自动切换「{rule}」→ {model}")
}

pub fn ttsr_triggered_text(rules: &[String]) -> String {
    let names: Vec<&str> = rules
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() {
        "流规则命中，引擎已中断并按规则重发".into()
    } else {
        format!("流规则命中并重发（{}）", names.join("、"))
    }
}

pub fn config_warning_text(warnings: &[String]) -> Option<String> {
    let texts: Vec<&str> = warnings
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .collect();
    (!texts.is_empty()).then(|| format!("配置警告：{}", texts.join("；")))
}

pub fn advisor_yielded_text() -> &'static str {
    "顾问模型审查完成（笔记见下方提示行）"
}

pub fn extension_error_text(message: &str) -> String {
    let message = if message.trim().is_empty() {
        "扩展执行出错"
    } else {
        message.trim()
    };
    format!("扩展错误：{message}")
}

fn frame_str<'a>(frame: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| frame.get(*key).and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn frame_list_text(frame: &serde_json::Value, keys: &[&str], fields: &[&str]) -> Vec<String> {
    let raw = keys.iter().find_map(|key| frame.get(*key).and_then(serde_json::Value::as_array));
    let mut out = Vec::new();
    if let Some(items) = raw {
        for item in items {
            let text = if let Some(text) = item.as_str() {
                Some(text.trim().to_string())
            } else if item.is_object() {
                frame_str(item, fields).map(str::to_string)
            } else {
                None
            };
            if let Some(text) = text.filter(|text| !text.is_empty()) {
                if !out.contains(&text) {
                    out.push(text);
                }
            }
        }
    }
    if let Some(fallback) = frame_str(frame, &["message", "text", "warning"]) {
        if !out.iter().any(|text| text == fallback) {
            out.insert(0, fallback.to_string());
        }
    }
    out
}

/// 帧对应的系统行（kind, text）：引擎重试/压缩、降级切换、扩展错误、流规则与配置警告。
/// 返回 None 的帧不改系统行（含桌面接管的引擎重试帧、todo_auto_clear、降级成功接管）。
pub fn frame_system_line(
    kind: &str,
    frame: &serde_json::Value,
    retry_takeover: bool,
) -> Option<(&'static str, String)> {
    match kind {
        "auto_compaction_start" => {
            let idle = frame_str(frame, &["reason"]) == Some("idle");
            Some(("compact", engine_compact_start(idle).to_string()))
        }
        "auto_compaction_end" => {
            let aborted = frame.get("aborted").and_then(serde_json::Value::as_bool) == Some(true);
            let skipped = frame.get("skipped").and_then(serde_json::Value::as_bool) == Some(true);
            let failure = frame_str(frame, &["errorMessage", "error"]).unwrap_or_default();
            Some(("compact", compact_end("引擎自动压缩", aborted, skipped, failure)))
        }
        "manual_compaction_start" => {
            Some(("compact", manual_compact_start(frame_str(frame, &["mode"]))))
        }
        "manual_compaction_end" => {
            let aborted = frame.get("aborted").and_then(serde_json::Value::as_bool) == Some(true);
            let skipped = frame.get("skipped").and_then(serde_json::Value::as_bool) == Some(true);
            let failure = frame_str(frame, &["errorMessage", "error"]).unwrap_or_default();
            Some(("compact", compact_end("上下文压缩", aborted, skipped, failure)))
        }
        "auto_retry_start" => {
            if retry_takeover {
                return None;
            }
            let attempt = frame.get("attempt").and_then(serde_json::Value::as_u64).unwrap_or(0) as u32;
            let max = frame
                .get("maxAttempts")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as u32;
            let delay_ms = frame
                .get("delayMs")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0)
                .max(0) as u64;
            let seconds = ((delay_ms + 999) / 1000).max(1);
            Some(("retry", engine_retry_waiting(attempt, max, seconds)))
        }
        "auto_retry_end" => {
            if retry_takeover {
                return None;
            }
            let success = frame.get("success").and_then(serde_json::Value::as_bool);
            let detail = frame_str(frame, &["finalError", "error"]).unwrap_or_default();
            engine_retry_end(success, detail).map(|text| ("retry", text))
        }
        "retry_fallback_applied" => retry_fallback_applied_text(
            frame_str(frame, &["from"]).unwrap_or_default(),
            frame_str(frame, &["to"]).unwrap_or_default(),
            frame_str(frame, &["role"]).unwrap_or_default(),
            frame_str(frame, &["reason"]).unwrap_or_default(),
        )
        .map(|text| ("fallback", text)),
        "retry_fallback_succeeded" => {
            retry_fallback_succeeded_text(frame_str(frame, &["model"]).unwrap_or_default())
                .map(|text| ("fallback", text))
        }
        "extension_error" => {
            let message = frame_str(frame, &["error", "message", "content"]).unwrap_or_default();
            Some(("extension-error", extension_error_text(message)))
        }
        "ttsr_triggered" => {
            let names = frame_list_text(frame, &["rules"], &["name", "id", "rule"]);
            Some(("ttsr", ttsr_triggered_text(&names)))
        }
        "config_warnings_changed" => {
            let warnings = frame_list_text(
                frame,
                &["warnings", "entries"],
                &["message", "text", "warning", "key"],
            );
            config_warning_text(&warnings).map(|text| ("config-warning", text))
        }
        "advisor_yielded" => Some(("advisor", advisor_yielded_text().to_string())),
        _ => None,
    }
}

/// 上游 max_tokens 上限的报错解析（对齐 Tauri error-explain.ts）。
pub fn parse_max_tokens_ceiling(detail: &str) -> Option<u64> {
    let re = Regex::new(r"(?i)invalid\s+max_?tokens?\s+value[^\[\]]*\[\s*(\d+)\s*,\s*(\d+)\s*\]").unwrap();
    let caps = re.captures(detail)?;
    let upper = caps.get(2)?.as_str().parse::<u64>().ok()?;
    (upper > 0).then_some(upper)
}

/// 按首个 `/` 拆模型选择器为 (provider, modelId)；空串无候选。
pub fn split_selector(selector: &str) -> Option<(String, String)> {
    let text = selector.trim();
    if text.is_empty() {
        return None;
    }
    match text.split_once('/') {
        Some((provider, model)) => Some((provider.trim().to_string(), model.trim().to_string())),
        None => Some((String::new(), text.to_string())),
    }
}

/// 修复后的 max_tokens = max(1, floor(ceiling * 0.98))。
pub fn repair_value_for(ceiling: u64) -> u64 {
    if ceiling == 0 {
        return 0;
    }
    ((ceiling as f64 * 0.98).floor() as u64).max(1)
}

/// 仅当上游给出上限且当前值超过上限时修复。
pub fn should_repair_max_tokens(current: u64, ceiling: u64) -> bool {
    ceiling > 0 && current > ceiling
}

fn format_thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn max_tokens_repaired_text(model: &str, value: u64) -> String {
    format!(
        "已把 {model} 的最大输出改为 {}（上游上限）。omp 只在启动时读取该配置，新开会话或重新打开本会话后生效。",
        format_thousands(value)
    )
}

pub fn max_tokens_repaired_toast(value: u64) -> String {
    format!(
        "已修正模型的最大输出为 {}，新开或重开会话后生效",
        format_thousands(value)
    )
}

pub fn retry_not_started_fallback_text() -> &'static str {
    "重试请求已发出，但引擎没有启动回合；已改发一条「继续」"
}

pub fn model_switch_nothing_to_resume_text() -> &'static str {
    "切换模型成功，但没有可继续的回合"
}

/// 参与「回合有进展」判定的帧类型（对齐 Tauri PROGRESS_FRAMES）。
pub const PROGRESS_FRAMES: &[&str] = &[
    "agent_start",
    "message_start",
    "message_update",
    "message_end",
    "tool_execution_start",
    "tool_execution_update",
    "tool_execution_end",
    "turn_end",
    "auto_compaction_start",
    "auto_compaction_end",
    "manual_compaction_start",
    "manual_compaction_end",
    "auto_retry_start",
    "auto_retry_end",
    "advisor_catchup_start",
    "advisor_catchup_end",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnActivity {
    pub generation: u64,
    pub started_at: u64,
    pub last_progress_at: u64,
    pub responded: bool,
    pub active: bool,
}

impl TurnActivity {
    pub fn note_turn_start(&mut self, now: u64) {
        self.generation = self.generation.wrapping_add(1);
        self.started_at = now;
        self.last_progress_at = now;
        self.responded = false;
        self.active = true;
    }

    pub fn note_turn_progress(&mut self, kind: &str, now: u64) {
        if !self.active || !PROGRESS_FRAMES.contains(&kind) {
            return;
        }
        self.last_progress_at = now;
        if kind != "agent_start" {
            self.responded = true;
        }
    }

    pub fn mark_inactive(&mut self) {
        self.active = false;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnStallKind {
    FirstResponse,
    Streaming,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TurnStallInput {
    pub attempts: u32,
    pub exited: bool,
    pub streaming: bool,
    pub awaiting_response: bool,
    pub retrying: bool,
    pub compacting: bool,
    pub recent_aux_activity: bool,
}

/// 判定是否应自动恢复：未回应超 180s、有回应后停滞超 900s，且无阻断。
pub fn diagnose_turn_stall(
    activity: &TurnActivity,
    input: TurnStallInput,
    now: u64,
) -> Option<TurnStallKind> {
    if !activity.active
        || input.attempts >= MAX_RECOVERY_ATTEMPTS
        || input.exited
        || (!input.streaming && !input.awaiting_response)
        || input.retrying
        || input.compacting
        || input.recent_aux_activity
    {
        return None;
    }
    let anchor = if activity.responded {
        activity.last_progress_at
    } else {
        activity.started_at
    };
    let waited = now.saturating_sub(anchor);
    let timeout = if activity.responded {
        TURN_STALL_TIMEOUT_MS
    } else {
        FIRST_RESPONSE_TIMEOUT_MS
    };
    if waited >= timeout {
        Some(if activity.responded {
            TurnStallKind::Streaming
        } else {
            TurnStallKind::FirstResponse
        })
    } else {
        None
    }
}

pub fn recovery_continue_prompt() -> &'static str {
    "继续"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析_max_tokens_上限() {
        assert_eq!(
            parse_max_tokens_ceiling("invalid max_tokens value 100000, [1, 8192]"),
            Some(8192)
        );
        assert_eq!(parse_max_tokens_ceiling("ok"), None);
    }

    fn at(time: &str) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 20)
            .unwrap()
            .and_hms_opt(time[..2].parse().unwrap(), time[3..].parse().unwrap(), 0)
            .unwrap()
    }

    fn next_day_at(time: &str) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 21)
            .unwrap()
            .and_hms_opt(time[..2].parse().unwrap(), time[3..].parse().unwrap(), 0)
            .unwrap()
    }

    fn candidate(selector: &str) -> FallbackCandidate {
        let (_provider, id) = selector.split_once('/').unwrap();
        FallbackCandidate::new(selector, "p", id, vec![])
    }

    fn settings() -> ReliabilitySettings {
        ReliabilitySettings {
            retry_enabled: true,
            ..Default::default()
        }
    }

    fn window(start: &str, end: &str, days: Vec<u8>) -> FallbackWindow {
        FallbackWindow {
            start: start.into(),
            end: end.into(),
            days,
        }
    }

    fn rule(kind: AutoSwitchKind) -> AutoSwitchRule {
        AutoSwitchRule {
            id: "r".into(),
            name: "备用".into(),
            kind,
            enabled: true,
            time: "09:00".into(),
            weekdays: vec![7],
            from_selector: "p/a".into(),
            to_selector: "p/b".into(),
            switch_primary: false,
        }
    }

    #[test]
    fn normalizes_error_codes_and_block_rules() {
        assert_eq!(
            RetryPolicy::normalize_error_codes(vec![600, 429, 100, 429, 599, 0]),
            vec![100, 429, 599]
        );
        assert_eq!(
            RetryPolicy::normalize_block_rules(vec![" A ".into(), "a".into(), " ".into()]),
            vec!["a"]
        );
        assert!(RetryPolicy::should_retry(429, &[429]));
        assert!(!RetryPolicy::should_retry(0, &[429]));
        assert_eq!(RetryPolicy::clamp_attempts(0), 1);
        assert_eq!(RetryPolicy::clamp_attempts(9), 5);
        assert_eq!(RetryPolicy::clamp_interval(0), 1);
        assert_eq!(RetryPolicy::clamp_interval(99), 10);
    }

    #[test]
    fn block_rules_are_literal_or_regex_and_ignore_invalid_regex() {
        assert!(RetryPolicy::match_block_rule("QUOTA exceeded", "quota"));
        assert!(RetryPolicy::match_block_rule("quota exceeded", "/QUOTA/"));
        assert!(RetryPolicy::match_block_rule("quota exceeded", "/QUOTA/gy"));
        assert!(!RetryPolicy::match_block_rule("quota exceeded", "/[/"));
        assert!(!RetryPolicy::match_block_rule("anything", "/quota/z"));
        assert!(!RetryPolicy::match_block_rule("anything", " "));
    }

    #[test]
    fn detects_only_empty_turns_with_thinking() {
        let mut messages = vec![
            TranscriptMessage {
                id: "u1".into(),
                role: "user".into(),
                ..Default::default()
            },
            TranscriptMessage {
                role: "assistant".into(),
                thinking: "hmm".into(),
                stop_reason: Some("stop".into()),
                ..Default::default()
            },
        ];
        assert_eq!(detect_empty_turn(&messages).as_deref(), Some("u1"));
        assert_eq!(
            empty_turn_verdict(&messages),
            EmptyTurnVerdict::Resume("u1".into())
        );
        messages[1].text = "hello".into();
        assert!(detect_empty_turn(&messages).is_none());
        messages[1].text.clear();
        messages[1].thinking.clear();
        assert!(detect_empty_turn(&messages).is_none());
        messages[1].thinking = "hmm".into();
        messages[1].tool_name = Some("bash".into());
        assert!(detect_empty_turn(&messages).is_none());
        messages[1].tool_name = None;
        for reason in ["error", "failed", "aborted"] {
            messages[1].stop_reason = Some(reason.into());
            assert!(detect_empty_turn(&messages).is_none());
        }
    }

    #[test]
    fn windows_support_overnight_weekdays_and_invalid_times() {
        let overnight = window("22:00", "06:00", vec![0]);
        assert!(is_time_in_window(at("23:00"), &overnight));
        assert!(is_time_in_window(next_day_at("02:00"), &overnight));
        assert!(!is_time_in_window(at("12:00"), &overnight));
        assert!(is_time_in_window(
            at("12:00"),
            &window("11:00", "13:00", vec![])
        ));
        assert!(!is_time_in_window(
            at("12:00"),
            &window("12:00", "12:00", vec![])
        ));
        assert!(!is_time_in_window(
            at("12:00"),
            &window("bad", "13:00", vec![])
        ));
        assert!(!is_time_in_window(
            at("12:00"),
            &window("11:00", "13:00", vec![1])
        ));
        assert!(!is_time_in_window(
            next_day_at("02:00"),
            &window("22:00", "06:00", vec![1])
        ));
    }

    #[test]
    fn candidate_selection_intersects_availability_stats_and_chain() {
        let available = vec![candidate("p/a"), candidate("p/b"), candidate("p/c")];
        let mut stats = BTreeMap::new();
        stats.insert("p/c".into(), (1, 1));
        stats.insert("p/a".into(), (2, 1));
        assert_eq!(
            select_fallback_candidate(
                FallbackMode::Preference,
                "p/current",
                &available,
                &stats,
                &[],
                &BTreeSet::new(),
                at("12:00"),
            )
            .unwrap()
            .selector,
            "p/a"
        );
        assert!(select_fallback_candidate(
            FallbackMode::Preference,
            "p/current",
            &available,
            &BTreeMap::new(),
            &[],
            &BTreeSet::new(),
            at("12:00"),
        )
        .is_none());
        let chain = vec![
            FallbackChainEntry {
                selector: "p/b".into(),
                windows: vec![],
            },
            FallbackChainEntry {
                selector: "p/a".into(),
                windows: vec![],
            },
        ];
        assert_eq!(
            select_fallback_candidate(
                FallbackMode::Custom,
                "p/current",
                &available,
                &stats,
                &chain,
                &BTreeSet::new(),
                at("12:00"),
            )
            .unwrap()
            .selector,
            "p/b"
        );
        assert!(select_fallback_candidate(
            FallbackMode::Custom,
            "p/current",
            &[candidate("p/outside")],
            &stats,
            &chain,
            &BTreeSet::new(),
            at("12:00"),
        )
        .is_none());
        assert!(selector_matches("b", "p/b"));
        assert!(!selector_matches("a", "p/b"));
    }

    #[test]
    fn custom_chain_skips_tried_current_unavailable_and_windowed() {
        let mut windowed = candidate("p/b");
        windowed
            .unavailable_windows
            .push(window("11:00", "13:00", vec![]));
        let mut unavailable = candidate("p/d");
        unavailable.available = false;
        let available = vec![candidate("p/a"), windowed, unavailable, candidate("p/c")];
        let chain: Vec<_> = ["p/a", "p/b", "p/d", "p/c"]
            .into_iter()
            .map(|selector| FallbackChainEntry {
                selector: selector.into(),
                windows: vec![],
            })
            .collect();
        let tried = BTreeSet::from(["p/a".into()]);
        assert_eq!(
            select_fallback_candidate(
                FallbackMode::Custom,
                "p/a",
                &available,
                &BTreeMap::new(),
                &chain,
                &tried,
                at("12:00"),
            )
            .unwrap()
            .selector,
            "p/c"
        );
    }

    #[test]
    fn retries_deduplicate_terminal_failures_and_cancel_by_generation() {
        let mut state = RetryState::default();
        let s = settings();
        assert!(state
            .on_turn_finished(true, false, 429, "", 1, "p/a", &[], 100, &s)
            .is_empty());
        let actions = state.on_turn_finished(true, true, 429, "", 1, "p/a", &[], 100, &s);
        assert_eq!(
            actions,
            vec![
                ReliabilityAction::Notice {
                    text: "请求失败（错误码 429），已重试 0/3 次".into()
                },
                ReliabilityAction::ScheduleRetry,
            ]
        );
        assert!(state
            .on_turn_finished(true, true, 429, "", 1, "p/a", &[], 100, &s)
            .is_empty());
        assert_eq!(state.attempts, 1);
        assert_eq!(state.tick(101, false, &s), Vec::new());
        assert_eq!(
            state.tick(102, false, &s),
            vec![ReliabilityAction::RetryNow]
        );
        assert!(state.pending_retry.is_none());
        state.cancel_for_user();
        assert_eq!(state.generation, 1);
        assert_eq!(state.attempts, 0);
        state.on_turn_finished(true, true, 429, "", 2, "p/a", &[], 200, &s);
        state.new_turn();
        assert!(state.tick(999, false, &s).is_empty());
    }

    #[test]
    fn retry_budget_and_block_rules_fall_back_once() {
        let mut s = settings();
        s.retry_max_attempts = 1;
        s.model_fallback_enabled = true;
        s.model_choice_stats = BTreeMap::from([("p/c".into(), (2, 1)), ("p/b".into(), (1, 1))]);
        let mut state = RetryState::default();
        let available = vec![candidate("p/b"), candidate("p/c")];
        state.on_turn_finished(true, true, 429, "", 1, "p/a", &available, 100, &s);
        let actions = state.on_turn_finished(true, true, 429, "", 2, "p/a", &available, 200, &s);
        assert_eq!(
            actions,
            vec![
                ReliabilityAction::Notice {
                    text: "请求失败（错误码 429），已重试 1/1 次".into()
                },
                ReliabilityAction::SwitchModel {
                    selector: "p/c".into()
                },
            ]
        );
        assert!(state.fallback_recovery.is_none());
        assert_eq!(state.tried_models.len(), 1);
        state.model_switched();
        let next = state.fallback_actions("p/c", &available, 300, &s);
        assert_eq!(
            next,
            vec![ReliabilityAction::SwitchModel {
                selector: "p/b".into()
            }]
        );
        assert!(state.fallback_recovery.is_none());
        assert_eq!(
            state.schedule_recovery("p/a", 300, &s),
            vec![ReliabilityAction::ScheduleRecovery]
        );
        assert_eq!(state.fallback_recovery.as_ref().unwrap().next_at, 480);

        s.retry_block_rules = vec!["quota".into()];
        let mut blocked = RetryState::default();
        let blocked_actions =
            blocked.on_turn_finished(true, true, 429, "quota", 1, "p/a", &available, 100, &s);
        assert_eq!(
            blocked_actions.last(),
            Some(&ReliabilityAction::SwitchModel {
                selector: "p/c".into()
            })
        );
        assert_eq!(blocked.attempts, 0);
        assert!(blocked
            .on_turn_finished(true, true, 0, "quota", 2, "p/a", &available, 200, &s)
            .is_empty());
        assert_eq!(blocked.tried_models.len(), 1);
    }

    #[test]
    fn success_clears_budget_and_disabled_settings_cancel_runtime() {
        let mut s = settings();
        s.model_fallback_enabled = true;
        let mut state = RetryState::default();
        state.on_turn_finished(true, true, 429, "", 1, "p/a", &[], 100, &s);
        state.on_turn_finished(false, true, 0, "", 2, "p/a", &[], 200, &s);
        assert_eq!(state.attempts, 0);
        assert!(state.pending_retry.is_none());
        s.retry_enabled = false;
        state.on_turn_finished(true, true, 429, "", 3, "p/a", &[], 300, &s);
        state.pending_retry = Some(PendingRetry {
            due_at: 999,
            generation: state.generation,
            attempt: 1,
            max_attempts: 3,
            code: 429,
        });
        assert!(state.tick(999, false, &s).is_empty());
        assert!(state.pending_retry.is_none());
    }

    #[test]
    fn 计时与恢复常量与_tauri_口径一致() {
        assert_eq!(EMPTY_TURN_RESUME_LIMIT, 1);
        assert_eq!(TURN_START_TIMEOUT_MS, 10_000);
        assert_eq!(FIRST_RESPONSE_TIMEOUT_MS, 180_000);
        assert_eq!(TURN_STALL_TIMEOUT_MS, 900_000);
        assert_eq!(RECOVERY_ABORT_TIMEOUT_MS, 10_000);
        assert_eq!(RECOVERY_CHECK_INTERVAL_MS, 15_000);
        assert_eq!(MAX_RECOVERY_ATTEMPTS, 2);
        assert_eq!(crate::mcp_pending::MCP_PENDING_POLL_MS, 1_000);
    }

    #[test]
    fn 引擎重试文案覆盖等待成功取消失败与中性结束() {
        assert_eq!(
            engine_retry_waiting(1, 3, 1),
            "请求失败，1 秒后自动重试（第 1/3 次）"
        );
        assert_eq!(
            engine_retry_waiting(0, 0, 2),
            "请求失败，2 秒后自动重试（第 ?/? 次）"
        );
        assert_eq!(
            engine_retry_end(Some(true), "").as_deref(),
            Some("引擎自动重试成功，本轮继续")
        );
        assert_eq!(
            engine_retry_end(Some(false), "Retry cancelled by user").as_deref(),
            Some("已取消引擎的自动重试")
        );
        assert_eq!(
            engine_retry_end(Some(false), "upstream context canceled").as_deref(),
            Some("引擎自动重试失败：upstream context canceled"),
            "上游报错里的 canceled 不能误报成取消"
        );
        assert_eq!(
            engine_retry_end(Some(false), "").as_deref(),
            Some("引擎自动重试失败，本轮已结束")
        );
        assert_eq!(engine_retry_end(None, "").as_deref(), Some("引擎自动重试结束"));
    }

    #[test]
    fn 引擎与手动压缩结束帧按中断跳过失败成功顺序回执() {
        let start = serde_json::json!({"type":"auto_compaction_start","reason":"idle"});
        assert_eq!(
            frame_system_line("auto_compaction_start", &start, false),
            Some(("compact", "空闲冷恢复，引擎正在自动压缩上下文…".to_string()))
        );
        let idle = serde_json::json!({"type":"auto_compaction_end","skipped":true,"errorMessage":"Nothing to compact"});
        assert_eq!(
            frame_system_line("auto_compaction_end", &idle, false).unwrap().1,
            "引擎检查后无需压缩：Nothing to compact",
            "skipped 优先于 errorMessage，不得报成失败"
        );
        let aborted = serde_json::json!({"type":"auto_compaction_end","aborted":true,"errorMessage":"x"});
        assert_eq!(
            frame_system_line("auto_compaction_end", &aborted, false).unwrap().1,
            "引擎自动压缩已中断"
        );
        let failed = serde_json::json!({"type":"auto_compaction_end","errorMessage":"overflow"});
        assert_eq!(
            frame_system_line("auto_compaction_end", &failed, false).unwrap().1,
            "引擎自动压缩失败：overflow"
        );
        let done = serde_json::json!({"type":"auto_compaction_end"});
        assert_eq!(
            frame_system_line("auto_compaction_end", &done, false).unwrap().1,
            "引擎上下文压缩完成"
        );
        let manual_start = serde_json::json!({"type":"manual_compaction_start","mode":"summary"});
        assert_eq!(
            frame_system_line("manual_compaction_start", &manual_start, false).unwrap().1,
            "正在压缩上下文（summary）…"
        );
        assert_eq!(
            frame_system_line("manual_compaction_start", &serde_json::json!({"type":"manual_compaction_start"}), false).unwrap().1,
            "正在压缩上下文…"
        );
        let manual_done = serde_json::json!({"type":"manual_compaction_end"});
        assert_eq!(
            frame_system_line("manual_compaction_end", &manual_done, false).unwrap().1,
            "上下文压缩完成"
        );
        let manual_skip = serde_json::json!({"type":"manual_compaction_end","skipped":true,"errorMessage":"too small"});
        assert_eq!(
            frame_system_line("manual_compaction_end", &manual_skip, false).unwrap().1,
            "无需压缩：too small"
        );
        let manual_abort = serde_json::json!({"type":"manual_compaction_end","aborted":true});
        assert_eq!(
            frame_system_line("manual_compaction_end", &manual_abort, false).unwrap().1,
            "上下文压缩已中断"
        );
        let manual_fail = serde_json::json!({"type":"manual_compaction_end","errorMessage":"boom"});
        assert_eq!(
            frame_system_line("manual_compaction_end", &manual_fail, false).unwrap().1,
            "上下文压缩失败：boom"
        );
    }

    #[test]
    fn 自动重试系统行在桌面接管时静音且其余按帧文案输出() {
        let start = serde_json::json!({"type":"auto_retry_start","attempt":2,"maxAttempts":3,"delayMs":500});
        assert_eq!(
            frame_system_line("auto_retry_start", &start, false),
            Some(("retry", "请求失败，1 秒后自动重试（第 2/3 次）".to_string()))
        );
        assert_eq!(frame_system_line("auto_retry_start", &start, true), None);
        let end = serde_json::json!({"type":"auto_retry_end","success":false,"finalError":"Retry cancelled"});
        assert_eq!(
            frame_system_line("auto_retry_end", &end, false).unwrap().1,
            "已取消引擎的自动重试"
        );
        assert_eq!(frame_system_line("auto_retry_end", &end, true), None);
        assert!(desktop_owns_engine_retry(true, 429, &[429], false));
        assert!(!desktop_owns_engine_retry(true, 429, &[429], true), "远程会话不接管");
        assert!(!desktop_owns_engine_retry(true, 500, &[429], false));
        assert!(!desktop_owns_engine_retry(false, 429, &[429], false));
    }

    #[test]
    fn 降级切换与自动切换文案对齐_tauri_键() {
        let applied = serde_json::json!({"type":"retry_fallback_applied","from":"p/a","to":"p/b","role":"fallback","reason":"429"});
        assert_eq!(
            frame_system_line("retry_fallback_applied", &applied, false).unwrap().1,
            "模型降级：p/a → p/b（fallback）· 429"
        );
        let plain = serde_json::json!({"type":"retry_fallback_applied","to":"p/b"});
        assert_eq!(
            frame_system_line("retry_fallback_applied", &plain, false).unwrap().1,
            "模型降级：p/b → p/b"
        );
        let succeeded = serde_json::json!({"type":"retry_fallback_succeeded","model":"p/b"});
        assert_eq!(
            frame_system_line("retry_fallback_succeeded", &succeeded, false).unwrap().1,
            "降级模型已接管本轮：p/b"
        );
        assert_eq!(
            auto_retry_fallback_switched("p/a", "p/b", 1),
            "模型降级：p/a → p/b（备用模型第 1 个），重试次数重新从第 1 次计"
        );
        assert_eq!(
            auto_retry_fallback_failed("setModel failed"),
            "自动降级切换模型失败：setModel failed"
        );
        assert_eq!(
            auto_retry_fallback_failed(""),
            "自动重试失败"
        );
        assert_eq!(
            auto_retry_fallback_exhausted(3),
            "自动降级已到偏好列表最后一个模型（已尝试 3 个模型）"
        );
        assert_eq!(auto_switched("夜间", "p/b"), "自动切换「夜间」→ p/b");
    }

    #[test]
    fn 桌面续期提示覆盖计划拦截穷尽与空回合() {
        assert_eq!(
            auto_retry_scheduled(1, 3, 2, 429),
            "请求失败（错误码 429），2 秒后自动重试（第 1/3 次）"
        );
        assert_eq!(
            auto_retry_blocked("已达到 5 小时的使用上限", 429),
            "命中不重试规则「已达到 5 小时的使用上限」，本轮失败不再重试（HTTP 429）"
        );
        assert_eq!(
            auto_retry_exhausted(3),
            "自动重试已达上限（3 次），请稍后手动重试或检查模型服务"
        );
        assert_eq!(auto_retry_failed("timeout"), "自动重试失败：timeout");
        assert_eq!(auto_retry_failed(""), "自动重试失败");
        assert_eq!(
            empty_turn_resume(1, 1),
            "本轮模型只输出了思考，没有正文和工具调用，已自动发送「继续」（1/1）。"
        );
        assert_eq!(
            empty_turn_gave_up(1),
            "模型连续只输出思考、没有正文；已自动催促 1 次后停止。建议压缩上下文或换模型再试。"
        );
        assert!(auto_recovery_started("长时间未开始回应", 1, 2).contains("（1/2）"));
        assert_eq!(auto_recovery_in_progress(2), "正在自动恢复会话（第 2 次）…");
    }

    #[test]
    fn 未处理帧映射到系统行含扩展错误与配置警告() {
        let ext = serde_json::json!({"type":"extension_error","error":"boom"});
        assert_eq!(
            frame_system_line("extension_error", &ext, false),
            Some(("extension-error", "扩展错误：boom".to_string()))
        );
        let ext_empty = serde_json::json!({"type":"extension_error"});
        assert_eq!(frame_system_line("extension_error", &ext_empty, false).unwrap().1, "扩展错误：扩展执行出错");
        let ttsr = serde_json::json!({"type":"ttsr_triggered","rules":[{"name":"no-secret"},"no-emoji"]});
        assert_eq!(
            frame_system_line("ttsr_triggered", &ttsr, false).unwrap().1,
            "流规则命中并重发（no-secret、no-emoji）"
        );
        assert_eq!(
            frame_system_line("ttsr_triggered", &serde_json::json!({"type":"ttsr_triggered"}), false).unwrap().1,
            "流规则命中，引擎已中断并按规则重发"
        );
        let warnings = serde_json::json!({"type":"config_warnings_changed","warnings":[{"message":"bad key"},"missing provider"]});
        assert_eq!(
            frame_system_line("config_warnings_changed", &warnings, false).unwrap().1,
            "配置警告：bad key；missing provider"
        );
        assert_eq!(frame_system_line("config_warnings_changed", &serde_json::json!({"type":"config_warnings_changed","warnings":[]}), false), None);
        assert_eq!(
            frame_system_line("advisor_yielded", &serde_json::json!({"type":"advisor_yielded"}), false).unwrap().1,
            "顾问模型审查完成（笔记见下方提示行）"
        );
        assert_eq!(frame_system_line("todo_auto_clear", &serde_json::json!({"type":"todo_auto_clear"}), false), None);
    }

    #[test]
    fn empty_turn_is_nudged_at_most_once() {
        let mut state = RetryState::default();
        assert_eq!(
            state.on_empty_turn("u1", true),
            vec![ReliabilityAction::NudgeEmptyTurn {
                turn_key: "u1".into()
            }]
        );
        assert!(state.on_empty_turn("u1", true).is_empty());
        assert!(state.on_empty_turn("u2", true).is_empty());
        assert!(state.on_empty_turn("u2", false).is_empty());
    }

    #[test]
    fn recovery_probe_runs_when_due_even_during_a_turn() {
        let mut s = settings();
        s.model_fallback_enabled = true;
        let mut state = RetryState::default();
        assert_eq!(
            state.schedule_recovery("p/a", 100, &s),
            vec![ReliabilityAction::ScheduleRecovery]
        );
        assert!(state.tick(279, false, &s).is_empty());
        assert_eq!(
            state.tick(280, true, &s),
            vec![ReliabilityAction::ProbeRecovery {
                original: "p/a".into()
            }]
        );
        assert!(state.fallback_recovery.is_none());
        s.model_fallback_enabled = false;
        state.fallback_recovery = Some(RecoveryState {
            original: "p/a".into(),
            next_at: 300,
            generation: 0,
        });
        assert!(state.tick(300, false, &s).is_empty());
        assert!(state.fallback_recovery.is_none());
    }

    #[test]
    fn schedule_due_once_per_day_and_app_start_once() {
        let mut data = AutoSwitchData {
            rules: vec![
                rule(AutoSwitchKind::Schedule),
                rule(AutoSwitchKind::AppStart),
            ],
            ..Default::default()
        };
        data.rules[1].id = "start".into();
        assert_eq!(due_rules(&data, at("09:00"), false), vec!["r"]);
        assert!(due_rules(&data, at("09:01"), false).is_empty());
        data.last_fired.insert("r".into(), "2026-12-20".into());
        assert_eq!(due_rules(&data, at("09:00"), true), vec!["start"]);
        data.last_fired.insert("start".into(), "2026-12-19".into());
        assert_eq!(due_rules(&data, at("09:00"), true), vec!["start"]);
        assert!(due_rules(&data, at("09:00"), false).is_empty());
        assert_eq!(trigger_quota(" p "), vec!["p"]);
        assert!(trigger_quota(" ").is_empty());
    }

    #[test]
    fn rules_filter_sources_dedupe_targets_and_log_matches() {
        let r = rule(AutoSwitchKind::QuotaDrain);
        let sessions = vec![
            AutoSwitchSession {
                id: "s1".into(),
                current_model: "p/a".into(),
                running: false,
            },
            AutoSwitchSession {
                id: "s2".into(),
                current_model: "p/b".into(),
                running: false,
            },
            AutoSwitchSession {
                id: "s3".into(),
                current_model: "p/a".into(),
                running: true,
            },
            AutoSwitchSession {
                id: "s4".into(),
                current_model: "unknown".into(),
                running: false,
            },
        ];
        let plan = apply_rule(&r, "quota", &sessions, 123);
        assert_eq!(plan.live_switches, vec![("s3".into(), "p/b".into())]);
        assert_eq!(
            plan.pending_models,
            BTreeMap::from([("s1".into(), "p/b".into())])
        );
        assert_eq!(plan.log.as_ref().unwrap().sessions, 2);
        assert_eq!(plan.log.as_ref().unwrap().rule, "备用");
    }
}
