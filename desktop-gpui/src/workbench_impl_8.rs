use super::*;
use super::fns2::*;

impl Workbench {
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = &self.active_id {
            self.actor.send(Command::Stop {
                task_id: id.clone(),
            });
            if self.run_state.is_unfinished(id)
                && self.run_state.transition(
                    id,
                    omp_core::session_run_state::RunPhase::Stopped,
                    "",
                    0,
                    now_unix_ms(),
                )
            {
                self.persist_run_state();
            }
        }
        cx.notify();
    }

    pub fn rename(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.set_session_name(id, name, cx);
    }

    /// 落会话名：内存覆盖、侧栏持久状态、会话列表、引擎四处同步，并让侧栏重读。
    pub(crate) fn set_session_name(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            self.session_name_overrides.remove(&id);
        } else {
            self.session_name_overrides.insert(id.clone(), name.clone());
        }
        if let Ok(mut state) = omp_core::sidebar_state::ProjectsState::load(&self.dirs) {
            if name.is_empty() {
                state.session_names.remove(&id);
            } else {
                state.session_names.insert(id.clone(), name.clone());
            }
            if let Err(error) = state.save(&self.dirs) {
                log::warn!("保存会话名失败：{error}");
            }
        }
        if !name.is_empty() {
            if let Some(session) = self.sessions.iter_mut().find(|session| session.id == id) {
                session.title = name.clone();
            }
        }
        self.actor.send(Command::Rename {
            task_id: id,
            name,
        });
        cx.emit(UiEvent::SessionsChanged);
        cx.notify();
    }

    /// 会话显示名：内存覆盖优先，其次磁盘目录里的标题。
    pub fn session_display_title(&self, session: &SessionMeta) -> String {
        self.session_name_overrides
            .get(&session.id)
            .map(|title| title.trim())
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| session.title.clone())
    }

    /// 会话信息栏（转录区顶部那一条）是否展开。
    ///
    /// 三态：手动切过就按手动值，没切过就按「会话信息栏默认展开」设置。
    pub fn info_bar_expanded(&self, session: &str) -> bool {
        self.session_ui
            .peek(session)
            .and_then(|state| state.info_bar_expanded)
            .unwrap_or(self.info_bar_default_expanded)
    }

    /// 点击顶栏会话名：展开 / 收起当前会话的信息栏。
    pub fn toggle_info_bar(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_id.clone() else {
            return;
        };
        let next = !self.info_bar_expanded(&id);
        self.session_ui
            .mutate(&id, |state| state.info_bar_expanded = Some(next));
        cx.notify();
    }

    /// 引擎给新会话的默认名（`session_info_update` 里没带名字时的兜底）。
    ///
    /// 它不是用户起的名：自动命名要把它当「还没名字」处理，否则新会话永远停在
    /// 「新会话」而不会按首条消息生成标题。
    pub(crate) const ENGINE_DEFAULT_TITLE: &'static str = "新会话";

    /// 会话是否还没有真正的名字（磁盘标题为空或仍是引擎默认名）。
    pub(crate) fn session_is_unnamed(session: &SessionMeta) -> bool {
        let title = session.title.trim();
        title.is_empty() || title == Self::ENGINE_DEFAULT_TITLE
    }

    /// 新会话的首条消息：挂一次自动命名。
    ///
    /// 命名时机对齐 Tauri：先把「待命名」标志位同步认领（避免总结冷启动期间
    /// 用户又发一条，两路各写一次标题互相覆盖），再异步问模型。
    ///
    /// 整条消息只有斜杠命令时不需要问模型：命令本身就是会话名。
    pub(crate) fn arm_auto_name(&mut self, id: &str, message: &str, cx: &mut Context<Self>) {
        if self.pending_auto_names.contains_key(id) {
            return;
        }
        // 已经有名字的会话不重命名（历史会话 / 用户手动改过名）。
        if let Some(session) = self.sessions.iter().find(|session| session.id == id) {
            if !Self::session_is_unnamed(session) {
                return;
            }
        }
        // 内存覆盖里已有名字（刚命名过）也不重命名。
        if self
            .session_name_overrides
            .get(id)
            .is_some_and(|title| !title.trim().is_empty())
        {
            return;
        }
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return;
        }
        // 先认领：同一会话只命名一次。
        self.pending_auto_names.insert(id.to_owned(), trimmed.to_owned());
        if crate::session_namer::is_command_only_message(trimmed) {
            let title = crate::session_namer::derive_title(trimmed, None);
            self.apply_auto_name(id, title, cx);
            return;
        }
        // 命令 + 普通词：命令片段剔除后再交给模型总结。
        let (body, _) = crate::session_namer::strip_slash_commands(trimmed);
        if body.is_empty() {
            let title = crate::session_namer::derive_title(trimmed, None);
            self.apply_auto_name(id, title, cx);
            return;
        }
        let model = self.selected_model.clone();
        let cwd = self
            .active_session()
            .map(|session| session.cwd.clone())
            .or_else(|| self.active_cwd.clone())
            .unwrap_or_else(|| ".".into());
        let dirs = self.dirs.clone();
        let instruction = crate::session_namer::build_instruction(&body);
        let weak = cx.weak_entity();
        // 闭包是 'static 的：id / trimmed 得先转成拥有所有权的副本。
        let id = id.to_owned();
        let trimmed = trimmed.to_owned();
        cx.spawn(async move |_, cx| {
            // 总结失败 / 超时 / 无模型：回落截取式命名，不打断用户流程。
            let summarized = if model.trim().is_empty() {
                None
            } else {
                blocking_task(cx, move || {
                    crate::oneshot::ask_cancellable_with(
                        &dirs,
                        &cwd,
                        &model,
                        &instruction,
                        "minimal",
                        crate::session_namer::NAME_CLI_FLAGS
                            .iter()
                            .map(|flag| flag.to_string())
                            .collect(),
                        crate::session_namer::NAME_ALLOWED_TOOLS
                            .iter()
                            .map(|tool| tool.to_string())
                            .collect(),
                        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    )
                })
                .await
                .and_then(|result| result.ok())
            };
            let title = crate::session_namer::derive_title(
                &trimmed,
                summarized.as_deref(),
            );
            let _ = weak.update(cx, |wb, cx| {
                wb.apply_auto_name(&id, title, cx);
            });
        })
        .detach();
    }

    /// 落会话名：写回侧栏覆盖名 + 通知引擎改名（写进会话文件）。
    pub(crate) fn apply_auto_name(&mut self, id: &str, title: String, cx: &mut Context<Self>) {
        // 异步总结回来时会话可能已经从临时 id 迁成真实 id：写到真实 id 上。
        let id = self
            .session_id_aliases
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_owned());
        self.pending_auto_names.remove(&id);
        if title.trim().is_empty() {
            return;
        }
        self.set_session_name(id, title, cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.actor.send(Command::LoadCatalog);
        self.last_catalog_refresh = Instant::now();
        self.refreshing = true;
        cx.notify();
    }

    pub fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let mut changed = self.drain_updates(cx);
        // 提示词数据或项目业务类型在设置/侧栏/控制接口里改动后，刷新快捷提示词条。
        if self.prompts_stamp != Some(self.quick_prompts_stamp()) {
            self.refresh_quick_prompts();
            changed = true;
            cx.notify();
        }
        // 按 id 打开会话的后台查盘回填：找到就打开，找不到报错。
        let lookup_done = self
            .pending_session_lookup
            .as_ref()
            .is_some_and(|pending| pending.ready.load(std::sync::atomic::Ordering::SeqCst));
        if lookup_done {
            if let Some(pending) = self.pending_session_lookup.take() {
                match pending.receiver.try_recv() {
                    Ok((_, Some(session))) if self.active_id == pending.base_active => {
                        self.open_session(&session, cx)
                    }
                    Ok((_, Some(_))) => {}
                    Ok((requested, None)) if self.active_id == pending.base_active => {
                        self.error = Some(format!("找不到会话 {requested}"));
                        cx.notify();
                    }
                    Ok((_, None)) => {}
                    Err(_) => self.pending_session_lookup = Some(pending),
                }
            }
        }
        // 后台 git 探测回填：结果属于当前工作区才应用并触发重绘。
        let git_result = self.git_pending.as_ref().and_then(|(pending, receiver)| {
            receiver
                .try_recv()
                .ok()
                .map(|inspection| (pending.clone(), inspection))
        });
        if let Some((pending_cwd, inspection)) = git_result {
            self.git_pending = None;
            self.git_cache = Some((pending_cwd.clone(), inspection.clone()));
            if self.active_cwd.as_deref() == Some(pending_cwd.as_str()) {
                self.apply_git_inspection(inspection);
                changed = true;
                cx.notify();
            }
        }
        self.emit_cross_session_plan_notices(cx);
        // 审批一小时有效期与忙闲状态变化均通过同一轮询刷新侧栏提醒；
        // 只在集合变化时触发重绘，审批等待期间不每秒全量重绘。
        let awaiting: std::collections::HashSet<String> = self
            .sessions
            .iter()
            .filter(|session| self.is_awaiting_input(&session.id, now_ms))
            .map(|session| session.id.clone())
            .collect();
        if awaiting != self.awaiting_sessions {
            let newly: Vec<String> = awaiting
                .iter()
                .filter(|id| !self.awaiting_sessions.contains(*id))
                .cloned()
                .collect();
            self.awaiting_sessions = awaiting;
            changed = true;
            for id in newly {
                // 跨项目会话有引擎 awaiting-ui 事件与 CrossSessionAwaitingUi 提醒，不重复弹卡片。
                if self.cross_sessions.contains(&id)
                    || self
                        .cross_sessions
                        .iter()
                        .any(|raw| self.resolve_session_id(raw) == id.as_str())
                {
                    continue;
                }
                let title = self
                    .sessions
                    .iter()
                    .find(|session| session.id == id)
                    .map(|session| {
                        let title = session.title.trim();
                        if title.is_empty() {
                            session.id.clone()
                        } else {
                            title.to_string()
                        }
                    })
                    .unwrap_or_else(|| id.clone());
                cx.emit(UiEvent::SessionAwaitingInput { task_id: id, title });
            }
        }
        changed |= self.tick_ask_timeouts(cx);
        // 待发送队列自动出队：回合结束后把队首依次发出去。
        // 不只在 `drain_updates` 里做——那一轮可能没有新帧（会话安静），
        // 队列就会一直卡着不发。
        changed |= self.drain_queues(cx);
        if self.last_catalog_refresh.elapsed() >= Duration::from_secs(30) {
            self.actor.send(Command::LoadCatalog);
            self.last_catalog_refresh = Instant::now();
        }
        if self.last_idle_badge_refresh.elapsed() >= Duration::from_secs(30) {
            self.last_idle_badge_refresh = Instant::now();
            changed |= self.refresh_idle_badges();
        }
        if self.last_auto_compact_check.elapsed()
            >= Duration::from_millis(omp_core::auto_compact::CHECK_INTERVAL_MS as u64)
        {
            self.last_auto_compact_check = Instant::now();
            self.run_auto_compact(cx);
        }
        self.load_model_catalog(cx);
        changed
    }

    pub(crate) fn emit_cross_session_plan_notices(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.cross_sessions.iter().cloned().collect();
        for raw_id in ids {
            let id = self.resolve_session_id(&raw_id).to_owned();
            if self.is_session_busy(&id) {
                continue;
            }
            let Some(anchor_id) = self
                .scan_pending(&id)
                .and_then(|(plan, confirmation)| plan.or(confirmation))
            else {
                continue;
            };
            if self
                .viewed_plans
                .get(&id)
                .is_some_and(|viewed| viewed.contains(&anchor_id))
            {
                continue;
            }
            let edge = (id.clone(), anchor_id.clone(), "plan".to_string());
            if !self.cross_session_awaiting_edges.insert(edge) {
                continue;
            }
            let session = self.sessions.iter().find(|session| session.id == id);
            let cwd = session.map(|session| session.cwd.clone()).unwrap_or_default();
            let title = session.map(|session| session.title.clone()).unwrap_or_default();
            let project = cwd.rsplit(['/', '\\']).next().unwrap_or(&cwd).to_string();
            let event = omp_core::cross_session::CrossSessionEvent {
                tab_id: id.clone(),
                cwd: cwd.clone(),
                title,
                request_id: anchor_id,
                method: "plan".into(),
            };
            let (notice_title, message) =
                omp_core::cross_session::awaiting_ui_notice(&event, &project);
            cx.emit(UiEvent::CrossSessionAwaitingUi {
                title: notice_title,
                message,
                tab_id: id,
                cwd,
                request_id: event.request_id,
                method: event.method,
            });
        }
    }

    /// 30 秒一轮：越界压缩 → 空闲退出 → 存活会话上限驱逐（对应 `useAutoCompact.ts`）。
    pub(crate) fn run_auto_compact(&mut self, cx: &mut Context<Self>) {
        if self.running.is_empty() {
            return;
        }
        let settings = crate::settings::store::load(&self.dirs).unwrap_or_default();
        let now_ms = now_unix_ms();
        let auto_settings = omp_core::auto_compact::AutoCompactSettings {
            idle_exit_enabled: settings.idle_exit,
            idle_exit_minutes: settings.idle_exit_minutes,
            max_live_sessions: settings.max_sessions.max(2) as usize,
        };
        let armed = omp_core::auto_compact::live_limit_armed(
            omp_core::perf::last_working_set(),
            settings.memory_threshold_gb.max(0) as u64,
        );
        // 空闲退出只评估进程仍存活的会话：不在 alive 里的历史 id 即使残留帧时间也不能重复弹卡片。
        let live_ids: Vec<String> = self
            .alive
            .iter()
            .filter(|id| self.running.contains_key(*id))
            .map(|id| self.resolve_session_id(id).to_owned())
            .collect();
        let sessions: Vec<omp_core::auto_compact::AutoCompactSession> = live_ids
            .iter()
            .map(|id| {
                let transcript = self.transcripts.get(id);
                let title = transcript
                    .map(|transcript| transcript.session_name.clone())
                    .filter(|name| !name.is_empty())
                    .or_else(|| {
                        self.sessions
                            .iter()
                            .find(|session| &session.id == id)
                            .map(|session| session.title.clone())
                    })
                    .unwrap_or_else(|| id.clone());
                omp_core::auto_compact::AutoCompactSession {
                    tab_id: id.clone(),
                    title,
                    busy: self.is_session_busy(id),
                    keep_alive: self.keep_alive.contains(id),
                    mirrored: false,
                    remote: false,
                    context_tokens: transcript.and_then(|transcript| transcript.context_tokens),
                    context_window: transcript.and_then(|transcript| transcript.context_window),
                    last_frame_at_ms: self.last_frame_at.get(id).copied().unwrap_or(0),
                    has_queued: self
                        .queues
                        .get(id)
                        .is_some_and(|queue| !queue.is_empty()),
                }
            })
            .collect();
        let actions = self.auto_compact.evaluate(now_ms, &auto_settings, &sessions);
        for action in actions {
            match action {
                omp_core::auto_compact::AutoCompactAction::CompactOverflow { tab_id } => {
                    self.actor.send(Command::Rpc {
                        task_id: tab_id,
                        command: "compact".into(),
                        params: serde_json::json!({}),
                        tag: omp_core::context_guard::COMPACT_TAG.into(),
                    });
                }
                omp_core::auto_compact::AutoCompactAction::IdleExit {
                    tab_id,
                    title,
                    idle_minutes,
                } => {
                    self.shutdown_session(&tab_id);
                    my_gpui_kit::services::toast_info(cx, format!("会话「{title}」空闲 {idle_minutes} 分钟，已退出"));
                }
            }
        }
        crate::live_sessions::enforce_live_limit(self, auto_settings.max_live_sessions, armed);
    }

    /// 可释放的空闲会话：存活、不忙、未保活（与 Tauri `idleLiveSessions` 同口径，当前打开的也释放）。
    pub(crate) fn idle_session_ids(&self) -> Vec<String> {
        self.sessions
            .iter()
            .map(|session| session.id.clone())
            .filter(|id| {
                self.is_session_live(id)
                    && !self.is_session_busy(id)
                    && !self.keep_alive.contains(id)
            })
            .collect()
    }

    /// 一键释放空闲的后台会话进程。
    /// 返回实际释放的数量；会话历史保留，再点会话或发送消息即 resume 重开。
    pub(crate) fn release_idle_sessions(&mut self) -> usize {
        let idle = self.idle_session_ids();
        for id in &idle {
            self.shutdown_session(id);
        }
        idle.len()
    }

    /// 结束一个存活会话进程并清理内存态（空闲退出 / 存活上限驱逐）。
    pub(crate) fn shutdown_session(&mut self, id: &str) {
        // 预热进程被关掉时必须同步清掉 prewarm，否则发送时会复用已死的预热 id。
        if self.matches_prewarm(id) {
            self.discard_prewarm(false);
        }
        self.actor.send(Command::Shutdown {
            task_id: id.to_owned(),
        });
        // alive 可能按临时 id 或真实 id 记账：两套键一起清，否则被驱逐的会话会一直留在 alive。
        let keys = [id.to_owned(), self.resolve_session_id(id).to_owned()];
        // 被关掉的进程不会再写盘：未落盘的 pending 会话立即摘掉，避免侧栏留下点不开的「新会话」。
        self.pending_sessions.remove(&keys[0]);
        self.pending_sessions.remove(&keys[1]);
        for key in &keys {
            self.running.remove(key);
            self.queues.remove(key);
            self.keep_alive.remove(key);
            self.starting_sessions.remove(key);
            self.last_frame_at.remove(key);
            self.alive.remove(key);
        }
        // 主动停止记 Stopped：否则随后的 Closed 会把未完成回合计成 Crashed（红点）。
        // 只更新已存在的未结束记录：从未发过消息的会话不能被写成永久 Stopped 记录。
        let mut changed = false;
        for key in &keys {
            if self.run_state.is_unfinished(key) {
                changed |= self.run_state.transition(
                    key,
                    omp_core::session_run_state::RunPhase::Stopped,
                    "",
                    0,
                    now_unix_ms(),
                );
            }
        }
        if changed {
            self.persist_run_state();
        }
    }

    pub(crate) fn ensure_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.is_none() {
            let input: Entity<my_gpui_kit::TextareaState> =
                window.use_keyed_state("workbench-composer-state", cx, |window, cx| {
                    my_gpui_kit::TextareaState::new(window, cx)
                        .auto_grow(2, crate::welcome_view::COMPOSER_MAX_ROWS)
                });
            input.update(cx, |input, cx| {
                input.set_placeholder(
                    my_gpui_kit::SharedString::from(
                        "输入消息，Enter 发送，Shift+Enter 换行，/ 查看命令，@ 引用文件",
                    ),
                    window,
                    cx,
                );
                input.set_submit_on_enter(true, cx);
            });
            let subscription = cx.subscribe(
                &input,
                |this,
                 input: Entity<my_gpui_kit::TextareaState>,
                 event: &my_gpui_kit::component::input::InputEvent,
                 cx: &mut Context<Self>| {
                    // 只有用户编辑才是草稿；PressEnter/焦点事件不写草稿：Enter 发送后输入框
                    // 尚未重绘清空时，PressEnter 会把已发送文本重新写回 drafts。
                    if this.programmatic_input
                        || !matches!(event, my_gpui_kit::component::input::InputEvent::Change)
                    {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
                    let history_key = this.history_key();
                    this.prompt_history.exit(&history_key);
                    this.update_completion(cx);
                    if let Some(id) = &this.active_id {
                        this.drafts.insert(id.clone(), value.clone());
                    } else if let Some(cwd) = &this.active_cwd {
                        this.drafts.insert(format!("welcome:{cwd}"), value);
                    }
                    this.record_welcome_draft();
                    this.persist_welcome_drafts();
                },
            );
            let search: Entity<my_gpui_kit::InputState> =
                window.use_keyed_state("workbench-model-search-state", cx, |window, cx| {
                    my_gpui_kit::InputState::new(window, cx)
                });
            let search_entity = search.clone();
            let search_subscription = cx.subscribe(
                &search,
                move |this, _, _: &my_gpui_kit::component::input::InputEvent, cx| {
                    this.model_query = search_entity.read(cx).value().to_string();
                    cx.notify();
                },
            );
            self.model_search = Some(search);
            self.model_search_subscription = Some(search_subscription);
            self.composer = Some(input);
            self.composer_subscription = Some(subscription);
        }
    }

    pub(crate) fn project_bar(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        live_sessions: Entity<crate::live_sessions::LiveSessions>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let active = self.active_id.is_some();
        let session = self.active_session().cloned();
        let project = session
            .as_ref()
            .map(|session| self.project_display_name(&session.cwd))
            .or_else(|| {
                self.active_cwd
                    .as_ref()
                    .map(|path| self.project_display_name(path))
            })
            .unwrap_or_else(|| "选择项目后开始".into());
        let title = session
            .as_ref()
            .map(|session| self.session_display_title(session))
            .unwrap_or_default();
        // 会话名药丸的箭头方向：展开时朝下（收起），收起时朝上（展开）。
        let info_bar_expanded = self
            .active_id
            .as_deref()
            .map(|id| self.info_bar_expanded(id))
            .unwrap_or(true);
        let branch = self.selected_branch.clone().unwrap_or_default();
        let in_worktree = session
            .as_ref()
            .is_some_and(|session| self.worktree_owners.is_worktree_workspace(&session.cwd));
        let lean = session
            .as_ref()
            .map(|session| session.lean)
            .unwrap_or(self.lean);
        let weak = Rc::new(cx.weak_entity());
        let tools: [(&str, &str, &str, UiEvent); 3] = [
            ("topbar-git", "Share", "Git 管理", UiEvent::OpenGit),
            (
                "topbar-terminal",
                "Terminal",
                "终端",
                UiEvent::ToggleTerminalDock,
            ),
            (
                "topbar-stats",
                "DataLine",
                "会话统计",
                UiEvent::OpenSessionStats(None),
            ),
        ];
        // 分支 chip 与精简徽标同一形态：worktree 检出或精简启动时用强调色。
        let chip = |id: &'static str,
                    highlight: bool,
                    icon: &'static str,
                    text: String,
                    badge: Option<&'static str>,
                    tip: String| {
            let mut content = div()
                .h(px(26.0))
                .max_w(px(260.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(8.0))
                .border_1()
                .border_color(if highlight { p.accent } else { p.bg_elevated })
                .bg(if highlight {
                    p.accent_subtle
                } else {
                    p.bg_elevated
                })
                .text_xs()
                .text_color(if highlight {
                    p.accent
                } else {
                    p.text_secondary
                })
                .child(MyIcon::new(icon).size(px(crate::ui_metrics::icon::INLINE)))
                .child(div().min_w_0().truncate().child(text));
            if let Some(badge) = badge {
                content = content.child(
                    div()
                        .px_1()
                        .rounded(px(4.0))
                        .bg(p.accent)
                        .text_color(p.accent_fg)
                        .text_xs()
                        .child(badge),
                );
            }
            my_gpui_kit::MyTooltip::new(id, tip).child(content)
        };
        div()
            .h(px(44.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    // 项目名 / 芯片（可点，不在拖动区里）
                    .child(if active {
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(360.0))
                            .h(px(26.0))
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded(px(8.0))
                            .bg(p.bg_elevated)
                            .text_xs()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child(MyIcon::new("FolderOpened").size(px(crate::ui_metrics::icon::INLINE)))
                            .child(div().min_w_0().truncate().child(project))
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(360.0))
                            .child(self.project_menu("project-select", &weak, cx))
                            .into_any_element()
                    })
                    .when(!branch.is_empty(), |this| {
                        this.child(chip(
                            "topbar-branch-chip",
                            in_worktree,
                            "Share",
                            branch.clone(),
                            in_worktree.then_some("worktree"),
                            if in_worktree {
                                format!(
                                    "本会话在独立 worktree 中检出分支 {branch}，主检出目录未改动"
                                )
                            } else {
                                branch.clone()
                            },
                        ))
                    })
                    .when(lean, |this| {
                        this.child(chip(
                            "topbar-lean-chip",
                            true,
                            "Lightning",
                            "精简".into(),
                            None,
                            "本会话以精简模式启动，注入的上下文更少".into(),
                        ))
                    })
                    // 可拖动区域：只盖空白处。把窗口拖动的区域不能包住可点击控件
                    // （Windows 上整块被当成标题栏，控件收不到点击）。
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .window_control_area(my_gpui_kit::WindowControlArea::Drag),
                    )
                    .child(if active {
                        let weak = weak.clone();
                        // 单击展开/收起信息栏，双击确保展开（会话详情）；MyButton 拿不到点击次数，所以用底层按钮。
                        my_gpui_kit::component::button::Button::new("topbar-session-name")
                            .h(px(26.0))
                            .max_w(px(360.0))
                            .px_2()
                            .rounded(px(8.0))
                            .text_sm()
                            .accessibility_label(if title.is_empty() {
                                "未命名会话".to_string()
                            } else {
                                title.clone()
                            })
                            .on_click(move |event, _, cx| {
                                let event_kind = if event.click_count() >= 2 {
                                    UiEvent::ToggleSessionDetails
                                } else {
                                    UiEvent::ToggleInfoBar
                                };
                                emit_to(weak.clone(), event_kind, cx)
                            })
                            .child(div().min_w_0().truncate().child(if title.is_empty() {
                                "未命名会话".to_string()
                            } else {
                                title.clone()
                            }))
                            .child(MyIcon::new(if info_bar_expanded {
                                "ChevronDown"
                            } else {
                                "ChevronUp"
                            })
                            .size(px(crate::ui_metrics::icon::CHEVRON))
                            .color(p.text_tertiary))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    // 右侧空白同样是拖动区（空白处无控件可点）。
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .window_control_area(my_gpui_kit::WindowControlArea::Drag),
                    ),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(div().h_full().flex().items_center().child(live_sessions))
                    .child({
                        let mut menu =
                            my_gpui_kit::MyDropdown::new("topbar-open-with", "打开方式")
                                .width(px(180.0))
                                .placement(my_gpui_kit::DropdownPlacement::BottomEnd)
                                .trigger(
                                    div()
                                        .h(px(26.0))
                                        .px_1()
                                        .flex()
                                        .items_center()
                                        .gap_0p5()
                                        .rounded(px(8.0))
                                        .hover(|this| this.bg(p.bg_elevated))
                                        .child(
                                            MyIcon::new("FolderOpened")
                                                .size(px(crate::ui_metrics::icon::BUTTON))
                                                .color(p.text_secondary),
                                        )
                                        .child(
                                            MyIcon::new("ChevronDown")
                                                .size(px(crate::ui_metrics::icon::CHEVRON))
                                                .color(p.text_disabled),
                                        ),
                                );
                        menu = menu.item(
                            my_gpui_kit::MyDropdownItem::new("资源管理器")
                                .icon("FolderOpened")
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| emit_to(weak.clone(), UiEvent::OpenFolder, cx)
                                }),
                        );
                        menu.item(my_gpui_kit::MyDropdownItem::new("VS Code").on_click({
                            let weak = weak.clone();
                            move |_, cx| emit_to(weak.clone(), UiEvent::OpenInVsCode, cx)
                        }))
                        .into_any_element()
                    })
                    // 上下文与能力面板由会话状态条承载，顶栏只保留通用工具入口。
                    .children(tools.into_iter().map(|(id, icon, label, event)| {
                        let weak = weak.clone();
                        my_gpui_kit::MyIconButton::new(id, icon)
                            .accessibility_label(label)
                            .tooltip(label)
                            .size(px(crate::ui_metrics::icon::BUTTON))
                            .on_click(move |_, cx| emit_to(weak.clone(), event.clone(), cx))
                            .into_any_element()
                    })),
            )
            .child(
                my_gpui_kit::MyWindowControls::new("main-window")
                    .height(px(44.0))
                    .icon_size(px(16.0))
                    .on_maximize(|window, _| my_gpui_shell::toggle_maximize(window))
                    .on_close(|window, cx| {
                        // 对齐 Tauri 版：关闭按钮只隐藏到托盘，托盘「退出」才结束进程。
                        if !crate::window_host::hide_to_tray(window) {
                            omp_core::host::quiesce_all();
                            cx.quit();
                        }
                    }),
            )
    }

    pub(crate) fn project_menu(
        &self,
        id: &str,
        weak: &Rc<my_gpui_kit::WeakEntity<Workbench>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let label = self
            .active_cwd
            .as_ref()
            .map(|path| self.project_display_name(path))
            .unwrap_or_else(|| "选择项目".into());
        let p = my_gpui_kit::palette(cx);
        let mut menu = my_gpui_kit::MyDropdown::new(id, label.clone())
            .width(px(240.0))
            .searchable("搜索项目")
            .trigger(
                my_gpui_kit::component::button::Button::new(format!("{id}-picker-action"))
                    .h(px(26.0))
                    .max_w(px(520.0))
                    .px_2()
                    .gap_1()
                    .rounded(px(8.0))
                    .text_xs()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .accessibility_label(label.clone())
                    .child(MyIcon::new("FolderOpened").size(px(crate::ui_metrics::icon::INLINE)))
                    .child(div().min_w_0().truncate().child(label))
                    .child(
                        MyIcon::new("ChevronDown")
                            .size(px(crate::ui_metrics::icon::CHEVRON))
                            .color(p.text_disabled),
                    ),
            );
        for (path, label) in self.project_options() {
            let weak = weak.clone();
            let selected = path.clone();
            menu = menu.item(
                my_gpui_kit::MyDropdownItem::new(label).on_click(move |_, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |wb, cx| wb.select_project(selected.clone(), cx));
                    }
                }),
            );
        }
        let remote_weak = weak.clone();
        menu = menu.item(
            my_gpui_kit::MyDropdownItem::new("新建远程项目").on_click(move |_, cx| {
                if let Some(entity) = remote_weak.upgrade() {
                    entity.update(cx, |_, cx| cx.emit(UiEvent::OpenRemoteProject));
                }
            }),
        );
        let _ = cx;
        menu
    }

    pub(crate) fn welcome(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = Rc::new(cx.weak_entity());
        crate::welcome_view::render_welcome(self, &weak, window, cx)
    }

    pub(crate) fn composer(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = Rc::new(cx.weak_entity());
        crate::welcome_view::render_session_composer(self, &weak, window, cx)
    }
}
