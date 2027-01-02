use super::*;

impl Actor {
    pub(super) fn cancel_user_task(&mut self, task_id: &str) {
        let Some(tab_id) = self.tab_id(task_id) else {
            return;
        };
        self.retry_states
            .entry(tab_id.clone())
            .or_default()
            .new_turn();
        self.restoring_models.remove(&tab_id);
    }
    /// 切模型时中止等待中的重试（引擎退避或桌面层待发 /retry）：返回是否取消了重试。
    pub(super) fn cancel_retry_on_model_switch(&mut self, tab_id: &str) -> bool {
        let transcript = self.transcripts.get(tab_id);
        let engine_retrying = transcript.is_some_and(|transcript| {
            transcript.retrying || transcript.retry_deadline.is_some() || transcript.retry_in_flight
        });
        let retry_in_flight = transcript.is_some_and(|transcript| transcript.retry_in_flight);
        let desktop_retrying = self.retry_takeover.contains(tab_id)
            || self
                .retry_states
                .get(tab_id)
                .is_some_and(|state| state.pending_retry.is_some());
        if !engine_retrying && !desktop_retrying {
            return false;
        }
        let _ = self.send(tab_id, "abort_retry", serde_json::json!({}));
        if retry_in_flight {
            // 重试请求在途或重试回合生成中：先中断当前回合，再由新模型重发 /retry。
            let _ = self.send(tab_id, "abort", serde_json::json!({}));
        }
        self.retry_takeover.remove(tab_id);
        self.nudge_deadlines.remove(tab_id);
        if let Some(state) = self.retry_states.get_mut(tab_id) {
            state.model_switched();
        }
        if let Some(transcript) = self.transcripts.get_mut(tab_id) {
            transcript.clear_retry();
        }
        self.defer_publish(tab_id);
        true
    }
    pub(super) fn tick_reliability(&mut self) {
        let now = crate::workbench::now_ms();
        let tabs = self.tabs.keys().cloned().collect::<Vec<_>>();
        for tab_id in tabs {
            let settings = self.reliability.clone();
            let running = self.running.get(&tab_id).copied().unwrap_or(false);
            let state = self.retry_states.entry(tab_id.clone()).or_default();
            let actions = state.tick(now, running, &settings);
            for action in actions {
                self.apply_reliability_action(&tab_id, action);
            }
        }
        self.check_nudge_deadlines(now);
        if now - self.last_recovery_check >= crate::reliability::RECOVERY_CHECK_INTERVAL_MS as i64 {
            self.last_recovery_check = now;
            self.check_turn_recovery(now);
        }
        self.expire_recovery_requests();
        if now - self.last_autoswitch_tick >= 1000 {
            self.last_autoswitch_tick = now;
            self.tick_autoswitch(now);
        }
    }
    pub(super) fn apply_reliability_action(
        &mut self,
        tab_id: &str,
        action: crate::reliability::ReliabilityAction,
    ) {
        use crate::reliability::ReliabilityAction;
        match action {
            ReliabilityAction::RetryNow => {
                if let Some(transcript) = self.transcripts.get_mut(tab_id) {
                    transcript.set_retry_in_flight(true);
                    self.publish(tab_id);
                }
                let _ = self.send(
                    tab_id,
                    "prompt",
                    serde_json::json!({"message": "/retry", "streamingBehavior": "followUp"}),
                );
                let (attempts, handled) = self
                    .retry_states
                    .get(tab_id)
                    .map(|state| (state.attempts, state.handled_failure_at))
                    .unwrap_or((0, None));
                self.nudge_deadlines.insert(
                    tab_id.to_string(),
                    (
                        crate::workbench::now_ms().max(0) as u64
                            + crate::reliability::TURN_START_TIMEOUT_MS,
                        attempts,
                        handled,
                    ),
                );
            }
            ReliabilityAction::NudgeEmptyTurn { .. } => {
                let _ = self.send(
                    tab_id,
                    "prompt",
                    serde_json::json!({"message": "继续", "streamingBehavior": "followUp"}),
                );
                self.notice(
                    tab_id,
                    &crate::reliability::empty_turn_resume(1, crate::reliability::EMPTY_TURN_RESUME_LIMIT),
                );
            }
            ReliabilityAction::SwitchModel { selector } => {
                let recovery = (self.reliability.model_fallback_enabled
                    && self.reliability.auto_retry_recover_original
                    && !self.current_model(tab_id).is_empty())
                .then(|| self.current_model(tab_id));
                if let Err(error) = self.switch_model(tab_id, &selector, recovery, false) {
                    self.notice(tab_id, &crate::reliability::auto_retry_fallback_failed(&error));
                }
            }
            ReliabilityAction::ProbeRecovery { original } => {
                let dirs = self.dirs.clone();
                let tab_id = tab_id.to_string();
                let request_id = format!("gpui-health-{}", next_id());
                let (sender, receiver) = mpsc::channel();
                self.health_receivers.push(receiver);
                self.pending_health
                    .insert(request_id.clone(), (tab_id, original.clone()));
                std::thread::spawn(move || {
                    let agent_dir = dirs.omp_dir().unwrap_or_default();
                    let result =
                        omp_core::model_health::probe_model_health_blocking(&agent_dir, &original);
                    let _ = sender.send((request_id, result));
                });
            }
            ReliabilityAction::Notice { text } => self.notice(tab_id, &text),
            ReliabilityAction::ScheduleRetry
            | ReliabilityAction::ScheduleRecovery
            | ReliabilityAction::CancelRetry => {}
        }
    }
    /// 超时未等到回合启动（agent_start）：改发一次「继续」，同一预算快照只触发一次。
    pub(super) fn check_nudge_deadlines(&mut self, now: i64) {
        let now = now.max(0) as u64;
        let due = self
            .nudge_deadlines
            .iter()
            .filter_map(|(tab_id, (deadline, attempts, handled))| {
                (now >= *deadline).then(|| (tab_id.clone(), *attempts, *handled))
            })
            .collect::<Vec<_>>();
        for (tab_id, attempts, handled) in due {
            self.nudge_deadlines.remove(&tab_id);
            if !self.running.get(&tab_id).copied().unwrap_or(false)
                || self.active_turns.contains(&tab_id)
                || !self.tabs.contains_key(&tab_id)
            {
                continue;
            }
            let same = self.retry_states.get(&tab_id).is_some_and(|state| {
                state.attempts == attempts && state.handled_failure_at == handled
            });
            if !same {
                continue;
            }
            let _ = self.send(
                &tab_id,
                "prompt",
                serde_json::json!({
                    "message": crate::reliability::recovery_continue_prompt(),
                    "streamingBehavior": "followUp"
                }),
            );
            if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                transcript.awaiting_response = false;
                transcript.push_system_line(
                    "retry",
                    crate::reliability::retry_not_started_fallback_text(),
                );
                self.publish(&tab_id);
            }
        }
    }
    /// 自动恢复定时检查：首响应超时或回合停滞时发起中止恢复（每会话最多 MAX_RECOVERY_ATTEMPTS 次）。
    pub(super) fn check_turn_recovery(&mut self, now: i64) {
        let now = now.max(0) as u64;
        let tabs = self.tabs.keys().cloned().collect::<Vec<_>>();
        for tab_id in tabs {
            if !self.running.get(&tab_id).copied().unwrap_or(false) {
                continue;
            }
            let Some(transcript) = self.transcripts.get(&tab_id) else {
                continue;
            };
            if transcript.recovery_phase.as_deref() == Some("recovering") {
                continue;
            }
            let attempts = self.recovery_attempts.get(&tab_id).copied().unwrap_or(0);
            let activity = self
                .turn_activities
                .get(&tab_id)
                .cloned()
                .unwrap_or_default();
            let recent_aux = (transcript.advisor_catchup
                || transcript.background_jobs > 0
                || transcript.has_pending_async_work == Some(true))
                && activity.last_progress_at > 0
                && now.saturating_sub(activity.last_progress_at)
                    < crate::reliability::TURN_STALL_TIMEOUT_MS;
            let input = crate::reliability::TurnStallInput {
                attempts,
                exited: false,
                streaming: transcript.busy,
                awaiting_response: transcript.awaiting_response,
                retrying: transcript.retrying,
                compacting: transcript.compacting,
                recent_aux_activity: recent_aux,
            };
            let Some(kind) = crate::reliability::diagnose_turn_stall(&activity, input, now)
            else {
                continue;
            };
            let attempt = attempts + 1;
            self.recovery_attempts.insert(tab_id.clone(), attempt);
            let kind_text = match kind {
                crate::reliability::TurnStallKind::FirstResponse => "长时间未开始回应",
                crate::reliability::TurnStallKind::Streaming => "长时间无进展",
            };
            let started = crate::reliability::auto_recovery_started(
                kind_text,
                attempt,
                crate::reliability::MAX_RECOVERY_ATTEMPTS,
            );
            let had_response = activity.responded;
            if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                transcript.set_recovery_phase(Some("recovering"));
                transcript.push_system_line("recovery", started);
                self.publish(&tab_id);
            }
            self.notice(
                &tab_id,
                &crate::reliability::auto_recovery_in_progress(attempt),
            );
            match self.send_request(
                &tab_id,
                "abort_and_restore_queue",
                serde_json::json!({
                    "timeoutMs": crate::reliability::RECOVERY_ABORT_TIMEOUT_MS,
                    "preserveRecovery": true
                }),
            ) {
                Ok(request_id) => {
                    self.recovery_requests.insert(
                        request_id,
                        RecoveryRequest {
                            tab_id,
                            kind,
                            had_response,
                            attempt,
                            deadline: Instant::now()
                                + Duration::from_millis(
                                    crate::reliability::RECOVERY_ABORT_TIMEOUT_MS,
                                ),
                        },
                    );
                }
                Err(_) => self.finish_recovery_restart(&tab_id),
            }
        }
    }
    /// 中止请求超时未应答：按重启路径恢复，避免卡在 recovering 阶段。
    pub(super) fn expire_recovery_requests(&mut self) {
        let now = Instant::now();
        let expired = self
            .recovery_requests
            .iter()
            .filter_map(|(id, request)| (now >= request.deadline).then(|| (id.clone(), request.tab_id.clone())))
            .collect::<Vec<_>>();
        for (id, tab_id) in expired {
            self.recovery_requests.remove(&id);
            self.finish_recovery_restart(&tab_id);
        }
    }
    pub(super) fn finish_recovery_continue(&mut self, recovery: &RecoveryRequest) {
        let tab_id = recovery.tab_id.clone();
        let _ = self.send(
            &tab_id,
            "prompt",
            serde_json::json!({
                "message": crate::reliability::recovery_continue_prompt(),
                "streamingBehavior": "followUp"
            }),
        );
        self.mark_recovery_done(&tab_id);
    }
    pub(super) fn finish_recovery_restart(&mut self, tab_id: &str) {
        let task_id = self
            .identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.to_string());
        // 重启后 Workbench 以真实 id 重开会话，继续指令挂在真实 id 上才能被 ready 事件命中。
        self.recovery_continue.insert(task_id.clone());
        let _ = self.updates.send(Update::RecoveryRestart { task_id });
        self.mark_recovery_done(tab_id);
    }
    pub(super) fn mark_recovery_done(&mut self, tab_id: &str) {
        self.recovery_attempts.insert(tab_id.to_string(), 0);
        let text = crate::reliability::auto_recovery_done_text();
        if let Some(transcript) = self.transcripts.get_mut(tab_id) {
            transcript.set_recovery_phase(Some("idle"));
            transcript.push_system_line("recovery", text);
            self.publish(tab_id);
        }
        self.notice(tab_id, text);
    }
    /// 失败详情带上游 max_tokens 上限时，按 98% 上限修正模型配置并回执（不重启会话）。
    pub(super) fn maybe_repair_max_tokens(&mut self, tab_id: &str, error_text: &str, selector: &str) {
        let Some(ceiling) = crate::reliability::parse_max_tokens_ceiling(error_text) else {
            return;
        };
        let Some((provider_hint, model_id)) = crate::reliability::split_selector(selector) else {
            return;
        };
        let applied = crate::reliability::repair_value_for(ceiling);
        if applied == 0 || self.max_tokens_repairs.get(selector).copied().unwrap_or(0) > 0 {
            return;
        }
        let Ok(providers) = omp_core::model_catalog::load_providers(&self.dirs) else {
            return;
        };
        let candidates = providers
            .iter()
            .filter(|provider| provider_hint.is_empty() || provider.id == provider_hint)
            .filter(|provider| provider.models.iter().any(|model| model.id == model_id))
            .collect::<Vec<_>>();
        if candidates.len() != 1 {
            return;
        }
        let mut provider = candidates[0].clone();
        let display = provider.alias.clone();
        let Some(model) = provider
            .models
            .iter_mut()
            .find(|model| model.id == model_id)
        else {
            return;
        };
        if !crate::reliability::should_repair_max_tokens(model.max_tokens, ceiling) {
            return;
        }
        model.max_tokens = applied;
        let label = if !display.trim().is_empty() {
            display
        } else {
            selector.to_string()
        };
        if crate::control::execute_data(
            &self.dirs,
            "models.providers.save",
            &serde_json::json!({ "provider": provider }),
            "",
        )
        .is_err()
        {
            return;
        }
        *self
            .max_tokens_repairs
            .entry(selector.to_string())
            .or_default() += 1;
        let line = crate::reliability::max_tokens_repaired_text(&label, applied);
        if let Some(transcript) = self.transcripts.get_mut(tab_id) {
            transcript.push_system_line("max-tokens", line);
            self.publish(tab_id);
        }
        self.notice(
            tab_id,
            &crate::reliability::max_tokens_repaired_toast(applied),
        );
    }
    pub(super) fn switch_model(
        &mut self,
        tab_id: &str,
        selector: &str,
        recovery: Option<String>,
        restoring: bool,
    ) -> Result<(), String> {
        let (provider, model_id) = selector
            .split_once('/')
            .ok_or_else(|| format!("模型选择器必须为 provider/id：{selector}"))?;
        let request_id = self.send_request(
            tab_id,
            "set_model",
            serde_json::json!({"provider": provider, "modelId": model_id}),
        )?;
        self.pending_model_switch
            .insert(request_id, (tab_id.into(), recovery, restoring, selector.to_string()));
        Ok(())
    }
    pub(super) fn model_candidates(&self, tab_id: &str) -> Vec<crate::reliability::FallbackCandidate> {
        self.model_options
            .get(tab_id)
            .map(|models| {
                models
                    .iter()
                    .map(|(provider, id)| crate::reliability::FallbackCandidate {
                        selector: format!("{provider}/{id}"),
                        provider: provider.clone(),
                        id: id.clone(),
                        available: true,
                        unavailable_windows: self
                            .reliability
                            .custom_fallback_chain
                            .iter()
                            .find(|entry| {
                                crate::reliability::selector_matches(
                                    &entry.selector,
                                    &format!("{provider}/{id}"),
                                )
                            })
                            .map(|entry| entry.windows.clone())
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    pub(super) fn current_model(&self, tab_id: &str) -> String {
        self.session_models.get(tab_id).cloned().unwrap_or_default()
    }
    pub(super) fn sync_model_state(&mut self, tab_id: &str, value: &Value) {
        let state = value.get("state").unwrap_or(value);
        let model = state.get("model").or_else(|| state.get("currentModel"));
        let selector = match model {
            Some(Value::String(selector)) => selector.clone(),
            Some(Value::Object(model)) => {
                let provider = model
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let id = model
                    .get("id")
                    .or_else(|| model.get("modelId"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if provider.is_empty() {
                    id.to_string()
                } else {
                    format!("{provider}/{id}")
                }
            }
            _ => return,
        };
        if !selector.is_empty() {
            self.session_models.insert(tab_id.into(), selector);
        }
    }
    pub(super) fn tick_autoswitch(&mut self, now: i64) {
        let local = chrono::DateTime::from_timestamp_millis(now)
            .unwrap_or_default()
            .with_timezone(&chrono::Local)
            .naive_local();
        let due = crate::reliability::due_rules(&self.autoswitch, local, !self.autoswitch_started);
        self.autoswitch_started = true;
        for id in due {
            if self.autoswitch.rules.iter().any(|rule| {
                rule.id == id && rule.kind == crate::settings::reliability::AutoSwitchKind::Schedule
            }) {
                self.autoswitch
                    .last_fired
                    .insert(id.clone(), local.format("%Y-%m-%d").to_string());
            }
            self.run_autoswitch(&id, now);
        }
    }
    pub(super) fn run_autoswitch(&mut self, id: &str, now: i64) {
        let Some(rule) = self
            .autoswitch
            .rules
            .iter()
            .find(|rule| rule.id == id)
            .cloned()
        else {
            return;
        };
        let disk = omp_core::catalog::list_sessions(&self.dirs, 1000, false).unwrap_or_default();
        let live: HashMap<String, String> = self
            .tabs
            .iter()
            .map(|(tab, _wire)| {
                (
                    self.identities
                        .get(tab)
                        .cloned()
                        .unwrap_or_else(|| tab.clone()),
                    tab.clone(),
                )
            })
            .collect();
        let mut sessions = Vec::new();
        for session in disk {
            sessions.push(crate::reliability::AutoSwitchSession {
                id: session.id.clone(),
                current_model: session.model.clone(),
                running: self
                    .running
                    .get(&live.get(&session.id).cloned().unwrap_or_default())
                    .copied()
                    .unwrap_or(false),
            });
        }
        for (task_id, tab_id) in &live {
            if !sessions.iter().any(|session| &session.id == task_id) {
                sessions.push(crate::reliability::AutoSwitchSession {
                    id: task_id.clone(),
                    current_model: self.current_model(tab_id),
                    running: true,
                });
            }
        }
        let trigger = match rule.kind {
            crate::settings::reliability::AutoSwitchKind::AppStart => "app_start",
            crate::settings::reliability::AutoSwitchKind::QuotaDrain => "quota",
            crate::settings::reliability::AutoSwitchKind::Schedule => "schedule",
        };
        let plan = crate::reliability::apply_rule(&rule, trigger, &sessions, now);
        let mut switched = 0u32;
        for (task_id, selector) in plan.live_switches {
            let tab = live.get(&task_id).cloned().unwrap_or(task_id);
            match self.switch_model(&tab, &selector, None, false) {
                Ok(()) => {
                    switched += 1;
                    let text = crate::reliability::auto_switched(&rule.name, &selector);
                    self.notice(&tab, &text);
                }
                Err(error) => self.notice(&tab, &format!("自动切换失败：{error}")),
            }
        }
        self.autoswitch.pending_models.extend(plan.pending_models);
        if let Some(log) = plan.log {
            self.autoswitch.logs.insert(0, log);
            self.autoswitch.logs.truncate(50);
        }
        if let Err(error) = crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch) {
            log::warn!("保存自动切换结果失败：{error}");
        }
        if rule.switch_primary {
            if let Ok(mut values) = crate::settings::store::load(&self.dirs) {
                values.default_model = rule.to_selector.clone();
                if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
                    log::warn!("保存默认模型失败：{error}");
                } else {
                    let _ = self
                        .updates
                        .send(Update::DefaultModelChanged(rule.to_selector.clone()));
                }
            }
        }
        if rule.kind == crate::settings::reliability::AutoSwitchKind::Schedule {
            let today = local_date(now);
            self.autoswitch.last_fired.insert(rule.id.clone(), today);
        }
        if switched > 0 || !self.autoswitch.pending_models.is_empty() {
            if let Err(error) =
                crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch)
            {
                log::warn!("保存自动切换状态失败：{error}");
            }
        }
    }
}
