use super::*;
use super::fns::*;
use super::fns2::*;
use super::fns3::*;

impl Workbench {
    /// 处理 SessionCreated 更新：已作废的预热忽略，预热中暂存，否则迁移会话状态。
    pub(crate) fn apply_session_created_update(
        &mut self,
        task_id: String,
        session: SessionMeta,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.discarded_prewarms.remove(&task_id) {
            // 已作废的预热会话：忽略迟到事件，并清掉它已带进来的运行态残留。
            self.alive.remove(&session.id);
            self.running.remove(&session.id);
            self.starting_sessions.remove(&session.id);
            self.transcripts.remove(&session.id);
            self.failures.remove(&session.id);
            self.notified_errors.remove(&session.id);
            self.model_options.remove(&session.id);
            self.pending_sessions.remove(&session.id);
            return false;
        }
        if self.active_id.is_none()
            && self
                .prewarm
                .as_ref()
                .is_some_and(|prewarm| prewarm.id == task_id)
        {
            // 预热会话先不暴露到侧栏/会话列表：用户还没发送，空会话不该出现。
            if let Some(prewarm) = self.prewarm.as_mut() {
                prewarm.session = Some(session);
            }
            return false;
        }
        self.apply_session_created(&task_id, &session, cx);
        true
    }

    pub(crate) fn apply_cross_session_started(
        &mut self,
        event: omp_core::cross_session::CrossSessionEvent,
    ) -> bool {
        let mut changed = false;
        if !event.tab_id.is_empty() {
            changed |= self.cross_sessions.insert(event.tab_id.clone());
        }
        if !event.tab_id.is_empty()
            && !self.sessions.iter().any(|entry| entry.id == event.tab_id)
        {
            self.sessions.push(SessionMeta {
                id: event.tab_id.clone(),
                title: if event.title.is_empty() {
                    event.cwd.clone()
                } else {
                    event.title.clone()
                },
                cwd: event.cwd.clone(),
                modified: crate::workbench::now_ms() as f64 / 1000.0,
                ..Default::default()
            });
            changed = true;
        }
        changed
    }

    pub(crate) fn apply_cross_session_awaiting(
        &mut self,
        event: omp_core::cross_session::CrossSessionEvent,
        cx: &mut Context<Self>,
    ) {
        let project = event.cwd.rsplit(['/', '\\']).next().unwrap_or(&event.cwd);
        let (title, message) = omp_core::cross_session::awaiting_ui_notice(&event, project);
        let edge = (
            event.tab_id.clone(),
            event.request_id.clone(),
            event.method.clone(),
        );
        if self.cross_session_awaiting_edges.insert(edge) {
            cx.emit(UiEvent::CrossSessionAwaitingUi {
                title,
                message,
                tab_id: event.tab_id,
                cwd: event.cwd,
                request_id: event.request_id,
                method: event.method,
            });
        }
    }

