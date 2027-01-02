use super::*;
use super::fns::*;
use super::fns2::*;
use super::fns3::*;

impl Workbench {
    pub(crate) fn sync_ask_timeout(&mut self, request_id: &str, request: &serde_json::Value) {
        if recommended_ask_fields(request).is_some() {
            self.ask_timeouts
                .entry(request_id.to_string())
                .or_insert_with(|| {
                    AskTimeout::new(request, self.ask_timeout_minutes, self.ask_timeout_enabled)
                });
        }
    }

    pub fn active_approval(&self) -> Option<&crate::session_actor::PendingApproval> {
        self.approvals.iter().find(|approval| match &self.active_id {
            Some(task_id) => &approval.task_id == task_id,
            None => true,
        })
    }

    pub fn effective_persona_id(&self) -> String {
        let session = self.active_session();
        let project = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        project
            .as_ref()
            .and_then(|state| {
                self.active_id
                    .as_ref()
                    .and_then(|id| state.session_personas.get(id))
                    .cloned()
            })
            .filter(|id| !id.is_empty())
            .or_else(|| {
                session.and_then(|session| {
                    let project_path = self.project_home(&session.cwd);
                    project.as_ref().and_then(|state| {
                        let project_path = self.registered_project_path(state, &project_path);
                        state.projects.get(&project_path).and_then(|meta| {
                            meta.expert_agent_names
                                .as_ref()
                                .and_then(|names| names.first())
                                .cloned()
                        })
                    })
                })
            })
            .unwrap_or_else(|| self.draft_persona.clone())
    }

    pub fn model_capabilities(&self, selector: &str) -> Vec<String> {
        self.catalog_models
            .iter()
            .find(|model| model.selector == selector)
            .map(|model| {
                let mut labels = Vec::new();
                if model.reasoning {
                    labels.push("推理".to_owned());
                }
                for (modality, label) in [
                    ("image", "图像"),
                    ("video", "视频"),
                    ("audio", "音频"),
                    ("file", "文件"),
                ] {
                    if model.input.iter().any(|kind| kind == modality) {
                        labels.push(label.to_owned());
                    }
                }
                if model.context_window > 0 {
                    labels.push(format!("上下文 {}K", model.context_window / 1000));
                }
                if model.max_tokens > 0 {
                    labels.push(format!("输出 {}K", model.max_tokens / 1000));
                }
                labels
            })
            .unwrap_or_default()
    }

    /// 按会话 id 打开会话；不在当前目录列表里时用磁盘索引补一条且不阻塞界面。
    pub fn open_session_by_id(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(session) = self
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .cloned()
        {
            self.open_session(&session, cx);
            return;
        }
        if self.is_looking_up_session(session_id) {
            // 同一个 id 的后台查找仍在飞行中：等 tick 回填后再打开。
            return;
        }
        let dirs = self.dirs.clone();
        let wanted = session_id.to_owned();
        let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_ready = ready.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let found = omp_core::catalog::list_sessions(&dirs, 500, false)
                .ok()
                .and_then(|sessions| sessions.into_iter().find(|session| session.id == wanted));
            let _ = sender.send((wanted, found));
            worker_ready.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        self.pending_session_lookup = Some(PendingSessionLookup {
            requested: session_id.to_owned(),
            base_active: self.active_id.clone(),
            ready,
            receiver,
        });
    }

    /// 是否正在后台查找某个会话 id（用于调用方区分「找不到」与「还在查」）。
    pub fn is_looking_up_session(&self, session_id: &str) -> bool {
        self.pending_session_lookup.as_ref().is_some_and(|pending| {
            pending.requested == session_id
                && !pending.ready.load(std::sync::atomic::Ordering::SeqCst)
        })
    }

    /// 启动选择器确认：依次打开选中会话，异常项各补发一条「继续」，最后激活第一条打开的会话。
    pub fn open_picked_sessions(&mut self, picks: &[(String, bool)], cx: &mut Context<Self>) {
        let mut first_opened: Option<String> = None;
        for (id, abnormal) in picks {
            self.open_session_by_id(id, cx);
            if self.active_id.as_deref() != Some(id.as_str()) {
                // 后台查盘还没回来：不算失败，等回填后打开。
                if self.is_looking_up_session(id) {
                    continue;
                }
                my_gpui_kit::services::toast_warning(cx, format!("打开会话失败：{id}"));
                continue;
            }
            first_opened.get_or_insert_with(|| id.clone());
            if *abnormal {
                self.submit_text("继续", cx);
            }
        }
        if let Some(first) = first_opened {
            if self.active_id.as_deref() != Some(first.as_str()) {
                self.open_session_by_id(&first, cx);
            }
        }
    }

