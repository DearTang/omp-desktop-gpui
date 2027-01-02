use super::*;
use super::fns::*;
use super::fns3::*;

impl Workbench {
    pub fn new(dirs: omp_core::host::AppDirs, status: StatusSnapshot) -> Self {
        let t_new = std::time::Instant::now();
        let actor = SessionActor::new(dirs.clone());
        let settings = crate::settings::store::load(&dirs);
        let defaults = settings.clone().unwrap_or_default();
        let shared = crate::settings::store::load_shared_preferences(&dirs);
        let resolved_model = if shared.active_selector.trim().is_empty() {
            shared.default_model.clone()
        } else {
            shared.active_selector.trim().to_owned()
        };
        let initial_model = if resolved_model.is_empty() {
            "默认模型".to_owned()
        } else {
            resolved_model
        };
        let initial_thinking = shared
            .model_profiles
            .get(&initial_model)
            .and_then(|profile| profile.thinking_level.as_deref())
            .unwrap_or(&shared.default_thinking);
        let default_thinking = normalize_thinking_setting(&shared.default_thinking);
        // 首屏只读索引缓存（不校验文件新鲜度，避免首帧被全量 stat 阻塞）；
        // actor 的 LoadCatalog 在后台做校验/增量刷新并经 Update::Sessions 回填。
        // 没有可用索引时才退回同步扫描。
        let t = std::time::Instant::now();
        let (sessions, catalog_error) = match omp_core::catalog::cached_sessions(&dirs, 1000) {
            Some(sessions) => (sessions, None),
            None => match omp_core::catalog::list_sessions(&dirs, 1000, false) {
                Ok(sessions) => (sessions, None),
                Err(error) => (Vec::new(), Some(error)),
            },
        };
        log::info!("启动计时：Workbench sessions {}ms ({} 条)", t.elapsed().as_millis(), sessions.len());
        let projects = omp_core::sidebar_state::ProjectsState::load(&dirs).unwrap_or_default();
        let workspace_settings = omp_core::app_state::read_data_or_default(&dirs, "settings").ok();
        let active_cwd = workspace_settings
            .as_ref()
            .and_then(|value| value.get("activeWorkspace"))
            .and_then(serde_json::Value::as_str)
            .filter(|path| projects.projects.contains_key(*path))
            .map(str::to_owned)
            .or_else(|| {
                projects
                    .project_order
                    .iter()
                    .find(|path| {
                        projects
                            .projects
                            .get(*path)
                            .is_some_and(|meta| meta.archived_at.is_none() && meta.remote.is_none())
                    })
                    .cloned()
            })
            .or_else(|| {
                projects
                    .projects
                    .iter()
                    .find(|(_, meta)| meta.archived_at.is_none() && meta.remote.is_none())
                    .map(|(path, _)| path.clone())
            });
        let saved_drafts = crate::welcome_state::WelcomeDrafts::from_data(
            &omp_core::app_state::read_data_or_default(&dirs, "app").unwrap_or_default(),
        );
        let worktree_owners = omp_core::worktree_owners::WorktreeOwners::load(&dirs)
            .unwrap_or_default();
        let read_only = omp_core::app_state::is_read_only(&dirs);
        let run_state = omp_core::session_run_state::RunStateStore::load(&dirs).unwrap_or_default();
        let idle_badges = crate::management::load_schedules(&dirs)
            .map(|state| crate::management::idle_badge_counts(&state))
            .unwrap_or((0, 0));
        log::info!("启动计时：Workbench::new 合计 {}ms", t_new.elapsed().as_millis());
        let mut workbench = Self {
            dirs,
            status,
            actor,
            sessions,
            pending_sessions: HashMap::new(),
            active_id: None,
            active_cwd,
            main_width: 1020.0,
            drafts: HashMap::new(),
            saved_drafts,
            transcripts: HashMap::new(),
            running: HashMap::new(),
            prewarm: None,
            discarded_prewarms: std::collections::HashSet::new(),
            prewarm_failed_key: None,
            starting_sessions: Default::default(),
            awaiting_sessions: std::collections::HashSet::new(),
            plan_scan_cache: Default::default(),
            queues: HashMap::new(),
            next_queue_id: 1,
            failures: HashMap::new(),
            notified_errors: HashMap::new(),
            run_state,
            connection_lost: std::collections::HashSet::new(),
            mcp_pending: crate::mcp_pending::PendingMcpApply::default(),
            mcp_pending_polled_at: None,
            approvals: Vec::new(),
            viewed_plans: HashMap::new(),
            cross_session_awaiting_edges: std::collections::HashSet::new(),
            cross_sessions: std::collections::HashSet::new(),
            ask_timeouts: HashMap::new(),
            ask_pages: HashMap::new(),
            pending_custom_answer: None,
            pending_multi_finish: None,
            ask_drafts: HashMap::new(),

            pending_ask_clears: Default::default(),
            dialog_cursor: Default::default(),
            ask_timeout_enabled: settings
                .as_ref()
                .map(|values| values.ask_timeout_enabled)
                .unwrap_or_default(),
            ask_timeout_minutes: settings
                .as_ref()
                .map(|values| values.ask_timeout_minutes)
                .unwrap_or(5),
            worktree_owners,
            models: Vec::new(),
            catalog_models: Vec::new(),
            model_providers: Vec::new(),
            model_picker_active: None,
            model_choice_stats: defaults.reliability.model_choice_stats.clone(),
            catalog_loaded: false,
            catalog_loading: false,
            catalog_error: None,
            catalog_failed_at: None,
            model_options: HashMap::new(),
            quick_prompts: Vec::new(),
            prompts_stamp: None,
            selected_model: initial_model,
            thinking: normalize_thinking_setting(initial_thinking),
            default_model: shared.default_model.clone(),
            default_thinking,
            session_selected_models: HashMap::new(),
            session_thinking_choices: HashMap::new(),
            welcome_thinking_touched: false,
            session_thinking_touched: HashMap::new(),
            mode: default_mode_label(&defaults.chat_mode).into(),
            default_mode: defaults.chat_mode,
            session_modes: HashMap::new(),
            plan_prev_modes: HashMap::new(),
            fast_modes: HashMap::new(),
            fast_supported: HashMap::new(),
            pending_fast_toast: None,
            slow_modes: HashMap::new(),
            slow_supported: HashMap::new(),
            slow_scopes: HashMap::new(),
            smart_plan_enabled: defaults.smart_plan_enabled,
            auto_send_prompt: defaults.auto_send_prompt,
            fast_mode_feature_enabled: defaults.fast_mode_feature_enabled,
            error: catalog_error.or_else(|| read_only.then(omp_core::app_state::read_only_error)),
            diagnostics: false,
            sidebar_open: false,
            composer: None,
            composer_rows: None,
            composer_subscription: None,
            model_search_subscription: None,
            approval_subscriptions: Vec::new(),
            pending_clear: false,
            pending_draft: None,
            pending_cursor: None,
            completion_scroll: ScrollHandle::new(),
            prompt_history: omp_core::prompt_history::PromptHistory::default(),
            sent_prompts: HashMap::new(),
            programmatic_input: false,
            management_changed: false,
            lean: false,
            selected_branch: None,
            selected_branch_mode: crate::project_ops::WorktreeMode::Current,
            git: Default::default(),
            draft_persona: String::new(),
            effective_persona: String::new(),
            draft_goal: None,
            goal_token_budget: None,
            attachments: Vec::new(),
            images: Vec::new(),
            original_prompt: None,
            completion: Default::default(),
            completion_epoch: 0,
            completion_cwd: String::new(),
            optimizing: None,
            sending: false,
            turn_hold: TurnHold::default(),
            turn_tick_active: false,
            history_picker: None,
            goal_state: None,
            goal_before_edit: None,
            more_open: false,
            model_query: String::new(),
            model_search: None,
            model_thinking: HashMap::new(),
            side_panel: None,
            side_panel_tabs: Vec::new(),
            side_window_split: clamp_side_window_split(
                settings
                    .as_ref()
                    .map(|values| values.side_window_split)
                    .unwrap_or(SIDE_WINDOW_SPLIT_DEFAULT),
            ),
            side_split_area_width: 0.0,
            side_ui_key: WELCOME_SIDE_UI_KEY.to_string(),
            terminal_dock: false,
            terminal_dock_height: settings
                .as_ref()
                .map(|values| values.terminal_dock_height)
                .unwrap_or(240.0),
            font_size_hover: (false, false),
            session_font_size: settings
                .as_ref()
                .map(|values| values.session_font_size)
                .unwrap_or(14.0),
            process_display: settings
                .as_ref()
                .map(|values| crate::process_display::ProcessDisplay::parse(&values.process_display))
                .unwrap_or_default(),
            details_default_collapsed: settings
                .as_ref()
                .map(|values| values.details_default != "expanded")
                .unwrap_or(true),
            my_terminal_tabs: Vec::new(),
            focused_hud_run: None,
            focused_hud_agent: None,
            extension_statuses: HashMap::new(),
            palette_open: false,
            live_sessions_open: false,
            stats_open: false,
            memories_open: false,
            memories_for_session: false,
            agent_console_open: false,
            btw_open: false,
            history_open: false,
            refreshing: false,
            keep_alive: Default::default(),
            alive: Default::default(),
            git_dialog: None,
            git_preselect_path: None,
            settings: None,
            memories_panel: None,
            session_changes_pill: None,
            task_hud: None,
            preview_file: None,
            context_open: false,
            capability_open: false,
            flow_open: false,
            capability_all: false,
            auto_compaction: true,
            stats_project: None,
            session_stats: None,
            context_sources: None,
            context_breakdown: None,
            question_tree: None,
            session_ledger: None,
            ledger_file: String::new(),
            ledger_completed_usage: 0,
            stats_epoch: 0,
            ledger_epoch: 0,
            auto_compaction_request: 0,
            auto_compaction_pending: None,
            clear_context_confirm: false,
            clear_context_busy: false,
            share_confirm: None,
            share_busy: false,
            extension_widgets: HashMap::new(),
            queue_revision: 0,
            queue_edit_id: None,
            queue_merge_open: false,
            queue_groups: Vec::new(),
            queue_expected_revision: 0,
            queue_edit_error: None,
            queue_edit_loaded_id: None,
            queue_edit_images: Vec::new(),
            queue_edit_attachments: Vec::new(),
            queue_merge: None,
            pending_prompt_jump: None,
            session_ui: omp_core::session_ui_state::SessionUiRegistry::new(20),
            pending_auto_names: HashMap::new(),
            info_bar_default_expanded: defaults.info_bar,
            session_name_overrides: HashMap::new(),
            session_id_aliases: HashMap::new(),
            temp_prompts: omp_core::temp_prompts::TempPromptStore::new(),
            launch_lean: false,
            pending_launch_id: None,
            last_catalog_refresh: Instant::now(),
            last_frame_at: HashMap::new(),
            control_rpc_results: Vec::new(),
            auto_compact: omp_core::auto_compact::AutoCompactState::new(),
            last_auto_compact_check: Instant::now(),
            idle_badges,
            last_idle_badge_refresh: Instant::now(),
            idle_save_confirm: None,
            branch_messages: HashMap::new(),
            pending_branch_action: None,
            navigate_fallback_entry: None,
            pending_session_lookup: None,
            git_cache: None,
            git_pending: None,
            last_persisted_workspace: None,
            last_persisted_drafts: None,
        };
        workbench.refresh_quick_prompts();
        workbench.restore_project_draft();
        workbench.refresh_git();
        workbench.reconcile_run_state();
        workbench
    }

