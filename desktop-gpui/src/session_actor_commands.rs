use super::*;

impl Actor {
    pub(super) fn handle(&mut self, command: Command) -> Result<(), String> {
        match command {
            Command::Wake => {
                self.wake_pending
                    .store(false, std::sync::atomic::Ordering::SeqCst);
            }
            Command::Rpc {
                task_id,
                command,
                params,
                tag,
            } => {
                let Some(tab_id) = self.tab_id(&task_id) else {
                    let _ = self.updates.send(Update::RpcResult {
                        task_id,
                        command,
                        tag,
                        result: Err("会话尚未连接".into()),
                    });
                    return Ok(());
                };
                match self.send_request(&task_id, &command, params) {
                    Ok(id) => {
                        self.rpc_waiters.insert(id, (tab_id, command, tag));
                    }
                    Err(error) => {
                        let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                        let _ = self.updates.send(Update::RpcResult {
                            task_id,
                            command,
                            tag,
                            result: Err(error),
                        });
                    }
                }
            }
            Command::Open {
                task_id,
                cwd,
                resume,
                restore,
                approval_mode,
                run_id,
                lean,
                model,
                resume_model,
            } => {
                if lean {
                    self.lean_tabs.insert(task_id.clone());
                }
                if let Some(run_id) = run_id {
                    self.management_runs.insert(task_id.clone(), run_id);
                }
                if let Some(mode) = &approval_mode {
                    self.session_modes.insert(task_id.clone(), mode.clone());
                }
                if let Some(selector) = model.clone().filter(|value| !value.trim().is_empty()) {
                    self.selected_models.insert(task_id.clone(), selector);
                }
                // 跨项目会话以 cross-N 键登记；Workbench 可能用解析后的真实 id 打开，
                // 先按真实 id 反查跨项目 tab 键，避免绕过跨会话分支
                let cross_key = if self.cross_sessions.contains(&task_id) {
                    Some(task_id.clone())
                } else {
                    self.identities
                        .iter()
                        .find(|(alias, real)| {
                            real.as_str() == task_id.as_str()
                                && self.cross_sessions.contains(*alias)
                        })
                        .map(|(alias, _)| alias.clone())
                };
                if let Some(cross_key) = cross_key {
                    if self.cross_session_closed.contains(&cross_key) {
                        return Err("跨项目会话已关闭".to_owned());
                    }
                    return Ok(());
                }
                if self.tabs.contains_key(&task_id) || self.alias_of(&task_id).is_some() {
                    // 预热复用时会对同一临时 id 再发一次 Open：新会话无需重放历史，
                    // 直接保留已启动的进程，等 Prompt 走正常排队/发送链路即可。
                    if resume.is_empty() {
                        return Ok(());
                    }
                    return self.restore_history(&task_id);
                }
                let running = omp_core::agent::shared_registry()
                    .processes()
                    .contains_key(&task_id);
                self.tabs.insert(task_id.clone(), task_id.clone());
                self.workspaces.insert(task_id.clone(), cwd.clone());
                self.transcripts.entry(task_id.clone()).or_default();
                if resume.is_empty() {
                    self.fallback_fired.remove(&task_id);
                }
                self.publish(&task_id);
                if running {
                    self.ready_started.insert(task_id.clone(), Instant::now());
                    self.set_run_state(&task_id, false, None);
                    let _ = self.updates.send(Update::SessionAlive {
                        task_id: task_id.clone(),
                        alive: true,
                    });
                    return self.restore_history(&task_id);
                }
                let has_resume = !resume.is_empty();
                let session_model = if has_resume {
                    resume_model
                        .filter(|model| !model.trim().is_empty())
                        .unwrap_or_else(|| {
                            omp_core::catalog::list_sessions(&self.dirs, 1000, false)
                                .ok()
                                .and_then(|sessions| {
                                    sessions.into_iter().find(|session| session.id == task_id)
                                })
                                .map(|session| session.model)
                                .unwrap_or_default()
                        })
                } else {
                    String::new()
                };
                let result = (|| {
                    let remote = remote_target_for_project(&self.dirs, &cwd)?;
                    if !has_resume && !self.management_runs.contains_key(&task_id) {
                        crate::session_prompt::claim_pending_bindings(&self.dirs, &task_id, &cwd)?;
                    }
                    let pending_model = self.autoswitch.pending_models.remove(&task_id);
                    if pending_model.is_some() {
                        if let Err(error) =
                            crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch)
                        {
                            log::warn!("消费待切换模型失败：{error}");
                        }
                    }
                    let prompt = crate::session_prompt::compose_session_prompt(
                        &self.dirs,
                        &task_id,
                        &cwd,
                        has_resume || self.management_runs.contains_key(&task_id),
                    )
                    .map_err(|error| format!("读取人格/记忆配置失败：{error}"))?;
                    let settings_values = crate::settings::store::load(&self.dirs).ok();
                    start_agent_process(
                        omp_core::agent::shared_registry(),
                        AgentStartOptions {
                            tab_id: task_id.clone(),
                            cwd: cwd.clone(),
                            resume: has_resume.then(|| resume),
                            restore,
                            untrusted_project: settings_values
                                .as_ref()
                                .is_some_and(|values| values.untrusted_project),
                            model: pending_model
                                .or_else(|| model.clone())
                                .or_else(|| self.selected_models.get(&task_id).cloned())
                                .or_else(|| {
                                    self.tab_id(&task_id)
                                        .and_then(|tab| self.selected_models.get(&tab).cloned())
                                })
                                .or_else(|| (!session_model.is_empty()).then_some(session_model)),
                            approval_mode,
                            thinking: lean.then(|| "medium".to_owned()),
                            cli_flags: lean.then(|| lean_cli_flags()),
                            allowed_tools: lean.then(|| lean_allowed_tools()),
                            excluded_tools: settings_values
                                .as_ref()
                                .filter(|values| values.memory_tools_disabled)
                                .map(|_| {
                                    omp_core::agent::memory_tool_names()
                                        .iter()
                                        .map(|name| (*name).to_owned())
                                        .collect()
                                }),
                            mcp_allowed: lean.then(Vec::new),
                            append_system_prompt: trim_lean_injections(
                                prompt.append_system_prompt.as_deref().unwrap_or_default(),
                            ),
                            guard_paths: prompt.guard_paths,
                            remote_host_id: remote.as_ref().map(|(host_id, _)| host_id.clone()),
                            remote_workspace: remote.as_ref().map(|(_, workspace)| workspace.clone()),
                            ..Default::default()
                        },
                        AgentObservers {
                            on_notice: Some(std::sync::Arc::new({
                                let updates = self.updates.clone();
                                let task_id = task_id.clone();
                                move |text: String| {
                                    let _ = updates.send(Update::ReliabilityNotice {
                                        task_id: task_id.clone(),
                                        text,
                                    });
                                }
                            })),
                            ..Default::default()
                        },
                    )
                    .map(|_| ())
                })();
                match result {
                    Ok(()) => {
                        self.ready_started.insert(task_id.clone(), Instant::now());
                        self.set_run_state(&task_id, false, None);
                        let _ = self.updates.send(Update::SessionAlive {
                            task_id: task_id.clone(),
                            alive: true,
                        });
                        self.history_done.insert(task_id.clone());
                        if has_resume {
                            self.resume_plan_tabs.insert(task_id.clone());
                            self.restore_history(&task_id)?;
                        }
                    }
                    Err(error) => {
                        self.set_run_state(&task_id, false, Some(error.clone()));
                        self.set_error(&task_id, error.clone());
                        self.finish_management_run(&task_id, false, &error);
                    }
                }
            }
            Command::Prompt {
                task_id,
                message,
                model,
                thinking,
                images,
                steer,
            } => {
                let result: Result<(), String> = (|| {
                    self.cancel_user_task(&task_id);
                    let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接，请先打开会话")?;
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.begin_user_turn();
                    }
                    let thinking = thinking
                        .filter(|value| !value.trim().is_empty())
                        .and_then(|value| {
                            omp_core::model_catalog::canonical_thinking_level(&value)
                        });
                    let mut payload = serde_json::json!({
                        "message": message,
                        "streamingBehavior": if steer { "steer" } else { "followUp" }
                    });
                    if !images.is_empty() {
                        payload["images"] = serde_json::to_value(images)
                            .map_err(|error| format!("序列化图片失败：{error}"))?;
                    }
                    let deferred = DeferredPrompt {
                        task_id: task_id.clone(),
                        payload,
                        thinking,
                    };
                    if let Some(model) =
                        model.filter(|value| !value.trim().is_empty() && value != "默认模型")
                    {
                        self.selected_models.insert(task_id.clone(), model.clone());
                        let options = self.model_options.get(&tab_id).cloned().unwrap_or_default();
                        let selected = model
                            .split_once('/')
                            .map(|(provider, id)| (provider.to_string(), id.to_string()))
                            .or_else(|| options.iter().find(|(_, id)| id == &model).cloned())
                            .ok_or_else(|| format!("模型清单中找不到 {model}，请刷新模型列表"))?;
                        let id = self.send_request(
                            &task_id,
                            "set_model",
                            serde_json::json!({"provider": selected.0, "modelId": selected.1}),
                        )?;
                        self.after_response.insert(id, deferred);
                    } else if let Some(level) = deferred.thinking.clone() {
                        let id = self.send_request(
                            &task_id,
                            "set_thinking_level",
                            serde_json::json!({"level": level}),
                        )?;
                        self.after_response.insert(id, deferred);
                    } else {
                        self.queue_or_send(&task_id, deferred.payload)?;
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    self.active_turns.remove(&task_id);
                    self.set_run_state(&task_id, false, Some(error.clone()));
                    self.set_error(&task_id, error.clone());
                    self.finish_management_run(&task_id, false, &error);
                    return Err(error);
                }
            }
            Command::AbortAndPrompt {
                task_id,
                message,
                images,
            } => {
                let result: Result<(), String> = (|| {
                    self.cancel_user_task(&task_id);
                    let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接，请先打开会话")?;
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.begin_user_turn();
                    }
                    self.active_turns.insert(tab_id);
                    let mut payload = serde_json::json!({"message": message});
                    if !images.is_empty() {
                        payload["images"] = serde_json::to_value(images)
                            .map_err(|error| format!("序列化图片失败：{error}"))?;
                    }
                    self.send(&task_id, "abort_and_prompt", payload)?;
                    Ok(())
                })();
                if let Err(error) = result {
                    if let Some(tab_id) = self.tab_id(&task_id) {
                        self.active_turns.remove(&tab_id);
                    }
                    self.set_run_state(&task_id, false, Some(error.clone()));
                    self.set_error(&task_id, error.clone());
                    self.finish_management_run(&task_id, false, &error);
                    return Err(error);
                }
            }
            Command::Stop { task_id } => {
                let Some(tab_id) = self.tab_id(&task_id) else {
                    return Ok(());
                };
                let busy = self.running.get(&tab_id).copied().unwrap_or(false)
                    || self
                        .transcripts
                        .get(&tab_id)
                        .is_some_and(|transcript| transcript.busy || transcript.awaiting_response);
                if !busy {
                    return Ok(());
                }
                self.cancel_user_task(&task_id);
                self.finish_management_run(&task_id, false, "用户停止了任务");
                let sent =
                    self.send(&tab_id, "abort_and_restore_queue", serde_json::json!({}));
                let _ = self.send(&tab_id, "abort_bash", serde_json::json!({}));
                // 正常路径等 abort_and_restore_queue 应答恢复服务端队列后再转空闲，
                // 否则 Workbench 会在恢复队列到达前抢跑本地队列。
                if sent.is_err() {
                    self.set_run_state(&tab_id, false, None);
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.busy = false;
                        transcript.awaiting_response = false;
                    }
                    self.publish(&tab_id);
                }
            }
            Command::Shutdown { task_id } => {
                // 调用方（Workbench）传真实会话 id，actor 的 tabs/进程注册表按 tab 键存储。
                let task_id = self.tab_id(&task_id).unwrap_or(task_id);
                // 跨会话在清理 identities 前先收口，否则后续 EVENT_CLOSED 取不到 real_id，
                // Workbench 的 cross_sessions 键（已迁移到 real_id）无法移除。
                if self.cross_sessions.contains(&task_id) {
                    self.close_cross_session(&task_id);
                }
                self.cancel_user_task(&task_id);
                self.finish_management_run(&task_id, false, "用户停止了任务");
                let _ = self.send(&task_id, "abort", serde_json::json!({}));
                let _ = self.send(&task_id, "abort_bash", serde_json::json!({}));
                self.active_turns.remove(&task_id);
                self.clear_task_state(&task_id);
                self.resume_plan_tabs.remove(&task_id);
                omp_core::agent::stop_agent_process_graceful(
                    omp_core::agent::shared_registry(),
                    &task_id,
                );
                self.set_run_state(&task_id, false, None);
                let _ = self.updates.send(Update::SessionAlive {
                    task_id: task_id.clone(),
                    alive: false,
                });
                if let Some(transcript) = self.transcripts.get_mut(&task_id) {
                    transcript.busy = false;
                    transcript.awaiting_response = false;
                }
                self.publish(&task_id);
                // 进程已停：摘掉 tab 与临时 id 别名，后续 Open 才会重新拉起引擎
                // （否则会被当成已打开会话，只走 restore_history 而不启动进程）。
                self.tabs.remove(&task_id);
                self.workspaces.remove(&task_id);
                // 会话级内存表同步清理：临时 tab 键下整份转录不清理会永久滞留
                self.transcripts.remove(&task_id);
                self.model_options.remove(&task_id);
                self.lean_tabs.remove(&task_id);
                self.session_modes.remove(&task_id);
                self.identities
                    .retain(|alias, real| alias != &task_id && real != &task_id);
            }
            Command::Rename { task_id, name } => {
                self.send(
                    &task_id,
                    "set_session_name",
                    serde_json::json!({"name": name}),
                )?;
            }
            Command::ReloadHistory { task_id, full } => {
                if full {
                    self.history_full.insert(task_id.clone());
                } else {
                    self.history_full.remove(&task_id);
                }
                self.restored.insert(task_id.clone());
                self.expecting_history.insert(task_id.clone());
                self.history_done.remove(&task_id);
                self.history_cursors.insert(task_id.clone(), None);
                self.history_seen_cursors.remove(&task_id);
                self.history_loaded.insert(task_id.clone(), 0);
                self.history_retry_due.remove(&task_id);
                self.history_retry_counts.remove(&task_id);
                self.history_retry_started.remove(&task_id);
                self.history_stale_reset.remove(&task_id);
                self.history_pages.remove(&task_id);
                self.history_flushed.remove(&task_id);
                self.pending.retain(|_, request| {
                    !(request.tab_id == task_id
                        && request.command == "get_messages_page")
                });
                if let Some(transcript) = self.transcripts.get_mut(&task_id) {
                    transcript.set_history_error(None);
                    transcript.set_history_progress(true, Some(0), None);
                    if !full {
                        transcript.retain_history_all = false;
                    }
                }
                self.publish(&task_id);
                let ready = self
                    .tab_id(&task_id)
                    .is_some_and(|tab| self.ready_tabs.contains(&tab));
                if ready {
                    if let Err(error) = self.request_history_page(&task_id) {
                        self.set_error(&task_id, error);
                        self.finish_history(&task_id);
                    }
                } else {
                    self.queued_history.insert(task_id);
                }
            }
            Command::Refresh { task_id } => {
                self.restored.insert(task_id.clone());
                self.send(
                    &task_id,
                    "get_messages_page",
                    serde_json::json!({"limit": 100}),
                )?;
            }
            Command::LoadCatalog => self.refresh_catalog(false)?,
            Command::RescanCatalog => self.refresh_catalog(true)?,
            Command::RespondUi {
                task_id,
                request_id,
                fields,
            } => self.respond_ui_or_requeue(&task_id, &request_id, &fields),
            Command::CancelUi {
                task_id,
                request_id,
            } => self.respond_ui_or_requeue(
                &task_id,
                &request_id,
                &serde_json::json!({"cancelled": true}),
            ),
            Command::SetMode { task_id, mode } => {
                let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接")?;
                omp_core::approval_overlay::set_approval_mode(&tab_id, &mode)?;
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                self.session_modes.insert(task_id, mode);
            }
            Command::SetPlanMode { task_id, enabled } => {
                let Some(tab_id) = self.tab_id(&task_id) else {
                    return Ok(());
                };
                let payload = serde_json::json!({
                    "message": if enabled { "/plan on" } else { "/plan off" },
                    "streamingBehavior": "steer",
                });
                let ready = self.ready_tabs.contains(&tab_id)
                    && (self.history_done.contains(&tab_id)
                        || !self.expecting_history.contains(&tab_id));
                if ready {
                    self.send(&tab_id, "prompt", payload)?;
                } else {
                    // 新会话首条消息前切档：排在 history_waiters 里，就绪后先于提示词发出。
                    self.history_waiters
                        .entry(tab_id)
                        .or_default()
                        .push((task_id, payload));
                }
            }
            Command::SyncReliability {
                settings,
                autoswitch,
            } => {
                if self.reliability != settings || self.autoswitch != autoswitch {
                    self.model_choice_stats = settings.model_choice_stats.clone();
                    self.reliability = settings;
                    self.autoswitch = autoswitch;
                    for state in self.retry_states.values_mut() {
                        state.settings_disabled(&self.reliability);
                    }
                }
            }
            Command::RecordModelChoice(selector) => {
                let now = crate::workbench::now_ms();
                let (count, last) = self.model_choice_stats.entry(selector.clone()).or_default();
                *count += 1;
                *last = now;
                self.reliability.model_choice_stats = self.model_choice_stats.clone();
                if let Ok(mut values) = crate::settings::store::load(&self.dirs) {
                    values.reliability.model_choice_stats = self.model_choice_stats.clone();
                    if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
                        log::warn!("保存模型选择统计失败：{error}");
                    }
                }
            }
            Command::RunAutoSwitch(id) => {
                self.run_autoswitch(&id, crate::workbench::now_ms());
            }
            Command::Goal { task_id, op } => {
                if !matches!(op.as_str(), "get" | "pause" | "resume" | "drop") {
                    return Err(format!("不支持的目标操作：{op}"));
                }
                self.send(&task_id, "goal", serde_json::json!({"op": op}))?;
            }
            Command::SetModel {
                task_id,
                selector,
                thinking,
            } => {
                let level = thinking.filter(|value| !value.trim().is_empty());
                self.selected_models
                    .insert(task_id.clone(), selector.clone());
                self.handle(Command::RecordModelChoice(selector.clone()))?;
                let Some(tab_id) = self.tab_id(&task_id) else {
                    return Ok(());
                };
                let cancelled_retry = self.cancel_retry_on_model_switch(&tab_id);
                if let Err(error) = self.switch_model(&tab_id, &selector, None, false) {
                    self.set_error(&tab_id, format!("切换模型失败：{error}"));
                    return Err(format!("切换模型失败：{error}"));
                }
                if cancelled_retry {
                    self.retry_after_switch.insert(tab_id.clone());
                }
                if let Some(level) = level {
                    let level = omp_core::model_catalog::canonical_thinking_level(&level)
                        .unwrap_or(level);
                    if let Err(error) = self.send(
                        &task_id,
                        "set_thinking_level",
                        serde_json::json!({"level": level}),
                    ) {
                        self.set_error(&tab_id, format!("切换思考等级失败：{error}"));
                        return Err(format!("切换思考等级失败：{error}"));
                    }
                }
            }
            Command::SetThinking { task_id, level } => {
                let Some(level) = omp_core::model_catalog::canonical_thinking_level(&level)
                    .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
                else {
                    return Err(format!("不支持的思考等级：{level}"));
                };
                let Some(tab_id) = self.tab_id(&task_id) else {
                    // 与 SetModel 一致：会话未连接时共享偏好已保存，恢复会话后 Prompt 链路会再下发
                    return Ok(());
                };
                self.send(
                    &task_id,
                    "set_thinking_level",
                    serde_json::json!({"level": level}),
                )
                .map_err(|error| {
                    self.set_error(&tab_id, format!("切换思考等级失败：{error}"));
                    format!("切换思考等级失败：{error}")
                })?;
            }
            Command::SetFastMode { task_id, enabled } => {
                let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接")?;
                let request_id = self.send_request(
                    &tab_id,
                    "set_fast_mode",
                    serde_json::json!({"enabled": enabled}),
                )?;
                self.fast_mode_latest
                    .insert(tab_id.clone(), request_id.clone());
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                self.pending_fast_mode
                    .insert(request_id, (task_id, enabled));
            }
            Command::SetSlowMode { task_id, enabled } => {
                let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接")?;
                let request_id = self.send_request(
                    &tab_id,
                    "set_slow_mode",
                    serde_json::json!({"enabled": enabled}),
                )?;
                self.slow_mode_latest
                    .insert(tab_id.clone(), request_id.clone());
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                self.pending_slow_mode
                    .insert(request_id, (task_id, enabled));
            }
        }
        Ok(())
    }
}