    /// 跨会话定位历史提问：先切到目标会话，等它的转录恢复就绪后按 ±1000ms 定位并派发
    /// [`UiEvent::JumpToMessage`]；找不到会话或消息流里未命中时 toast 提示。
    pub fn request_prompt_jump(
        &mut self,
        session_id: String,
        timestamp: i64,
        cx: &mut Context<Self>,
    ) {
        self.pending_prompt_jump = Some(PendingPromptJump {
            session_id: session_id.clone(),
            timestamp,
        });
        if self.active_id.as_deref() != Some(session_id.as_str()) {
            self.open_session_by_id(&session_id, cx);
        }
        if self.active_id.as_deref() != Some(session_id.as_str()) {
            // 目标会话还在后台查盘：保留定位请求，打开后的转录更新会继续解析。
            if self.is_looking_up_session(&session_id) {
                return;
            }
            self.pending_prompt_jump = None;
            my_gpui_kit::services::toast_warning(cx, "未能在当前消息流里定位该提问");
            return;
        }
        self.try_resolve_prompt_jump(cx);
    }

    /// 目标会话转录就绪后解析待处理的定位请求；未就绪时保留，等下一帧 `Update::Transcript`。
    pub(crate) fn try_resolve_prompt_jump(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_prompt_jump.clone() else {
            return;
        };
        if self.starting_sessions.contains(&pending.session_id) {
            return;
        }
        let Some(transcript) = self.transcripts.get(&pending.session_id) else {
            return;
        };
        let hit = match_prompt_jump(transcript, pending.timestamp);
        self.pending_prompt_jump = None;
        match hit {
            Some(message_id) => cx.emit(UiEvent::JumpToMessage(message_id)),
            None => my_gpui_kit::services::toast_warning(cx, "未能在当前消息流里定位该提问"),
        }
    }

    /// 指定会话最近一轮是否以失败收尾（通知分级用）。
    pub fn turn_failed(&self, task_id: &str) -> bool {
        self.transcripts
            .get(task_id)
            .and_then(|transcript| transcript.last_stop_reason.as_deref())
            .is_some_and(omp_core::session_transcript::is_failure_stop_reason)
    }

    pub fn active_session(&self) -> Option<&SessionMeta> {
        self.active_id
            .as_ref()
            .and_then(|id| self.sessions.iter().find(|session| &session.id == id))
    }

    pub fn selection_info(&self, cx: &Context<Self>) -> Option<usize> {
        let input = self.composer.as_ref()?;
        let state = input.read(cx);
        let range = state.selected_range();
        Some(range.end.saturating_sub(range.start))
    }

    pub fn welcome_chip(
        &self,
        id: String,
        label: String,
        success: bool,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        div()
            .id(id)
            .test_support()
            .max_w(px(300.0))
            .px_2()
            .h(px(26.0))
            .flex_shrink_0()
            .items_center()
            .rounded(px(8.0))
            .bg(p.bg_elevated)
            .text_xs()
            .text_color(if success {
                p.success_text
            } else {
                p.text_secondary
            })
            .child(div().min_w_0().truncate().child(label))
            .into_any_element()
    }

    pub fn select_project(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.reset_queue_merge();
        let cwd = self.project_home(&cwd);
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        self.persist_workspace(&cwd);
        self.active_id = None;
        self.stats_project = None;
        self.sync_side_ui();
        self.active_cwd = Some(cwd);
        self.restore_project_draft();
        self.error = None;
        self.refresh_quick_prompts();
        self.refresh_git();
        self.lean = false;
        self.draft_persona.clear();
        self.effective_persona.clear();
        self.invalidate_prewarm();
        self.maybe_prewarm_new_session(cx);
        cx.notify();
    }