    pub fn restore_project_draft(&mut self) {
        let draft = self
            .active_cwd
            .as_deref()
            .map(|cwd| self.saved_drafts.project(cwd))
            .unwrap_or_default();
        self.drafts.insert(
            format!("welcome:{}", self.active_cwd.clone().unwrap_or_default()),
            draft.text.clone(),
        );
        self.attachments = draft.attachments;
        self.draft_goal = draft.objective;
        self.goal_token_budget = draft.token_budget;
        self.pending_draft = Some(draft.text);
    }

    pub fn persist_welcome_drafts(&mut self) {
        let saved = self.saved_drafts.clone();
        // 草稿未变化时跳过整份 settings.json 的读改写。
        if self.last_persisted_drafts.as_ref() == Some(&saved) {
            return;
        }
        let dirs = self.dirs.clone();
        let stored = saved.clone();
        // 草稿自动保存失败不打断输入：只读态由启动提示与显式操作失败承担。
        if omp_core::app_state::update_data(&dirs, "settings", move |data| {
            saved.write_data(data);
            Ok(())
        })
        .is_ok()
        {
            self.last_persisted_drafts = Some(stored);
        }
    }

    pub fn load_model_catalog(&mut self, cx: &mut Context<Self>) {
        if self.catalog_loaded || self.catalog_loading {
            return;
        }
        if self
            .catalog_failed_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
        {
            return;
        }
        // 先用落盘缓存把模型名/下拉列表立刻铺上（`omp models` 实测要十几秒），
        // 随后仍跑一次实时目录覆盖，成功后写回缓存。
        if let Some(cached) = omp_core::model_catalog::read_models_cache(&self.dirs) {
            if self.catalog_models.is_empty() {
                self.apply_model_catalog_values(cached);
            }
        }
        self.catalog_loading = true;
        let dirs = self.dirs.clone();
        let cwd = self.active_cwd.clone().unwrap_or_default();
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = blocking_task(cx, move || {
                omp_core::model_catalog::list_models(&dirs, &cwd)
            })
            .await
            .unwrap_or_else(|| Err("后台任务异常终止".to_string()));
            if let Some(entity) = weak.upgrade() {
                let _ = entity.update(cx, |this, cx| {
                    this.catalog_loading = false;
                    match result {
                        Ok(models) => {
                            omp_core::model_catalog::write_models_cache(&this.dirs, &models);
                            this.catalog_loaded = true;
                            this.catalog_error = None;
                            this.catalog_failed_at = None;
                            this.apply_model_catalog(models);
                        }
                        Err(error) => {
                            // 实时目录失败但已有缓存时继续用缓存，不再让“选择模型”空着。
                            this.catalog_failed_at = Some(Instant::now());
                            this.catalog_error = Some(error);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn apply_model_catalog(&mut self, catalog: Vec<omp_core::model_catalog::ModelInfo>) {
        self.apply_model_catalog_values(catalog);
        // 目录到达时只按真实档位收敛当前显示，不写共享偏好也不触发会话切换。
        let selector = self.selected_model.trim().to_string();
        if !selector.is_empty() && selector != "默认模型" {
            self.thinking = self.normalize_thinking_for(&selector, &self.thinking);
        }
    }

    /// 模型管理页保存/排序后重读 models.yml：模型选择器立刻按新顺序展示。
    pub fn reload_model_providers(&mut self, cx: &mut Context<Self>) {
        let catalog = self.catalog_models.clone();
        self.apply_model_catalog_values(catalog);
        // 新增/改名/删除的模型不在旧目录里：失效目录缓存后重拉 `omp models`，
        // 否则新模型要等重启才出现在选择器里。
        self.catalog_loaded = false;
        self.catalog_failed_at = None;
        self.load_model_catalog(cx);
        cx.notify();
    }

    /// 只更新模型表与思考档位，不触发 `set_model` 的会话/落盘副作用（缓存预热用）。
    pub(crate) fn apply_model_catalog_values(&mut self, catalog: Vec<omp_core::model_catalog::ModelInfo>) {
        // omp 会把同名内置目录并进自定义供应商；按 models.yml 声明清单收紧，
        // 否则只声明 2 个模型的渠道会列出十几个内置模型。
        let providers = omp_core::model_catalog::load_providers(&self.dirs);
        self.model_providers = providers
            .iter()
            .flatten()
            .map(|provider| crate::welcome_state::ModelProviderMeta {
                id: provider.id.clone(),
                label: if provider.alias.trim().is_empty() {
                    provider.id.clone()
                } else {
                    provider.alias.trim().to_string()
                },
                model_ids: provider.models.iter().map(|model| model.id.clone()).collect(),
            })
            .collect();
        let catalog = match providers {
            Ok(providers) => omp_core::model_catalog::filter_declared_models(catalog, &providers),
            Err(_) => catalog,
        };
        self.catalog_models = catalog;
        self.models = self.catalog_menu();
        self.model_thinking = self
            .catalog_models
            .iter()
            .map(|model| {
                (
                    if model.selector.is_empty() {
                        model.id.clone()
                    } else {
                        model.selector.clone()
                    },
                    model.thinking_levels(),
                )
            })
            .collect();
    }

    pub fn remove_attachment(&mut self, index: usize) {
        if index < self.attachments.len() {
            self.attachments.remove(index);
            self.record_welcome_draft();
            self.persist_welcome_drafts();
        }
    }

    pub fn remove_image(&mut self, index: usize) {
        if index < self.images.len() {
            self.images.remove(index);
            self.record_welcome_draft();
            self.persist_welcome_drafts();
        }
    }

    /// 目录里的对话模型 → 欢迎页/输入栏模型菜单的 `(label, selector)`。
    pub(crate) fn catalog_menu(&self) -> Vec<(String, String)> {
        self.catalog_models
            .iter()
            .filter(|model| {
                let kind = model.kind.trim();
                kind.is_empty() || kind.eq_ignore_ascii_case("chat")
            })
            .map(|model| {
                (
                    if model.name.is_empty() {
                        model.id.clone()
                    } else {
                        model.name.clone()
                    },
                    if model.selector.is_empty() {
                        model.id.clone()
                    } else {
                        model.selector.clone()
                    },
                )
            })
            .collect()
    }

    /// 重建模型菜单：目录优先；目录未到时退回当前会话上报的 `(provider, id)` 清单。
    pub(crate) fn rebuild_models(&mut self) {
        if !self.catalog_models.is_empty() {
            self.models = self.catalog_menu();
            return;
        }
        self.models = self
            .active_id
            .as_ref()
            .and_then(|id| self.model_options.get(id))
            .map(|options| self.session_models(options))
            .unwrap_or_default();
    }

    /// 会话上报的 `(provider, id)` → 声明清单内的 `(label, selector)`，与目录选择器同形。
    pub(crate) fn session_models(&self, options: &[(String, String)]) -> Vec<(String, String)> {
        let providers = omp_core::model_catalog::load_providers(&self.dirs).unwrap_or_default();
        options
            .iter()
            .filter(|(provider, id)| omp_core::model_catalog::allows_model(&providers, provider, id))
            .map(|(provider, id)| {
                let selector = format!("{provider}/{id}");
                (selector.clone(), selector)
            })
            .collect()
    }

    pub(crate) fn top_effort_for(&self, selector: &str) -> Option<String> {
        if let Some(model) = self.catalog_models.iter().find(|model| {
            let key = if model.selector.is_empty() {
                model.id.as_str()
            } else {
                model.selector.as_str()
            };
            key == selector
        }) {
            let efforts = model
                .thinking
                .as_ref()
                .map(|spec| {
                    spec.efforts
                        .iter()
                        .filter_map(|level| omp_core::model_catalog::canonical_thinking_level(level))
                        .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if let Some(top) = efforts.last() {
                return Some(top.clone());
            }
            return None;
        }
        let levels = self.levels_for_model(selector);
        let is_full_fallback = levels.len() == omp_core::model_catalog::KNOWN_THINKING_LEVELS.len()
            && levels.iter().any(|level| level == "auto");
        if levels.len() > 1 && !is_full_fallback {
            levels.last().cloned()
        } else {
            None
        }
    }

    pub(crate) fn levels_for_model(&self, selector: &str) -> Vec<String> {
        if let Some(levels) = self.model_thinking.get(selector).filter(|levels| !levels.is_empty()) {
            return levels.clone();
        }
        if let Some(active) = &self.active_id {
            if let Some(transcript) = self.transcripts.get(active) {
                if transcript.model.as_deref() == Some(selector)
                    && !transcript.thinking_levels.is_empty()
                {
                    return transcript.thinking_levels.clone();
                }
            }
        }
        Vec::new()
    }

    pub(crate) fn normalize_thinking_for(&self, selector: &str, requested: &str) -> String {
        let levels = self.levels_for_model(selector);
        if levels.is_empty() {
            return omp_core::model_catalog::canonical_thinking_level(requested)
                .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
                .unwrap_or_else(|| "medium".into());
        }
        omp_core::model_catalog::normalize_thinking_level(requested, &levels)
    }

    pub(crate) fn prompt_thinking(&self) -> Option<String> {
        if self.lean {
            return Some("medium".into());
        }
        let options = self.thinking_options();
        if options.is_empty() {
            return None;
        }
        Some(omp_core::model_catalog::normalize_thinking_level(
            &self.thinking,
            &options,
        ))
    }

    pub fn set_model(&mut self, value: String) {
        self.select_model(value);
    }

    pub(crate) fn select_model(&mut self, value: String) {
        // 模型切换前越界守卫：上下文已超过当前窗口时先压缩，避免新模型一开轮就溢出。
        if let Some(task_id) = &self.active_id {
            let overflow = self.transcripts.get(task_id).is_some_and(|transcript| {
                omp_core::context_guard::session_context_overflow(
                    transcript.context_tokens,
                    transcript.context_window,
                )
            });
            if overflow {
                self.actor.send(Command::Rpc {
                    task_id: task_id.clone(),
                    command: "compact".into(),
                    params: serde_json::json!({}),
                    tag: omp_core::context_guard::COMPACT_TAG.into(),
                });
            }
        }
        let shared = crate::settings::store::load_shared_preferences(&self.dirs);
        let configured = shared
            .model_profiles
            .get(&value)
            .and_then(|profile| profile.thinking_level.as_deref());
        let touched = match &self.active_id {
            Some(task_id) => self.session_thinking_touched.contains_key(task_id),
            None => self.welcome_thinking_touched,
        };
        let requested = if let Some(configured) = configured {
            configured.to_owned()
        } else if !touched {
            self.top_effort_for(&value)
                .unwrap_or_else(|| self.thinking.clone())
        } else {
            self.thinking.clone()
        };
        let next_thinking = self.normalize_thinking_for(&value, &requested);
        self.selected_model = value.clone();
        self.thinking = next_thinking.clone();
        let stat = self.model_choice_stats.entry(value.clone()).or_default();
        stat.0 += 1;
        stat.1 = now_ms();
        let is_session = self.active_id.is_some();
        if let Some(task_id) = &self.active_id {
            self.session_selected_models
                .insert(task_id.clone(), value.clone());
            self.session_thinking_choices
                .insert(task_id.clone(), next_thinking.clone());
            self.actor.send(Command::SetModel {
                task_id: task_id.clone(),
                selector: value.clone(),
                thinking: Some(next_thinking),
            });
        } else {
            self.default_model = value.clone();
            self.default_thinking = next_thinking.clone();
            self.actor.send(Command::RecordModelChoice(value.clone()));
        }
        let selector = if value == "默认模型" { String::new() } else { value };
        let default_model = self.default_model.clone();
        let default_thinking = self.default_thinking.clone();
        let thinking = self.thinking.clone();
        if let Err(error) = crate::settings::store::update_shared_preferences(&self.dirs, |prefs| {
            if is_session {
                prefs.active_selector = selector.clone();
            } else {
                prefs.default_model = default_model;
                prefs.default_thinking = default_thinking;
                prefs.active_selector.clear();
            }
            if !selector.is_empty() {
                prefs
                    .model_profiles
                    .entry(selector)
                    .or_default()
                    .thinking_level = Some(thinking);
            }
        }) {
            log::warn!("保存共享模型偏好失败：{error}");
        }
    }

    pub fn set_thinking(&mut self, value: String, cx: &mut Context<Self>) -> bool {
        let Some(level) = omp_core::model_catalog::canonical_thinking_level(&value)
            .filter(|level| omp_core::model_catalog::is_known_thinking_level(level))
        else {
            return false;
        };
        let options = self.thinking_options();
        if !options.is_empty()
            && !options.iter().any(|option| option.eq_ignore_ascii_case(&level))
        {
            return false;
        }
        let level = if options.is_empty() {
            level
        } else {
            omp_core::model_catalog::normalize_thinking_level(&level, &options)
        };
        self.thinking = level.clone();
        if let Some(task_id) = self.active_id.clone() {
            self.session_thinking_choices
                .insert(task_id.clone(), level.clone());
            self.session_thinking_touched.insert(task_id.clone(), true);
            self.actor.send(Command::SetThinking { task_id, level: level.clone() });
        } else {
            self.default_thinking = level.clone();
            self.welcome_thinking_touched = true;
        }
        let selector = if self.selected_model == "默认模型" {
            String::new()
        } else {
            self.selected_model.clone()
        };
        let set_default = self.active_id.is_none();
        let default_thinking = self.default_thinking.clone();
        if let Err(error) = crate::settings::store::update_shared_preferences(&self.dirs, |prefs| {
            if set_default {
                prefs.default_thinking = default_thinking;
            }
            if !selector.is_empty() {
                prefs
                    .model_profiles
                    .entry(selector)
                    .or_default()
                    .thinking_level = Some(level);
            }
        }) {
            log::warn!("保存共享模型偏好失败：{error}");
        }
        cx.notify();
        true
    }

    pub fn select_new_branch(&mut self, branch: String) {
        self.selected_branch = Some(branch);
        self.selected_branch_mode = crate::project_ops::WorktreeMode::New;
    }

    pub(crate) fn sync_selected_branch_mode(&mut self) {
        let current = self.git.current_branch.as_deref().or_else(|| {
            self.git
                .branches
                .iter()
                .find(|entry| entry.current)
                .map(|entry| entry.name.as_str())
        });
        self.selected_branch_mode = match self.selected_branch.as_deref() {
            Some(branch) if Some(branch) == current => {
                crate::project_ops::WorktreeMode::Current
            }
            Some(branch)
                if self
                    .git
                    .branches
                    .iter()
                    .any(|entry| entry.current && entry.name == branch) =>
            {
                crate::project_ops::WorktreeMode::Current
            }
            Some(branch) if self.git.branches.iter().any(|entry| entry.name == branch) => {
                crate::project_ops::WorktreeMode::Existing
            }
            Some(_) => crate::project_ops::WorktreeMode::New,
            None => crate::project_ops::WorktreeMode::Current,
        };
    }

    pub fn select_branch(&mut self, branch: String) {
        let existing = self
            .git
            .branches
            .iter()
            .any(|entry| entry.name == branch);
        self.selected_branch = Some(branch.clone());
        self.sync_selected_branch_mode();
        if existing {
            self.remember_last_branch(&branch);
        }
    }

    /// 新会话分支名校验（对齐 Tauri GitBranchPicker.validateBranchName）。
    pub fn validate_new_branch(&self, branch: &str) -> Result<(), String> {
        crate::project_ops::valid_branch(branch)?;
        if self
            .git
            .occupied_branches
            .iter()
            .any(|name| name == branch)
        {
            return Err(
                "该分支已在其他 worktree 中检出，不能重复检出；可先到 worktree 列表移除或换一个分支"
                    .into(),
            );
        }
        if self.git.branches.iter().any(|entry| entry.name == branch) {
            return Err(format!("分支已存在：{branch}"));
        }
        Ok(())
    }

    pub(crate) fn project_last_branch(&self) -> String {
        let Some(cwd) = self.active_cwd.as_deref() else {
            return String::new();
        };
        let project = self.project_home(cwd);
        let Ok(state) = omp_core::sidebar_state::ProjectsState::load(&self.dirs) else {
            return String::new();
        };
        let normalized = omp_core::worktree_owners::normalize_owner_path(&project);
        state
            .projects
            .iter()
            .find(|(key, _)| omp_core::worktree_owners::normalize_owner_path(key) == normalized)
            .and_then(|(_, meta)| meta.last_branch.clone())
            .unwrap_or_default()
    }

    pub(crate) fn remember_last_branch(&self, branch: &str) {
        let branch = branch.trim();
        if branch.is_empty() || self.is_remote_active() {
            return;
        }
        let Some(cwd) = self.active_cwd.as_deref() else {
            return;
        };
        let project = self.project_home(cwd);
        if project.trim().is_empty() {
            return;
        }
        let Ok(mut state) = omp_core::sidebar_state::ProjectsState::load(&self.dirs) else {
            return;
        };
        let normalized = omp_core::worktree_owners::normalize_owner_path(&project);
        let existing = state
            .projects
            .iter()
            .find(|(key, _)| omp_core::worktree_owners::normalize_owner_path(key) == normalized)
            .map(|(key, _)| key.clone());
        if let Some(key) = existing {
            if let Some(meta) = state.projects.get_mut(&key) {
                meta.last_branch = Some(branch.to_owned());
            }
        } else {
            let mut meta = omp_core::sidebar_state::ProjectMeta {
                path: project.clone(),
                r#type: "dev".into(),
                ..Default::default()
            };
            meta.last_branch = Some(branch.to_owned());
            state.projects.insert(project.clone(), meta);
            if !state
                .project_order
                .iter()
                .any(|path| omp_core::worktree_owners::normalize_owner_path(path) == normalized)
            {
                state.project_order.push(project);
            }
        }
        if let Err(error) = state.save(&self.dirs) {
            log::warn!("保存项目上次分支失败：{error}");
        }
    }

    /// 会话/项目路径 → 源项目路径：worktree 目录归到源仓库根。
    pub(crate) fn project_home(&self, path: &str) -> String {
        self.worktree_owners
            .lookup(path)
            .unwrap_or_else(|| path.to_string())
    }

    /// 对齐到 ProjectsState 里已登记项目的原始键（吸收分隔符/大小写/verbatim 差异）。
    pub(crate) fn registered_project_path(
        &self,
        state: &omp_core::sidebar_state::ProjectsState,
        path: &str,
    ) -> String {
        let normalized = omp_core::worktree_owners::normalize_owner_path(path);
        state
            .projects
            .keys()
            .find(|key| omp_core::worktree_owners::normalize_owner_path(key) == normalized)
            .cloned()
            .unwrap_or_else(|| path.to_string())
    }

    pub(crate) fn is_session_live(&self, id: &str) -> bool {
        self.running.get(id).copied().unwrap_or(false)
            || self.starting_sessions.contains(id)
            || self.alive.contains(id)
    }

    pub fn remember_worktree_owner(&mut self, worktree_path: &str, source_cwd: &str) {
        let source_cwd = self.project_home(source_cwd);
        let mut owners = omp_core::worktree_owners::WorktreeOwners::load(&self.dirs)
            .unwrap_or_else(|_| self.worktree_owners.clone());
        if owners.remember(worktree_path, &source_cwd) {
            if let Err(error) = owners.save(&self.dirs) {
                log::warn!("保存 worktree 归属账本失败：{error}");
            }
        }
        self.worktree_owners = owners;
    }

    pub fn begin_goal_edit(&mut self) {
        if self.goal_before_edit.is_none() {
            self.goal_before_edit = Some((self.draft_goal.clone(), self.goal_token_budget));
        }
    }
    pub fn commit_goal(&mut self, objective: Option<String>, goal_token_budget: Option<u32>) {
        self.draft_goal = objective.filter(|value| !value.trim().is_empty());
        self.goal_token_budget = if self.draft_goal.is_some() {
            goal_token_budget.filter(|value| *value > 0)
        } else {
            None
        };
        self.goal_before_edit = None;
        self.record_welcome_draft();
    }
    pub fn cancel_goal_edit(&mut self) {
        if let Some((objective, goal_token_budget)) = self.goal_before_edit.take() {
            self.draft_goal = objective;
            self.goal_token_budget = goal_token_budget;
        }
    }
    pub fn cancel_optimize(&mut self) {
        if let Some(cancel) = &self.optimizing {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        }
        self.optimizing = None;
    }

    /// 当前激活项目是否为远程项目（键形如 `remote:<hostId>:<workspace>`）。
    pub fn is_remote_active(&self) -> bool {
        self.active_cwd.as_deref().is_some_and(|cwd| {
            cwd.starts_with(omp_core::sidebar_state::REMOTE_PROJECT_PREFIX)
        })
    }

    /// 同步刷新当前工作区的 git 探测；同一工作区命中缓存时不重复跑 git 子进程。
    pub fn refresh_git(&mut self) {
        if !self.is_remote_active() {
            if let (Some(cwd), Some((cached_cwd, cached))) =
                (&self.active_cwd, &self.git_cache)
            {
                if cached_cwd == cwd {
                    let inspection = cached.clone();
                    self.git_pending = None;
                    self.apply_git_inspection(inspection);
                    return;
                }
            }
        }
        self.refresh_git_force();
    }

    /// 强制重跑 git 探测并更新缓存（分支操作/工作树变更后调用）。
    pub fn refresh_git_force(&mut self) {
        let cwd = self.active_cwd.clone();
        // 远程项目的工作区不在本机，跳过本地 git 探测避免把无效路径当本机仓库。
        let inspection = if self.is_remote_active() {
            Default::default()
        } else {
            cwd.as_deref()
                .map(crate::project_ops::inspect_git)
                .unwrap_or_default()
        };
        if let Some(cwd) = cwd {
            self.git_cache = Some((cwd, inspection.clone()));
        }
        self.git_pending = None;
        self.apply_git_inspection(inspection);
    }

    /// 会话切换热路径：命中缓存立即应用，未命中交给后台线程，tick 回填后刷新界面。
    pub(crate) fn refresh_git_async(&mut self, cx: &mut Context<Self>) {
        if self.is_remote_active() {
            self.git_pending = None;
            self.apply_git_inspection(Default::default());
            return;
        }
        let Some(cwd) = self.active_cwd.clone() else {
            self.git_pending = None;
            self.apply_git_inspection(Default::default());
            return;
        };
        if let Some((cached_cwd, cached)) = &self.git_cache {
            if cached_cwd == &cwd {
                let inspection = cached.clone();
                self.git_pending = None;
                self.apply_git_inspection(inspection);
                return;
            }
        }
        if self
            .git_pending
            .as_ref()
            .is_some_and(|(pending, _)| pending == &cwd)
        {
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let probe_cwd = cwd.clone();
        std::thread::spawn(move || {
            let _ = sender.send(crate::project_ops::inspect_git(&probe_cwd));
        });
        self.git_pending = Some((cwd, receiver));
        // 未命中缓存时先清空旧工作区的分支，避免把上一个项目的分支显示成当前会话的。
        self.apply_git_inspection(Default::default());
        cx.notify();
    }

    /// 把探测结果落到 git / selected_branch（同步、缓存与后台回填共用）。
    pub(crate) fn apply_git_inspection(&mut self, inspection: crate::project_ops::GitInspection) {
        self.git = inspection;
        let current = self
            .git
            .current_branch
            .clone()
            .or_else(|| {
                self.git
                    .branches
                    .iter()
                    .find(|branch| branch.current)
                    .map(|branch| branch.name.clone())
            });
        self.selected_branch = if self.active_id.is_none() && !self.is_remote_active() {
            let stored = self.project_last_branch();
            crate::project_ops::resolve_new_session_branch(
                &self.git.branches,
                current.as_deref(),
                &stored,
                &self.git.occupied_branches,
            )
        } else {
            current
        };
        self.sync_selected_branch_mode();
    }

    pub fn personas(&self) -> Vec<(String, String)> {
        let Ok(root) = self.dirs.data_dir().join("ompdesktop").canonicalize() else {
            return Vec::new();
        };
        let Ok(state) = omp_core::prompt_data::load_personas(&root) else {
            return Vec::new();
        };
        state
            .get("personas")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|persona| {
                persona.get("enabled").and_then(serde_json::Value::as_bool) != Some(false)
            })
            .filter_map(|persona| {
                Some((
                    persona.get("id")?.as_str()?.to_owned(),
                    persona.get("name")?.as_str()?.to_owned(),
                ))
            })
            .collect()
    }

    pub fn persona_label(&self) -> String {
        let selected = if self.draft_persona.is_empty() {
            &self.effective_persona
        } else {
            &self.draft_persona
        };
        let effective;
        let id = if self.active_id.is_some() {
            effective = self.effective_persona_id();
            effective.as_str()
        } else {
            selected
        };
        if id.is_empty() {
            return "人格".into();
        }
        self.personas()
            .into_iter()
            .find(|(persona, _)| persona == id)
            .map(|(_, name)| format!("{name} ({id})"))
            .unwrap_or_else(|| id.to_owned())
    }

    pub fn active_fast_mode(&self) -> bool {
        self.active_id
            .as_ref()
            .and_then(|id| self.fast_modes.get(id))
            .copied()
            .unwrap_or(false)
    }

    /// 请求切换极速模式：记录待提示，等 RPC 回包后由 [`Update::FastMode`] 弹提示。
    pub fn request_fast_mode(&mut self, enabled: bool) {
        if let Some(task_id) = self.active_id.clone() {
            self.pending_fast_toast = Some(enabled);
            self.actor.send(Command::SetFastMode { task_id, enabled });
        }
    }

    /// 低优先级模式菜单项数据：(当前开合, 作用域提示)；仅 omp 上报当前模型支持时才有值。
    pub fn active_slow_mode(&self) -> Option<(bool, &'static str)> {
        let id = self.active_id.as_ref()?;
        if !self.slow_supported.get(id).copied().unwrap_or(false) {
            return None;
        }
        let scope = self.slow_scopes.get(id).map(String::as_str).unwrap_or("session");
        Some((
            self.slow_modes.get(id).copied().unwrap_or(false),
            crate::welcome_state::slow_mode_tip(scope),
        ))
    }

    pub fn thinking_options(&self) -> Vec<String> {
        self.levels_for_model(&self.selected_model)
    }

    pub fn thinking_options_for(&self, selector: &str) -> Vec<String> {
        let selector = if selector.trim().is_empty() {
            self.selected_model.as_str()
        } else {
            selector.trim()
        };
        self.levels_for_model(selector)
    }

    pub fn accept_completion(&mut self, index: usize, cx: &mut Context<Self>) {
        let selected = self.completion.value_at(index).map(str::to_owned);
        let is_file = matches!(self.completion, crate::welcome_state::WelcomeCompletion::File { .. });
        self.completion_epoch += 1;
        let Some(item) = selected else {
            self.completion = crate::welcome_state::WelcomeCompletion::None;
            cx.notify();
            return;
        };
        let replacement = if is_file {
            format!("@{item} ")
        } else {
            item
        };
        if let Some(input) = &self.composer {
            let state = input.read(cx);
            let current = state.value().to_string();
            let cursor = state.cursor();
            let (next, cursor) =
                crate::welcome_state::accept_completion(&current, cursor, &replacement);
            self.pending_cursor = Some(cursor);
            self.set_draft(next, cx);
        }
        self.completion = crate::welcome_state::WelcomeCompletion::None;
        self.completion_scroll.scroll_to_item(0);
        cx.notify();
    }

    pub fn move_completion(&mut self, delta: isize, cx: &mut Context<Self>) {
        let mut next = self.completion.index();
        crate::welcome_state::move_selection(&mut next, self.completion.len(), delta);
        self.completion.set_index(next);
        self.completion_scroll.scroll_to_item(next);
        cx.notify();
    }

    pub fn close_completion(&mut self, cx: &mut Context<Self>) {
        let was_open = !self.completion.is_none();
        self.completion_epoch += 1;
        self.completion = crate::welcome_state::WelcomeCompletion::None;
        if was_open {
            cx.notify();
        }
    }

    /// 补全菜单打开时由捕获阶段拦截 Up/Down/Enter；返回 true 表示已消费。
    pub fn completion_key_move(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if !self.completion_key_active(cx) {
            return false;
        }
        self.move_completion(delta, cx);
        true
    }

    pub fn completion_key_accept(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.completion_key_active(cx) {
            return false;
        }
        let index = self.completion.index();
        self.accept_completion(index, cx);
        true
    }

    pub(crate) fn completion_key_active(&self, cx: &Context<Self>) -> bool {
        if self.palette_open || self.history_picker.is_some() || self.completion.is_none() {
            return false;
        }
        !self
            .composer
            .as_ref()
            .is_some_and(|input| input.read(cx).is_composing())
    }

    pub fn update_completion(&mut self, cx: &mut Context<Self>) {
        self.update_completion_in(cx, crate::welcome_state::FILE_MENTION_DEBOUNCE_MS);
    }

    pub fn update_completion_in(&mut self, cx: &mut Context<Self>, debounce_ms: u64) {
        let Some(input) = &self.composer else {
            return;
        };
        let (text, cursor) = {
            let state = input.read(cx);
            (state.value().to_string(), state.cursor())
        };
        let cwd = self.active_cwd.clone().unwrap_or_default();
        if cwd != self.completion_cwd {
            self.close_completion(cx);
            self.completion_cwd = cwd.clone();
        }
        // 欢迎页尚无 active 会话时用预热会话上报的命令，避免技能清单缺失。
        let session_id = self
            .active_id
            .as_deref()
            .or_else(|| self.prewarm.as_ref().map(|prewarm| prewarm.id.as_str()));
        let reported = session_id
            .and_then(|id| self.transcripts.get(id))
            .map(|transcript| transcript.available_commands.clone())
            .unwrap_or_default();
        let commands = crate::welcome_state::merged_slash_commands(&reported);
        let before = text[..cursor.min(text.len())].to_owned();
        let slash = crate::welcome_state::slash_context(&before);
        let file = crate::welcome_state::file_context(&before);
        if slash.is_some() || file.is_none() || crate::welcome_state::is_remote_project_root(&cwd) {
            self.completion = crate::welcome_state::completion_with_commands(
                &text,
                cursor,
                &commands,
                |query| match cwd.is_empty() {
                    true => crate::welcome_state::search_files(
                        query,
                        crate::welcome_state::FILE_MENTION_MAX_ITEMS,
                    ),
                    false => crate::welcome_state::search_files_in(
                        std::path::Path::new(&cwd),
                        query,
                        crate::welcome_state::FILE_MENTION_MAX_ITEMS,
                    ),
                },
            );
            self.completion_epoch += 1;
            self.completion_scroll.scroll_to_item(0);
            cx.notify();
            return;
        }
        let query = file.map(|(_, query)| query).unwrap_or_default().to_owned();
        self.completion_epoch += 1;
        let epoch = self.completion_epoch;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(debounce_ms))
                .await;
            let root = if cwd.is_empty() {
                None
            } else {
                Some(std::path::PathBuf::from(&cwd))
            };
            let files = blocking_task(cx, move || {
                root.map(|root| {
                    crate::welcome_state::search_files_in(
                        &root,
                        &query,
                        crate::welcome_state::FILE_MENTION_MAX_ITEMS,
                    )
                })
                .unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            if let Some(entity) = weak.upgrade() {
                let _ = entity.update(cx, |this, cx| {
                    if this.completion_epoch == epoch
                        && this.active_cwd.clone().unwrap_or_default() == cwd
                    {
                        this.completion = crate::welcome_state::completion_with_commands(
                            &text,
                            cursor,
                            &commands,
                            |_| files.clone(),
                        );
                        this.completion_scroll.scroll_to_item(0);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
    pub(crate) fn merge_session_catalog(&mut self, mut disk: Vec<SessionMeta>) -> bool {
        disk.retain(|session| !self.is_hidden_prewarm_session(&session.id));
        self.pending_sessions
            .retain(|id, _| !disk.iter().any(|session| &session.id == id));
        disk.extend(self.pending_sessions.values().cloned());
        let previous = std::mem::replace(&mut self.sessions, disk);
        previous != self.sessions
    }
}
