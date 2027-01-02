use super::*;
use super::fns::*;
use super::fns3::*;

impl Workbench {
    /// 把会话帧里的真实模型 / 思考档 / 可用档位同步到工作台；用户刚做的选择在首次快照不被旧值覆盖。
    pub(crate) fn sync_session_model_state(&mut self, task_id: &str, transcript: &Transcript) -> bool {
        let previous = self.transcripts.get(task_id);
        let previous_model = previous.and_then(|entry| entry.model.as_deref());
        let previous_level = previous.and_then(|entry| entry.thinking_level.as_deref());
        let previous_levels = previous.map(|entry| entry.thinking_levels.as_slice());
        let model_changed = previous_model != transcript.model.as_deref();
        let level_changed = previous_level != transcript.thinking_level.as_deref();
        let levels_changed = previous_levels != Some(transcript.thinking_levels.as_slice());
        let active = self.active_id.as_deref() == Some(task_id);
        let mut changed = false;

        if let Some(model) = transcript.model.as_deref().filter(|model| !model.is_empty()) {
            // 用户在该会话里显式选过模型时以用户选择为准：切会话、重连恢复、在途旧快照
            // 都不能把选择拖回旧值；用户没选过才跟随引擎帧（/model 等外部切换会清掉选择）。
            let has_choice = self.session_selected_models.contains_key(task_id);
            if model_changed && !has_choice && active {
                changed |= self.selected_model != model;
                self.selected_model = model.to_owned();
            }
        }

        if let Some(level) = transcript
            .thinking_level
            .as_deref()
            .and_then(omp_core::model_catalog::canonical_thinking_level)
            .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
        {
            let first_snapshot = previous.is_none_or(|entry| entry.thinking_level.is_none());
            let has_choice = self.session_thinking_choices.contains_key(task_id);
            if level_changed && (!first_snapshot || !has_choice) {
                let normalized = if transcript.thinking_levels.is_empty() {
                    level
                } else {
                    omp_core::model_catalog::normalize_thinking_level(
                        &level,
                        &transcript.thinking_levels,
                    )
                };
                changed |= self
                    .session_thinking_choices
                    .get(task_id)
                    .map(String::as_str)
                    != Some(normalized.as_str());
                self.session_thinking_choices
                    .insert(task_id.to_owned(), normalized.clone());
                if active {
                    changed |= self.thinking != normalized;
                    self.thinking = normalized;
                }
            }
        }

        if !transcript.thinking_levels.is_empty() && levels_changed {
            changed = true;
            if active && transcript.model.as_deref() == Some(self.selected_model.as_str()) {
                let normalized =
                    omp_core::model_catalog::normalize_thinking_level(
                        &self.thinking,
                        &transcript.thinking_levels,
                    );
                changed |= self.thinking != normalized;
                self.thinking = normalized;
            }
        }
        changed
    }

    /// 活动会话的转录帧：换了账本文件就重读；回合开始把账本定时器切到 3s 快档；空闲帧 400ms 防抖补拉统计。
    pub(crate) fn sync_active_transcript(
        &mut self,
        task_id: &str,
        transcript: &Transcript,
        cx: &mut Context<Self>,
    ) {
        let mut file_changed = false;
        if let Some(session) = self.active_session() {
            if self.ledger_file != session.file {
                file_changed = true;
                self.refresh_session_ledger(cx);
                self.refresh_context_sources(cx);
            }
        }
        let mut completed_usage = 0usize;
        for message in &transcript.messages {
            if message.role == "assistant" && message.usage.is_some() && !message.streaming {
                completed_usage += 1;
            }
        }
        if file_changed {
            self.ledger_completed_usage = completed_usage;
        } else if completed_usage != self.ledger_completed_usage {
            self.ledger_completed_usage = completed_usage;
            self.refresh_session_ledger(cx);
        }
        // 回合刚开始就切快档，不等上一个 30s 慢档自然到期。
        if transcript.busy && !self.transcripts.get(task_id).is_some_and(|old| old.busy) {
            self.restart_ledger_timer(cx);
        }
        if !transcript.busy {
            self.schedule_session_stats(cx);
        }
    }