    /// 统一关闭命令面板：Esc、Ctrl+K、外点关闭和 App 级快捷键都走这里，
    /// 关闭后把焦点交还 composer，避免面板关掉后窗口没有键盘落点。
    pub fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        if let Some(composer) = self.composer.clone() {
            let focus = composer.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub fn show_welcome(&mut self, cwd: Option<String>, cx: &mut Context<Self>) {
        self.reset_queue_merge();
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        let cwd = cwd
            .or_else(|| self.active_cwd.clone())
            .map(|path| self.project_home(&path));
        if let Some(cwd) = &cwd {
            self.persist_workspace(cwd);
        }
        self.active_id = None;
        self.stats_project = None;
        self.sync_side_ui();
        self.active_cwd = cwd;
        self.restore_project_draft();
        self.error = None;
        self.refresh_git();
        self.lean = false;
        self.refresh_quick_prompts();
        self.maybe_prewarm_new_session(cx);
        cx.notify();
    }

    pub(crate) fn persist_workspace(&mut self, cwd: &str) {
        let cwd = self.project_home(cwd);
        // 同工作区重复切换不重写 settings.json。
        if self.last_persisted_workspace.as_deref() == Some(cwd.as_str()) {
            return;
        }
        let dirs = self.dirs.clone();
        let stored = cwd.clone();
        if let Err(error) = omp_core::app_state::update_data(&dirs, "settings", move |data| {
            let object = data
                .as_object_mut()
                .ok_or("settings.json 的 data 必须是对象")?;
            object.insert(
                "activeWorkspace".into(),
                serde_json::Value::String(cwd.clone()),
            );
            let recent = object
                .entry("recentWorkspaces")
                .or_insert_with(|| serde_json::json!([]));
            let recent = recent.as_array_mut().ok_or("recentWorkspaces 必须是数组")?;
            recent.retain(|value| value.as_str() != Some(cwd.as_str()));
            recent.insert(0, serde_json::Value::String(cwd));
            recent.truncate(8);
            Ok(())
        }) {
            log::warn!("保存当前项目失败：{error}");
        } else {
            self.last_persisted_workspace = Some(stored);
        }
    }

    pub(crate) fn save_welcome_draft(&mut self, cx: &Context<Self>) {
        if self.active_id.is_none() {
            if let (Some(cwd), Some(input)) = (&self.active_cwd, &self.composer) {
                self.drafts
                    .insert(format!("welcome:{cwd}"), input.read(cx).value().to_string());
                self.record_welcome_draft();
            }
        }
    }

    pub(crate) fn record_welcome_draft(&mut self) {
        let Some(cwd) = self.active_cwd.clone() else {
            return;
        };
        let text = self
            .drafts
            .get(&format!("welcome:{cwd}"))
            .cloned()
            .unwrap_or_default();
        self.saved_drafts.projects.insert(
            cwd,
            crate::welcome_state::WelcomeDraft {
                text,
                attachments: self.attachments.clone(),
                objective: self.draft_goal.clone(),
                token_budget: self.goal_token_budget,
            },
        );
    }

    pub fn project_display_name(&self, path: &str) -> String {
        let path = self.project_home(path);
        let state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        project_display_name(state.as_ref(), &path)
    }

    pub fn project_options(&self) -> Vec<(String, String)> {
        let state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        let align = |path: String| match &state {
            Some(state) => self.registered_project_path(state, &path),
            None => path,
        };
        let mut paths = self
            .sessions
            .iter()
            .map(|session| align(self.project_home(&session.cwd)))
            .collect::<Vec<_>>();
        if let Some(state) = &state {
            paths.extend(
                state
                    .projects
                    .iter()
                    .filter(|(_, meta)| meta.archived_at.is_none() && meta.remote.is_none())
                    .map(|(path, _)| path.clone()),
            );
        }
        paths.retain(|path| !self.worktree_owners.is_worktree_workspace(path));
        paths.sort();
        paths.dedup();
        paths
            .into_iter()
            .map(|path| {
                let label = state
                    .as_ref()
                    .and_then(|state| state.projects.get(&path))
                    .and_then(|meta| meta.name.clone())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| path_label(&path).to_string());
                (path, label)
            })
            .collect()
    }

    pub(crate) fn refresh_quick_prompts(&mut self) {
        let state = omp_core::prompt_data::load_prompts(&self.dirs.data_dir().join("ompdesktop"))
            .unwrap_or_default();
        let project_state = omp_core::sidebar_state::ProjectsState::load(&self.dirs).ok();
        let cwd = self.active_cwd.as_deref().map(|path| {
            let home = self.project_home(path);
            project_state
                .as_ref()
                .map(|state| self.registered_project_path(state, &home))
                .unwrap_or(home)
        });
        let scope = cwd
            .as_deref()
            .map(|path| {
                project_state
                    .as_ref()
                    .and_then(|state| state.projects.get(path).map(|meta| meta.r#type.clone()))
                    .unwrap_or_else(|| "dev".into())
            })
            .unwrap_or_else(|| "global".into());
        self.quick_prompts =
            crate::settings::prompts_view::welcome_prompts(&state, &scope, cwd.as_deref());
        self.prompts_stamp = Some(self.quick_prompts_stamp());
    }

    /// 提示词文件与项目状态文件的修改时间；设置页/侧栏/控制接口改动提示词后由 tick 感知。
    pub(crate) fn quick_prompts_stamp(
        &self,
    ) -> (
        Option<std::time::SystemTime>,
        Option<std::time::SystemTime>,
    ) {
        let prompts = std::fs::metadata(
            self.dirs
                .data_dir()
                .join("ompdesktop")
                .join(format!("{}.json", omp_core::prompt_data::PROMPTS_KEY)),
        )
        .and_then(|meta| meta.modified())
        .ok();
        let projects = omp_core::sidebar_state::ProjectsState::projects_path(&self.dirs)
            .ok()
            .and_then(|path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok());
        (prompts, projects)
    }

    pub(crate) fn pending_bindings_present(&self) -> bool {
        let root = self.dirs.data_dir().join("ompdesktop");
        let personas = omp_core::prompt_data::load_personas(&root).unwrap_or_default();
        if personas
            .get("personaBySession")
            .and_then(|sessions| sessions.get(omp_core::prompt_data::PENDING_SESSION_ID))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| !id.trim().is_empty())
        {
            return true;
        }
        let memories = omp_core::prompt_data::load_memories(&root).unwrap_or_default();
        memories
            .get("bySession")
            .and_then(|sessions| sessions.get(omp_core::prompt_data::PENDING_SESSION_ID))
            .is_some_and(|pending| {
                ["memories", "guardrails"].iter().any(|field| {
                    pending
                        .get(*field)
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|list| !list.is_empty())
                })
            })
    }

