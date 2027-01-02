use super::*;
use super::fns::*;

impl Workbench {
    /// 临时 id 与真实 id 在审批/计划查询中使用同一身份。
    pub(crate) fn resolve_session_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.session_id_aliases
            .get(id)
            .map(String::as_str)
            .unwrap_or(id)
    }

    /// 临时 tab id → 真实会话 id（占用面板按临时键记账，标签查询要跟着映射）。
    pub(crate) fn session_id_aliases(&self) -> &HashMap<String, String> {
        &self.session_id_aliases
    }

    /// 返回（待确认计划锚点, 确认请求锚点）；按 transcript revision + live 缓存。
    pub(crate) fn scan_pending(&self, id: &str) -> Option<(Option<String>, Option<String>)> {
        let transcript = self.transcripts.get(id)?;
        let live = transcript.busy || transcript.awaiting_response || transcript.retrying;
        let last = transcript.messages.last();
        let last_id = last.map(|message| message.id.clone()).unwrap_or_default();
        let last_text_len = last.map(|message| message.text.len()).unwrap_or(0);
        let mut cache = self.plan_scan_cache.borrow_mut();
        if let Some(entry) = cache.get(id) {
            if entry.revision == transcript.revision
                && entry.live == live
                && entry.len == transcript.messages.len()
                && entry.last_id == last_id
                && entry.last_text_len == last_text_len
            {
                return Some((entry.anchor.clone(), entry.confirmation.clone()));
            }
        }
        let anchor = omp_core::plan_detect::pending_plan(&transcript.messages, live)
            .map(|plan| plan.anchor_id);
        let confirmation = omp_core::plan_detect::pending_confirmation(&transcript.messages, live);
        if cache.len() >= 256 && !cache.contains_key(id) {
            cache.clear();
        }
        cache.insert(
            id.to_owned(),
            PlanScanEntry {
                revision: transcript.revision,
                live,
                len: transcript.messages.len(),
                last_id,
                last_text_len,
                anchor: anchor.clone(),
                confirmation: confirmation.clone(),
            },
        );
        Some((anchor, confirmation))
    }

    /// 审批一小时内的提醒不受运行态门控；过期仅隐藏，仍保留审批供用户应答。
    pub fn is_awaiting_input(&self, task_id: &str, now_ms: i64) -> bool {
        let id = self.resolve_session_id(task_id);
        if self.approvals.iter().any(|approval| {
            self.resolve_session_id(&approval.task_id) == id
                && now_ms.saturating_sub(approval.received_at_ms) < 60 * 60_000
        }) {
            return true;
        }
        if self.is_session_busy(id) {
            return false;
        }
        let Some((plan, confirmation)) = self.scan_pending(id) else {
            return false;
        };
        [plan, confirmation].into_iter().flatten().any(|anchor| {
            !self
                .viewed_plans
                .get(id)
                .is_some_and(|viewed| viewed.contains(&anchor))
        })
    }

    pub(crate) fn mark_current_plan_viewed(&mut self, id: &str) {
        let Some((plan, confirmation)) = self.scan_pending(id) else {
            return;
        };
        let anchors: Vec<String> = [plan, confirmation].into_iter().flatten().collect();
        if anchors.is_empty() {
            return;
        }
        self.viewed_plans
            .entry(id.to_owned())
            .or_default()
            .extend(anchors.iter().cloned());
        self.cross_session_awaiting_edges
            .retain(|(tab, request_id, method)| {
                !(tab == id && method == "plan" && anchors.contains(request_id))
            });
    }

    /// 跨项目会话必须同时有真实绑定和存活进程；绝不退回新建普通会话。
    pub fn open_cross_session(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        // 进程与 cross_sessions 以跨项目 tab 键（cross-N）登记；resolve_session_id 会把它映射成
        // 真实会话 id，所以存活判断同时接受原始键与解析后的 id。
        let resolved = self.resolve_session_id(tab_id).to_owned();
        let live = {
            let processes = omp_core::agent::shared_registry().processes();
            // apply_session_created 会把 cross_sessions 的键从 cross-N 迁到真实 id，
            // 但进程表始终以 cross-N 为键：成员判断与进程判断必须分开做，再靠别名桥接。
            let is_cross =
                self.cross_sessions.contains(tab_id) || self.cross_sessions.contains(&resolved);
            let has_process = processes.contains_key(tab_id)
                || processes.contains_key(&resolved)
                || self
                    .session_id_aliases
                    .iter()
                    .any(|(alias, real)| real == &resolved && processes.contains_key(alias));
            is_cross && has_process
        };
        if !live {
            my_gpui_kit::services::toast_warning(cx, "该跨项目会话已退出或不可用，无法打开");
            return;
        }
        let tab_id = resolved;
        if let Some(session) = self
            .sessions
            .iter()
            .find(|session| session.id == tab_id)
            .cloned()
        {
            self.open_session(&session, cx);
        } else {
            self.error = Some(format!("找不到跨项目会话 {tab_id}"));
            cx.notify();
        }
    }

    pub fn is_session_busy(&self, id: &str) -> bool {
        self.running.get(id).copied().unwrap_or(false)
            || self
                .transcripts
                .get(id)
                .is_some_and(|transcript| transcript.busy || transcript.awaiting_response)
            || self
                .sent_prompts
                .get(id)
                .is_some_and(|pending| !pending.is_empty())
    }

    /// 当前会话是否运行中（决定发送键显示停止按钮）。
    pub fn active_busy(&self) -> bool {
        self.active_id
            .as_deref()
            .is_some_and(|id| self.is_session_busy(id))
    }

    /// 任意会话在流式输出/等回包：应用层据此加快轮询，让增量帧及时落到界面。
    pub fn streaming_active(&self) -> bool {
        self.running.values().any(|busy| *busy)
            || self.transcripts.values().any(|transcript| {
                transcript.busy || transcript.awaiting_response || transcript.retrying
            })
            || self.sent_prompts.values().any(|pending| !pending.is_empty())
    }

    pub fn compose_prompt(&self, message: &str) -> String {
        let attachments: Vec<String> = self
            .attachments
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        self.compose_prompt_with(message, &attachments)
    }

    /// 按给定附件路径拼最终提示词（队列条目编辑后重新拼装用）。
    pub fn compose_prompt_with(&self, message: &str, attachments: &[String]) -> String {
        let mode = self.mode_label();
        let mut prompt = plan_prompt(&mode, self.smart_plan_enabled, self.engine_plan_supported(), message);
        if !attachments.is_empty() {
            prompt.push_str("\n\n附件：\n");
            for path in attachments {
                prompt.push_str(&format!("{path}\n"));
            }
        }
        prompt
    }

    pub(crate) fn collect_prompt_images(&self) -> Vec<crate::session_actor::PromptImage> {
        prompt_images_from(&self.images)
    }

    pub(crate) fn clear_input_state(&mut self) {
        self.images.clear();
        self.attachments.clear();
        self.original_prompt = None;
        self.lean = false;
        self.pending_clear = true;
    }

    /// 欢迎页已发出的输入不再保留：清掉内存与落盘草稿，避免下次进入同一项目的新建会话时回填。
    pub(crate) fn clear_project_welcome_draft(&mut self, cwd: &str) {
        self.drafts.remove(&format!("welcome:{cwd}"));
        if let Some(draft) = self.saved_drafts.projects.get_mut(cwd) {
            draft.text.clear();
            draft.attachments.clear();
        }
        self.persist_welcome_drafts();
    }

    pub(crate) fn enqueue_prompt(
        &mut self,
        id: &str,
        raw: String,
        message: String,
        images: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let queue_id = self.next_queue_id;
        self.next_queue_id += 1;
        let attachments = self
            .attachments
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        self.queues
            .entry(id.to_owned())
            .or_default()
            .push(QueuedPrompt {
                id: queue_id,
                raw,
                message,
                images,
                attachments,
                lean: self.lean,
            });
        self.queue_revision = self.queue_revision.wrapping_add(1);
        my_gpui_kit::services::toast_info(cx, "已加入待提交队列");
    }

    pub fn bump_queue_revision(&mut self) {
        self.queue_revision = self.queue_revision.wrapping_add(1);
    }

    /// 会话页「只看对话」：隐藏工具卡行，状态按会话记在 `SessionUiRegistry`。
    pub fn toggle_prose_only(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_id.clone() else {
            return;
        };
        self.session_ui.mutate(&id, |state| {
            state.prose_only = !state.prose_only;
        });
        cx.notify();
    }

    /// 悬浮工具「历史问题」：关着时广播打开事件（对话框重置缓存并重新拉取），开着时直接收起。
    pub fn toggle_question_history(&mut self, cx: &mut Context<Self>) {
        if self.history_open {
            self.history_open = false;
            cx.notify();
        } else {
            cx.emit(UiEvent::OpenQuestionHistory);
        }
    }

    /// 悬浮工具「侧问」：关着时广播打开事件，开着时直接收起。
    pub fn toggle_btw(&mut self, cx: &mut Context<Self>) {
        if self.btw_open {
            self.btw_open = false;
            cx.notify();
        } else {
            cx.emit(UiEvent::OpenBtw);
        }
    }

    /// 乐观切换并下发 set_auto_compaction；只有最新一次请求失败才回滚并提示（Tauri toggleEngineCompaction）。
    pub fn set_auto_compaction(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let previous = self.auto_compaction;
        self.auto_compaction = enabled;
        if let Some(task_id) = self.active_id.clone() {
            self.auto_compaction_request += 1;
            let request = self.auto_compaction_request;
            self.auto_compaction_pending = Some((request, previous));
            self.actor.send(Command::Rpc {
                task_id,
                command: "set_auto_compaction".into(),
                params: serde_json::json!({ "enabled": enabled }),
                tag: format!("auto-compaction:{request}"),
            });
        }
        cx.notify();
    }

    /// 清空上下文是否可用：本机、非精简模式、有活动会话、omp ≥ 19.4.1（Tauri clearContextSupported）。
    pub fn clear_context_supported(&self) -> bool {
        let lean = self.active_session().map_or(self.lean, |session| session.lean);
        self.active_id.is_some()
            && !lean
            && !self.is_remote_active()
            && crate::session_panels::clear_context_version_ok(&self.status.omp_version)
    }

    /// 清空上下文先交给父级确认框；回合进行中不允许。
    pub fn request_clear_context(&mut self, cx: &mut Context<Self>) {
        if !self.clear_context_supported() {
            return;
        }
        if self.active_id.as_deref().is_some_and(|id| self.is_session_busy(id)) {
            my_gpui_kit::services::toast_warning(cx, "当前会话正在运行，无法清空上下文");
            return;
        }
        self.clear_context_confirm = true;
        cx.notify();
    }

    pub fn cancel_clear_context(&mut self, cx: &mut Context<Self>) {
        self.clear_context_confirm = false;
        cx.notify();
    }

    pub fn confirm_clear_context(&mut self, cx: &mut Context<Self>) {
        self.clear_context_confirm = false;
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        self.clear_context_busy = true;
        self.actor.send(Command::Rpc {
            task_id,
            command: "clear_context".into(),
            params: serde_json::json!({}),
            tag: "clear-context".into(),
        });
        cx.notify();
    }

    /// 手动「让 AI 更新待办」：向当前会话发一条 steering 提示，请模型调用 todo 工具补更新。
    pub fn request_todo_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "steer".into(),
            params: serde_json::json!({
                "message": "请立即调用 todo 工具核对并更新待办进度：把已完成的任务标 done、正在做的标 start，让任务面板与实际进度一致。",
                "streamingBehavior": "steer"
            }),
            tag: "todo-refresh".into(),
        });
        cx.notify();
    }

    /// 切换 omp 模型预设：透传 `/modelpreset switch <name>`。
    pub fn apply_model_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.submit_text(&format!("/modelpreset switch {name}"), cx);
        self.schedule_context_refresh(cx);
    }

    /// 斜杠命令（/modelpreset）不改实时帧推送状态：稍后补一次 get_state 回填。
    pub(crate) fn schedule_context_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(700))
                .await;
            let _ = weak.update(cx, |wb, cx| {
                wb.refresh_context_sources(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 当前活动会话的模型预设（`get_state.modelPresets`）：(预设名, 当前生效预设)。
    pub fn active_model_presets(&self) -> (Vec<String>, Option<String>) {
        self.active_id
            .as_ref()
            .and_then(|id| self.transcripts.get(id))
            .and_then(|transcript| transcript.model_presets.as_ref())
            .map(|presets| (presets.names.clone(), presets.active.clone()))
            .unwrap_or_default()
    }

    /// 当前会话是否上报过 `get_state.modelPresets`（omp ≥ 19.9.0 才有预设管理）。
    pub fn model_presets_supported(&self) -> bool {
        self.active_id
            .as_ref()
            .and_then(|id| self.transcripts.get(id))
            .is_some_and(|transcript| transcript.model_presets.is_some())
    }

    /// 保存当前模型配置为预设：透传 `/modelpreset save <name>`。
    pub fn save_model_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.submit_text(&format!("/modelpreset save {name}"), cx);
        self.schedule_context_refresh(cx);
    }

    /// 删除模型预设：透传 `/modelpreset delete <name>`。
    pub fn delete_model_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        self.submit_text(&format!("/modelpreset delete {name}"), cx);
        self.schedule_context_refresh(cx);
    }

    /// 用 `omp --restore <会话文件>` 恢复当前会话上次中断的轮次与子代理。
    pub fn restore_active_session(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active_session().cloned() else {
            my_gpui_kit::services::toast_warning(cx, "当前没有可恢复的会话");
            return;
        };
        if self.running.get(&session.id).copied().unwrap_or(false)
            || self.is_session_busy(&session.id)
        {
            my_gpui_kit::services::toast_warning(cx, "会话正在运行中，无法恢复；请先停止本轮");
            return;
        }
        let target = if session.file.trim().is_empty() {
            session.id.clone()
        } else {
            session.file.clone()
        };
        if self.is_session_live(&session.id) {
            self.actor.send(Command::Shutdown {
                task_id: session.id.clone(),
            });
        }
        self.starting_sessions.insert(session.id.clone());
        let approval = approval_mode(self.mode_label()).map(str::to_owned);
        let open_model = self.session_selected_models.get(&session.id).cloned();
        self.actor.send(Command::Open {
            task_id: session.id.clone(),
            cwd: session.cwd.clone(),
            resume: target,
            restore: true,
            approval_mode: approval,
            run_id: None,
            lean: session.lean,
            model: open_model,
            resume_model: (!session.model.trim().is_empty()).then(|| session.model.clone()),
        });
        my_gpui_kit::services::toast_info(cx, "正在恢复上次中断的会话…");
        cx.notify();
    }

    /// 按用户消息文本匹配 `get_branch_messages` 的 entryId：先归一化文本，同文本按出现顺序对应。
    pub fn branch_entry_for_text(&self, task_id: &str, text: &str) -> Option<String> {
        let target = normalize_prompt_text(text);
        if target.is_empty() {
            return None;
        }
        let entries = self.branch_messages.get(task_id)?;
        let mut ordinal = 0usize;
        for (entry_id, candidate) in entries {
            if normalize_prompt_text(candidate) == target {
                if ordinal == 0 {
                    return Some(entry_id.clone());
                }
                ordinal -= 1;
            }
        }
        None
    }

    /// 拉取可分支的用户消息列表，作为用户消息 → tree entryId 的映射来源。
    pub fn request_branch_messages(&mut self, task_id: &str) {
        self.actor.send(Command::Rpc {
            task_id: task_id.to_string(),
            command: "get_branch_messages".into(),
            params: serde_json::json!({}),
            tag: "branch-messages".into(),
        });
    }

    /// 撤回一条用户消息：切活动叶子到该问题的父位置，原文回填输入框。
    pub fn recall_question(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        if self.is_session_busy(&task_id) {
            my_gpui_kit::services::toast_warning(cx, "等待当前回合结束后再撤回");
            return;
        }
        self.pending_branch_action = Some(PendingBranchAction::Recall {
            task_id: task_id.clone(),
            text: text.to_string(),
        });
        self.request_branch_messages(&task_id);
        cx.notify();
    }

    /// 同文件切分支：RPC `navigate_tree`，原路径留在会话树里可切回。
    pub fn navigate_tree_from_entry(&mut self, entry_id: &str, tag: &str, cx: &mut Context<Self>) {
        let entry_id = entry_id.trim();
        if entry_id.is_empty() {
            return;
        }
        let Some(task_id) = self.active_id.clone() else {
            my_gpui_kit::services::toast_warning(cx, "请先选择会话后再切换分支");
            return;
        };
        if tag == "app-ui-navigate" {
            self.navigate_fallback_entry = Some(entry_id.to_string());
        }
        self.actor.send(Command::Rpc {
            task_id,
            command: "navigate_tree".into(),
            params: serde_json::json!({ "entryId": entry_id }),
            tag: tag.to_string(),
        });
        cx.notify();
    }

    pub(crate) fn apply_branch_messages_result(
        &mut self,
        task_id: &str,
        result: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Ok(payload) = result else {
            match self.pending_branch_action.take() {
                Some(PendingBranchAction::SaveIdle { text, cwd }) => {
                    // 无活 omp 时拿不到可撤回列表：保留确认态，由用户决定是否仅保存。
                    self.idle_save_confirm = Some(IdleSaveConfirm {
                        text,
                        cwd,
                        entry_id: None,
                    });
                    my_gpui_kit::services::toast_warning(cx, "无法撤回，可仅保存为闲时任务");
                }
                _ => my_gpui_kit::services::toast_error(cx, "获取可撤回问题失败，请稍后重试"),
            }
            cx.notify();
            return;
        };
        let entries: Vec<(String, String)> = payload
            .get("messages")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let id = item.get("entryId")?.as_str()?;
                        let text = item.get("text")?.as_str()?;
                        Some((id.to_string(), text.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.branch_messages.insert(task_id.to_string(), entries);
        let Some(action) = self.pending_branch_action.take() else {
            return;
        };
        match action {
            PendingBranchAction::Recall { task_id: target, text } => {
                if let Some(entry_id) = self.branch_entry_for_text(&target, &text) {
                    self.navigate_tree_from_entry(&entry_id, "app-ui-recall", cx);
                } else {
                    my_gpui_kit::services::toast_warning(cx, "该问题暂不可撤回");
                }
            }
            PendingBranchAction::SaveIdle { text, cwd } => {
                if let Some(entry_id) = self.branch_entry_for_text(task_id, &text) {
                    self.actor.send(Command::Rpc {
                        task_id: task_id.to_string(),
                        command: "navigate_tree".into(),
                        params: serde_json::json!({ "entryId": entry_id }),
                        tag: "app-ui-idle-recall".into(),
                    });
                    self.idle_save_confirm = Some(IdleSaveConfirm {
                        text,
                        cwd,
                        entry_id: None,
                    });
                } else {
                    // 映射不到就不撤回，退化为纯保存。
                    self.insert_idle_result(&text, &cwd, cx, "已保存为闲时任务");
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn apply_navigate_tree_result(
        &mut self,
        task_id: &str,
        tag: &str,
        result: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        let cancelled = result
            .as_ref()
            .ok()
            .and_then(|value| value.get("cancelled").and_then(serde_json::Value::as_bool))
            .unwrap_or(false);
        let payload = match result {
            Ok(payload) if !cancelled => payload,
            Err(error) if tag == "app-ui-navigate" && is_unknown_command(&error) => {
                // 老 omp 没有 navigate_tree：回退 fork（新建会话文件）。
                if let Some(entry_id) = self.navigate_fallback_entry.take() {
                    self.fork_from_entry(&entry_id, cx);
                }
                cx.notify();
                return;
            }
            _ => {
                if tag == "app-ui-navigate" {
                    self.navigate_fallback_entry = None;
                }
                if tag == "app-ui-idle-recall" {
                    // 撤回失败：不建闲时任务，避免同一问题重复排队。
                    self.idle_save_confirm = None;
                    let reason = result.as_ref().err().cloned().unwrap_or_else(|| "已取消".into());
                    my_gpui_kit::services::toast_error(cx, format!("撤回问题失败：{reason}"));
                } else if tag == "app-ui-recall" {
                    let reason = result.as_ref().err().cloned().unwrap_or_else(|| "已取消".into());
                    my_gpui_kit::services::toast_error(cx, format!("撤回问题失败：{reason}"));
                }
                cx.notify();
                return;
            }
        };
        if tag == "app-ui-navigate" {
            self.navigate_fallback_entry = None;
        }

        self.branch_messages.remove(task_id);
        self.actor.send(Command::ReloadHistory {
            task_id: task_id.to_string(),
            full: false,
        });
        self.actor.send(Command::Rpc {
            task_id: task_id.to_string(),
            command: "get_state".into(),
            params: serde_json::json!({}),
            tag: "context-sources".into(),
        });
        self.refresh_session_stats(cx);

        if tag == "app-ui-idle-recall" {
            if let Some(confirm) = self.idle_save_confirm.take() {
                self.insert_idle_result(&confirm.text, &confirm.cwd, cx, "已撤回并添加闲时任务");
            }
        } else if let Some(editor_text) = payload.get("editorText").and_then(serde_json::Value::as_str) {
            if !editor_text.trim().is_empty() {
                self.set_draft(editor_text.to_string(), cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn insert_idle_result(&mut self, text: &str, cwd: &str, cx: &mut Context<Self>, ok_msg: &str) {
        match self.insert_idle_task(
            text,
            cwd,
            &self.idle_task_model(),
            &self.thinking.clone(),
            &self.mode_label().to_string(),
        ) {
            Ok(_) => {
                self.refresh_idle_badges();
                my_gpui_kit::services::toast_success(cx, ok_msg);
            }
            Err(error) => my_gpui_kit::services::toast_error(cx, format!("保存为闲时任务失败：{error}")),
        }
        cx.notify();
    }

    /// 从会话树条目开新分支：RPC `fork`（结果由 app-ui-fork 回包刷新状态）。
    pub fn fork_from_entry(&mut self, entry_id: &str, cx: &mut Context<Self>) {
        let entry_id = entry_id.trim();
        if entry_id.is_empty() {
            return;
        }
        let Some(task_id) = self.active_id.clone() else {
            my_gpui_kit::services::toast_warning(cx, "请先选择会话后再开分支");
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "fork".into(),
            params: serde_json::json!({ "entryId": entry_id }),
            tag: "app-ui-fork".into(),
        });
        cx.notify();
    }

    /// 拉取会话树（`get_tree`）：历史问题面板优先用它，失败回退本地文件解析。
    pub fn request_question_tree(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            self.question_tree = None;
            return;
        };
        self.question_tree = None;
        self.actor.send(Command::Rpc {
            task_id,
            command: "get_tree".into(),
            params: serde_json::json!({}),
            tag: "question-tree".into(),
        });
        cx.notify();
    }

    /// 让引擎导出当前会话 HTML（RPC `export_html`；不传 outputPath 时 omp 用默认文件名）。
    pub fn export_active_session_html(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            my_gpui_kit::services::toast(
                cx,
                "请先选择会话后再导出",
                my_gpui_kit::services::ToastOptions {
                    kind: Some(my_gpui_kit::services::FeedbackKind::Warning),
                    ..Default::default()
                },
            );
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "export_html".into(),
            params: serde_json::json!({}),
            tag: "export-html".into(),
        });
        cx.notify();
    }

    /// 从引擎原生队列移除一条（RPC `remove_queued_message`）。
    pub fn remove_native_queued(
        &mut self,
        kind: crate::queue_panel::NativeRowKind,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        let queue = match kind {
            crate::queue_panel::NativeRowKind::Steering => "steering",
            crate::queue_panel::NativeRowKind::FollowUp => "followUp",
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "remove_queued_message".into(),
            params: serde_json::json!({ "message": text, "queue": queue }),
            tag: "native-queue".into(),
        });
        cx.notify();
    }

    /// 把引擎原生队列里的一条提前（RPC `promote_queued_message`）。
    pub fn promote_native_queued(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(task_id) = self.active_id.clone() else {
            return;
        };
        self.actor.send(Command::Rpc {
            task_id,
            command: "promote_queued_message".into(),
            params: serde_json::json!({ "message": text }),
            tag: "native-queue".into(),
        });
        cx.notify();
    }

    /// 能力面板的斜杠入口：/compact、/handoff 直接执行，其余填入输入框。
    pub fn run_slash_command(&mut self, command: &str, cx: &mut Context<Self>) {
        match command {
            "/compact" => self.compact_context(cx),
            "/handoff" => self.handoff_context(cx),
            _ => self.copy_capability_command(command.to_string(), cx),
        }
    }

    pub fn close_stats(&mut self, cx: &mut Context<Self>) {
        self.stats_open = false;
        self.stats_project = None;
        cx.notify();
    }

    /// `Some` 是侧栏项目右键指定的项目（可看非当前项目）；`None` 跟随当前会话所在项目（顶栏入口）。
    pub fn open_stats_for(&mut self, project: Option<String>, cx: &mut Context<Self>) {
        self.stats_project = project;
        self.stats_open = true;
        cx.notify();
    }
}