    /// 回合结束 omp 已落盘用量：与 Tauri agent_end 一样 400ms 防抖后补拉统计与账本，
    /// 否则 /compact 这类命令成功后的面板读数停在命令执行前。
    pub(crate) fn turn_finished(&mut self, task_id: &str, cx: &mut Context<Self>) -> bool {
        // 回合已终止，等待回显的发送记录无论是否文本匹配都不该再让会话保持忙碌。
        let cleared = self.sent_prompts.remove(task_id).is_some();
        let finished = self.run_state.transition(
            task_id,
            omp_core::session_run_state::RunPhase::Done,
            "",
            0,
            now_unix_ms(),
        );
        if finished {
            self.persist_run_state();
        }
        if self.active_id.as_deref() == Some(task_id) {
            self.schedule_session_stats(cx);
        }
        cx.emit(UiEvent::TurnFinished(task_id.to_string()));
        cleared || finished
    }

    /// 一轮结束后 400ms 防抖刷新统计（Tauri STATS_REFRESH_DELAY_MS）。
    pub(crate) fn schedule_session_stats(&mut self, cx: &mut Context<Self>) {
        self.stats_epoch += 1;
        let epoch = self.stats_epoch;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(STATS_DEBOUNCE_MS))
                .await;
            let _ = weak.update(cx, |wb, cx| {
                if wb.stats_epoch == epoch {
                    wb.refresh_session_stats(cx);
                    wb.refresh_session_ledger(cx);
                }
            });
        })
        .detach();
    }

    pub fn refresh_session_stats(&mut self, cx: &mut Context<Self>) {
        if let Some(task_id) = self.active_id.clone() {
            self.actor.send(Command::Rpc {
                task_id,
                command: "get_session_stats".into(),
                params: serde_json::json!({}),
                tag: "session-stats".into(),
            });
        }
        cx.notify();
    }

    /// get_state 回传 systemPrompt / dumpTools / autoCompactionEnabled：上下文六段拆分与开关真实值。
    pub fn refresh_context_sources(&mut self, cx: &mut Context<Self>) {
        if let Some(task_id) = self.active_id.clone() {
            self.actor.send(Command::Rpc {
                task_id: task_id.clone(),
                command: "get_state".into(),
                params: serde_json::json!({}),
                tag: "context-sources".into(),
            });
            // 19.9.0+ 才有 get_context_breakdown；旧版不发，避免无谓的错误回包。
            let supported = omp_core::omp_env::version_tuple(self.status.omp_version.as_str())
                .zip(omp_core::omp_env::version_tuple("19.9.0"))
                .is_some_and(|(current, min)| current >= min);
            if supported {
                self.actor.send(Command::Rpc {
                    task_id,
                    command: "get_context_breakdown".into(),
                    params: serde_json::json!({}),
                    tag: "context-breakdown".into(),
                });
            }
        }
    }

    /// 本会话账本（jsonl）在后台线程读取；切会话第一帧先清空旧读数，回来时会话已切走则丢弃。
    pub fn refresh_session_ledger(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active_session().cloned() else {
            self.session_ledger = None;
            self.ledger_file.clear();
            self.ledger_completed_usage = 0;
            return;
        };
        let file = session.file;
        if file.is_empty() {
            self.session_ledger = None;
            self.ledger_file.clear();
            self.ledger_completed_usage = 0;
            return;
        }
        if self.ledger_file != file {
            self.ledger_file = file.clone();
            self.session_ledger = None;
            self.ledger_completed_usage = 0;
            self.restart_ledger_timer(cx);
        }
        let path = std::path::PathBuf::from(&file);
        let task_id = self.active_id.clone();
        cx.spawn(async move |weak, cx| {
            let ledger =
                blocking_task(cx, move || omp_core::usage::session_ledger(&path)).await;
            let _ = weak.update(cx, |wb, cx| {
                if wb.active_id == task_id && wb.ledger_file == file {
                    wb.session_ledger = ledger;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 上下文面板或统计弹窗打开期间的定时刷新：有进行中回合 3s，否则 30s（Tauri USAGE_REFRESH_MS）；都关着只续定时器不读盘。
    pub(crate) fn restart_ledger_timer(&mut self, cx: &mut Context<Self>) {
        let interval = ledger_interval_ms(self.active_id.as_deref().is_some_and(|id| self.is_session_busy(id)));
        self.ledger_epoch += 1;
        let epoch = self.ledger_epoch;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(interval))
                .await;
            let _ = weak.update(cx, |wb, cx| {
                if wb.ledger_epoch == epoch && wb.active_id.is_some() {
                    wb.refresh_session_ledger(cx);
                    if wb.context_open {
                        wb.refresh_session_stats(cx);
                        wb.refresh_context_sources(cx);
                    } else if wb.stats_open {
                        // 回合进行中的 message_end：Tauri 逐帧拉统计，这里由快档定时器兜底。
                        wb.refresh_session_stats(cx);
                    }
                    wb.restart_ledger_timer(cx);
                }
            });
        })
        .detach();
    }

    pub fn copy_capability_command(&mut self, command: String, cx: &mut Context<Self>) {
        self.set_draft(command, cx);
    }

    /// 能力面板 MCP 启停：写回对应层级 mcp.json，新会话生效。
    pub fn toggle_mcp_server(
        &mut self,
        name: &str,
        scope: &str,
        cwd: Option<&str>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        match omp_core::mcp_config::set_server_enabled(&self.dirs, cwd, scope, name, enabled) {
            Ok(()) => {
                if let Some(task_id) = self.active_id.clone() {
                    self.mcp_pending.mark(&task_id);
                    self.mcp_pending_polled_at = Some(Instant::now());
                    my_gpui_kit::services::toast_info(cx, "已记录：本次回合结束后自动生效");
                } else {
                    my_gpui_kit::services::toast_success(cx, format!(
                        "已{} MCP 服务 {name}（下次会话生效）",
                        if enabled { "启用" } else { "禁用" }
                    ));
                }
            }
            Err(error) => my_gpui_kit::services::toast_error(cx, error),
        }
        cx.notify();
    }

    /// 每 1s 检查待应用的 MCP 改动：会话已关丢弃、忙则下一拍、空闲则重启会话使其生效。
    pub(crate) fn drain_pending_mcp(&mut self, cx: &mut Context<Self>) {
        if self.mcp_pending.is_empty() {
            return;
        }
        let now = Instant::now();
        if self
            .mcp_pending_polled_at
            .is_some_and(|last| now.duration_since(last).as_millis() < crate::mcp_pending::MCP_PENDING_POLL_MS as u128)
        {
            return;
        }
        self.mcp_pending_polled_at = Some(now);
        let ids = self.mcp_pending.snapshot();
        let states: Vec<Option<bool>> = ids
            .iter()
            .map(|task_id| {
                let exists = self.sessions.iter().any(|session| &session.id == task_id)
                    || self.pending_sessions.contains_key(task_id)
                    || self.transcripts.contains_key(task_id);
                if !exists {
                    return None;
                }
                let busy = self.running.get(task_id).copied().unwrap_or(false)
                    || self
                        .transcripts
                        .get(task_id)
                        .is_some_and(|transcript| transcript.busy || transcript.awaiting_response);
                Some(busy)
            })
            .collect();
        let mut index = 0usize;
        let ready = self.mcp_pending.drain(|task_id| {
            let position = ids.iter().position(|id| id == task_id).unwrap_or(index);
            index += 1;
            states.get(position).copied().flatten()
        });
        for task_id in ready {
            // ≥19.9.0：RPC 侧 `/mcp reload` 会真实重连 MCP，空闲会话直接发斜杠命令；旧版退回重启。
            if crate::mcp_pending::hot_reload_supported(&self.status.omp_version) {
                self.actor.send(Command::Prompt {
                    task_id: task_id.clone(),
                    message: "/mcp reload".into(),
                    model: None,
                    thinking: None,
                    images: Vec::new(),
                    steer: false,
                });
                my_gpui_kit::services::toast_success(cx, "MCP 配置已应用：已重载 MCP 服务");
            } else {
                self.restart_session_keep_history(&task_id, "MCP 配置已应用：会话已重启，历史保留", cx);
            }
        }
    }

    /// 关闭后按原会话重开（历史保留）：MCP 改动应用与自动恢复判定共用。
    pub(crate) fn restart_session_keep_history(&mut self, task_id: &str, notice: &str, cx: &mut Context<Self>) {
        let session = self
            .sessions
            .iter()
            .find(|session| session.id == task_id)
            .cloned()
            .unwrap_or_else(|| SessionMeta {
                id: task_id.to_owned(),
                cwd: self.active_cwd.clone().unwrap_or_default(),
                ..Default::default()
            });
        // 主动重启记 Stopped：否则随后的 Closed 会把未完成回合记成 Crashed 红点。
        if self.run_state.is_unfinished(task_id)
            && self.run_state.transition(
                task_id,
                omp_core::session_run_state::RunPhase::Stopped,
                "",
                0,
                now_unix_ms(),
            )
        {
            self.persist_run_state();
        }
        self.actor.send(Command::Shutdown {
            task_id: task_id.to_owned(),
        });
        self.actor.send(Command::Open {
            task_id: task_id.to_owned(),
            cwd: session.cwd.clone(),
            resume: task_id.to_owned(),
            restore: false,
            approval_mode: approval_mode(self.mode_label()).map(str::to_owned),
            run_id: None,
            lean: session.lean,
            model: self.session_selected_models.get(task_id).cloned(),
            resume_model: (!session.model.trim().is_empty()).then(|| session.model.clone()),
        });
        my_gpui_kit::services::toast_success(cx, notice);
    }

    /// 合并按钮可用：多于一条、未在编辑 / 确认方案 / 分析中、且没有正在派发的发送。
    pub fn can_merge_queue(&self) -> bool {
        self.active_queue().len() > 1
            && self.queue_edit_id.is_none()
            && !self.queue_merge_open
            && self.queue_merge.is_none()
            && !self.queue_sending()
    }

    /// 队列正在派发（刚发出的提示词尚未被会话接收）：此时不启动整合分析。
    pub fn queue_sending(&self) -> bool {
        self.active_id
            .as_ref()
            .is_some_and(|id| {
                self.sent_prompts
                    .get(id)
                    .is_some_and(|pending| !pending.is_empty())
            })
            || !self.approvals.is_empty()
    }

    /// 当前会话的 omp 原生队列（引擎侧排队的插话 / 追问）。
    pub fn native_queue(&self) -> Option<&omp_core::session_transcript::NativeQueue> {
        self.active_id
            .as_ref()
            .and_then(|id| self.transcripts.get(id))
            .and_then(|transcript| transcript.native_queue.as_ref())
    }

    pub fn queued_count(&self) -> usize {
        self.active_id
            .as_ref()
            .and_then(|id| self.transcripts.get(id))
            .map(|transcript| transcript.queued_count as usize)
            .unwrap_or(0)
    }

    /// AI 整合：优先走当前会话的侧问（复用进程与上下文），忙则回退一次性只读会话。
    pub fn open_queue_merge(&mut self, cx: &mut Context<Self>) {
        if !self.can_merge_queue() {
            return;
        }
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        let snapshot: Vec<QueuedPrompt> = self.active_queue().to_vec();
        let tasks: Vec<crate::queue_consolidation::ConsolidationTask> = snapshot
            .iter()
            .map(|item| crate::queue_consolidation::ConsolidationTask {
                id: item.id.to_string(),
                text: item.raw.clone(),
                attachments: item.attachments.clone(),
            })
            .collect();
        let instruction = match crate::queue_consolidation::instruction(&tasks) {
            Ok(instruction) => instruction,
            Err(failure) => {
                my_gpui_kit::services::toast_error(cx, failure.toast());
                cx.notify();
                return;
            }
        };
        let marker = crate::queue_consolidation::marker(
            now_ms(),
            &format!("{:x}", self.next_queue_id.wrapping_mul(2654435761) & 0xffffff),
        );
        self.queue_edit_error = None;
        self.queue_merge = Some(QueueMergeRun {
            task_id: task_id.clone(),
            revision: self.queue_revision,
            snapshot,
            instruction: instruction.clone(),
            marker: marker.clone(),
            started_ms: now_ms(),
            oneshot: None,
            records: Vec::new(),
        });
        self.actor.send(Command::Rpc {
            task_id: task_id.clone(),
            command: "btw".into(),
            params: serde_json::json!({"question": format!("{instruction}\n\n{marker}")}),
            tag: crate::queue_consolidation::TAG_BTW.into(),
        });
        self.poll_queue_merge(cx);
    }

    /// 侧问阶段每 200ms 拉一次历史，直到记录完成或超时（对齐 Tauri BTW_POLL_MS）。
    pub(crate) fn poll_queue_merge(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self
            .queue_merge
            .as_ref()
            .filter(|run| run.oneshot.is_none())
            .map(|run| run.task_id.clone())
        else {
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "get_btw_history".into(),
            params: serde_json::Value::Null,
            tag: crate::queue_consolidation::TAG_HISTORY.into(),
        });
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(
                    crate::queue_consolidation::BTW_POLL_MS,
                ))
                .await;
            let _ = weak.update(cx, |wb, cx| wb.tick_queue_merge(cx));
        })
        .detach();
    }

    /// 轮询到点：侧问阶段超时则取消侧问并提示，否则继续拉取。
    pub(crate) fn tick_queue_merge(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.queue_merge.as_ref() else {
            return;
        };
        if run.oneshot.is_some() {
            return;
        }
        if now_ms() - run.started_ms >= crate::queue_consolidation::QUEUE_CONSOLIDATION_TIMEOUT_MS {
            self.cancel_btw();
            self.finish_queue_merge(crate::queue_consolidation::Notice::Timeout, cx);
            return;
        }
        self.poll_queue_merge(cx);
    }

    pub(crate) fn cancel_btw(&mut self) {
        let Some(run) = self.queue_merge.as_ref() else {
            return;
        };
        let task_id = run.task_id.clone();
        let mut params = serde_json::Map::new();
        if let Some(record_id) = run.btw_record_id() {
            params.insert("recordId".into(), serde_json::Value::String(record_id));
        }
        self.actor.send(Command::Rpc {
            task_id,
            command: "btw_cancel".into(),
            params: serde_json::Value::Object(params),
            tag: crate::queue_consolidation::TAG_CANCEL.into(),
        });
    }

    /// 切换会话/项目时清空队列整合与编辑状态，并取消绑定在旧会话上的分析。
    pub(crate) fn reset_queue_merge(&mut self) {
        if let Some(cancel) = self
            .queue_merge
            .as_ref()
            .and_then(|run| run.oneshot.clone())
        {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        } else if self.queue_merge.is_some() {
            self.cancel_btw();
        }
        self.queue_merge = None;
        self.queue_merge_open = false;
        self.queue_groups.clear();
        self.queue_expected_revision = 0;
        self.queue_edit_error = None;
        self.queue_edit_id = None;
        self.queue_edit_loaded_id = None;
    }

    /// 合并分析的 RPC 应答：侧问被拒（已有侧问在跑）回退一次性只读会话，历史用于推进状态。
    pub(crate) fn apply_queue_rpc_result(
        &mut self,
        task_id: &str,
        tag: &str,
        result: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        use crate::queue_consolidation::{Notice, TAG_BTW, TAG_HISTORY};
        if self.active_id.as_deref() != Some(task_id)
            || self
                .queue_merge
                .as_ref()
                .is_none_or(|run| run.task_id != task_id)
        {
            return;
        }
        match (tag, result) {
            (TAG_BTW, Err(error)) => {
                if crate::queue_consolidation::btw_busy_error(error) {
                    self.fallback_queue_merge_oneshot(cx);
                } else {
                    log::warn!("队列整合侧问失败 task={task_id}: {error}");
                    self.finish_queue_merge(Notice::Failed, cx);
                }
            }
            (TAG_HISTORY, Ok(payload)) => {
                if let Some(run) = self.queue_merge.as_mut() {
                    run.records = crate::btw_dialog::parse_history(payload);
                }
                self.advance_queue_merge(cx);
            }
            _ => {}
        }
    }

    /// 侧问帧（btw_record / btw_delta）直接归并到分析记录，完成即可推进。
    pub(crate) fn apply_queue_merge_frame(&mut self, task_id: &str, frame: &serde_json::Value, cx: &mut Context<Self>) {
        if self.active_id.as_deref() != Some(task_id) {
            return;
        }
        let Some(run) = self.queue_merge.as_mut() else {
            return;
        };
        if run.oneshot.is_some() || !crate::btw_dialog::merge_frame(&mut run.records, frame) {
            return;
        }
        self.advance_queue_merge(cx);
    }

    pub(crate) fn advance_queue_merge(&mut self, cx: &mut Context<Self>) {
        use crate::queue_consolidation::{BtwOutcome, Notice};
        let Some(run) = self.queue_merge.as_ref() else {
            return;
        };
        let outcome = crate::queue_consolidation::btw_outcome(&run.records, &run.marker);
        match outcome.0 {
            BtwOutcome::Pending => {}
            BtwOutcome::Complete => {
                let answer = run
                    .records
                    .iter()
                    .find(|record| record.question.contains(&run.marker))
                    .map(|record| record.latest_answer().to_string())
                    .unwrap_or_default();
                self.finish_queue_merge_with(&answer, cx);
            }
            BtwOutcome::Cancelled | BtwOutcome::Failed => {
                self.finish_queue_merge(Notice::Failed, cx);
            }
        }
    }

    /// 已有侧问在跑：不抢占用户的侧问通道，改用不落盘的一次性只读会话。
    pub(crate) fn fallback_queue_merge_oneshot(&mut self, cx: &mut Context<Self>) {
        use crate::queue_consolidation::{ONESHOT_ALLOWED_TOOLS, ONESHOT_CLI_FLAGS};
        let Some(task_id) = self
            .queue_merge
            .as_ref()
            .filter(|run| run.oneshot.is_none())
            .map(|run| run.task_id.clone())
        else {
            return;
        };
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Some(run) = self.queue_merge.as_mut() {
            run.oneshot = Some(cancel.clone());
        }
        let dirs = self.dirs.clone();
        let cwd = self
            .active_session()
            .map(|session| session.cwd.clone())
            .or_else(|| self.active_cwd.clone())
            .unwrap_or_else(|| ".".into());
        let model = self.selected_model.clone();
        let (instruction, started_ms) = match self.queue_merge.as_ref() {
            Some(run) => (run.instruction.clone(), run.started_ms),
            None => return,
        };
        cx.spawn(async move |weak, cx| {
            let answer = blocking_task(cx, move || {
                crate::oneshot::ask_cancellable_with(
                    &dirs,
                    &cwd,
                    &model,
                    &instruction,
                    "minimal",
                    ONESHOT_CLI_FLAGS.iter().map(|flag| flag.to_string()).collect(),
                    ONESHOT_ALLOWED_TOOLS.iter().map(|tool| tool.to_string()).collect(),
                    cancel,
                )
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            let _ = weak.update(cx, |wb, cx| {
                wb.finish_queue_merge_oneshot(&task_id, started_ms, answer, cx)
            });
        })
        .detach();
    }

    pub(crate) fn finish_queue_merge_oneshot(
        &mut self,
        task_id: &str,
        started_ms: i64,
        answer: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.queue_merge.as_ref() else {
            return;
        };
        if run.oneshot.is_none() || run.started_ms != started_ms || run.task_id != task_id {
            return;
        }
        match answer {
            Ok(answer) => self.finish_queue_merge_with(&answer, cx),
            Err(error) => {
                log::warn!("队列整合一次性会话失败 task={task_id}: {error}");
                self.finish_queue_merge(crate::queue_consolidation::classify_oneshot_error(&error), cx);
            }
        }
    }

    /// 模型回答 → 分组 → 打开确认对话框；解析失败不动原队列。
    pub(crate) fn finish_queue_merge_with(&mut self, answer: &str, cx: &mut Context<Self>) {
        let Some(run) = self.queue_merge.take() else {
            return;
        };
        let source_ids: Vec<String> = run.snapshot.iter().map(|item| item.id.to_string()).collect();
        match crate::queue_consolidation::parse(answer, &source_ids) {
            Ok(groups) => {
                let texts: HashMap<u64, String> = run
                    .snapshot
                    .iter()
                    .map(|item| (item.id, item.raw.clone()))
                    .collect();
                self.queue_groups = crate::queue_consolidation::to_queue_groups(&groups, &texts);
                self.queue_expected_revision = run.revision;
                self.queue_edit_error = None;
                self.queue_merge_open = true;
            }
            Err(failure) => {
                self.queue_merge = Some(run);
                self.finish_queue_merge(
                    if failure == crate::queue_consolidation::Failure::TooLarge {
                        crate::queue_consolidation::Notice::TooLarge
                    } else {
                        crate::queue_consolidation::Notice::Failed
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub(crate) fn finish_queue_merge(&mut self, notice: crate::queue_consolidation::Notice, cx: &mut Context<Self>) {
        self.queue_merge = None;
        if let Some(text) = notice.clone().text() {
            my_gpui_kit::services::toast(
                cx,
                text,
                my_gpui_kit::services::ToastOptions {
                    kind: Some(match notice {
                        crate::queue_consolidation::Notice::Done(_) => {
                            my_gpui_kit::services::FeedbackKind::Success
                        }
                        crate::queue_consolidation::Notice::Cancelled => {
                            my_gpui_kit::services::FeedbackKind::Info
                        }
                        _ => my_gpui_kit::services::FeedbackKind::Error,
                    }),
                    ..Default::default()
                },
            );
        }
        cx.notify();
    }

    /// 用户取消分析：一次性会话置取消旗标，侧问阶段取消对应记录。
    pub fn cancel_queue_merge(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self
            .queue_merge
            .as_ref()
            .and_then(|run| run.oneshot.clone())
        {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        } else if self.queue_merge.is_some() {
            self.cancel_btw();
        }
        self.finish_queue_merge(crate::queue_consolidation::Notice::Cancelled, cx);
    }

    /// 关闭方案对话框：队列不动，方案保留在 `queue_groups` 供再次打开时复用。
    pub fn close_queue_merge(&mut self, cx: &mut Context<Self>) {
        self.queue_merge_open = false;
        self.queue_edit_error = None;
        cx.notify();
    }

    /// 方案对话框里的本地上移 / 下移：只改方案，不动队列 revision。
    pub fn move_queue_group(&mut self, index: usize, delta: isize, cx: &mut Context<Self>) {
        match omp_core::queue_edit::move_group(&mut self.queue_groups, index, delta) {
            Ok(()) => self.queue_edit_error = None,
            Err(error) => self.queue_edit_error = Some(error),
        }
        cx.notify();
    }

    pub fn split_queue_group(&mut self, index: usize, cx: &mut Context<Self>) {
        match omp_core::queue_edit::split_group(&mut self.queue_groups, index) {
            Ok(()) => self.queue_edit_error = None,
            Err(error) => self.queue_edit_error = Some(error),
        }
        cx.notify();
    }

    pub fn merge_queue_adjacent(&mut self, index: usize, cx: &mut Context<Self>) {
        if index + 1 >= self.queue_groups.len() {
            self.queue_edit_error = Some("没有可合并的下一组".into());
            cx.notify();
            return;
        }
        let next = self.queue_groups.remove(index + 1);
        let current_id = self.queue_groups[index].id.clone();
        let next_id = next.id.clone();
        {
            let current = &mut self.queue_groups[index];
            current.items.extend(next.items);
            current.after.extend(next.after);
            current.after.retain(|dep| dep != &current_id && dep != &next_id);
        }
        // 被合并掉的 next 组若被其它组依赖，改指向合并后的组，避免悬空引用。
        for group in self.queue_groups.iter_mut() {
            if group.id == current_id {
                continue;
            }
            for dep in group.after.iter_mut() {
                if dep == &next_id {
                    *dep = current_id.clone();
                }
            }
        }
        self.queue_edit_error = None;
        cx.notify();
    }
}