    /// 丢弃预热会话：记下要忽略的临时 id 与真实 id，清掉已写入的运行态残留。
    pub(crate) fn discard_prewarm(&mut self, shutdown: bool) {
        let Some(prewarm) = self.prewarm.take() else {
            return;
        };
        if self.discarded_prewarms.len() >= 64 {
            self.discarded_prewarms.clear();
        }
        self.discarded_prewarms.insert(prewarm.id.clone());
        self.alive.remove(&prewarm.id);
        self.running.remove(&prewarm.id);
        self.starting_sessions.remove(&prewarm.id);
        self.transcripts.remove(&prewarm.id);
        if let Some(session) = &prewarm.session {
            self.discarded_prewarms.insert(session.id.clone());
            self.alive.remove(&session.id);
            self.running.remove(&session.id);
            self.starting_sessions.remove(&session.id);
            self.transcripts.remove(&session.id);
            self.failures.remove(&session.id);
            self.notified_errors.remove(&session.id);
            self.model_options.remove(&session.id);
        }
        if shutdown {
            self.actor.send(Command::Shutdown {
                task_id: prewarm.id,
            });
        }
    }

    /// 预热会话尚未被用户采用：不暴露到运行中列表与磁盘合并结果。
    /// 临时 id 也要认：否则存活上限驱逐时会把预热进程当普通空闲会话关掉。
    pub(crate) fn is_hidden_prewarm_session(&self, id: &str) -> bool {
        self.discarded_prewarms.contains(id) || self.matches_prewarm(id)
    }

    /// id 是否命中当前预热会话（临时任务 id 或已上报的真实会话 id）。
    pub(crate) fn matches_prewarm(&self, id: &str) -> bool {
        self.prewarm.as_ref().is_some_and(|prewarm| {
            prewarm.id == id
                || prewarm
                    .session
                    .as_ref()
                    .is_some_and(|session| session.id == id)
        })
    }

    /// 关掉欢迎页后台预热进程（离开欢迎页、切换项目/人格或参数不再匹配时调用）。
    pub fn invalidate_prewarm(&mut self) {
        self.discard_prewarm(true);
    }

    /// 欢迎页当前所选的模型选择器；占位符「默认模型」与空串表示交给引擎默认。
    pub(crate) fn welcome_model_choice(&self) -> String {
        let model = self.selected_model.trim();
        if model.is_empty() || model == "默认模型" {
            String::new()
        } else {
            model.to_owned()
        }
    }