    /// 把临时 tab id 的会话状态迁移到真实会话 id（`Update::SessionCreated` 与预热复用时共用）。
    pub(crate) fn apply_session_created(
        &mut self,
        task_id: &str,
        session: &SessionMeta,
        cx: &mut Context<Self>,
    ) {
        let real_id = session.id.clone();
        if self.starting_sessions.remove(task_id) {
            self.starting_sessions.insert(real_id.clone());
        }
        if self.alive.remove(task_id) {
            self.alive.insert(real_id.clone());
        }
        if let Some(transcript) = self.transcripts.remove(task_id) {
            self.transcripts.insert(real_id.clone(), transcript);
        }
        if let Some(sent) = self.sent_prompts.remove(task_id) {
            self.sent_prompts.insert(real_id.clone(), sent);
        }
        if let Some(draft) = self.drafts.remove(task_id) {
            self.drafts.insert(real_id.clone(), draft);
        }
        if let Some(error) = self.failures.remove(task_id) {
            self.failures.insert(real_id.clone(), error);
        }
        if let Some(error) = self.notified_errors.remove(task_id) {
            self.notified_errors.insert(real_id.clone(), error);
        }
        if let Some(running) = self.running.remove(task_id) {
            self.running.insert(real_id.clone(), running);
        }
        if let Some(mode) = self.session_modes.remove(task_id) {
            self.session_modes.insert(real_id.clone(), mode);
        }
        if let Some(mode) = self.plan_prev_modes.remove(task_id) {
            self.plan_prev_modes.insert(real_id.clone(), mode);
        }
        if let Some(fast) = self.fast_modes.remove(task_id) {
            self.fast_modes.insert(real_id.clone(), fast);
        }
        if let Some(supported) = self.fast_supported.remove(task_id) {
            self.fast_supported.insert(real_id.clone(), supported);
        }
        if let Some(slow) = self.slow_modes.remove(task_id) {
            self.slow_modes.insert(real_id.clone(), slow);
        }
        if let Some(supported) = self.slow_supported.remove(task_id) {
            self.slow_supported.insert(real_id.clone(), supported);
        }
        if let Some(scope) = self.slow_scopes.remove(task_id) {
            self.slow_scopes.insert(real_id.clone(), scope);
        }
        if let Some(options) = self.model_options.remove(task_id) {
            self.model_options.insert(real_id.clone(), options);
        }
        if let Some(viewed) = self.viewed_plans.remove(task_id) {
            self.viewed_plans
                .entry(real_id.clone())
                .or_default()
                .extend(viewed);
        }
        let migrated_edges: Vec<_> = self
            .cross_session_awaiting_edges
            .iter()
            .filter(|(tab, _, _)| tab == task_id)
            .cloned()
            .collect();
        for (tab, request_id, method) in migrated_edges {
            self.cross_session_awaiting_edges
                .remove(&(tab, request_id.clone(), method.clone()));
            self.cross_session_awaiting_edges
                .insert((real_id.clone(), request_id, method));
        }
        if self.cross_sessions.remove(task_id) {
            self.cross_sessions.insert(real_id.clone());
        }
        if let Some(queue) = self.queues.remove(task_id) {
            self.queues.insert(real_id.clone(), queue);
        }
        self.prompt_history.migrate(task_id, &real_id);
        migrate_project_session_id(&self.dirs, task_id, &real_id);
        if let Some(model) = self.session_selected_models.remove(task_id) {
            self.session_selected_models.insert(real_id.clone(), model);
        }
        if let Some(thinking) = self.session_thinking_choices.remove(task_id) {
            self.session_thinking_choices.insert(real_id.clone(), thinking);
        }
        if let Some(touched) = self.session_thinking_touched.remove(task_id) {
            self.session_thinking_touched.insert(real_id.clone(), touched);
        }
        // 临时 id → 真实 id 的别名：自动命名的异步结果回来时可能已经迁移过。
        self.session_id_aliases
            .insert(task_id.to_owned(), real_id.clone());
        // 待命名的会话跟着真实 id 迁移：标题要写到真实会话 id 上。
        if let Some(message) = self.pending_auto_names.remove(task_id) {
            self.pending_auto_names.insert(real_id.clone(), message);
        }
        // 内存里的显示名覆盖也跟着迁移（临时 id → 真实 id）。
        if let Some(title) = self.session_name_overrides.remove(task_id) {
            self.session_name_overrides.insert(real_id.clone(), title);
        }
        for approval in &mut self.approvals {
            if approval.task_id == task_id {
                approval.task_id = real_id.clone();
            }
        }
        let mut sessions_changed = false;
        if task_id != real_id {
            let before = self.sessions.len();
            self.sessions.retain(|entry| entry.id != task_id);
            sessions_changed |= self.sessions.len() != before;
        }
        if !self.sessions.iter().any(|entry| entry.id == real_id) {
            self.sessions.push(session.clone());
            sessions_changed = true;
        }
        if sessions_changed {
            cx.emit(UiEvent::SessionsChanged);
        }
        self.pending_sessions
            .insert(session.id.clone(), session.clone());
        if self.run_state.rekey(task_id, &real_id) {
            self.persist_run_state();
        }
        if self.active_id.as_ref().map(String::as_str) == Some(task_id) {
            self.persist_side_ui();
            self.session_ui.migrate(task_id, &real_id);
            if self.side_ui_key == task_id {
                self.side_ui_key = real_id.clone();
            }
            self.active_id = Some(real_id);
            self.rebuild_models();
        }
    }

