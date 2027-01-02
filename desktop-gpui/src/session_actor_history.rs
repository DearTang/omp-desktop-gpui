use super::*;

impl Actor {
    pub(super) fn mirror_cross_session(&mut self, event: &omp_core::cross_session::CrossSessionEvent) {
        let tab_id = event.tab_id.clone();
        if self.cross_session_closed.contains(&tab_id) || self.tabs.contains_key(&tab_id) {
            return;
        }
        self.cross_sessions.insert(tab_id.clone());
        let alive = omp_core::agent::shared_registry()
            .processes()
            .contains_key(&tab_id);
        self.tabs.insert(tab_id.clone(), tab_id.clone());
        self.workspaces.insert(tab_id.clone(), event.cwd.clone());
        self.transcripts.entry(tab_id.clone()).or_default();
        self.publish(&tab_id);
        self.ready_started
            .entry(tab_id.clone())
            .or_insert_with(Instant::now);
        self.set_run_state(&tab_id, false, None);
        let _ = self.updates.send(Update::SessionAlive {
            task_id: tab_id.clone(),
            alive,
        });
        if let Err(error) = self.restore_history(&tab_id) {
            self.set_error(&tab_id, error);
        }
        if let Some(frames) = self.cross_session_frames.remove(&tab_id) {
            for frame in frames {
                self.apply_event(omp_core::host::Event::Frame {
                    tab_id: tab_id.clone(),
                    frame,
                });
            }
        }
    }
    pub(super) fn close_cross_session(&mut self, tab_id: &str) {
        if !self.cross_session_closed.insert(tab_id.to_owned()) {
            return;
        }
        self.cross_session_frames.remove(tab_id);
        let real_id = self.identities.get(tab_id).cloned();
        self.clear_task_state(tab_id);
        self.active_turns.remove(tab_id);
        self.resume_plan_tabs.remove(tab_id);
        self.pending_goals.remove(tab_id);
        self.retry_takeover.remove(tab_id);
        self.approvals.retain(|_, request| {
            request.task_id != tab_id
                && real_id.as_deref() != Some(request.task_id.as_str())
        });
        self.running.insert(tab_id.to_owned(), false);
        if let Some(transcript) = self.transcripts.get_mut(tab_id) {
            transcript.busy = false;
            transcript.awaiting_response = false;
            transcript.retrying = false;
            transcript.retry_in_flight = false;
            self.publish(tab_id);
        }
        self.set_run_state(tab_id, false, None);
        let _ = self.updates.send(Update::SessionAlive {
            task_id: tab_id.to_owned(),
            alive: false,
        });
        let _ = self.updates.send(Update::Closed {
            task_id: tab_id.to_owned(),
        });
        if let Some(real_id) = real_id {
            let _ = self.updates.send(Update::Closed {
                task_id: real_id,
            });
        }
    }
    pub(super) fn restore_history(&mut self, task_id: &str) -> Result<(), String> {
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.retain_history_all = false;
        }
        self.restored.insert(task_id.into());
        self.expecting_history.insert(task_id.into());
        self.history_done.remove(task_id);
        self.history_cursors.insert(task_id.into(), None);
        self.history_seen_cursors.remove(task_id);
        self.history_loaded.insert(task_id.into(), 0);
        self.history_total.remove(task_id);
        self.history_full.remove(task_id);
        self.history_retry_due.remove(task_id);
        self.history_retry_counts.remove(task_id);
        self.history_retry_started.remove(task_id);
        self.history_stale_reset.remove(task_id);
        self.history_pages.remove(task_id);
        self.history_flushed.remove(task_id);
        // 重开/重载时丢弃上一代未返回的分页请求，旧响应到达后不再按新状态追加或误报游标重复。
        self.pending.retain(|_, request| {
            !(request.tab_id == task_id && request.command == "get_messages_page")
        });
        let ready = self
            .tab_id(task_id)
            .is_some_and(|tab| self.ready_tabs.contains(&tab));
        if ready {
            self.request_history_page(task_id)?;
        } else {
            self.queued_history.insert(task_id.into());
        }
        Ok(())
    }
    pub(super) fn request_history_page(&mut self, task_id: &str) -> Result<(), String> {
        let mut payload = serde_json::json!({"limit": HISTORY_PAGE_LIMIT});
        if let Some(Some(cursor)) = self.history_cursors.get(task_id) {
            payload["cursor"] = serde_json::Value::String(cursor.clone());
        }
        self.sync_history_progress(task_id, true);
        self.send(task_id, "get_messages_page", payload)
    }
    /// session_busy 在 60 秒预算内做封顶指数退避；预算用尽返回 false 交给错误分支。
    pub(super) fn schedule_history_retry(&mut self, task_id: &str) -> bool {
        let now = Instant::now();
        let started = *self.history_retry_started.entry(task_id.into()).or_insert(now);
        if now.duration_since(started) >= HISTORY_RETRY_BUDGET {
            return false;
        }
        let attempts = self.history_retry_counts.get(task_id).copied().unwrap_or(0);
        let shift = attempts.min(5);
        let delay = (HISTORY_RETRY_BASE * (1u32 << shift)).min(HISTORY_RETRY_MAX_DELAY);
        self.history_retry_counts
            .insert(task_id.into(), attempts + 1);
        self.history_retry_due
            .insert(task_id.into(), now + delay);
        log::info!(
            "会话正忙，历史分页退避重试 tab={task_id} 第 {} 次（{}ms 后）",
            attempts + 1,
            delay.as_millis()
        );
        true
    }
    /// stale_cursor 游标已失效：丢弃旧游标并从第一页重新分页一次。
    pub(super) fn restart_history_after_stale_cursor(&mut self, task_id: &str) -> bool {
        if !self.history_stale_reset.insert(task_id.into()) {
            return false;
        }
        self.history_cursors.insert(task_id.into(), None);
        self.history_seen_cursors.remove(task_id);
        self.history_loaded.insert(task_id.into(), 0);
        self.history_pages.remove(task_id);
        self.history_flushed.remove(task_id);
        self.history_retry_due.remove(task_id);
        self.history_retry_counts.remove(task_id);
        self.history_retry_started.remove(task_id);
        self.history_retry_due.insert(task_id.into(), Instant::now());
        log::info!("历史分页游标失效，从头重新加载 tab={task_id}");
        true
    }
    pub(super) fn tick_history_retries(&mut self) {
        let now = Instant::now();
        let due: Vec<String> = self
            .history_retry_due
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(task_id, _)| task_id.clone())
            .collect();
        for task_id in due {
            self.history_retry_due.remove(&task_id);
            if let Err(error) = self.request_history_page(&task_id) {
                self.set_error(&task_id, error);
                self.finish_history(&task_id);
            }
        }
    }
    /// 把 actor 累积的已载条数 / 总数写回转录；仅进度变化时发布，返回是否已发布。
    pub(super) fn sync_history_progress(&mut self, task_id: &str, loading: bool) -> bool {
        let loaded = self.history_loaded.get(task_id).copied();
        let total = self.history_total.get(task_id).copied();
        let changed = self
            .transcripts
            .get_mut(task_id)
            .is_some_and(|transcript| transcript.set_history_progress(loading, loaded, total));
        if changed {
            self.publish(task_id);
        }
        changed
    }
    pub(super) fn mark_ready(&mut self, tab_id: &str) {
        if !self.ready_tabs.insert(tab_id.to_owned()) {
            return;
        }
        self.ready_started.remove(tab_id);
        for (command, payload) in [
            ("get_available_models", serde_json::json!({})),
            (
                "negotiate_protocol",
                serde_json::json!({"protocolVersion": 2}),
            ),
            ("set_ask_dialog", serde_json::json!({"enabled": true})),
            (
                "set_subagent_subscription",
                serde_json::json!({"level": "progress"}),
            ),
        ] {
            if let Err(error) = self.send(tab_id, command, payload) {
                self.record_init_degraded(tab_id, &format!("{command} 失败：{error}"));
                self.notice(tab_id, &format!("RPC 初始化 {command} 失败：{error}"));
            }
        }
        if let Err(error) = self.send(tab_id, "set_event_filter", serde_json::json!({
            "events": EVENT_FILTER,
            "messageUpdates": "full"
        })) {
            self.record_init_degraded(tab_id, &format!("set_event_filter 失败：{error}"));
            self.notice(tab_id, &format!("事件订阅失败，已降级使用默认事件流：{error}"));
        }
        if let Err(error) = self.send(tab_id, "get_state", serde_json::json!({})) {
            self.record_init_degraded(tab_id, &format!("get_state 失败：{error}"));
            self.notice(tab_id, &format!("读取会话状态失败：{error}"));
        }
        if self.queued_history.remove(tab_id) {
            if let Err(error) = self.request_history_page(tab_id) {
                self.set_error(tab_id, error);
                self.finish_history(tab_id);
            }
        }
        if let Some(prompts) = self.history_waiters.remove(tab_id) {
            if self.history_done.contains(tab_id) || !self.expecting_history.contains(tab_id) {
                for (id, payload) in prompts {
                    if let Err(error) = self.send(&id, "prompt", payload) {
                        self.set_error(&id, error.clone());
                        self.set_run_state(&id, false, Some(error));
                    }
                }
            } else {
                self.history_waiters.insert(tab_id.to_owned(), prompts);
            }
        }
        self.register_goal(tab_id);
    }
    pub(super) fn finish_history(&mut self, task_id: &str) {
        self.history_done.insert(task_id.into());
        self.restored.remove(task_id);
        self.expecting_history.remove(task_id);
        self.history_cursors.insert(task_id.into(), None);
        self.history_pages.remove(task_id);
        self.history_flushed.remove(task_id);
        self.history_retry_due.remove(task_id);
        self.history_retry_counts.remove(task_id);
        self.history_retry_started.remove(task_id);
        if !self.sync_history_progress(task_id, false) {
            self.publish(task_id);
        }
        if let Some(prompts) = self.history_waiters.remove(task_id) {
            for (id, payload) in prompts {
                if let Err(error) = self.send(&id, "prompt", payload) {
                    self.set_error(&id, error.clone());
                    self.set_run_state(&id, false, Some(error));
                }
            }
        }
        if self.resume_plan_tabs.remove(task_id) {
            self.inject_resume_plan(task_id);
        }
    }
    /// 上下文压缩会改写消息流；历史载入后若落盘计划已不在消息流里，作为提示注入模型。
    pub(super) fn inject_resume_plan(&mut self, task_id: &str) {
        let session_id = self
            .transcripts
            .get(task_id)
            .map(|transcript| transcript.session_id.clone())
            .filter(|id| !id.is_empty())
            .or_else(|| self.identities.get(task_id).cloned())
            .unwrap_or_else(|| task_id.to_owned());
        let Ok(stored) = omp_core::session_plan::load_plan(&self.dirs, &session_id) else {
            return;
        };
        let stored = stored.trim();
        if stored.is_empty() {
            return;
        }
        let tail: String = {
            let chars = stored.chars().collect::<Vec<_>>();
            chars[chars.len().saturating_sub(80)..].iter().collect()
        };
        let present = self
            .transcripts
            .get(task_id)
            .map(|transcript| {
                omp_core::plan_detect::latest_plan_text(&transcript.messages).contains(&tail)
            })
            .unwrap_or(false);
        if present {
            return;
        }
        let note = format!(
            "以下是本会话之前保存的计划正文；请把它作为继续执行的依据（相关且未完成就继续，陈旧或不相关就忽略）：\n\n{stored}"
        );
        if let Err(error) = self.send(
            task_id,
            "prompt",
            serde_json::json!({"message": note, "streamingBehavior": "followUp"}),
        ) {
            log::warn!("注入恢复计划失败：{error}");
        }
    }
    pub(super) fn restore_response(&mut self, task_id: &str, payload: &mut Value) {
        // 分页恢复会连续多次回调本函数：restored 必须保留到 finish_history 才清。
        if !self.restored.contains(task_id) {
            return;
        }
        // 成功翻到一页说明忙态已解除，重试计数清零。
        self.history_retry_due.remove(task_id);
        self.history_retry_counts.remove(task_id);
        self.history_retry_started.remove(task_id);
        let messages = take_message_page(payload);
        let full = self.history_full.contains(task_id);
        // 首页（cursor 为空）或已有攒页缓冲时走攒页：攒到末页一次性恢复，
        // 避免每页重建整份转录与界面行模型；实时帧到达会提前提交并退回逐页追加。
        let buffering = !self.history_flushed.contains(task_id)
            && (self
                .history_cursors
                .get(task_id)
                .is_none_or(|cursor| cursor.is_none())
                || self.history_pages.contains_key(task_id));
        let page_len = messages
            .as_deref()
            .map(|items| transcript_message_count(items) as u32)
            .unwrap_or(0);
        if let Some(messages) = messages {
            if buffering {
                self.history_pages
                    .entry(task_id.into())
                    .or_default()
                    .extend(messages);
            } else {
                self.apply_history_page(task_id, messages, full);
            }
        }
        if page_len > 0 {
            let loaded = self.history_loaded.entry(task_id.into()).or_insert(0);
            *loaded = loaded.saturating_add(page_len);
        }
        if let Some(total) = payload
            .get("totalMessages")
            .or_else(|| payload.get("total_messages"))
            .or_else(|| payload.get("total"))
            .and_then(Value::as_u64)
        {
            self.history_total.insert(task_id.into(), total as u32);
        }
        let next = payload
            .get("nextCursor")
            .or_else(|| payload.get("next_cursor"))
            .and_then(Value::as_str)
            .filter(|cursor| !cursor.is_empty())
            .map(str::to_owned);
        if let Some(cursor) = next {
            let seen = self.history_seen_cursors.entry(task_id.into()).or_default();
            if !seen.insert(cursor.clone()) {
                self.set_error(task_id, "历史分页游标重复，已停止加载".into());
                self.finish_history(task_id);
                return;
            }
            self.history_cursors.insert(task_id.into(), Some(cursor));
            self.sync_history_progress(task_id, true);
            if let Err(error) = self.request_history_page(task_id) {
                self.set_error(task_id, error);
                self.finish_history(task_id);
            }
        } else {
            if buffering {
                self.commit_history_pages(task_id, full);
            }
            self.finish_history(task_id);
        }
    }
    /// 直通模式（攒页提前提交后的后续页 / 无缓冲续页）：落盘后按游标逐页恢复或追加。
    pub(super) fn apply_history_page(&mut self, task_id: &str, mut messages: Vec<Value>, full: bool) {
        let session_id = self.history_session_id(task_id);
        let spilled = omp_core::tool_output::spill_history_tool_outputs(
            &self.dirs,
            &session_id,
            &mut messages,
        );
        if spilled > 0 {
            log::info!("历史工具输出已落盘：{spilled} 条");
        }
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.retain_history_all = full;
            if self
                .history_cursors
                .get(task_id)
                .is_some_and(|cursor| cursor.is_some())
            {
                transcript.append_messages_with_policy(&messages, !full);
            } else {
                transcript.restore_messages(&messages);
                transcript.trim_history_window();
            }
        }
        self.publish(task_id);
    }
    /// 提交攒页缓冲：落盘工具输出后一次性恢复并裁剪窗口（不发布，由调用方发布）。
    pub(super) fn commit_history_pages(&mut self, task_id: &str, full: bool) {
        let Some(mut messages) = self.history_pages.remove(task_id) else {
            return;
        };
        self.history_flushed.remove(task_id);
        let session_id = self.history_session_id(task_id);
        let spilled = omp_core::tool_output::spill_history_tool_outputs(
            &self.dirs,
            &session_id,
            &mut messages,
        );
        if spilled > 0 {
            log::info!("历史工具输出已落盘：{spilled} 条");
        }
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.retain_history_all = full;
            transcript.restore_messages(&messages);
            transcript.trim_history_window();
        }
    }
    pub(super) fn history_session_id(&self, task_id: &str) -> String {
        self.transcripts
            .get(task_id)
            .map(|transcript| transcript.session_id.clone())
            .filter(|id| !id.is_empty())
            .or_else(|| self.identities.get(task_id).cloned())
            .unwrap_or_else(|| task_id.to_owned())
    }
}