    /// 欢迎页空闲时后台启动一个新会话进程，用户发送时直接复用，缩短等待。
    pub fn maybe_prewarm_new_session(&mut self, cx: &mut Context<Self>) {
        if self.active_id.is_some() {
            return;
        }
        let Some(cwd) = self
            .active_cwd
            .clone()
            .map(|path| self.project_home(&path))
        else {
            return;
        };
        if cwd.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX) {
            return;
        }
        if self.selected_branch_mode != crate::project_ops::WorktreeMode::Current {
            return;
        }
        if self.status.install_state != crate::app::InstallState::Ready {
            return;
        }
        if !self
            .status
            .omp_executable
            .as_deref()
            .is_some_and(|exe| std::path::Path::new(exe).is_file())
        {
            return;
        }
        // 目标、已选人格与 @pending 绑定都会在启动时固化进进程参数/提示词：
        // 等用户真正发送时再启动，避免提前消费绑定或注入过期内容。
        if self.draft_goal.is_some()
            || !self.draft_persona.trim().is_empty()
            || self.pending_bindings_present()
        {
            return;
        }
        let mode_label = self.mode_label().to_string();
        let approval = approval_mode(&mode_label).map(str::to_owned);
        let lean = self.lean;
        let model = self.welcome_model_choice();
        let key = format!(
            "{cwd}|{lean}|{}|{model}",
            approval.as_deref().unwrap_or_default()
        );
        if let Some(current) = &self.prewarm {
            if current.key() == key {
                return;
            }
        }
        if self.prewarm_failed_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.invalidate_prewarm();
        let temp_id = format!("gpui-new-{}", next_id());
        self.actor.send(Command::Open {
            task_id: temp_id.clone(),
            cwd: cwd.clone(),
            resume: String::new(),
            restore: false,
            approval_mode: approval.clone(),
            run_id: None,
            lean,
            model: (!model.is_empty()).then_some(model.clone()),
            resume_model: None,
        });
        self.prewarm = Some(PrewarmSession {
            id: temp_id,
            cwd,
            lean,
            approval_mode: approval,
            model,
            session: None,
        });
        cx.notify();
    }

    pub fn take_control_rpc_results(&mut self) -> Vec<(String, Result<serde_json::Value, String>)> {
        std::mem::take(&mut self.control_rpc_results)
    }

    pub fn open_session(&mut self, session: &SessionMeta, cx: &mut Context<Self>) {
        if self.active_id.as_deref() != Some(session.id.as_str()) {
            self.reset_queue_merge();
        }
        self.invalidate_prewarm();
        self.persist_workspace(&session.cwd);
        self.mark_current_plan_viewed(&session.id);
        self.active_id = Some(session.id.clone());
        let session_error = self
            .transcripts
            .get(&session.id)
            .and_then(|transcript| transcript.last_error.clone());
        self.notify_session_error(&session.id, session_error.as_deref(), cx);
        self.acknowledge_session(&session.id);
        self.stats_project = None;
        self.sync_side_ui();
        self.session_modes
            .entry(session.id.clone())
            .or_insert_with(|| self.default_mode.clone());
        self.mode = default_mode_label(self.mode_for(&session.id)).into();
        let stored_model = self
            .session_selected_models
            .get(&session.id)
            .cloned()
            .or_else(|| self.transcripts.get(&session.id).and_then(|entry| entry.model.clone()))
            .unwrap_or_else(|| {
                if self.default_model.is_empty() {
                    "默认模型".into()
                } else {
                    self.default_model.clone()
                }
            });
        let stored_thinking = self
            .session_thinking_choices
            .get(&session.id)
            .cloned()
            .or_else(|| {
                self.transcripts
                    .get(&session.id)
                    .and_then(|entry| entry.thinking_level.clone())
            })
            .unwrap_or_else(|| self.default_thinking.clone());
        self.thinking = self.normalize_thinking_for(&stored_model, &stored_thinking);
        self.selected_model = stored_model;
        self.rebuild_models();
        // 从欢迎页切换过来时先记下欢迎页草稿（active_id 尚未赋值，仅此一次有效）。
        self.save_welcome_draft(cx);
        self.active_cwd = Some(session.cwd.clone());
        self.refresh_git_async(cx);
        self.pending_draft = Some(self.drafts.get(&session.id).cloned().unwrap_or_default());
        self.error = None;
        self.persist_welcome_drafts();
        // 需要 resume（非 live）或新会话时记入启动中，避免后续 submit_message 再发一次 resume；
        // 已 live 的会话只是切标签，不标启动中。
        if !self.is_session_live(&session.id) || !self.transcripts.contains_key(&session.id) {
            self.starting_sessions.insert(session.id.clone());
        }
        let approval = approval_mode(self.mode_label()).map(str::to_owned);
        let open_model = self.session_selected_models.get(&session.id).cloned();
        self.actor.send(Command::Open {
            task_id: session.id.clone(),
            cwd: session.cwd.clone(),
            resume: session.id.clone(),
            restore: false,
            approval_mode: approval,
            run_id: None,
            lean: session.lean,
            model: open_model,
            resume_model: (!session.model.trim().is_empty()).then(|| session.model.clone()),
        });
        cx.notify();
    }

    pub fn refresh_idle_badges(&mut self) -> bool {
        let badges = crate::management::load_schedules(&self.dirs)
            .map(|state| crate::management::idle_badge_counts(&state))
            .unwrap_or((0, 0));
        if badges != self.idle_badges {
            self.idle_badges = badges;
            true
        } else {
            false
        }
    }

    /// 当前运行中的任务数：所有忙碌会话（含普通会话、定时任务与闲时任务）。
    pub fn running_count(&self) -> usize {
        self.running
            .keys()
            .filter(|id| self.is_session_busy(id))
            .count()
    }

    pub fn open_management_command(
        &mut self,
        command: crate::management::ManagementCommand,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        self.open_management_command_with_focus(command, true, cx)
    }

    /// `focus=false`：后台发起（闲时任务自动发起），不切换当前活动会话与模式。
    pub fn open_management_command_with_focus(
        &mut self,
        command: crate::management::ManagementCommand,
        focus: bool,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let (name, cwd, prompt, model, thinking, mode, attachments, run_id) = match command {
            crate::management::ManagementCommand::StartSession {
                name,
                cwd,
                prompt,
                model,
                thinking,
                mode,
                attachments,
                run_id,
            } => (name, cwd, prompt, model, thinking, mode, attachments, run_id),
            crate::management::ManagementCommand::Skipped { reason, .. } => {
                return Err(reason);
            }
            crate::management::ManagementCommand::Failed { error, .. } => return Err(error),
        };
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let task_id = format!(
            "gpui-new-{}-{}",
            now_ms(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let message = if attachments.is_empty() {
            prompt
        } else {
            format!("{prompt}\n\n附件：\n{}", attachments.join("\n"))
        };
        self.actor.send(Command::Open {
            task_id: task_id.clone(),
            cwd: cwd.clone(),
            resume: String::new(),
            restore: false,
            approval_mode: Some(
                approval_mode(&mode).unwrap_or("always-ask").into(),
            ),
            run_id: (!run_id.is_empty()).then_some(run_id),
            lean: false,
            model: (!model.is_empty()).then_some(model.clone()),
            resume_model: None,
        });
        if mode_code(&mode) == "plan" {
            self.sync_engine_plan_mode(&task_id, true);
        }
        self.actor.send(Command::Prompt {
            task_id: task_id.clone(),
            message: plan_prompt(&mode, self.smart_plan_enabled, self.engine_plan_supported(), &message),
            model: (!model.is_empty()).then_some(model),
            thinking: (!thinking.is_empty()).then_some(thinking),
            images: Vec::new(),
            steer: false,
        });
        self.session_modes.insert(task_id.clone(), mode_code(&mode).into());
        if focus {
            self.active_id = Some(task_id.clone());
            self.active_cwd = Some(cwd);
            self.mode = default_mode_label(mode_code(&mode)).into();
            self.sync_side_ui();
        }
        self.running.insert(task_id.clone(), true);
        self.transcripts.insert(task_id.clone(), Default::default());
        self.mark_session_starting(&task_id);
        if self.run_state.start_run(&task_id, now_unix_ms()) {
            self.persist_run_state();
        }
        self.rename(task_id, name, cx);
        cx.notify();
        Ok(false)
    }

    pub fn new_session(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.save_welcome_draft(cx);
        self.persist_welcome_drafts();
        self.persist_workspace(&cwd);
        if self.prewarm.is_some() {
            self.invalidate_prewarm();
        }
        let id = self
            .pending_launch_id
            .take()
            .unwrap_or_else(|| format!("gpui-new-{}", next_id()));
        // "默认模型" 是占位符不是显式选择：不能写进会话选择表，否则首个模型快照
        // 会因已有选择而跳过同步。
        if self.selected_model != "默认模型" {
            self.session_selected_models
                .insert(id.clone(), self.selected_model.clone());
        }
        self.session_thinking_choices
            .insert(id.clone(), self.thinking.clone());
        self.session_thinking_touched.remove(&id);
        self.active_id = Some(id.clone());
        self.rebuild_models();
        self.stats_project = None;
        self.sync_side_ui();
        self.session_modes
            .insert(id.clone(), self.default_mode.clone());
        self.mode = default_mode_label(&self.default_mode).into();
        self.active_cwd = Some(cwd.clone());
        self.pending_draft = Some(
            self.drafts
                .get(&format!("welcome:{cwd}"))
                .cloned()
                .unwrap_or_default(),
        );
        self.transcripts.entry(id.clone()).or_default();
        self.running.entry(id.clone()).or_insert(false);
        self.starting_sessions.insert(id.clone());
        let approval = approval_mode(self.mode_label()).map(str::to_owned);
        let open_model = self.session_selected_models.get(&id).cloned();
        self.actor.send(Command::Open {
            task_id: id,
            cwd,
            resume: String::new(),
            restore: false,
            approval_mode: approval,
            run_id: None,
            lean: self.launch_lean,
            model: open_model,
            resume_model: None,
        });
        self.launch_lean = false;
        self.lean = false;
        self.refresh_git();
        cx.notify();
    }

    pub(crate) fn mark_session_starting(&mut self, task_id: &str) {
        self.starting_sessions.insert(task_id.to_owned());
    }

    pub(crate) fn is_session_starting(&self, task_id: &str) -> bool {
        self.starting_sessions.contains(task_id)
    }

    pub fn can_send_enter(&self, window: &Window, cx: &Context<Self>) -> bool {
        if !self.approvals.is_empty() {
            return false;
        }
        let Some(input) = &self.composer else {
            return false;
        };
        let state = input.read(cx);
        state.focus_handle(cx).is_focused(window) && !state.is_composing()
    }

    pub fn send(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.composer else {
            return;
        };
        let message = input.read(cx).value().trim().to_string();
        if message.is_empty() {
            return;
        }
        self.submit_message(message, true, cx);
    }

    pub(crate) fn restore_failed_draft(
        &mut self,
        _message: String,
        _from_composer: bool,
        cx: &mut Context<Self>,
    ) {
        // 外部文本从未写入输入框，失败时不能覆盖用户正在编辑的草稿；错误由 self.error 展示。
        cx.notify();
    }

    /// 发送提示前拍一份工作区检查点（同步执行，非 Git 工作区静默跳过）。
    /// 必须早于 `Command::Prompt`：后台线程会和 agent 写文件并发，基线拍到改后/半写状态。
    pub(crate) fn snapshot_turn_checkpoint(&self, workspace: &str) {
        let store = omp_core::checkpoint_store::CheckpointStore::new(&self.dirs);
        let path = std::path::PathBuf::from(workspace);
        match store.snapshot(&path, now_unix_ms()) {
            Ok(meta) => log::info!(
                "检查点已创建 workspace={workspace} id={} dirty={}",
                meta.id,
                meta.dirty.len()
            ),
            Err(error) => log::debug!("检查点未创建 workspace={workspace} error={error}"),
        }
    }

    pub(crate) fn submit_message(&mut self, message: String, from_composer: bool, cx: &mut Context<Self>) {
        // 欢迎页（未建会话）发出的输入成功后不再回填到该项目的草稿。
        let welcome_cwd = self
            .active_id
            .is_none()
            .then(|| self.active_cwd.clone())
            .flatten();
        let Some(cwd) = self.active_cwd.clone() else {
            self.error = Some("当前没有可用项目目录，请先从项目栏选择项目".into());
            self.restore_failed_draft(message, from_composer, cx);
            return;
        };
        let lean = self.lean;
        if self.active_id.is_none() {
            let isolate = self.selected_branch_mode != crate::project_ops::WorktreeMode::Current;
            let launch_cwd = if isolate {
                let mode = self.selected_branch_mode;
                let branch = self.selected_branch.clone().unwrap_or_default();
                match crate::project_ops::create_worktree(&cwd, &branch, mode) {
                    Ok(created) => {
                        self.remember_worktree_owner(&created.workspace, &created.source_cwd);
                        my_gpui_kit::services::toast_info(cx, format!(
                            "已创建 worktree（分支 {}），会话在独立工作树中进行",
                            created.branch
                        ));
                        created.workspace
                    }
                    Err(error) => {
                        self.error = Some(format!("所选分支的工作树创建失败，会话未启动：{error}"));
                        self.restore_failed_draft(message, from_composer, cx);
                        return;
                    }
                }
            } else {
                cwd.clone()
            };
            let approval = approval_mode(&self.mode_label().to_string()).map(str::to_owned);
            let compatible = self.prewarm.as_ref().is_some_and(|prewarm| {
                prewarm.cwd == launch_cwd
                    && prewarm.lean == lean
                    && prewarm.approval_mode == approval
                    && prewarm.model == self.welcome_model_choice()
                    && self.draft_goal.is_none()
                    && self.draft_persona.trim().is_empty()
                    && !self.pending_bindings_present()
            });
            let warm = compatible
                .then(|| self.prewarm.take())
                .flatten()
                .map(|prewarm| (prewarm.id, prewarm.session));
            if let Some((warm_id, warm_session)) = warm {
                self.launch_lean = lean;
                self.pending_launch_id = Some(warm_id.clone());
                self.new_session(launch_cwd, cx);
                self.pending_draft = None;
                if let Some(session) = warm_session {
                    self.apply_session_created(&warm_id, &session, cx);
                }
            } else {
                self.invalidate_prewarm();
                let temp_id = format!("gpui-new-{}", next_id());
                if let Err(error) = crate::session_prompt::prepare_persona(
                    &self.dirs,
                    &temp_id,
                    &launch_cwd,
                    &self.draft_persona,
                ) {
                    self.error = Some(error);
                    self.restore_failed_draft(message, from_composer, cx);
                    return;
                }
                if let Some(goal) = &self.draft_goal {
                    if let Err(error) = crate::session_prompt::prepare_goal(
                        &self.dirs,
                        &temp_id,
                        goal,
                        self.goal_token_budget,
                    ) {
                        self.error = Some(error);
                        self.restore_failed_draft(message, from_composer, cx);
                        return;
                    }
                }
                self.launch_lean = lean;
                self.pending_launch_id = Some(temp_id);
                self.new_session(launch_cwd, cx);
                self.pending_draft = None;
            }
        }
        let Some(id) = self.active_id.clone() else {
            self.error = Some("新会话创建失败".into());
            return;
        };
        if !self
            .active_id
            .as_ref()
            .is_some_and(|id| id.starts_with("gpui-new-"))
            && self.active_session().is_none()
        {
            self.error = Some("当前会话不在目录中，请重新打开会话。".into());
            self.restore_failed_draft(message, from_composer, cx);
            return;
        }
        // 空闲释放后进程已结束：发送前先 resume 重开，Prompt 随后按顺序处理。
        if !id.starts_with("gpui-new-") && !self.is_session_live(&id) {
            if let Some(session) = self.active_session() {
                let cwd = session.cwd.clone();
                let resume = session.id.clone();
                let lean = session.lean;
                let resume_model = (!session.model.trim().is_empty()).then(|| session.model.clone());
                let approval = approval_mode(self.mode_label()).map(str::to_owned);
                self.starting_sessions.insert(id.clone());
                self.actor.send(Command::Open {
                    task_id: id.clone(),
                    cwd,
                    resume,
                    restore: false,
                    approval_mode: approval,
                    run_id: None,
                    lean,
                    model: self.session_selected_models.get(&id).cloned(),
                    resume_model,
                });
            }
        }
        // 直接键入「按计划执行」类确认文案时，静默恢复自动进入规划前的模式（对齐 Tauri approvePlanByTyping）。
        let pending_plan = self.transcripts.get(&id).is_some_and(|transcript| {
            let live = transcript.busy || transcript.awaiting_response || transcript.retrying;
            omp_core::plan_detect::pending_plan(&transcript.messages, live).is_some()
        });
        if crate::welcome_state::should_approve_plan_by_typing(
            pending_plan,
            self.is_session_busy(&id),
            false,
            self.is_remote_active(),
            &message,
        ) {
            self.leave_plan_mode(&id, true);
        }
        let history_key = self.history_key();
        self.prompt_history.push(&history_key, &message);
        let mode = self.mode_label().to_string();
        if let Some(overlay) = approval_mode(&mode) {
            self.actor.send(Command::SetMode {
                task_id: id.clone(),
                mode: overlay.into(),
            });
        }
        let prompt_message = self.compose_prompt(&message);
        if self.is_session_busy(&id) {
            // 入队时不拍：真正发送在 dispatch_prompt，那时才是对本轮的正确基线。
            let images = self.images.clone();
            self.enqueue_prompt(&id, message, prompt_message, images, cx);
            if from_composer {
                self.drafts.insert(id.clone(), String::new());
                self.clear_input_state();
            }
            cx.notify();
            return;
        }
        if from_composer {
            // 已发出的内容不能留在草稿里，否则切走再切回会被回填进输入框。
            self.drafts.insert(id.clone(), String::new());
        }
        // 新会话选了「规划」档：首条消息前先下发 `/plan on`（未就绪时会排在提示词之前）。
        let fresh_plan = id.starts_with("gpui-new-")
            && !self
                .transcripts
                .get(&id)
                .is_some_and(|transcript| transcript.plan_mode_enabled);
        if fresh_plan && self.mode_label() == "规划" {
            self.sync_engine_plan_mode(&id, true);
        }
        if let Some(cwd) = self.active_cwd.clone() {
            self.snapshot_turn_checkpoint(&cwd);
        }
        let images = self.collect_prompt_images();
        let image_count = self.images.len();
        self.actor.send(Command::Prompt {
            task_id: id.clone(),
            message: prompt_message.clone(),
            model: Some(self.selected_model.clone()),
            thinking: self.prompt_thinking(),
            images,
            steer: false,
        });
        if self.run_state.start_run(&id, now_unix_ms()) {
            self.persist_run_state();
        }
        // 新会话的首条消息：挂一次自动命名（标题还没定的会话才会挂上）。
        self.arm_auto_name(&id, &message, cx);
        self.sent_prompts
            .entry(id.clone())
            .or_default()
            .push((prompt_message, image_count, from_composer.then(|| message.clone())));
        self.sending = true;
        self.turn_hold.update(true, now_unix_ms());
        self.ensure_turn_tick(cx);
        // 发送后立刻清空输入框，不等首帧确认，避免已发送的提示词停留在输入框里；
        // 启动失败时由 RunState error 把草稿还原回来。
        if from_composer {
            self.clear_input_state();
            self.pending_draft = None;
            if let Some(cwd) = welcome_cwd.clone() {
                self.clear_project_welcome_draft(&cwd);
                // worktree 会话的启动目录与源项目不同，new_session 保存过一份启动目录草稿。
                if let Some(launch) = self.active_cwd.clone() {
                    if launch != cwd {
                        self.clear_project_welcome_draft(&launch);
                    }
                }
            }
        } else {
            self.images.clear();
            self.attachments.clear();
        }
        self.original_prompt = None;
        self.lean = false;
        cx.notify();
    }
}
