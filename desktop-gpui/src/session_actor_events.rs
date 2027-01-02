use super::*;

impl Actor {
    pub(super) fn apply_event(&mut self, event: omp_core::host::Event) {
        match event {
            omp_core::host::Event::Frame { tab_id, frame } => {
                let Ok(mut value) = serde_json::from_str::<Value>(&frame) else {
                    return;
                };
                let kind = value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let mut skip_transcript_frame = false;
                if let Some(id) = value.get("id").and_then(Value::as_str).map(str::to_owned) {
                    if let Some(request) = self.pending.remove(&id) {
                        let command = request.command;
                        if let Some((tab_id, rpc_command, tag)) = self.rpc_waiters.remove(&id) {
                            let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                            let result = if response_failed(&value) {
                                Err(response_error(&value, "请求失败"))
                            } else {
                                Ok(value
                                    .get("payload")
                                    .or_else(|| value.get("data"))
                                    .cloned()
                                    .unwrap_or_else(|| value.clone()))
                            };
                            let _ = self.updates.send(Update::RpcResult {
                                task_id,
                                command: rpc_command,
                                tag,
                                result,
                            });
                            return;
                        }
                        if kind == "response" {
                            if command == "abort_and_restore_queue" {
                                let task_id = self
                                    .identities
                                    .get(&tab_id)
                                    .cloned()
                                    .unwrap_or_else(|| tab_id.clone());
                                if response_failed(&value) {
                                    let _ = self.send(&tab_id, "abort", serde_json::json!({}));
                                    let _ =
                                        self.send(&tab_id, "abort_bash", serde_json::json!({}));
                                    let _ = self.updates.send(Update::QueueRestored {
                                        task_id: task_id.clone(),
                                        steering: Vec::new(),
                                        follow_up: Vec::new(),
                                    });
                                    self.notice(&tab_id, "恢复队列失败，已改用兼容中止");
                                } else {
                                    let payload = value
                                        .get("payload")
                                        .or_else(|| value.get("data"))
                                        .unwrap_or(&value);
                                    let steering = prompt_texts(payload, &["steering"]);
                                    let follow_up =
                                        prompt_texts(payload, &["followUp", "follow_up"]);
                                    let _ = self.updates.send(Update::QueueRestored {
                                        task_id: task_id.clone(),
                                        steering,
                                        follow_up,
                                    });
                                }
                                self.set_run_state(&tab_id, false, None);
                                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                    transcript.busy = false;
                                    transcript.awaiting_response = false;
                                }
                                self.defer_publish(&tab_id);
                                if let Some(recovery) = self.recovery_requests.remove(&id) {
                                    if response_failed(&value) {
                                        self.finish_recovery_restart(&recovery.tab_id);
                                    } else {
                                        self.finish_recovery_continue(&recovery);
                                    }
                                }
                            }
                            if command == "goal" {
                                self.sync_goal_state(
                                    &tab_id,
                                    value
                                        .get("payload")
                                        .or_else(|| value.get("data"))
                                        .unwrap_or(&value),
                                );
                                if let Some((goal_tab, _)) = self
                                    .pending_goals
                                    .iter()
                                    .find(|(_, goal)| goal.request_id.as_deref() == Some(id.as_str()))
                                {
                                    let goal_tab = goal_tab.clone();
                                    if response_succeeded(&value) {
                                        if let Some(goal) = self.pending_goals.remove(&goal_tab) {
                                            if let Err(error) = std::fs::remove_file(&goal.path) {
                                                log::warn!("清理已登记目标文件失败：{error}");
                                            }
                                        }
                                    } else {
                                        let error = response_error(&value, "创建会话目标失败");
                                        self.retain_goal(&goal_tab);
                                        self.set_error(&goal_tab, error.clone());
                                        self.set_run_state(&goal_tab, false, Some(error));
                                    }
                                }
                            }
                            if command == "get_messages_page" {
                                if let Some(payload) = value.get_mut("payload") {
                                    self.restore_response(&tab_id, payload);
                                } else if let Some(payload) = value.get_mut("data") {
                                    self.restore_response(&tab_id, payload);
                                }
                            }
                            if command == "get_state" {
                                if let Some(payload) =
                                    value.get("payload").or_else(|| value.get("data"))
                                {
                                    self.sync_model_state(&tab_id, payload);
                                    self.session_created(&tab_id, payload);
                                    let state = payload.get("state").unwrap_or(payload);
                                    // 补拉回包乱序保护：请求发出后有新的 todo 权威帧到达，
                                    // 回包的 todoPhases 可能旧于它，跳过以免面板回退。
                                    let stale_poll = match self.todo_poll_inflight.remove(&tab_id) {
                                        Some(sent_at) => self
                                            .todo_frame_at
                                            .get(&tab_id)
                                            .is_some_and(|at| *at > sent_at),
                                        None => false,
                                    };
                                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                        transcript.apply_state_snapshot(state);
                                        if !stale_poll {
                                            if let Some(phases) = state
                                                .get("todoPhases")
                                                .or_else(|| state.get("todo_phases"))
                                            {
                                                transcript.apply_todo_snapshot(phases);
                                            }
                                        }
                                        self.defer_publish(&tab_id);
                                    }
                                }
                            }
                            if command == "negotiate_protocol" && response_succeeded(&value) {
                                let payload = value
                                    .get("payload")
                                    .or_else(|| value.get("data"))
                                    .unwrap_or(&value);
                                let version = payload
                                    .get("protocolVersion")
                                    .or_else(|| payload.get("protocol_version"))
                                    .or_else(|| value.get("protocolVersion"))
                                    .and_then(Value::as_u64);
                                if let Some(version) = version {
                                    self.protocol_versions.insert(tab_id.clone(), version);
                                    self.emit_rpc_diagnostics();
                                }
                            }
                            if command == "set_model" {
                                if let Some((target_tab, recovery, restoring, requested)) =
                                    self.pending_model_switch.remove(&id)
                                {
                                    if response_succeeded(&value) {
                                        let reported = value
                                            .get("model")
                                            .or_else(|| value.get("selector"))
                                            .and_then(Value::as_str)
                                            .map(str::to_owned)
                                            .unwrap_or_default();
                                        let selector = if reported.is_empty() {
                                            requested
                                        } else {
                                            reported
                                        };
                                        if !selector.is_empty() {
                                            self.session_models
                                                .insert(target_tab.clone(), selector.clone());
                                            let task_id = self
                                                .identities
                                                .get(&target_tab)
                                                .cloned()
                                                .unwrap_or_else(|| target_tab.clone());
                                            let _ = self.updates.send(Update::ModelSwitched {
                                                task_id,
                                                selector,
                                            });
                                        }
                                        if let Some(state) = self.retry_states.get_mut(&target_tab)
                                        {
                                            state.model_switched();
                                        }
                                        if self.retry_after_switch.remove(&target_tab) {
                                            self.apply_reliability_action(
                                                &target_tab,
                                                crate::reliability::ReliabilityAction::RetryNow,
                                            );
                                        }
                                        if let Some(original) = recovery {
                                            let state = self
                                                .retry_states
                                                .entry(target_tab.clone())
                                                .or_default();
                                            if restoring {
                                                state.fallback_recovery = None;
                                                let _ = self.send(&target_tab, "prompt", serde_json::json!({"message": "/retry", "streamingBehavior": "followUp"}));
                                                self.notice(
                                                    &target_tab,
                                                    &format!("已切回原模型 {original}"),
                                                );
                                            } else {
                                                state.schedule_recovery(
                                                    &original,
                                                    crate::workbench::now_ms(),
                                                    &self.reliability,
                                                );
                                            }
                                        }
                                    } else {
                                        self.retry_after_switch.remove(&target_tab);
                                        let error = value
                                            .get("error")
                                            .and_then(Value::as_str)
                                            .unwrap_or("切换模型失败");
                                        self.notice(&target_tab, error);
                                    }
                                }
                            }
                            if command == "set_fast_mode"
                                && self.fast_mode_latest.get(&tab_id).map(String::as_str)
                                    == Some(id.as_str())
                            {
                                if let Some((task_id, enabled)) = self.pending_fast_mode.remove(&id)
                                {
                                    self.fast_mode_latest.remove(&tab_id);
                                    let task_id =
                                        self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                                    let error = if response_succeeded(&value) {
                                        None
                                    } else {
                                        Some(
                                            value
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("极速模式切换失败")
                                                .to_string(),
                                        )
                                    };
                                    let _ = self.updates.send(Update::FastMode {
                                        task_id,
                                        enabled: error.is_none() && enabled,
                                        supported: true,
                                        error,
                                    });
                                }
                            }
                            if command == "set_slow_mode"
                                && self.slow_mode_latest.get(&tab_id).map(String::as_str)
                                    == Some(id.as_str())
                            {
                                if let Some((task_id, enabled)) = self.pending_slow_mode.remove(&id)
                                {
                                    self.slow_mode_latest.remove(&tab_id);
                                    let task_id =
                                        self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                                    let error = if response_succeeded(&value) {
                                        None
                                    } else {
                                        Some(
                                            value
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("低优先级模式切换失败")
                                                .to_string(),
                                        )
                                    };
                                    // omp 回的是生效后的真实值，以它为准；scope 由状态帧 sync_slow_mode_state 维护。
                                    let applied = value.as_bool().unwrap_or(enabled);
                                    let _ = self.updates.send(Update::SlowMode {
                                        task_id,
                                        enabled: error.is_none() && applied,
                                        supported: true,
                                        scope: String::new(),
                                        error,
                                    });
                                }
                            }
                            if command == "get_available_models" {
                                if let Some(payload) =
                                    value.get("payload").or_else(|| value.get("data"))
                                {
                                    if let Some(models) =
                                        payload.get("models").and_then(Value::as_array)
                                    {
                                        let mut options = Vec::new();
                                        let mut thinking = HashMap::new();
                                        for model in models {
                                            let id = model
                                                .get("id")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default();
                                            let provider = model
                                                .get("provider")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default();
                                            if !id.is_empty() && !provider.is_empty() {
                                                let selector = format!("{provider}/{id}");
                                                let reasoning = model
                                                    .get("reasoning")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(true);
                                                let spec = model.get("thinking").map(|thinking| {
                                                    omp_core::model_catalog::ThinkingSpec {
                                                        efforts: thinking
                                                            .get("efforts")
                                                            .and_then(Value::as_array)
                                                            .into_iter()
                                                            .flatten()
                                                            .filter_map(Value::as_str)
                                                            .map(str::to_owned)
                                                            .collect(),
                                                        ..Default::default()
                                                    }
                                                });
                                                let levels =
                                                    omp_core::model_catalog::thinking_levels_for(
                                                        reasoning,
                                                        spec.as_ref(),
                                                    );
                                                thinking.insert(selector, levels);
                                                options.push((provider.into(), id.into()));
                                            }
                                        }
                                        self.model_options.insert(tab_id.clone(), options.clone());
                                        let _ = self.updates.send(Update::Models {
                                            task_id: tab_id.clone(),
                                            models: options,
                                            thinking: thinking.clone(),
                                        });
                                        if let Some(real_id) = self.identities.get(&tab_id) {
                                            let _ = self.updates.send(Update::Models {
                                                task_id: real_id.clone(),
                                                models: self.model_options[&tab_id].clone(),
                                                thinking: thinking.clone(),
                                            });
                                        }
                                    }
                                }
                            }
                            if let Some(mut deferred) = self.after_response.remove(&id) {
                                let failed = response_failed(&value);
                                if failed {
                                    // 切模型/思考等级失败不应该吃掉用户的消息：
                                    // 记一条提示后继续把提示词发出去。
                                    let error = response_error(&value, "切换模型或思考等级失败");
                                    self.notice(
                                        &deferred.task_id,
                                        &format!("{error}，已按当前设置继续发送"),
                                    );
                                }
                                if failed {
                                    // 直接把提示词发出去，不再等下一层 after_response。
                                    if let Err(error) =
                                        self.queue_or_send(&deferred.task_id, deferred.payload)
                                    {
                                        self.set_error(&deferred.task_id, error.clone());
                                        self.set_run_state(
                                            &deferred.task_id,
                                            false,
                                            Some(error),
                                        );
                                    }
                                } else if let Some(level) = deferred.thinking.take() {
                                    match self.send_request(
                                        &deferred.task_id,
                                        "set_thinking_level",
                                        serde_json::json!({"level": level}),
                                    ) {
                                        Ok(id) => {
                                            self.after_response.insert(id, deferred);
                                        }
                                        Err(error) => {
                                            // 发送思考等级失败：提示词照样发出去，
                                            // 不能因为它没送达就把用户输入丢掉。
                                            self.notice(
                                                &deferred.task_id,
                                                &format!("{error}，已按当前设置继续发送"),
                                            );
                                            if let Err(error) = self.queue_or_send(
                                                &deferred.task_id,
                                                deferred.payload,
                                            ) {
                                                self.set_error(&deferred.task_id, error.clone());
                                                self.set_run_state(
                                                    &deferred.task_id,
                                                    false,
                                                    Some(error),
                                                );
                                            }
                                        }
                                    }
                                } else if let Err(error) =
                                    self.queue_or_send(&deferred.task_id, deferred.payload)
                                {
                                    self.set_error(&deferred.task_id, error.clone());
                                    self.set_run_state(&deferred.task_id, false, Some(error));
                                }
                            }
                            if response_failed(&value) {
                                let error = response_error(&value, "请求失败");
                                // 历史分页失败只写 history_error（状态条芯片 + 重试入口），
                                // 不写 last_error：会话本身照常运行，写 last_error 会被判成异常（红点）。
                                let history_failed = command == "get_messages_page";
                                // session_busy 在 60 秒预算内退避重试；stale_cursor 旧游标
                                // 已失效，改为从第一页重启一次；都不把错误提前甩给用户。
                                let retrying_history = history_failed
                                    && if is_stale_cursor_error(&value) {
                                        self.restart_history_after_stale_cursor(&tab_id)
                                    } else if is_session_busy_error(&value) {
                                        self.schedule_history_retry(&tab_id)
                                    } else {
                                        false
                                    };
                                if history_failed {
                                    // 失败帧不能进 Transcript.apply_frame，否则它会把
                                    // last_error 写进红色横幅并让会话被判成异常。
                                    skip_transcript_frame = true;
                                } else if command == "abort_and_restore_queue" {
                                    // 已在上方按成功/失败分别处理并回传队列。
                                } else if matches!(
                                    command.as_str(),
                                    "set_event_filter"
                                        | "get_available_models"
                                        | "negotiate_protocol"
                                        | "set_ask_dialog"
                                        | "set_subagent_subscription"
                                        | "get_state"
                                ) {
                                    self.record_init_degraded(
                                        &tab_id,
                                        &format!("{command} 失败：{error}"),
                                    );
                                    self.notice(
                                        &tab_id,
                                        &format!("RPC 初始化 {command} 失败，已降级：{error}"),
                                    );
                                } else {
                                    self.set_error(&tab_id, error.clone());
                                }
                                if history_failed && !retrying_history {
                                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                        transcript.set_history_error(Some(format!(
                                            "加载历史失败：{error}"
                                        )));
                                    }
                                    self.finish_history(&tab_id);
                                }
                                if command == "prompt" {
                                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                        transcript.busy = false;
                                        transcript.awaiting_response = false;
                                        self.defer_publish(&tab_id);
                                    }
                                    self.active_turns.remove(&tab_id);
                                    self.set_run_state(&tab_id, false, Some(error.clone()));
                                    self.finish_management_run(&tab_id, false, &error);
                                }
                            }
                        }
                    }
                }
                let remote_tab = self
                    .workspaces
                    .get(&tab_id)
                    .is_some_and(|cwd| cwd.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX));
                let owns_engine_retry = kind == "auto_retry_start" && {
                    let code = self
                        .transcripts
                        .get(&tab_id)
                        .and_then(|transcript| transcript.last_error_status)
                        .unwrap_or(0);
                    let retry_enabled = self.reliability.retry_enabled;
                    let codes = self.reliability.retry_error_codes.clone();
                    crate::reliability::desktop_owns_engine_retry(
                        retry_enabled,
                        code,
                        &codes,
                        remote_tab,
                    )
                };
                if owns_engine_retry {
                    // 桌面层接管引擎重试：中止引擎自己的退避，退避文案与状态位静音。
                    self.retry_takeover.insert(tab_id.clone());
                    let _ = self.send(&tab_id, "abort_retry", serde_json::json!({}));
                }
                let retry_takeover = self.retry_takeover.contains(&tab_id)
                    && matches!(kind.as_str(), "auto_retry_start" | "auto_retry_end");
                if matches!(
                    kind.as_str(),
                    "btw_delta"
                        | "btw_record"
                        | "subagent_lifecycle"
                        | "subagent_progress"
                        | "todo_auto_clear"
                ) {
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = self.updates.send(Update::Frame {
                        task_id,
                        frame: value.clone(),
                    });
                }
                if kind == "session_info_update" {
                    self.sync_model_state(&tab_id, &value);
                    self.session_created(&tab_id, &value);
                }
                if kind == "model_changed" {
                    self.sync_model_state(&tab_id, &value);
                }
                if kind == "extension_ui_request" {
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let request_id = value
                        .get("id")
                        .or_else(|| value.get("requestId"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if request_id.is_empty() {
                        return;
                    }
                    let method = value
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    // `cancel` 是引擎收回待确认请求的单向通知（targetId 指向原请求），
                    // 不是新的弹窗请求：按 targetId 出队并让界面收起对应弹窗，不回响应。
                    if method == "cancel" {
                        let target_id = value
                            .get("targetId")
                            .or_else(|| value.get("target_id"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        log::debug!(
                            "扩展 UI 取消帧 tab={tab_id} request_id={request_id} target_id={target_id}"
                        );
                        if !target_id.is_empty() {
                            if let Some(pending) = self.approvals.remove(&target_id) {
                                let _ = self.updates.send(Update::ApprovalCancelled {
                                    task_id: pending.task_id,
                                    request_id: target_id,
                                });
                            }
                        }
                        return;
                    }
                    let yolo = self.session_modes.get(&tab_id).map(String::as_str) == Some("yolo")
                        || self
                            .identities
                            .get(&tab_id)
                            .and_then(|id| self.session_modes.get(id))
                            .map(String::as_str)
                            == Some("yolo");
                    if yolo {
                        let fields = match method {
                            "ask" => crate::workbench::automatic_ask_fields(&value),
                            "form" => crate::workbench::automatic_form_fields(&value),
                            "select" => crate::ui_request::automatic_approval_fields(&value),
                            _ => None,
                        };
                        if let Some(fields) = fields {
                            let _ = self.respond_ui(&tab_id, &request_id, &fields);
                            return;
                        }
                    }
                    if matches!(method, "setStatus" | "setWidget") {
                        if method == "setStatus" {
                            let _ = self.updates.send(Update::ExtensionStatus {
                                task_id: task_id.clone(),
                                request: value.clone(),
                            });
                        }
                        if method == "setWidget" {
                            let _ = self.updates.send(Update::ExtensionWidget {
                                task_id: task_id.clone(),
                                widget: value.clone(),
                            });
                        }
                        let _ = self.respond_ui(&tab_id, &request_id, &serde_json::json!({}));
                        return;
                    }
                    if matches!(method, "notify" | "open_url") {
                        let fields = if method == "notify" {
                            let _ = self.updates.send(Update::ExtensionNotice {
                                text: crate::extension_widgets::notify_text(&value),
                                task_id: task_id.clone(),
                            });
                            serde_json::json!({"confirmed": true})
                        } else {
                            match value
                                .get("url")
                                .and_then(Value::as_str)
                                .map(omp_core::external_open::open_url)
                            {
                                Some(Ok(_)) => serde_json::json!({"confirmed": true}),
                                Some(Err(error)) => {
                                    serde_json::json!({"confirmed": false, "error": error})
                                }
                                None => serde_json::json!({
                                    "confirmed": false,
                                    "error": "缺少 url 参数"
                                }),
                            }
                        };
                        let _ = self.respond_ui(&tab_id, &request_id, &fields);
                        return;
                    }
                    // 只有六类弹窗方法进队列：setTitle / set_editor_text 等单向通知与未来未知
                    // 方法不能落进确认弹窗兜底（会渲染成空白「OMP 请求确认」）。
                    if !matches!(
                        method,
                        "select" | "confirm" | "input" | "editor" | "ask" | "form"
                    ) {
                        log::debug!(
                            "忽略非弹窗扩展 UI 请求 tab={tab_id} request_id={request_id} method={method}"
                        );
                        return;
                    }
                    let received_at_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|duration| duration.as_millis() as i64)
                        .unwrap_or(0);
                    self.approvals.insert(
                        request_id.clone(),
                        PendingApproval {
                            task_id: task_id.clone(),
                            request: value.clone(),
                            received_at_ms,
                        },
                    );
                    let _ = self.updates.send(Update::Approval {
                        task_id,
                        request: value,
                        received_at_ms,
                    });
                    return;
                }
                if kind == "ready" {
                    self.mark_ready(&tab_id);
                    if self.recovery_continue.remove(&tab_id) {
                        let _ = self.send(
                            &tab_id,
                            "prompt",
                            serde_json::json!({
                                "message": crate::reliability::recovery_continue_prompt(),
                                "streamingBehavior": "followUp"
                            }),
                        );
                    }
                    return;
                }
                if kind == "goal_updated" {
                    self.sync_goal_state(
                        &tab_id,
                        value
                            .get("payload")
                            .or_else(|| value.get("data"))
                            .unwrap_or(&value),
                    );
                }
                if kind == "tool_execution_end" {
                    let tool_name = ["toolName", "tool_name", "name"]
                        .iter()
                        .find_map(|key| value.get(*key).and_then(Value::as_str));
                    if omp_core::session_transcript::is_todo_tool(tool_name) {
                        self.schedule_todo_poll(&tab_id);
                    }
                    let session_id = self
                        .transcripts
                        .get(&tab_id)
                        .map(|transcript| transcript.session_id.clone())
                        .filter(|id| !id.is_empty())
                        .or_else(|| self.identities.get(&tab_id).cloned())
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = omp_core::tool_output::spill_frame_tool_output(
                        &self.dirs,
                        &session_id,
                        &mut value,
                    );
                }
                let terminal = kind != "agent_end"
                    || (value.get("awaitingAsyncWork").and_then(Value::as_bool) != Some(true)
                        && value.get("isTerminal").and_then(Value::as_bool) != Some(false));
                let restoring_history =
                    self.restored.contains(&tab_id) || self.expecting_history.contains(&tab_id);
                let now_ms = crate::workbench::now_ms().max(0) as u64;
                if !restoring_history
                    && matches!(
                        kind.as_str(),
                        "turn_end" | "agent_end" | "todo_updated" | "todo_auto_clear"
                    )
                {
                    self.schedule_todo_poll(&tab_id);
                }
                if kind == "agent_start" && !restoring_history {
                    self.active_turns.insert(tab_id.clone());
                    self.retry_takeover.remove(&tab_id);
                    self.nudge_deadlines.remove(&tab_id);
                    self.turn_activities
                        .entry(tab_id.clone())
                        .or_default()
                        .note_turn_start(now_ms);
                } else {
                    let activity = self.turn_activities.entry(tab_id.clone()).or_default();
                    activity.note_turn_progress(&kind, now_ms);
                    if kind == "agent_end" && terminal && !restoring_history {
                        activity.mark_inactive();
                    }
                }
                if kind == "message_update" {
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.set_recovery_phase(Some("idle"));
                    }
                }
                if self.recovery_attempts.get(&tab_id).copied().unwrap_or(0) > 0
                    && self
                        .turn_activities
                        .get(&tab_id)
                        .is_some_and(|activity| activity.responded)
                {
                    self.recovery_attempts.insert(tab_id.clone(), 0);
                }
                if matches!(kind.as_str(), "agent_start" | "agent_end") {
                    self.set_run_state(&tab_id, kind == "agent_start" || !terminal, None);
                }
                if kind == "session_settled" {
                    // 引擎保证此刻无运行/排队/流转：yielded agent_end 之后 running 只能靠它收口，
                    // 否则 running 恒真会让 is_session_busy 卡住，待发队列永远不出队。
                    if self.running.get(&tab_id).copied().unwrap_or(false) {
                        self.set_run_state(&tab_id, false, None);
                    }
                    if self.active_turns.remove(&tab_id) {
                        let task_id = self
                            .identities
                            .get(&tab_id)
                            .cloned()
                            .unwrap_or_else(|| tab_id.clone());
                        self.dirty_publish.remove(&tab_id);
                        self.publish(&tab_id);
                        let _ = self.updates.send(Update::TurnFinished { task_id });
                    }
                    self.finish_management_run(&tab_id, true, "");
                }
                let system_line = crate::reliability::frame_system_line(&kind, &value, retry_takeover);
                // 攒页期间到达会改转录的实时帧：先把已攒页提交进转录，后续页退回逐页追加。
                if self.history_pages.contains_key(&tab_id)
                    && kind != "response"
                    && (!skip_transcript_frame || system_line.is_some())
                {
                    let full = self.history_full.contains(&tab_id);
                    self.commit_history_pages(&tab_id, full);
                    self.history_flushed.insert(tab_id.clone());
                }
                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                    if !skip_transcript_frame {
                        transcript.apply_frame(&value);
                    }
                    if let Some((line_kind, text)) = system_line {
                        transcript.push_system_line(line_kind, text);
                    }
                    self.defer_publish(&tab_id);
                }
                if kind == "auto_retry_end" {
                    self.retry_takeover.remove(&tab_id);
                }
                if kind == "agent_end" && terminal && !restoring_history {
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.set_retry_in_flight(false);
                    }
                    self.retry_takeover.remove(&tab_id);
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let snapshot = self.transcripts.get(&tab_id).cloned().unwrap_or_default();
                    let failed = snapshot.last_error.is_some()
                        || snapshot
                            .last_stop_reason
                            .as_deref()
                            .is_some_and(|reason| matches!(reason, "error" | "aborted" | "failed"));
                    let code = snapshot.last_error_status.unwrap_or(0);
                    let error_text = snapshot.last_error.clone().unwrap_or_default();
                    let failure_at = snapshot
                        .last_failure_at
                        .unwrap_or_else(crate::workbench::now_ms);
                    // 回合以错误收尾（用户主动中断/取消重试除外）：运行态记 Failed，
                    // 状态条与侧栏据此标红「异常」，而不是被 TurnFinished 写成「已完成」。
                    let cancelled = snapshot
                        .last_stop_reason
                        .as_deref()
                        .is_some_and(|reason| {
                            matches!(reason, "aborted" | "interrupted" | "cancelled")
                        })
                        || snapshot.last_error.as_deref().is_some_and(|error| {
                            error.trim().to_ascii_lowercase().starts_with("retry cancel")
                        });
                    let abnormal = !cancelled
                        && (snapshot.last_error.is_some()
                            || snapshot
                                .last_stop_reason
                                .as_deref()
                                .is_some_and(omp_core::session_transcript::is_failure_stop_reason));
                    if abnormal {
                        let reason = if error_text.is_empty() {
                            "本轮执行失败".to_owned()
                        } else {
                            error_text.clone()
                        };
                        self.set_run_state(&tab_id, false, Some(reason));
                    }
                    if self.active_turns.remove(&tab_id) {
                        // 先发布转录再发回合结束：通知分级读 last_stop_reason，
                        // 不能让它落在 80ms 节流窗口后面读到上一回合。
                        self.dirty_publish.remove(&tab_id);
                        self.publish(&tab_id);
                        let _ = self.updates.send(Update::TurnFinished { task_id });
                    }
                    let settings = self.reliability.clone();
                    let available = self.model_candidates(&tab_id);
                    let current = self.current_model(&tab_id);
                    let state = self.retry_states.entry(tab_id.clone()).or_default();
                    if failed {
                        let actions = state.on_turn_finished(
                            true,
                            true,
                            code,
                            &error_text,
                            failure_at,
                            &current,
                            &available,
                            crate::workbench::now_ms(),
                            &settings,
                        );
                        for action in actions {
                            self.apply_reliability_action(&tab_id, action);
                        }
                    } else {
                        state.on_turn_finished(
                            false,
                            true,
                            0,
                            "",
                            0,
                            &current,
                            &available,
                            crate::workbench::now_ms(),
                            &settings,
                        );
                        if let Some(turn_key) =
                            crate::reliability::detect_empty_turn(&snapshot.messages)
                        {
                            let actions =
                                state.on_empty_turn(&turn_key, settings.empty_turn_resume_enabled);
                            if actions.is_empty()
                                && state.empty_turn_attempts
                                    >= crate::reliability::EMPTY_TURN_RESUME_LIMIT
                                && state.handled_turn_key.as_deref() != Some(turn_key.as_str())
                            {
                                let text = crate::reliability::empty_turn_gave_up(
                                    state.empty_turn_attempts,
                                );
                                self.notice(&tab_id, &text);
                            }
                            for action in actions {
                                self.apply_reliability_action(&tab_id, action);
                            }
                        }
                    }
                    self.nudge_deadlines.remove(&tab_id);
                    if failed {
                        self.maybe_repair_max_tokens(&tab_id, &error_text, &current);
                    }
                    self.finish_management_run(&tab_id, !failed, &error_text);
                }
            }
            omp_core::host::Event::Exit {
                tab_id,
                ..
            } if self.cross_sessions.contains(&tab_id) => {
                self.close_cross_session(&tab_id);
            }
            omp_core::host::Event::Exit {
                tab_id,
                code,
                detail,
            } => {
                let remote_tab = self
                    .workspaces
                    .get(&tab_id)
                    .is_some_and(|cwd| cwd.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX));
                if remote_tab {
                    // 远程会话进程退出：保留会话条目与历史，标记连接丢失供告警条展示。
                    self.running.insert(tab_id.clone(), false);
                    self.active_turns.remove(&tab_id);
                    self.retry_takeover.remove(&tab_id);
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.busy = false;
                        transcript.awaiting_response = false;
                        transcript.last_error =
                            Some(crate::connection_banner::DISCONNECTED_TEXT.to_string());
                        self.defer_publish(&tab_id);
                    }
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = self.updates.send(Update::ConnectionLost {
                        task_id: task_id.clone(),
                    });
                    let _ = self.updates.send(Update::ReliabilityNotice {
                        task_id,
                        text: crate::connection_banner::DISCONNECTED_TEXT.to_string(),
                    });
                    return;
                }
                let stderr = detail.clone().unwrap_or_default();
                let reason = crate::session_exit_reason::classify_omp_exit(&stderr);
                if let Some(reason) = reason {
                    if self.exit_guides.should_show(reason) {
                        if let Some(guidance) = crate::session_exit_reason::exit_guidance(reason) {
                            self.notice(&tab_id, guidance);
                        }
                    }
                }
                let fallback_model = crate::settings::store::load(&self.dirs)
                    .map(|values| values.default_model)
                    .unwrap_or_default();
                let recorded = crate::session_exit_reason::restore_failed_model(&stderr);
                let usable_recorded = (!recorded.is_empty()
                    && self
                        .model_candidates(&tab_id)
                        .iter()
                        .any(|candidate| candidate.selector == recorded))
                .then_some(recorded.as_str())
                .unwrap_or("");
                let tried = self.fallback_fired.entry(tab_id.clone()).or_default();
                if let Some(fallback) = crate::session_exit_reason::pick_session_fallback(
                    reason,
                    tried,
                    &fallback_model,
                    usable_recorded,
                ) {
                    tried.insert(fallback);
                    use crate::session_exit_reason::SessionFallback;
                    let (kind, model, resume, text) = match fallback {
                        SessionFallback::Model => {
                            let label = if fallback_model.trim().is_empty() {
                                "默认模型".to_string()
                            } else {
                                fallback_model.clone()
                            };
                            (
                                "model",
                                (!fallback_model.trim().is_empty()).then(|| fallback_model.clone()),
                                false,
                                format!("模型 {label} 不可用，已回退 omp 默认模型并重开会话"),
                            )
                        }
                        SessionFallback::SessionModel => {
                            let model = if fallback_model.trim().is_empty() {
                                usable_recorded.to_string()
                            } else {
                                fallback_model.clone()
                            };
                            (
                                "session-model",
                                Some(model.clone()),
                                false,
                                format!(
                                    "该会话记录的模型已失效，已改用 {model} 重新打开（对话记录不丢）"
                                ),
                            )
                        }
                        SessionFallback::Resume => (
                            "resume",
                            None,
                            true,
                            "原历史会话不存在（可能已被删除），已自动新建会话".to_string(),
                        ),
                    };
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = self.updates.send(Update::SessionFallback {
                        task_id,
                        kind: kind.to_string(),
                        model,
                        resume,
                        text,
                    });
                }
                self.tabs.remove(&tab_id);
                self.clear_task_state(&tab_id);
                self.goal_states.remove(&tab_id);
                self.restoring_models.remove(&tab_id);
                self.resume_plan_tabs.remove(&tab_id);
                self.session_modes.remove(&tab_id);
                self.finish_management_run(&tab_id, false, "会话进程提前退出");
                self.running.insert(tab_id.clone(), false);
                self.active_turns.remove(&tab_id);
                self.restored.remove(&tab_id);
                self.expecting_history.remove(&tab_id);
                self.approvals
                    .retain(|_, request| request.task_id != tab_id);
                self.lean_tabs.remove(&tab_id);
                self.pending_goals.remove(&tab_id);
                // 进程没了但界面可能还挂着「已发送」的提示词：
                // 把失败显式回填，界面才会清掉发送态并把草稿还原回来。
                let exit_error = detail
                    .clone()
                    .or_else(|| code.map(|code| format!("omp 退出（{code}）")))
                    .unwrap_or_else(|| "会话进程已退出".to_string());
                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                    transcript.busy = false;
                    transcript.awaiting_response = false;
                    transcript.last_error = Some(exit_error.clone());
                    self.defer_publish(&tab_id);
                }
                self.set_run_state(&tab_id, false, Some(exit_error.clone()));
                self.set_error(&tab_id, exit_error);
                let _ = self.updates.send(Update::Closed {
                    task_id: tab_id.clone(),
                });
                if let Some(real_id) = self.identities.get(&tab_id) {
                    let _ = self.updates.send(Update::Closed {
                        task_id: real_id.clone(),
                    });
                }
                if self.refresh_catalog(true).is_err() {
                    let _ = self.refresh_catalog(false);
                }
            }
            omp_core::host::Event::Other { tab_id, name, payload } => {
                let cross_tab_id = payload
                    .get("tabId")
                    .and_then(Value::as_str)
                    .or(tab_id.as_deref())
                    .unwrap_or_default();
                if name == omp_core::cross_session_bridge::EVENT_FRAME {
                    let Some(frame) = payload.get("frame").and_then(Value::as_str) else {
                        return;
                    };
                    if cross_tab_id.is_empty() {
                        return;
                    }
                    if self.cross_session_closed.contains(cross_tab_id) {
                        // 会话已关闭：桥退出后的迟到帧丢弃，避免写回已关闭会话。
                    } else if self.tabs.contains_key(cross_tab_id) {
                        self.apply_event(omp_core::host::Event::Frame {
                            tab_id: cross_tab_id.to_string(),
                            frame: frame.to_string(),
                        });
                    } else {
                        self.cross_session_frames
                            .entry(cross_tab_id.to_string())
                            .or_default()
                            .push(frame.to_string());
                    }
                } else if name == omp_core::cross_session_bridge::EVENT_CLOSED {
                    self.cross_session_frames.remove(cross_tab_id);
                    if !cross_tab_id.is_empty() {
                        self.close_cross_session(cross_tab_id);
                    }
                } else if name == omp_core::cross_session::EVENT_STARTED {
                    if let Some(event) = omp_core::cross_session::parse_event(&payload) {
                        self.mirror_cross_session(&event);
                        let _ = self.updates.send(Update::CrossSessionStarted { event });
                    }
                } else if name == omp_core::cross_session::EVENT_AWAITING_UI {
                    if let Some(event) = omp_core::cross_session::parse_event(&payload) {
                        let _ = self.updates.send(Update::CrossSessionAwaitingUi { event });
                    }
                }
            }
            _ => {}
        }
    }
}