    /// 统计相关 RPC 回包：解析快照、开关失败回滚、清空结果提示，治理成功后补拉三项。
    pub(crate) fn apply_stats_rpc_result(
        &mut self,
        tag: &str,
        result: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        match tag {
            "session-stats" => {
                self.session_stats = result
                    .as_ref()
                    .ok()
                    .and_then(crate::session_panels::parse_session_stats);
            }
            "context-sources" => {
                if let Ok(payload) = result {
                    // 通用 RPC 回包不走 actor 的 get_state 同步分支：这里补一次快照合并，
                    // 让 planModeEnabled / modelPresets / compactionBoundaries 随刷新回填。
                    if let Some(task_id) = self.active_id.clone() {
                        if let Some(transcript) = self.transcripts.get_mut(&task_id) {
                            let state = payload.get("state").unwrap_or(payload);
                            transcript.apply_state_snapshot(state);
                        }
                    }
                    let sources = crate::session_panels::ContextSources::parse(payload);
                    if let Some(enabled) = sources.as_ref().and_then(|sources| sources.auto_compaction)
                    {
                        self.auto_compaction = enabled;
                    }
                    self.context_sources = sources;
                }
            }
            "context-breakdown" => {
                self.context_breakdown = result
                    .as_ref()
                    .ok()
                    .and_then(|payload| crate::session_panels::ContextBreakdown::parse(payload));
            }
            "question-tree" => {
                self.question_tree = result.as_ref().ok().cloned();
            }
            "export-html" => match result {
                Ok(payload) => {
                    let path = payload
                        .get("path")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if path.is_empty() {
                        my_gpui_kit::services::toast(
                            cx,
                            "已导出会话 HTML",
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(my_gpui_kit::services::FeedbackKind::Success),
                                ..Default::default()
                            },
                        );
                    } else {
                        my_gpui_kit::services::copy_text(cx, path.clone());
                        my_gpui_kit::services::toast(
                            cx,
                            format!("已导出会话 HTML：{path}（路径已复制）"),
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(my_gpui_kit::services::FeedbackKind::Success),
                                ..Default::default()
                            },
                        );
                    }
                }
                Err(error) => {
                    my_gpui_kit::services::toast_error(cx, format!("导出会话 HTML 失败：{error}"));
                }
            },
            "native-queue" => {
                if let Err(error) = result {
                    my_gpui_kit::services::toast_error(cx, format!("原生队列操作失败：{error}"));
                }
            }
            tag if tag.starts_with("auto-compaction:") => {
                // 回执带请求号：旧请求的结果直接丢弃，只有最新一次请求失败才回滚
                // （Tauri engineCompactionRequestId 同构）。
                if tag["auto-compaction:".len()..].parse().ok() == Some(self.auto_compaction_request)
                {
                    let error = result.as_ref().err();
                    if let Some((_, previous)) = self.auto_compaction_pending.take() {
                        if let Some(error) = error {
                            self.auto_compaction = previous;
                            my_gpui_kit::services::toast_error(cx, format!("动作失败：{error}"));
                        }
                    }
                }
            }
            "clear-context" => {
                self.clear_context_busy = false;
                let (message, failed) = match result {
                    Ok(payload) => (
                        format!(
                            "已清空 {} 条上下文消息",
                            payload
                                .get("droppedCount")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0)
                        ),
                        false,
                    ),
                    Err(error) => (format!("动作失败：{error}"), true),
                };
                my_gpui_kit::services::toast(
                    cx,
                    message,
                    my_gpui_kit::services::ToastOptions {
                        kind: Some(if failed {
                            my_gpui_kit::services::FeedbackKind::Error
                        } else {
                            my_gpui_kit::services::FeedbackKind::Success
                        }),
                        ..Default::default()
                    },
                );
            }
            _ => {}
        }
        if result.is_ok()
            && matches!(tag, "context-compact" | "context-handoff" | "clear-context")
        {
            self.refresh_context_sources(cx);
            self.schedule_session_stats(cx);
            self.refresh_session_ledger(cx);
        }
    }

    /// 会话运行态回填：失败时清掉「已发送」残留并把用户草稿还原回输入框。
    ///
    /// 这条路径是「新会话发消息后卡死」的收口：`sent_prompts` 非空会让
    /// `is_session_busy()` 恒真，后续输入只能进队列，看起来像界面死了。
    pub(crate) fn apply_run_state(
        &mut self,
        task_id: &str,
        running: bool,
        error: Option<String>,
    ) -> bool {
        if self
            .prewarm
            .as_ref()
            .is_some_and(|prewarm| prewarm.id == task_id)
        {
            if let Some(error) = error {
                log::warn!("预热会话启动失败：{error}");
                if let Some(key) = self.prewarm.as_ref().map(PrewarmSession::key) {
                    self.prewarm_failed_key = Some(key);
                }
                self.discard_prewarm(false);
            }
            return false;
        }
        let resolved_id = self.resolve_session_id(task_id).to_owned();
        let task_id = resolved_id.as_str();
        let mut changed = self.running.get(task_id).copied() != Some(running);
        if let Some(error) = error {
            changed |= self.starting_sessions.remove(task_id);
            changed |= self.failures.get(task_id) != Some(&error);
            let code = failure_code(&error);
            self.failures.insert(task_id.to_owned(), error.clone());
            if self.run_state.transition(
                task_id,
                omp_core::session_run_state::RunPhase::Failed,
                &error,
                code,
                now_unix_ms(),
            ) {
                self.persist_run_state();
                // 运行态转异常必须重绘：否则状态条/侧栏停在旧的「已完成」。
                changed = true;
            }
            // 启动/投递失败：清掉永远不会有回执的「已发送」记录，解除 busy 假象。
            let pending = self.sent_prompts.remove(task_id).unwrap_or_default();
            if pending.is_empty() {
                // 没有在途提示词：这次失败与用户输入无关，不要动输入框。
                self.running.insert(task_id.to_owned(), running);
                return changed;
            }
            changed = true;
            // 用户消息尚未进入转录：把草稿还原回输入框，避免静默丢失。
            let accepted = self.transcripts.get(task_id).is_some_and(|transcript| {
                transcript
                    .messages
                    .iter()
                    .any(|message| message.role == "user")
            });
            if !accepted {
                if let Some(draft) = pending.iter().find_map(|(_, _, draft)| draft.clone()) {
                    if !draft.is_empty() {
                        self.drafts.insert(task_id.to_owned(), draft.clone());
                        if self.active_id.as_deref() == Some(task_id) {
                            self.pending_draft = Some(draft);
                            self.pending_clear = false;
                        }
                        changed = true;
                    }
                }
            }
        }
        if running {
            // 新回合开始覆盖上一轮终态（自动重试 / 后台续跑不经过发送侧的 start_run），
            // 否则旧的 Failed 是终态，Running 与随后的 Done 都写不进去，红点会一直挂着。
            if !self.run_state.is_unfinished(task_id) {
                self.run_state.start_run(task_id, now_unix_ms());
            }
            if self.run_state.transition(
                task_id,
                omp_core::session_run_state::RunPhase::Running,
                "",
                0,
                now_unix_ms(),
            ) {
                self.persist_run_state();
            }
        }
        self.running.insert(task_id.to_owned(), running);
        changed
    }

    /// 会话关闭：清掉挂着的「已发送」提示词，否则会话永远被判忙。
    pub(crate) fn apply_closed(&mut self, task_id: &str) -> bool {
        let dropped = self.sent_prompts.remove(task_id).unwrap_or_default();
        let mut changed = !dropped.is_empty();
        // 只把用户手输的那条还原回输入框；自动预置提示词不污染输入框。
        if let Some(draft) = dropped.iter().find_map(|(_, _, draft)| draft.clone()) {
            if !draft.is_empty() {
                self.drafts.insert(task_id.to_owned(), draft.clone());
                if self.active_id.as_deref() == Some(task_id) {
                    self.pending_draft = Some(draft);
                    self.pending_clear = false;
                }
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn persist_run_state(&self) {
        if let Err(error) = self.run_state.save(&self.dirs) {
            log::warn!("保存会话运行状态失败：{error}");
        }
    }

    /// 启动对账：未结束记录与磁盘会话对齐，补做尾部探测，清理过期失败。
    pub(crate) fn reconcile_run_state(&mut self) {
        let now = now_unix_ms();
        let live: Vec<String> = self
            .sessions
            .iter()
            .filter(|session| !session.file.is_empty())
            .map(|session| session.file.clone())
            .collect();
        let mut changed = !self.run_state.reconcile(&live, now).is_empty();
        for id in self.run_state.unfinished_ids() {
            let Some(session) = self.sessions.iter().find(|session| session.id == id) else {
                continue;
            };
            match omp_core::session_run_state::tail_incomplete(std::path::Path::new(&session.file)) {
                Some(true) => {
                    changed |= self.run_state.transition(
                        &id,
                        omp_core::session_run_state::RunPhase::Failed,
                        omp_core::session_run_state::INTERRUPTED_REASON,
                        0,
                        now,
                    );
                }
                Some(false) => {
                    changed |= self.run_state.transition(
                        &id,
                        omp_core::session_run_state::RunPhase::Done,
                        "",
                        0,
                        now,
                    );
                }
                None => {}
            }
        }
        changed |= self.run_state.prune_expired(now);
        if changed {
            self.persist_run_state();
        }
    }

    /// 失败/崩溃且未查看（24h 内）：启动选择器异常段与侧栏红点同源。
    pub fn is_abnormal_session(&self, id: &str) -> bool {
        self.run_state.is_abnormal(id, now_unix_ms())
    }

    /// 进入会话即视为已查看其失败状态（对齐 Tauri acknowledgeTaskFailure）。
    pub fn acknowledge_session(&mut self, id: &str) {
        if self.run_state.mark_seen(id, now_unix_ms()) {
            self.persist_run_state();
        }
    }

    /// 会话报错改走右上角卡片（替代原本常驻对话流顶部的红色横幅）：
    /// 仅当前会话弹出、同文案只弹一次、10 秒自动关闭；错误清空后允许再次弹出。
    pub(crate) fn notify_session_error(
        &mut self,
        task_id: &str,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(error) = error else {
            self.notified_errors.remove(task_id);
            return;
        };
        if self.active_id.as_deref() != Some(task_id) {
            return;
        }
        if self.notified_errors.get(task_id).map(String::as_str) == Some(error) {
            return;
        }
        self.notified_errors
            .insert(task_id.to_owned(), error.to_owned());
        my_gpui_kit::services::toast(
            cx,
            error.to_owned(),
            my_gpui_kit::services::ToastOptions {
                kind: Some(my_gpui_kit::services::FeedbackKind::Error),
                dedupe_key: Some("session-error".into()),
                duration_ms: Some(10_000),
                ..Default::default()
            },
        );
    }

    pub fn drain_updates(&mut self, cx: &mut Context<Self>) -> bool {
        let updates = self.actor.drain();
        if updates.is_empty() {
            return false;
        }
        let mut changed = false;
        for update in updates {
            match update {
                Update::Sessions(sessions) => {
                    changed |= self.merge_session_catalog(sessions) || self.error.is_some();
                    self.error = None;
                    changed |= self.refreshing;
                    self.refreshing = false;
                }
                Update::WorktreeOwners(entries) => {
                    let mut owners = omp_core::worktree_owners::WorktreeOwners::default();
                    owners.hydrate(&entries);
                    changed |= owners != self.worktree_owners;
                    self.worktree_owners = owners;
                }
                Update::FastMode {
                    task_id,
                    enabled,
                    supported,
                    error,
                } => {
                    changed |= self.fast_modes.get(&task_id).copied() != Some(enabled);
                    changed |= self.fast_supported.get(&task_id).copied() != Some(supported);
                    self.fast_modes.insert(task_id.clone(), enabled);
                    self.fast_supported.insert(task_id.clone(), supported);
                    if let Some(error) = error {
                        changed |= self.failures.get(&task_id) != Some(&error);
                        self.failures.insert(task_id.clone(), error.clone());
                        if self.pending_fast_toast.take().is_some() {
                            my_gpui_kit::services::toast_warning(cx, error);
                        }
                    } else {
                        if self.failures.contains_key(&task_id) {
                            self.failures.remove(&task_id);
                            changed = true;
                        }
                        if self.pending_fast_toast.take().is_some() {
                            my_gpui_kit::services::toast_info(cx, crate::welcome_state::fast_mode_toast(enabled));
                        }
                    }
                }
                Update::SlowMode {
                    task_id,
                    enabled,
                    supported,
                    scope,
                    error,
                } => {
                    changed |= self.slow_modes.get(&task_id).copied() != Some(enabled);
                    changed |= self.slow_supported.get(&task_id).copied() != Some(supported);
                    self.slow_modes.insert(task_id.clone(), enabled);
                    self.slow_supported.insert(task_id.clone(), supported);
                    if !scope.is_empty() {
                        changed |= self.slow_scopes.get(&task_id).map(String::as_str) != Some(scope.as_str());
                        self.slow_scopes.insert(task_id.clone(), scope);
                    }
                    if let Some(error) = error {
                        my_gpui_kit::services::toast_warning(cx, &error);
                    }
                }
                Update::DefaultModelChanged(selector) => {
                    changed |= self.selected_model != selector;
                    self.thinking = self.normalize_thinking_for(&selector, &self.thinking);
                    if let Some(task_id) = self.active_id.clone() {
                        self.session_selected_models
                            .insert(task_id, selector.clone());
                    }
                    self.selected_model = selector;
                }
                Update::ModelSwitched { task_id, selector } => {
                    let id = self.resolve_session_id(&task_id).to_owned();
                    changed |= self.session_selected_models.get(&id) != Some(&selector);
                    self.session_selected_models.insert(id.clone(), selector.clone());
                    if self.active_id.as_deref() == Some(id.as_str()) {
                        changed |= self.selected_model != selector;
                        self.thinking =
                            self.normalize_thinking_for(&selector, &self.thinking);
                        self.selected_model = selector;
                    }
                }
                Update::Models {
                    task_id,
                    models,
                    thinking,
                } => {
                    changed |= self.model_options.get(&task_id) != Some(&models);
                    self.model_options.insert(task_id.clone(), models);
                    if self.active_id.as_ref() == Some(&task_id) {
                        for (selector, levels) in thinking {
                            if !levels.is_empty() {
                                changed |= self.model_thinking.get(&selector) != Some(&levels);
                                self.model_thinking.insert(selector, levels);
                            }
                        }
                        let previous = self.models.clone();
                        self.rebuild_models();
                        changed |= self.models != previous;
                    }
                }
                Update::Transcript {
                    task_id,
                    transcript,
                } => {
                    self.last_frame_at.insert(task_id.clone(), now_unix_ms());
                    changed |= self.sync_session_model_state(&task_id, &transcript);
                    if self.active_id.as_deref() == Some(task_id.as_str()) {
                        self.sync_active_transcript(task_id.as_str(), &transcript, cx);
                    }
                    if !transcript.messages.is_empty()
                        || transcript.busy
                        || transcript.awaiting_response
                        || transcript.compacting
                        || transcript.retrying
                        || transcript.last_error.is_some()
                    {
                        changed |= self.starting_sessions.remove(&task_id);
                    }
                    // revision 只在转录实际变化时递增：不再对整份消息做深比较。
                    changed |= self
                        .transcripts
                        .get(&task_id)
                        .is_none_or(|previous| previous.revision != transcript.revision);
                    if let Some(error) = &transcript.last_error {
                        self.failures.insert(task_id.clone(), error.clone());
                    } else {
                        self.failures.remove(&task_id);
                    }
                    self.notify_session_error(&task_id, transcript.last_error.as_deref(), cx);
                    let watched_id = self
                        .active_id
                        .clone()
                        .or_else(|| self.prewarm.as_ref().map(|prewarm| prewarm.id.clone()));
                    let commands_changed = watched_id.as_deref() == Some(task_id.as_str())
                        && self
                            .transcripts
                            .get(&task_id)
                            .map_or(!transcript.available_commands.is_empty(), |previous| {
                                previous.available_commands != transcript.available_commands
                            });
                    self.transcripts.insert(task_id.clone(), transcript.clone());
                    if commands_changed {
                        self.update_completion(cx);
                    }
                    let live = transcript.busy
                        || transcript.awaiting_response
                        || transcript.retrying;
                    // `pending_plan` 只在会话空闲（!live）时可能为真，流式期间跳过全量消息扫描。
                    let pending = !live
                        && omp_core::plan_detect::pending_plan(&transcript.messages, live).is_some();
                    if pending {
                        if !self.plan_prev_modes.contains_key(&task_id) {
                            let current = self
                                .session_modes
                                .get(&task_id)
                                .cloned()
                                .unwrap_or_else(|| self.default_mode.clone());
                            if mode_code(&current) != "plan" {
                                self.plan_prev_modes.insert(task_id.clone(), current);
                                self.session_modes.insert(task_id.clone(), "plan".into());
                                if self.active_id.as_ref() == Some(&task_id) {
                                    self.mode = "规划".into();
                                    if let Some(overlay) = approval_mode("规划") {
                                        self.actor.send(Command::SetMode {
                                            task_id: task_id.clone(),
                                            mode: overlay.into(),
                                        });
                                    }
                                    self.sync_engine_plan_mode(task_id.as_str(), true);
                                }
                                my_gpui_kit::services::toast_info(cx, crate::welcome_state::PLAN_AUTO_ENTER_TOAST);
                                changed = true;
                            }
                        }
                    } else if let Some(previous) = self.plan_prev_modes.remove(&task_id) {
                        self.session_modes
                            .insert(task_id.clone(), mode_code(&previous).into());
                        if self.active_id.as_ref() == Some(&task_id) {
                            let label = default_mode_label(mode_code(&previous));
                            self.mode = label.into();
                            if let Some(overlay) = approval_mode(label) {
                                self.actor.send(Command::SetMode {
                                    task_id: task_id.clone(),
                                    mode: overlay.into(),
                                });
                            }
                            self.sync_engine_plan_mode(task_id.as_str(), false);
                        }
                        my_gpui_kit::services::toast_info(cx, crate::welcome_state::plan_auto_exit_toast(mode_code(&previous)));
                        changed = true;
                    }
                    if let Some(sent) = self.sent_prompts.get_mut(&task_id) {
                        sent.retain(|(message, _, _)| {
                            // 引擎回显的 user 文本可能已剥掉模式指令（也可能没剥），
                            // 两边都归一化后再比，否则这条待确认记录永远清不掉，
                            // 会话会被永久判成「忙」，待发送队列也就永远不自动出队。
                            let wanted = normalize_prompt_text(message);
                            !transcript.messages.iter().any(|entry| {
                                entry.role == "user"
                                    && normalize_prompt_text(&entry.text) == wanted
                            })
                        });
                    }
                    if self.sent_prompts.get(&task_id).is_some_and(Vec::is_empty) {
                        self.sent_prompts.remove(&task_id);
                    }
                    self.try_resolve_prompt_jump(cx);
                }
                Update::Goal { task_id, state } => {
                    if self.active_id.as_ref() == Some(&task_id) {
                        let inner = state.get("goal").filter(|value| !value.is_null());
                        if let Some(objective) = inner
                            .and_then(|goal| goal.get("objective"))
                            .and_then(serde_json::Value::as_str)
                        {
                            // 会话态目标优先覆盖欢迎草稿，卡片展示真实目标。
                            self.draft_goal = Some(objective.to_owned());
                        } else if let Some(objective) =
                            state.get("objective").and_then(serde_json::Value::as_str)
                        {
                            self.draft_goal = Some(objective.to_owned());
                        }
                        self.goal_state = Some(state);
                    }
                    changed = true;
                }
                Update::TurnFinished { task_id } => {
                    changed |= self.turn_finished(&task_id, cx);
                }
                Update::RunState {
                    task_id,
                    running,
                    error,
                } => {
                    changed |= self.apply_run_state(&task_id, running, error);
                }
                Update::QueueRestored {
                    task_id,
                    steering,
                    follow_up,
                } => {
                    let restored_notice = crate::queue_consolidation::stop_restored_notice(&steering, &follow_up);
                    let mut restored = restored_queue_items(steering, follow_up, &mut self.next_queue_id);
                    changed |= self.sent_prompts.remove(&task_id).is_some();
                    let queue = self.queues.entry(task_id).or_default();
                    restored.append(queue);
                    *queue = restored;
                    changed = true;
                    if let Some(text) = restored_notice {
                        my_gpui_kit::services::toast_success(cx, text);
                    }
                }
                Update::ExtensionWidget { task_id, widget } => {
                    let list = self.extension_widgets.entry(task_id).or_default();
                    crate::extension_widgets::apply_ext_widget(list, &widget);
                    changed = true;
                }
                Update::ExtensionStatus { task_id, request } => {
                    self.apply_extension_status(&task_id, &request);
                    changed = true;
                }
                Update::ExtensionNotice { text, .. } => self.notify_extension_notice(cx, text),
                Update::SessionAlive { task_id, alive } => {
                    // 临时 id 与真实 id 都可能在 alive 里：按别名双向清理，避免已结束会话永远存活。
                    if alive {
                        let id = self.resolve_session_id(&task_id).to_owned();
                        changed |= self.alive.insert(id);
                    } else {
                        changed |= self.alive.remove(&task_id);
                        if let Some(real) = self.session_id_aliases.get(&task_id) {
                            changed |= self.alive.remove(real);
                        }
                        if let Some((temp, _)) = self
                            .session_id_aliases
                            .iter()
                            .find(|(_, real)| **real == task_id)
                        {
                            changed |= self.alive.remove(temp);
                        }
                    }
                }
                Update::Closed { task_id } => {
                    let resolved_id = self.resolve_session_id(&task_id).to_owned();
                    self.connection_lost.remove(&task_id);
                    if self.matches_prewarm(&task_id) {
                        self.discard_prewarm(false);
                    }
                    changed |= self.starting_sessions.remove(&task_id);
                    self.cross_session_awaiting_edges
                        .retain(|(tab, _, _)| tab != &task_id);
                    self.cross_sessions.remove(&task_id);
                    self.session_ui.discard(&task_id);
                    self.pending_auto_names.remove(&task_id);
                    // 别名表以临时 id 为键、真实 id 为值，两边都要清。
                    self.session_id_aliases
                        .retain(|temp, real| temp != &task_id && real != &task_id);
                    self.temp_prompts.discard(&task_id);
                    self.extension_widgets.remove(&task_id);
                    self.extension_statuses.remove(&task_id);
                    changed |= self.alive.remove(&task_id);
                    changed |= self.pending_sessions.remove(&task_id).is_some();
                    changed |= self.queues.remove(&task_id).is_some();
                    changed |= self.plan_prev_modes.remove(&task_id).is_some();
                    changed |= self.running.get(&task_id).copied() == Some(true);
                    self.running.insert(task_id.clone(), false);
                    // 进程在回合未结束时退出 = 异常结束，下次启动由选择器置顶。
                    // 只有确实存在未结束记录时才记异常：正常关闭（已标 Stopped）、
                    // 从未发过消息的会话、预热/临时 id 都不能误报红点。
                    let run_key = if self.run_state.is_unfinished(&task_id) {
                        task_id.clone()
                    } else {
                        resolved_id
                    };
                    if self.run_state.is_unfinished(&run_key)
                        && self.run_state.transition(
                            &run_key,
                            omp_core::session_run_state::RunPhase::Crashed,
                            omp_core::session_run_state::INTERRUPTED_REASON,
                            0,
                            now_unix_ms(),
                        )
                    {
                        self.persist_run_state();
                        changed = true;
                    }
                    let closed_requests: std::collections::HashSet<_> = self
                        .approvals
                        .iter()
                        .filter(|approval| approval.task_id == task_id)
                        .map(approval_id)
                        .collect();
                    self.approvals
                        .retain(|approval| approval.task_id != task_id);
                    self.ask_timeouts
                        .retain(|request_id, _| !closed_requests.contains(request_id));
                    self.ask_drafts
                        .retain(|request_id, _| !closed_requests.contains(request_id));
                    self.ask_pages
                        .retain(|request_id, _| !closed_requests.contains(request_id));

                    changed |= !closed_requests.is_empty();
                    // 会话被关闭时还挂着的「已发送」提示词永远不会有回执：
                    // 清掉它们，否则 is_session_busy 恒真，会话再也发不出消息。
                    changed |= self.apply_closed(&task_id);
                }
                Update::ApprovalCancelled {
                    task_id,
                    request_id,
                } => {
                    if self
                        .approvals
                        .iter()
                        .any(|approval| approval.task_id == task_id && approval_id(approval) == request_id)
                    {
                        self.forget_approval(&task_id, &request_id);
                        changed = true;
                    }
                }
                Update::Approval {
                    task_id,
                    request,
                    received_at_ms,
                } => {
                    let request_id = approval_id(&crate::session_actor::PendingApproval {
                        task_id: task_id.clone(),
                        request: request.clone(),
                        received_at_ms,
                    });
                    let method = crate::ui_request::method_of(&request);
                    if matches!(method, "input" | "editor") {
                        if let Some(answer) = self.pending_custom_answer.take() {
                            self.respond_approval(
                                task_id,
                                request_id,
                                crate::ui_request::value_fields(answer),
                            );
                            changed = true;
                            continue;
                        }
                    } else {
                        self.pending_custom_answer = None;
                    }
                    // 多选链式收卷的最后一跳：Other 文本回填后 omp 重发的同一道 checkbox select 到达即自动应答收卷行；换了题就作废。
                    if let Some(key) = self.pending_multi_finish.take() {
                        let options = parse_select_options(&request);
                        if method == "select" && select_question_key(&request, &options) == key {
                            if let Some(done) = options.into_iter().find(|option| option.done) {
                                self.respond_approval(
                                    task_id.clone(),
                                    request_id.clone(),
                                    crate::ui_request::value_fields(done.value),
                                );
                                changed = true;
                                continue;
                            }
                        }
                    }
                    self.sync_ask_timeout(&request_id, &request);
                    if !self
                        .approvals
                        .iter()
                        .any(|approval| approval_id(approval) == request_id)
                    {
                        self.approvals
                            .push(crate::session_actor::PendingApproval {
                                task_id,
                                request,
                                received_at_ms,
                            });
                    }
                    changed = true;
                }
                Update::ManagementChanged => {
                    self.management_changed = true;
                    self.refresh_idle_badges();
                    changed = true;
                }
                Update::RpcResult {
                    task_id,
                    command,
                    tag,
                    result,
                } => {
                    if tag == "branch-messages" {
                        self.apply_branch_messages_result(&task_id, &result, cx);
                    } else if matches!(
                        tag.as_str(),
                        "app-ui-recall" | "app-ui-navigate" | "app-ui-idle-recall"
                    ) {
                        self.apply_navigate_tree_result(&task_id, &tag, &result, cx);
                    } else if matches!(tag.as_str(), "app-ui-branch" | "app-ui-fork") {
                        let cancelled = result
                            .as_ref()
                            .ok()
                            .and_then(|value| value.get("cancelled").and_then(serde_json::Value::as_bool))
                            .unwrap_or(false);
                        if result.is_ok() && !cancelled {
                            // 分支/fork 会换会话文件：刷新 get_state 与统计，让新会话身份/用量回填。
                            self.actor.send(Command::Rpc {
                                task_id: task_id.clone(),
                                command: "get_state".into(),
                                params: serde_json::json!({}),
                                tag: "context-sources".into(),
                            });
                            self.refresh_session_stats(cx);
                        }
                    }
                    if tag.starts_with("app-control-") {
                        if tag.starts_with("app-control-model-") {
                            if let Ok(value) = &result {
                                if let Some(model) = value
                                    .get("model")
                                    .or_else(|| value.get("selector"))
                                    .and_then(serde_json::Value::as_str)
                                {
                                    // 回包可能晚于标签页切换：按 RPC 的 task_id 归属会话，
                                    // 只有它仍是活动会话时才改当前选择。
                                    let base_thinking = self
                                        .session_thinking_choices
                                        .get(&task_id)
                                        .cloned()
                                        .unwrap_or_else(|| self.thinking.clone());
                                    let normalized =
                                        self.normalize_thinking_for(model, &base_thinking);
                                    if self.active_id.as_deref() == Some(task_id.as_str()) {
                                        self.selected_model = model.to_string();
                                        self.thinking = normalized.clone();
                                    }
                                    self.session_selected_models
                                        .insert(task_id.clone(), model.to_string());
                                    self.session_thinking_choices
                                        .insert(task_id.clone(), normalized);
                                }
                            }
                        }
                        self.control_rpc_results.push((tag.clone(), result.clone()));
                    }
                    if tag == omp_core::context_guard::COMPACT_TAG {
                        let outcome = omp_core::context_guard::compact_outcome(&result);
                        let message = omp_core::context_guard::compact_notice(&outcome);
                        let failed = matches!(
                            outcome,
                            omp_core::context_guard::CompactOutcome::Failed(_)
                        );
                        if failed {
                            self.auto_compact.mark_compact_failed(&task_id);
                        }
                        my_gpui_kit::services::toast(
                            cx,
                            message,
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(if failed {
                                    my_gpui_kit::services::FeedbackKind::Error
                                } else {
                                    my_gpui_kit::services::FeedbackKind::Info
                                }),
                                ..Default::default()
                            },
                        );
                    } else if tag == omp_core::context_guard::HANDOFF_TAG {
                        let message = omp_core::context_guard::handoff_notice(&result);
                        let failed = result.is_err();
                        my_gpui_kit::services::toast(
                            cx,
                            message,
                            my_gpui_kit::services::ToastOptions {
                                kind: Some(if failed {
                                    my_gpui_kit::services::FeedbackKind::Error
                                } else {
                                    my_gpui_kit::services::FeedbackKind::Info
                                }),
                                ..Default::default()
                            },
                        );
                    }
                    self.apply_stats_rpc_result(&tag, &result, cx);
                    self.apply_queue_rpc_result(&task_id, &tag, &result, cx);
                    cx.emit(UiEvent::RpcResult {
                        task_id,
                        command,
                        tag,
                        result,
                    })
                }
                Update::Frame { task_id, frame } => {
                    self.last_frame_at.insert(task_id.clone(), now_unix_ms());
                    self.apply_queue_merge_frame(&task_id, &frame, cx);
                    cx.emit(UiEvent::Frame { task_id, frame })
                }
                Update::RpcDiagnostics {
                    protocol_version,
                    degraded,
                } => cx.emit(UiEvent::RpcDiagnostics {
                    protocol_version,
                    degraded,
                }),
                Update::ReliabilityNotice { task_id, text } => {
                    changed |= self.failures.get(&task_id) != Some(&text);
                    self.failures.insert(task_id, text);
                }
                Update::ConnectionLost { task_id } => {
                    changed |= self.connection_lost.insert(task_id.clone());
                    my_gpui_kit::services::toast_warning(cx, crate::connection_banner::DISCONNECTED_TEXT);
                }
                // 退出回退：会话列表换用回退后的模型，回退说明挂到失败提示（与可靠性提示同一出口）。
                Update::SessionFallback {
                    task_id,
                    model,
                    text,
                    ..
                } => {
                    if let Some(model) = model {
                        if let Some(session) = self
                            .sessions
                            .iter_mut()
                            .find(|session| session.id == task_id)
                        {
                            changed |= session.model != model;
                            session.model = model;
                        }
                    }
                    if !text.is_empty() {
                        changed |= self.failures.get(&task_id) != Some(&text);
                        self.failures.insert(task_id, text);
                    }
                }
                Update::RecoveryRestart { task_id } => {
                    self.restart_session_keep_history(
                        &task_id,
                        "会话已自动恢复：历史保留",
                        cx,
                    );
                }
                Update::SessionCreated { task_id, session } => {
                    changed |= self.apply_session_created_update(task_id, session, cx);
                }
                Update::CrossSessionStarted { event } => {
                    changed |= self.apply_cross_session_started(event);
                }
                Update::CrossSessionAwaitingUi { event } => {
                    self.apply_cross_session_awaiting(event, cx);
                }
            }
        }
        self.drain_pending_mcp(cx);
        changed |= self.drain_active_queue(cx);
        let now = now_unix_ms();
        let live = self.active_turn_live();
        let was_active = self.live_turn_active(now);
        self.turn_hold.update(live, now);
        if !live && self.sending {
            self.sending = false;
            changed = true;
        }
        if live {
            self.ensure_turn_tick(cx);
        }
        if self.live_turn_active(now) {
            changed = true;
        } else if was_active {
            changed = true;
        }
        if changed {
            cx.notify();
        }
        changed
    }
}
