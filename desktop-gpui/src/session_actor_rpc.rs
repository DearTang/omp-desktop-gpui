use super::*;

impl Actor {
    pub(super) fn notice(&self, tab_id: &str, text: &str) {
        let _ = self.updates.send(Update::ReliabilityNotice {
            task_id: self
                .identities
                .get(tab_id)
                .cloned()
                .unwrap_or_else(|| tab_id.into()),
            text: text.into(),
        });
    }
    /// 记录一条 RPC 初始化降级项并推给诊断抽屉（同一项不重复记）。
    pub(super) fn record_init_degraded(&mut self, tab_id: &str, item: &str) {
        let entry = self.init_degraded.entry(tab_id.to_owned()).or_default();
        if !entry.iter().any(|existing| existing == item) {
            entry.push(item.to_owned());
        }
        self.emit_rpc_diagnostics();
    }
    pub(super) fn emit_rpc_diagnostics(&self) {
        let mut degraded: Vec<String> = Vec::new();
        for items in self.init_degraded.values() {
            for item in items {
                if !degraded.contains(item) {
                    degraded.push(item.clone());
                }
            }
        }
        let _ = self.updates.send(Update::RpcDiagnostics {
            protocol_version: self.protocol_versions.values().next().copied(),
            degraded,
        });
    }
    pub(super) fn alias_of(&self, task_id: &str) -> Option<String> {
        if self.tabs.contains_key(task_id) {
            return Some(task_id.into());
        }
        self.identities
            .iter()
            .find(|(alias, real)| {
                real.as_str() == task_id && self.tabs.contains_key(alias.as_str())
            })
            .map(|(alias, _)| alias.clone())
    }
    pub(super) fn tab_id(&self, task_id: &str) -> Option<String> {
        self.alias_of(task_id)
            .and_then(|alias| self.tabs.get(&alias).cloned())
    }
    pub(super) fn refresh_catalog(&mut self, refresh: bool) -> Result<(), String> {
        let mut sessions = omp_core::catalog::list_sessions(&self.dirs, 1000, refresh)?;
        let lean = omp_core::session_lean::lean_ids(&self.dirs).unwrap_or_default();
        for session in &mut sessions {
            session.lean = lean.contains(&session.id);
        }
        if omp_core::desktop_sessions::needs_rebuild(&self.dirs) {
            let running = self.transcripts.keys().cloned().collect::<Vec<_>>();
            let _ = omp_core::desktop_sessions::enable(&self.dirs, &sessions, &running);
        }
        let paths = sessions
            .iter()
            .map(|session| session.cwd.clone())
            .collect::<Vec<_>>();
        if let Ok(mut owners) = omp_core::worktree_owners::WorktreeOwners::load(&self.dirs) {
            if let Err(error) = owners.resolve(&self.dirs, &paths) {
                log::warn!("解析 worktree 归属失败：{error}");
            }
            let _ = self
                .updates
                .send(Update::WorktreeOwners(owners.entries().clone()));
        }
        let _ = self.updates.send(Update::Sessions(sessions));
        Ok(())
    }
    pub(super) fn set_run_state(&mut self, task_id: &str, running: bool, error: Option<String>) {
        if let Some(error) = error.as_ref() {
            // 记下本次失败：run() 靠它判断这条错误是否已经回填给界面。
            self.last_failure = Some((task_id.to_owned(), error.clone()));
        }
        self.running.insert(task_id.into(), running);
        if !running {
            if let Some(original) = self.restoring_models.take(task_id) {
                if let Err(error) =
                    self.switch_model(task_id, &original.clone(), Some(original), true)
                {
                    self.notice(task_id, &format!("恢复原模型失败：{error}"));
                }
            }
        }
        let _ = self.updates.send(Update::RunState {
            task_id: task_id.into(),
            running,
            error: error.clone(),
        });
        if let Some(real_id) = self.identities.get(task_id) {
            let _ = self.updates.send(Update::RunState {
                task_id: real_id.clone(),
                running,
                error,
            });
        }
    }
    pub(super) fn set_error(&mut self, task_id: &str, error: String) {
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.last_error = Some(error);
            self.publish(task_id);
        }
    }
    pub(super) fn respond_ui(
        &mut self,
        task_id: &str,
        request_id: &str,
        fields: &Value,
    ) -> Result<(), String> {
        let tab_id = self.tab_id(task_id).ok_or("会话尚未连接")?;
        let response = ui_response(request_id, fields);
        send_agent_line(
            omp_core::agent::shared_registry(),
            &tab_id,
            &response.to_string(),
        )?;
        self.approvals.remove(request_id);
        Ok(())
    }
    /// 界面已先把请求出队；进程写入失败时重新发回 UI 队列，避免请求丢失。
    pub(super) fn respond_ui_or_requeue(&mut self, task_id: &str, request_id: &str, fields: &Value) {
        if let Err(error) = self.respond_ui(task_id, request_id, fields) {
            log::warn!("扩展 UI 应答发送失败，重新排队 request_id={request_id}: {error}");
            if let Some(pending) = self.approvals.get(request_id).cloned() {
                let _ = self.updates.send(Update::Approval {
                    task_id: pending.task_id,
                    request: pending.request,
                    received_at_ms: pending.received_at_ms,
                });
            }
        }
    }
    pub(super) fn send(&mut self, task_id: &str, command_type: &str, payload: Value) -> Result<(), String> {
        self.send_request(task_id, command_type, payload)
            .map(|_| ())
    }
    pub(super) fn send_request(
        &mut self,
        task_id: &str,
        command_type: &str,
        payload: Value,
    ) -> Result<String, String> {
        let tab_id = self.tab_id(task_id).ok_or("会话尚未连接")?;
        // 进程已不在注册表（已停止/正在关闭）时直接失败，避免向死会话写管道刷 WARN。
        if !omp_core::agent::has_agent_process(omp_core::agent::shared_registry(), &tab_id) {
            return Err(format!("标签 {tab_id} 没有运行中的会话"));
        }
        let id = format!("gpui-{}", next_id());
        let mut request = serde_json::json!({"id": id, "type": command_type});
        if let Some(fields) = payload.as_object() {
            for (key, value) in fields {
                request[key] = value.clone();
            }
        }
        send_agent_line(
            omp_core::agent::shared_registry(),
            &tab_id,
            &request.to_string(),
        )
        .map_err(|error| format!("发送 {command_type} 失败：{error}"))?;
        self.pending.insert(
            id.clone(),
            PendingRequest {
                tab_id,
                command: command_type.into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        Ok(id)
    }
    pub(super) fn expire_requests(&mut self) {
        let now = Instant::now();
        let expired = self
            .pending
            .iter()
            .filter_map(|(id, request)| {
                (now >= request.deadline)
                    .then(|| (id.clone(), request.tab_id.clone(), request.command.clone()))
            })
            .collect::<Vec<_>>();
        for (id, tab_id, command) in expired {
            self.pending.remove(&id);
            let error = format!("请求超时：{command}（180 秒）");
            // 记住被丢弃的延迟提示词：超时后它再也不会被投递，
            // 必须把失败回填到界面，否则用户输入静默消失。
            let deferred = self.after_response.remove(&id);
            if let Some((tab_id, rpc_command, tag)) = self.rpc_waiters.remove(&id) {
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                let _ = self.updates.send(Update::RpcResult {
                    task_id,
                    command: rpc_command,
                    tag,
                    result: Err(error.clone()),
                });
                continue;
            }
            if let Some((task_id, _)) = self.pending_fast_mode.remove(&id) {
                let _ = self.updates.send(Update::FastMode {
                    task_id,
                    enabled: false,
                    supported: true,
                    error: Some(error.clone()),
                });
            }
            if let Some((target, _, _, _)) = self.pending_model_switch.remove(&id) {
                self.retry_after_switch.remove(&target);
                self.notice(&target, &error);
            }
            if command == "goal" {
                if let Some((_, goal)) = self
                    .pending_goals
                    .iter_mut()
                    .find(|(_, goal)| goal.request_id.as_deref() == Some(id.as_str()))
                {
                    goal.request_id = None;
                }
            }
            if command == "get_messages_page" {
                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                    transcript.set_history_error(Some(format!("加载历史超时：{error}")));
                }
                self.finish_history(&tab_id);
            }
            if matches!(command.as_str(), "prompt" | "get_messages_page" | "goal") {
                self.set_error(&tab_id, error.clone());
            }
            if command == "prompt" {
                self.set_run_state(&tab_id, false, Some(error.clone()));
                self.finish_management_run(&tab_id, false, &error);
            } else if matches!(command.as_str(), "set_model" | "set_thinking_level") {
                self.notice(&tab_id, &error);
                if let Some(deferred) = deferred {
                    // 切模型/思考等级超时不代表提示词本身发不出去：
                    // 降级为「按当前设置继续发」，只有连提示词都投不出去才报失败。
                    if let Err(send_error) =
                        self.queue_or_send(&deferred.task_id, deferred.payload)
                    {
                        let message = format!("{error}，提示词未送达：{send_error}");
                        self.set_error(&deferred.task_id, message.clone());
                        self.set_run_state(&deferred.task_id, false, Some(message));
                    }
                }
            } else if command != "set_event_filter" {
                self.notice(&tab_id, &error);
            }
        }
    }
    pub(super) fn expire_ready_tabs(&mut self) {
        let now = Instant::now();
        let expired = self
            .ready_started
            .iter()
            .filter_map(|(tab_id, started)| {
                (now.duration_since(*started) >= Duration::from_secs(180)).then(|| tab_id.clone())
            })
            .collect::<Vec<_>>();
        for tab_id in expired {
            let error = "RPC ready 超时（180 秒）".to_owned();
            if self.cross_sessions.contains(&tab_id) {
                // 跨项目进程归桥所有，Actor 只保留 mirror 等桥的 closed。
                self.ready_started.remove(&tab_id);
                self.set_run_state(&tab_id, false, Some(error.clone()));
                self.set_error(&tab_id, error);
                continue;
            }
            omp_core::agent::stop_agent_process(omp_core::agent::shared_registry(), &tab_id);
            self.clear_task_state(&tab_id);
            self.tabs.remove(&tab_id);
            self.set_run_state(&tab_id, false, Some(error.clone()));
            self.set_error(&tab_id, error.clone());
            self.finish_management_run(&tab_id, false, &error);
            let _ = self.updates.send(Update::Closed {
                task_id: tab_id.clone(),
            });
            if let Some(real_id) = self.identities.get(&tab_id) {
                let _ = self.updates.send(Update::Closed {
                    task_id: real_id.clone(),
                });
            }
        }
    }
    pub(super) fn clear_task_state(&mut self, task_id: &str) {
        let tab_id = self.tab_id(task_id).unwrap_or_else(|| task_id.to_owned());
        self.cross_session_frames.remove(&tab_id);
        self.pending.retain(|_, request| request.tab_id != tab_id);
        self.pending_health.retain(|_, (tab, _)| tab != &tab_id);
        self.after_response
            .retain(|_, prompt| prompt.task_id != task_id && prompt.task_id != tab_id);
        self.pending_fast_mode
            .retain(|_, (tab, _)| tab != &task_id && tab != &tab_id);
        self.pending_slow_mode
            .retain(|_, (tab, _)| tab != &task_id && tab != &tab_id);
        self.slow_mode_latest.remove(&tab_id);
        self.pending_model_switch
            .retain(|_, (tab, _, _, _)| tab != &tab_id);
        self.retry_after_switch.remove(&tab_id);
        self.fast_mode_latest.remove(&tab_id);
        self.ready_started.remove(&tab_id);
        self.ready_tabs.remove(&tab_id);
        self.queued_history.remove(&tab_id);
        self.expecting_history.remove(&tab_id);
        self.history_waiters.remove(&tab_id);
        self.history_waiters.remove(task_id);
        self.history_done.remove(&tab_id);
        self.history_cursors.remove(&tab_id);
        self.history_seen_cursors.remove(&tab_id);
        self.history_full.remove(&tab_id);
        self.restored.remove(&tab_id);
        self.history_retry_due.remove(&tab_id);
        self.history_retry_counts.remove(&tab_id);
        self.history_retry_started.remove(&tab_id);
        self.history_stale_reset.remove(&tab_id);
        self.history_pages.remove(&tab_id);
        self.history_flushed.remove(&tab_id);
        self.goal_states.remove(&tab_id);
    }
    pub(super) fn goal_task_id(&self, tab_id: &str) -> String {
        self.identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.into())
    }
    pub(super) fn sync_goal_state(&mut self, tab_id: &str, value: &Value) {
        let state = value
            .get("state")
            .or_else(|| value.get("goal"))
            .unwrap_or(value);
        let task_id = self.goal_task_id(tab_id);
        self.goal_states.insert(tab_id.into(), state.clone());
        let _ = self.updates.send(Update::Goal {
            task_id,
            state: state.clone(),
        });
    }
    pub(super) fn queue_or_send(&mut self, task_id: &str, payload: Value) -> Result<(), String> {
        let Some(tab_id) = self.tab_id(task_id) else {
            return Err("会话尚未连接".to_owned());
        };
        let ready = self.ready_tabs.contains(&tab_id);
        if ready
            && (self.history_done.contains(&tab_id) || !self.expecting_history.contains(&tab_id))
        {
            self.send(&tab_id, "prompt", payload)?;
        } else {
            self.history_waiters
                .entry(tab_id.clone())
                .or_default()
                .push((task_id.into(), payload));
            // 会话还没就绪时提示词只是排队：告诉用户它没丢，
            // 否则界面看起来像「输入没反应」。
            self.notice(task_id, "会话尚未就绪，提示词已排队等待发送");
        }
        Ok(())
    }
    pub(super) fn finish_management_run(&mut self, task_id: &str, succeeded: bool, error: &str) {
        let Some(run_id) = self.management_runs.remove(task_id) else {
            return;
        };
        let session_id = self
            .identities
            .get(task_id)
            .cloned()
            .unwrap_or_else(|| task_id.into());
        let result = self
            .transcripts
            .get(task_id)
            .map(last_assistant_text)
            .unwrap_or_default();
        if let Err(error) = crate::management::finish_management_run(
            &self.dirs,
            &run_id,
            &session_id,
            succeeded,
            error,
            &result,
        ) {
            log::warn!("任务运行记录收尾失败：{error}");
        }
        let _ = self.updates.send(Update::ManagementChanged);
    }
    /// 命令通道等待时长：默认 200ms，有等待节流到期的发布时提前唤醒。
    pub(super) fn next_command_timeout(&self) -> Duration {
        let base = Duration::from_millis(200);
        let Some(earliest) = self
            .dirty_publish
            .iter()
            .map(|tab| {
                self.last_publish_at
                    .get(tab)
                    .map(|at| PUBLISH_THROTTLE.saturating_sub(at.elapsed()))
                    .unwrap_or(Duration::ZERO)
            })
            .min()
        else {
            return base;
        };
        earliest.max(Duration::from_millis(1)).min(base)
    }
    /// 到期的待发布 tab 立即发布，未到期的留到下一个节流窗口。
    pub(super) fn flush_due_publishes(&mut self) {
        if self.dirty_publish.is_empty() {
            return;
        }
        let due: Vec<String> = self
            .dirty_publish
            .iter()
            .filter(|tab| {
                self.last_publish_at
                    .get(*tab)
                    .is_none_or(|at| at.elapsed() >= PUBLISH_THROTTLE)
            })
            .cloned()
            .collect();
        for tab in due {
            self.dirty_publish.remove(&tab);
            self.publish(&tab);
        }
    }
    /// 高频事件路径延迟发布：同 tab 在 PUBLISH_THROTTLE 窗口内合并成一次克隆与推送。
    pub(super) fn defer_publish(&mut self, task_id: &str) {
        self.dirty_publish.insert(task_id.to_owned());
    }
    pub(super) fn publish(&mut self, task_id: &str) {
        self.last_publish_at.insert(task_id.to_owned(), Instant::now());
        let Some((signature, key, cached_plan)) =
            self.transcripts.get(task_id).map(|transcript| {
                let signature = PlanScanSignature::from(transcript);
                let key = if !transcript.session_id.is_empty() {
                    transcript.session_id.clone()
                } else {
                    self.identities
                        .get(task_id)
                        .cloned()
                        .unwrap_or_else(|| task_id.to_owned())
                };
                let cached = self
                    .plan_cache
                    .get(task_id)
                    .filter(|(cached_signature, _)| cached_signature == &signature)
                    .map(|(_, text)| text.clone());
                (signature, key, cached)
            })
        else {
            return;
        };
        let plan = match cached_plan {
            Some(text) => text,
            None => {
                let text = self
                    .transcripts
                    .get(task_id)
                    .map(|transcript| {
                        omp_core::plan_detect::latest_plan_text(&transcript.messages)
                    })
                    .unwrap_or_default();
                if self.plan_cache.len() >= 256 && !self.plan_cache.contains_key(task_id) {
                    self.plan_cache.clear();
                }
                self.plan_cache
                    .insert(task_id.to_owned(), (signature, text.clone()));
                text
            }
        };
        if !plan.trim().is_empty()
            && self
                .saved_plans
                .get(task_id)
                .is_none_or(|(saved_key, saved)| saved_key != &key || saved != &plan)
        {
            match omp_core::session_plan::save_plan(&self.dirs, &key, &plan) {
                Ok(()) => {
                    self.saved_plans.insert(task_id.to_owned(), (key, plan));
                }
                Err(error) => log::warn!("保存会话计划失败：{error}"),
            }
        }
        if let Some(transcript) = self.transcripts.get(task_id) {
            let _ = self.updates.send(Update::Transcript {
                task_id: task_id.into(),
                transcript: transcript.clone(),
            });
            if let Some(real_id) = self.identities.get(task_id) {
                let _ = self.updates.send(Update::Transcript {
                    task_id: real_id.clone(),
                    transcript: transcript.clone(),
                });
            }
        }
    }
    pub(super) fn register_goal(&mut self, tab_id: &str) {
        let real_id = self.identities.get(tab_id).cloned();
        let Some(real_id) = real_id else {
            return;
        };
        if self.pending_goals.contains_key(tab_id) {
            if self.pending_goals[tab_id].request_id.is_none() {
                self.send_pending_goal(tab_id);
            }
            return;
        }
        let Some((path, goal)) = [tab_id, real_id.as_str()].into_iter().find_map(|session| {
            let path = self
                .dirs
                .data_dir()
                .join("ompdesktop/goals")
                .join(format!("{session}.json"));
            let bytes = std::fs::read(&path).ok()?;
            let goal = serde_json::from_slice::<Value>(&bytes).ok()?;
            Some((path, goal))
        }) else {
            return;
        };
        let Some(mut payload) = goal.as_object().cloned() else {
            return;
        };
        if let Some(budget) = payload.remove("tokenBudget") {
            payload.insert("token_budget".into(), budget);
        }
        payload.insert("op".into(), Value::String("create".into()));
        self.pending_goals.insert(
            tab_id.into(),
            PendingGoal {
                payload: Value::Object(payload),
                path,
                request_id: None,
            },
        );
        self.send_pending_goal(tab_id);
    }
    pub(super) fn send_pending_goal(&mut self, tab_id: &str) {
        let Some(goal) = self.pending_goals.get(tab_id) else {
            return;
        };
        let payload = goal.payload.clone();
        if !self.ready_tabs.contains(tab_id) {
            return;
        }
        match self.send_request(tab_id, "goal", payload) {
            Ok(request_id) => {
                if let Some(goal) = self.pending_goals.get_mut(tab_id) {
                    goal.request_id = Some(request_id);
                }
            }
            Err(error) => self.set_error(tab_id, format!("登记会话目标失败：{error}")),
        }
    }
    pub(super) fn retain_goal(&mut self, tab_id: &str) {
        let Some(goal) = self.pending_goals.remove(tab_id) else {
            return;
        };
        let bytes = match serde_json::to_vec(&goal.payload) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::warn!("序列化会话目标失败：{error}");
                return;
            }
        };
        if let Err(error) = omp_core::file_storage::atomic_write(&goal.path, &bytes) {
            log::warn!("保留会话目标失败：{error}");
        }
    }
    pub(super) fn session_created(&mut self, tab_id: &str, value: &Value) {
        let Some(real_id) = session_id_from_state(value) else {
            return;
        };
        if real_id.is_empty() || real_id == tab_id {
            return;
        }
        self.identities.insert(tab_id.into(), real_id.clone());
        if let Some(selector) = self.selected_models.remove(tab_id) {
            self.selected_models.insert(real_id.clone(), selector);
        }
        if self.lean_tabs.contains(tab_id) {
            if let Err(error) =
                omp_core::session_lean::set_lean(&self.dirs, &[real_id.clone()], true)
            {
                self.set_error(tab_id, format!("登记精简模式失败：{error}"));
            }
        }
        if let Err(error) =
            crate::session_prompt::migrate_session_bindings(&self.dirs, tab_id, &real_id)
        {
            self.set_error(tab_id, format!("迁移人格/记忆绑定失败：{error}"));
        }
        let file = session_file_from_state(value).unwrap_or_default();
        if !file.is_empty() {
            if let Err(error) = omp_core::desktop_sessions::mark(&self.dirs, &[file.clone()]) {
                log::warn!("登记桌面会话来源失败：{error}");
            }
        }
        let title = value
            .get("sessionName")
            .or_else(|| value.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("新会话");
        let lean = self.lean_tabs.contains(tab_id);
        let session = SessionMeta {
            id: real_id.clone(),
            title: title.into(),
            cwd: self.workspaces.get(tab_id).cloned().unwrap_or_default(),
            file,
            modified: crate::workbench::now_ms() as f64 / 1000.0,
            owned: true,
            lean,
            ..Default::default()
        };
        self.register_goal(tab_id);
        let alive = omp_core::agent::shared_registry()
            .processes()
            .contains_key(tab_id);
        let _ = self.updates.send(Update::SessionAlive {
            task_id: real_id.clone(),
            alive,
        });
        let _ = self.updates.send(Update::SessionCreated {
            task_id: tab_id.into(),
            session,
        });
        self.sync_fast_mode_state(tab_id, value);
        self.sync_slow_mode_state(tab_id, value);
    }
    pub(super) fn sync_fast_mode_state(&mut self, tab_id: &str, value: &Value) {
        let state = value.get("state").unwrap_or(value);
        let Some(enabled) = state
            .get("fastModeEnabled")
            .or_else(|| state.get("fastMode"))
            .and_then(Value::as_bool)
        else {
            return;
        };
        let task_id = self
            .identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.into());
        let _ = self.updates.send(Update::FastMode {
            task_id,
            enabled,
            supported: state.get("fastModeSupported").and_then(Value::as_bool) == Some(true),
            error: None,
        });
    }
    pub(super) fn sync_slow_mode_state(&mut self, tab_id: &str, value: &Value) {
        let state = value.get("state").unwrap_or(value);
        let Some(supported) = state.get("slowModeSupported").and_then(Value::as_bool) else {
            return;
        };
        let task_id = self
            .identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.into());
        let _ = self.updates.send(Update::SlowMode {
            task_id,
            enabled: state.get("slowModeEnabled").and_then(Value::as_bool) == Some(true),
            supported,
            scope: state
                .get("slowModeScope")
                .and_then(Value::as_str)
                .unwrap_or("session")
                .to_string(),
            error: None,
        });
    }
}
