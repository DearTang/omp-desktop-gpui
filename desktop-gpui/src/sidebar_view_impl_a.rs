use super::*;
use super::events::*;
use super::schedule::*;

impl SidebarView {
    pub fn new(
        workbench: Entity<Workbench>,
        settings: Entity<crate::settings::state::SettingsState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let t_new = std::time::Instant::now();
        let weak = cx.weak_entity();
        SIDEBAR_VIEW.with(|cell| *cell.borrow_mut() = Some(weak));
        let dirs = workbench.read(cx).dirs.clone();
        let values = settings.read(cx).values.clone();
        let (mut model, error) = match ProjectsState::load(&dirs) {
            Ok(state) => (
                SidebarModel::from_state(state, workbench.read(cx).sessions.clone()),
                None,
            ),
            Err(error) => (SidebarModel::default(), Some(error)),
        };
        model.refresh_filters(&dirs);
        let view = View::from(model.state.sidebar_view);
        let subscription = cx.subscribe(
            &settings,
            |this: &mut Self,
             _,
             event: &crate::settings::state::SettingsEvent,
             cx: &mut Context<Self>| {
                if let crate::settings::state::SettingsEvent::RunAutoSwitch(id) = event {
                    this.workbench.update(cx, |workbench, _| {
                        workbench
                            .actor
                            .send(crate::session_actor::Command::RunAutoSwitch(id.clone()));
                    });
                }
                this.usage_open = this.settings.read(cx).values.usage_visible;
                this.usage_hide_details = this.settings.read(cx).values.usage_hide_details;
                this.usage_theme = if this.settings.read(cx).values.usage_theme == "compact" {
                    UsageTheme::Compact
                } else {
                    UsageTheme::Classic
                };
                let (enabled, minutes) = {
                    let settings = this.settings.read(cx);
                    (
                        settings.values.ask_timeout_enabled,
                        settings.values.ask_timeout_minutes,
                    )
                };
                let (mode, smart_plan, fast_mode_feature) = {
                    let settings = this.settings.read(cx);
                    (
                        settings.values.chat_mode.clone(),
                        settings.values.smart_plan_enabled,
                        settings.values.fast_mode_feature_enabled,
                    )
                };
                let (reliability, autoswitch) = {
                    let settings = this.settings.read(cx);
                    (
                        settings.values.reliability.clone(),
                        settings.autoswitch.clone(),
                    )
                };
                let workspace = this
                    .workbench
                    .read(cx)
                    .active_cwd
                    .clone()
                    .unwrap_or_default();
                this.workbench.update(cx, |workbench, cx| {
                    workbench.sync_ask_timeout_settings(enabled, minutes);
                    workbench.sync_default_settings(mode, smart_plan, fast_mode_feature);
                    workbench
                        .actor
                        .send(crate::session_actor::Command::SyncReliability {
                            settings: reliability,
                            autoswitch,
                        });
                    cx.notify();
                });
                this.settings
                    .update(cx, |settings, cx| settings.set_workspace(workspace, cx));
                let dirs = this.workbench.read(cx).dirs.clone();
                match ProjectsState::load(&dirs) {
                    Ok(state) => {
                        this.model.state = state;
                        this.model.refresh_filters(&dirs);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            },
        );
        let _ = crate::management::reap_interrupted_runs(&dirs);
        log::info!("启动计时：SidebarView::new {}ms", t_new.elapsed().as_millis());
        Self {
            workbench,
            settings,
            _settings_subscription: Some(subscription),
            model,
            view,
            filter: Filter::All,
            error,
            panel: Panel::None,
            confirm: None,
            input_dialog: None,
            expanded: HashSet::new(),
            batch: false,
            selected: HashSet::new(),
            usage_open: values.usage_visible,
            usage_hide_details: values.usage_hide_details,
            usage_dim: UsageDim::Models,
            usage_theme: if values.usage_theme == "compact" {
                UsageTheme::Compact
            } else {
                UsageTheme::Classic
            },
            usage: None,
            usage_error: None,
            usage_loading: false,
            last_usage: Instant::now() - Duration::from_secs(30),
            notice: None,
            search_input: None,
            name_input: None,
            project_kind: "dev".into(),
            project_tags: Vec::new(),
            project_extra_dirs: Vec::new(),
            pending_pick: None,
            worktrees: Vec::new(),
            worktree_error: None,
            worktree_cwd: None,
            expert_teams: Vec::new(),
            tags_input: None,
            dialog_input: None,
            pending_project: None,
            pending_usage: false,
            pending_input_reset: false,
            usage_receiver: None,
            search_subscription: None,
            recycle_kind: RecycleKind::All,
            recycle_project: None,
            recycle_query: String::new(),
            recycle_search_input: None,
            recycle_search_subscription: None,
            management: ManagementPanels::default(),
            perf: None,
            perf_receiver: None,
            last_perf: Instant::now() - Duration::from_secs(30),
            context_menu: None,
            context_menu_seq: 0,
            batch_scope: None,
            list_scroll: ScrollHandle::new(),
            located: None,
            located_at: None,
            pending_scroll: None,
            sync: SyncPanelState {
                status: None,
                hosts: Vec::new(),
                sessions: Vec::new(),
                local_id: None,
                remote_id: None,
                error: None,
            },
            sync_receiver: None,
            sync_busy: false,
        }
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        let (dirs, active_cwd) = {
            let workbench = self.workbench.read(cx);
            (workbench.dirs.clone(), workbench.active_cwd.clone())
        };
        if let Err(error) = self.model.state.save(&dirs) {
            self.error = Some(error);
        } else {
            crate::app_ui_actions::sync_cross_session_config_from_dirs(&dirs, active_cwd.as_deref());
        }
        cx.notify();
    }

    pub(super) fn sync_usage(&mut self, cx: &mut Context<Self>) {
        let visible = self.usage_open;
        let theme = match self.usage_theme {
            UsageTheme::Classic => "classic",
            UsageTheme::Compact => "compact",
        };
        self.settings
            .update(cx, |settings, cx| settings.sync_usage(visible, theme, cx));
    }

    pub(super) fn status(&self, id: &str, cx: &Context<Self>) -> (bool, bool) {
        let wb = self.workbench.read(cx);
        (
            wb.running.get(id).copied().unwrap_or(false),
            wb.is_abnormal_session(id),
        )
    }

    pub(super) fn run_state(&self, id: &str, cx: &Context<Self>) -> SessionRunState {
        let wb = self.workbench.read(cx);
        if wb.running.get(id).copied().unwrap_or(false) {
            SessionRunState::Running
        } else if wb.is_abnormal_session(id) {
            SessionRunState::Failed
        } else if wb.alive.contains(id)
            && wb.transcripts.get(id).is_some_and(|transcript| {
                transcript
                    .messages
                    .iter()
                    .any(|message| message.role == "assistant")
            })
        {
            // 绿/黄点只属于存活会话；停止后进程已退，不能再留点。
            SessionRunState::Done
        } else {
            SessionRunState::Stopped
        }
    }

    pub(super) fn visible_tasks(
        &self,
        group: &crate::sidebar_model::ProjectGroup,
        cx: &Context<Self>,
    ) -> Vec<omp_core::catalog::SessionMeta> {
        let mut tasks: Vec<_> = group
            .tasks
            .iter()
            .filter(|task| {
                self.model.search.trim().is_empty()
                    || format!(
                        "{} {} {}",
                        self.model.session_title(task),
                        task.cwd,
                        task.model
                    )
                    .to_lowercase()
                    .contains(&self.model.search.trim().to_lowercase())
            })
            .filter(|task| match self.filter {
                Filter::All => true,
                Filter::Busy => self.status(&task.id, cx).0,
                Filter::Idle => {
                    let (running, failed) = self.status(&task.id, cx);
                    !running && !failed
                }
                Filter::Failed => self.status(&task.id, cx).1,
            })
            .cloned()
            .collect();
        tasks.sort_by(|a, b| {
            self.model
                .state
                .pinned_sessions
                .get(&b.id)
                .copied()
                .unwrap_or(false)
                .cmp(
                    &self
                        .model
                        .state
                        .pinned_sessions
                        .get(&a.id)
                        .copied()
                        .unwrap_or(false),
                )
                .then_with(|| b.modified.total_cmp(&a.modified))
        });
        tasks
    }

    pub(super) fn open_session(&mut self, task: &omp_core::catalog::SessionMeta, cx: &mut Context<Self>) {
        self.workbench
            .update(cx, |wb, cx| wb.open_session(task, cx));
        // 侧栏不观察 workbench，需主动重绘，否则高亮要等下一次 tick 才切换。
        cx.notify();
    }

    /// 关闭定时任务弹窗时清掉编辑草稿、执行记录视图与输入订阅，下次打开回到列表态。
    pub(super) fn reset_schedule_panels_if_closed(&mut self) {
        if matches!(self.panel, Panel::Schedules) {
            return;
        }
        self.management.editor = None;
        self.management.history_for = None;
        self.management.task_tab = TaskTab::Schedules;
        self.management.idle_page = 0;
        self.management.idle_history = false;
        self.management.idle_history_page = 0;
        self.management.idle_result_for = None;
        self.management.optimizing = false;
        self.management.model_query.clear();
        self.management.model_picker_active = None;
        self.management.model_search = None;
        self.management.input_subscriptions.clear();
        self.management.inputs.clear();
        self.management.prompt = None;
    }

    pub(super) fn refresh_worktrees(&mut self, cwd: String, cx: &Context<Self>) {
        self.worktree_cwd = Some(cwd.clone());
        match crate::project_ops::list_worktrees(&cwd) {
            Ok(mut worktrees) => {
                let sessions = self.model.sessions.clone();
                let wb = self.workbench.read(cx);
                for worktree in &mut worktrees {
                    let path = omp_core::worktree_owners::normalize_owner_path(
                        &worktree.path.to_string_lossy(),
                    );
                    worktree.session_count = Some(
                        sessions
                            .iter()
                            .filter(|task| {
                                omp_core::worktree_owners::normalize_owner_path(&task.cwd) == path
                                    && wb.is_session_live(&task.id)
                            })
                            .count() as i64,
                    );
                }
                self.worktrees = worktrees;
                self.worktree_error = None;
            }
            Err(error) => {
                self.worktrees.clear();
                self.worktree_error = Some(error);
            }
        }
    }

    pub(super) fn live_worktree_sessions(&self, path: &std::path::Path, cx: &Context<Self>) -> usize {
        let normalized = omp_core::worktree_owners::normalize_owner_path(&path.to_string_lossy());
        let wb = self.workbench.read(cx);
        self.model
            .sessions
            .iter()
            .filter(|task| {
                omp_core::worktree_owners::normalize_owner_path(&task.cwd) == normalized
                    && wb.is_session_live(&task.id)
            })
            .count()
    }

    pub(super) fn task_belongs_to_project(&self, task_cwd: &str, project: &str) -> bool {
        let owner = self.model.owner_path(task_cwd);
        omp_core::worktree_owners::normalize_owner_path(&owner)
            == omp_core::worktree_owners::normalize_owner_path(project)
    }

    pub(super) fn worktree_panel(
        &mut self,
        cwd: String,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let refresh = MyButton::new("worktree-refresh")
            .label("刷新")
            .small()
            .on_click({
                let weak = weak.clone();
                move |_, cx| weak_emit(&weak, SidebarEvent::WorktreeRefresh, cx)
            });
        let mut body = div()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .child("工作树"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .truncate()
                                    .child(cwd.clone()),
                            ),
                    )
                    .child(refresh),
            );
        if let Some(error) = self.worktree_error.clone() {
            body = body.child(
                div()
                    .id("worktree-error")
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error),
            );
        } else if self.worktrees.is_empty() {
            body = body.child(
                div()
                    .id("worktree-empty")
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("当前目录没有可列出的工作树"),
            );
        }
        let rows: Vec<my_gpui_kit::AnyElement> = self
            .worktrees
            .iter()
            .enumerate()
            .map(|(index, worktree)| {
                let badges = crate::sidebar_actions::worktree_badges(worktree);
                let head: String = worktree.head.chars().take(12).collect();
                let path = worktree.path.to_string_lossy().to_string();
                let badge_elements: Vec<my_gpui_kit::AnyElement> = badges
                    .iter()
                    .map(|badge| {
                        let tone = match badge.as_str() {
                            "有未提交修改" | "锁定" => my_gpui_kit::MyTone::Danger,
                            "主检出" => my_gpui_kit::MyTone::Info,
                            "可清理" => my_gpui_kit::MyTone::Success,
                            _ => my_gpui_kit::MyTone::Neutral,
                        };
                        my_gpui_kit::MyBadge::new()
                            .label(badge.clone())
                            .tone(tone)
                            .into_any_element()
                    })
                    .collect();
                let reveal = MyButton::new(format!("worktree-reveal-{index}"))
                    .label("打开目录")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::WorktreeReveal(index), cx)
                    });
                let enter = MyButton::new(format!("worktree-enter-{index}"))
                    .label("进入会话")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::WorktreeEnter(index), cx)
                    });
                let remove = MyButton::new(format!("worktree-remove-{index}"))
                    .label("移除")
                    .small()
                    .danger()
                    .disabled(worktree.is_main || !worktree.managed)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::WorktreeRemove(index), cx)
                    });
                div()
                    .id(format!("worktree-row-{index}"))
                    .test_support()
                    .p_2()
                    .border_1()
                    .border_color(p.border_subtle)
                    .rounded(px(8.0))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(path),
                            )
                            .children(badge_elements),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!("HEAD {head}")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(reveal)
                            .child(enter)
                            .child(remove),
                    )
                    .into_any_element()
            })
            .collect();
        body = body.children(rows);
        if self
            .worktrees
            .iter()
            .any(|worktree| !worktree.is_main && !worktree.managed)
        {
            body = body.child(
                div()
                    .id("worktree-unmanaged-hint")
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("只有 ~/.omp/wt 下的工作树可以在这里移除；其他路径属于你在别处创建的检出，仅作展示。"),
            );
        }
        body.into_any_element()
    }

    /// 「使用统计」入口：刷新侧栏用量并跳到设置的用量页（omp desktop 行为）。
    pub fn open_usage_page(&mut self, cx: &mut Context<Self>) {
        self.on_event(SidebarEvent::OpenUsagePage, cx);
    }

    pub fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if matches!(panel, Panel::Flows) {
            self.workbench.update(cx, |wb, cx| {
                wb.flow_open = true;
                cx.notify();
            });
            self.panel = Panel::None;
            self.reset_schedule_panels_if_closed();
            cx.notify();
            return;
        }
        self.panel = panel;
        self.reset_schedule_panels_if_closed();
        if let Panel::Worktree(cwd) = &self.panel {
            let cwd = cwd.clone();
            self.refresh_worktrees(cwd, cx);
        }
        if matches!(self.panel, Panel::Sync(_)) {
            self.refresh_sync(cx);
        }
        if let Panel::Prompt(cwd) = &self.panel {
            let cwd = cwd.clone();
            self.settings.update(cx, |settings, cx| {
                settings.jump_to_field("model.prompts.prompts".into(), cx);
                settings.set_workspace(cwd, cx);
            });
        }
        if matches!(self.panel, Panel::Schedules | Panel::Flows) {
            self.load_management(cx);
        }
        cx.notify();
    }

    pub(super) fn new_session(&mut self, cx: &mut Context<Self>) {
        self.pending_input_reset = true;
        let cwd = self
            .model
            .state
            .projects
            .iter()
            .find(|(_, meta)| meta.remote.is_none() && meta.archived_at.is_none())
            .map(|(path, _)| path.clone());
        if let Some(cwd) = cwd {
            if let Some(meta) = self.model.state.projects.get_mut(&cwd) {
                meta.archived_at = None;
            }
            self.save(cx);
            self.workbench
                .update(cx, |wb, cx| wb.show_welcome(Some(cwd), cx));
        } else {
            self.input_dialog = Some(InputDialog {
                title: "新建项目与会话".into(),
                value: String::new(),
                target: InputTarget::NewProject,
            });
        }

        self.pending_input_reset = true;
        cx.notify();
    }

    pub(super) fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.batch_scope = None;
        let dirs = self.workbench.read(cx).dirs.clone();
        let result = self.model.set_view(&dirs, view.mode());
        self.persist_model(result, cx);
    }

    pub(super) fn is_group_collapsed(&self, cwd: &str) -> bool {
        self.model
            .state
            .collapsed_groups
            .get(cwd)
            .copied()
            .unwrap_or(false)
    }

    /// 当前视图下是否已全部收起（决定「全部收起 / 全部展开」按钮的图标与语义）。
    pub fn fold_all_collapsed(&self) -> bool {
        match self.view {
            View::Project => {
                let groups = self.model.groups();
                !groups.is_empty()
                    && groups
                        .iter()
                        .all(|group| self.is_group_collapsed(&group.cwd))
            }
            View::Tag => {
                let tags = self.model.tag_groups();
                !tags.is_empty()
                    && tags.iter().all(|group| {
                        self.model
                            .state
                            .collapsed_tags
                            .get(&group.tag)
                            .copied()
                            .unwrap_or(false)
                    })
            }
            View::Time => false,
        }
    }

    /// 全部收起 / 全部展开：按视图作用于项目分组或标签分组（标签视图两层一起收放）。
    pub(super) fn toggle_fold_all(&mut self, cx: &mut Context<Self>) {
        let collapse = !self.fold_all_collapsed();
        let (cwds, tags) = match self.view {
            View::Project => (
                self.model
                    .groups()
                    .into_iter()
                    .map(|group| group.cwd)
                    .collect::<Vec<_>>(),
                Vec::new(),
            ),
            View::Tag => {
                let groups = self.model.tag_groups();
                let mut cwds = Vec::new();
                let mut tags = Vec::new();
                for group in groups {
                    tags.push(group.tag);
                    cwds.extend(group.projects.into_iter().map(|item| item.cwd));
                }
                (cwds, tags)
            }
            View::Time => return,
        };
        if cwds.is_empty() && tags.is_empty() {
            return;
        }
        for cwd in &cwds {
            self.model
                .state
                .collapsed_groups
                .insert(cwd.clone(), collapse);
        }
        for tag in &tags {
            self.model
                .state
                .collapsed_tags
                .insert(tag.clone(), collapse);
        }
        if collapse {
            for cwd in &cwds {
                self.expanded.remove(cwd);
            }
        }
        self.save(cx);
    }

    /// 定位当前会话：展开所属分组（及「显示更多」/ 标签组）并滚到那一行，1.4 秒脉冲高亮。
    pub(super) fn locate_active(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.workbench.read(cx).active_id.clone() else {
            self.notice = Some("当前没有活动会话".into());
            cx.notify();
            return;
        };
        let Some(target_group) = self
            .model
            .groups()
            .into_iter()
            .find(|group| group.tasks.iter().any(|task| task.id == target))
        else {
            self.notice = Some("当前会话不在侧栏列表中（可能已归档或尚未落盘）".into());
            cx.notify();
            return;
        };
        match self.view {
            View::Time => {
                let index = self
                    .model
                    .time_entries()
                    .iter()
                    .position(|(_, task)| task.id == target);
                if index.is_some_and(|index| index >= 30) {
                    self.expanded.insert("time".into());
                }
            }
            View::Tag => {
                let tags: Vec<String> = self
                    .model
                    .tag_groups()
                    .into_iter()
                    .filter(|group| {
                        group
                            .projects
                            .iter()
                            .any(|item| item.cwd == target_group.cwd)
                    })
                    .map(|group| group.tag)
                    .collect();
                for tag in tags {
                    self.model.state.collapsed_tags.insert(tag, false);
                }
                self.model
                    .state
                    .collapsed_groups
                    .insert(target_group.cwd.clone(), false);
                self.expanded.insert(target_group.cwd.clone());
            }
            View::Project => {
                self.model
                    .state
                    .collapsed_groups
                    .insert(target_group.cwd.clone(), false);
                if target_group.tasks.len() > 6 {
                    self.expanded.insert(target_group.cwd.clone());
                }
            }
        }
        self.pending_scroll = Some(target.clone());
        self.located = Some(target);
        self.located_at = Some(Instant::now());
        self.save(cx);
        cx.notify();
        let entity = cx.entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1400))
                .await;
            entity.update(cx, |this, cx| {
                this.located = None;
                this.located_at = None;
                cx.notify();
            })
        })
        .detach();
    }

    pub(super) fn edit_project(&mut self, cwd: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.model.project_name(&cwd);
        let meta = self.model.state.projects.get(&cwd);
        let kind = meta
            .map(|meta| meta.business_type().to_string())
            .unwrap_or_else(|| "dev".into());
        let project_tags = meta.map(|meta| meta.normalized_tags()).unwrap_or_default();
        let extra_dirs = meta
            .map(|meta| meta.normalized_extra_dirs())
            .unwrap_or_default();
        let name_input: Entity<my_gpui_kit::component::input::InputState> =
            window.use_keyed_state("project-name-input", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            });
        let tags_input: Entity<my_gpui_kit::component::input::InputState> =
            window.use_keyed_state("project-tags-input", cx, |window, cx| {
                my_gpui_kit::component::input::InputState::new(window, cx)
            });
        name_input.update(cx, |input, cx| input.set_value(name, window, cx));
        tags_input.update(cx, |input, cx| input.set_value("", window, cx));
        self.name_input = Some(name_input);
        self.tags_input = Some(tags_input);
        self.project_kind = kind;
        self.project_tags = project_tags;
        self.project_extra_dirs = extra_dirs;
        self.pending_pick = None;
        let dirs = self.workbench.read(cx).dirs.clone();
        self.expert_teams = omp_core::expert_teams::list_expert_teams(&dirs, Some(&cwd));
        self.panel = Panel::Project(cwd);
        cx.notify();
    }

    pub(super) fn save_project(&mut self, cwd: String, cx: &mut Context<Self>) {
        let read = |input: &Option<Entity<my_gpui_kit::component::input::InputState>>| {
            input
                .as_ref()
                .map(|input| my_gpui_kit::input_state::value(input, cx))
        };
        let Some(name) = read(&self.name_input) else {
            return;
        };
        let kind = match crate::sidebar_actions::validate_project_kind(&self.project_kind) {
            Ok(kind) => kind,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let query = read(&self.tags_input).unwrap_or_default();
        let mut tags = self.project_tags.clone();
        for tag in crate::sidebar_actions::split_tag_input(&query) {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        if extra_dirs_blocked(&self.project_extra_dirs) {
            self.error = Some("附加目录不可用，无法保存".into());
            cx.notify();
            return;
        }
        let conflict = crate::sidebar_actions::project_name_conflict(
            &self.model.state.projects,
            &cwd,
            &name,
        );
        let state = &mut self.model.state;
        state.workspace_aliases.remove(&cwd);
        let meta = state
            .projects
            .entry(cwd.clone())
            .or_insert_with(|| ProjectMeta {
                path: cwd.clone(),
                ..Default::default()
            });
        crate::sidebar_actions::apply_project_settings(
            meta,
            &name,
            &kind,
            &tags,
            &self.project_extra_dirs,
        );
        for paths in state.tag_project_order.values_mut() {
            paths.retain(|path| path != &cwd);
        }
        state.tag_project_order.retain(|_, paths| !paths.is_empty());
        for tag in &tags {
            let order = state.tag_project_order.entry(tag.clone()).or_default();
            order.retain(|path| path != &cwd);
            order.push(cwd.clone());
            if !state.tag_order.contains(tag) {
                state.tag_order.push(tag.clone());
            }
        }
        state
            .tag_order
            .retain(|tag| state.tag_project_order.contains_key(tag));
        self.error = None;
        self.notice = conflict;
        self.panel = Panel::None;
        self.save(cx);
    }

    pub(super) fn cycle_label(&mut self, id: &str, project: bool, cx: &mut Context<Self>) {
        let colors = [
            None,
            Some(LabelColor::Red),
            Some(LabelColor::Orange),
            Some(LabelColor::Amber),
            Some(LabelColor::Green),
            Some(LabelColor::Teal),
            Some(LabelColor::Blue),
            Some(LabelColor::Violet),
            Some(LabelColor::Pink),
        ];
        let current = self.model.label_color(id, project);
        let next = colors
            .iter()
            .skip_while(|color| **color == current)
            .nth(1)
            .copied()
            .unwrap_or(None);
        let dirs = self.workbench.read(cx).dirs.clone();
        let result = self.model.set_label(&dirs, id, project, next);
        self.persist_model(result, cx);
    }

    pub(super) fn persist_model(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => self.error = None,
            Err(error) => self.error = Some(format!("保存侧栏状态失败：{error}")),
        }
        cx.notify();
    }

    pub(super) fn start_sync(&mut self, request: SyncRequest, cx: &mut Context<Self>) {
        if self.sync_busy {
            return;
        }
        let dirs = self.workbench.read(cx).dirs.clone();
        let status = omp_core::session_sync::status(&dirs);
        let hosts = omp_core::remote_host::load().map(|file| file.hosts);
        self.sync.error = match (&status, &hosts) {
            (Err(error), _) => Some(error.clone()),
            (_, Err(error)) => Some(format!("读取远程主机失败：{error}")),
            _ => None,
        };
        self.sync.status = status.ok();
        self.sync.hosts = hosts.unwrap_or_default();
        if let Some(status) = &self.sync.status {
            if !status.configured || !status.key_set || !status.enabled {
                self.sync.error =
                    Some("同步凭据未配置完整（需要 relay、设备凭据与同步密钥）".into());
            }
        }
        if self.sync.error.is_some() {
            cx.notify();
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        self.sync_receiver = Some(receiver);
        self.sync_busy = true;
        cx.background_executor()
            .spawn(async move {
                let result = match request {
                    SyncRequest::Refresh => {
                        omp_core::session_sync::list_sessions(&dirs).map(SyncResponse::Sessions)
                    }
                    SyncRequest::Push { file, cwd } => {
                        omp_core::session_sync::push_session(&dirs, &file, &cwd)
                            .map(SyncResponse::Pushed)
                    }
                    SyncRequest::Pull { meta, cwd } => {
                        omp_core::session_sync::pull_session(&dirs, meta, &cwd)
                            .map(SyncResponse::Pulled)
                    }
                };
                let _ = sender.send(result);
            })
            .detach();
        cx.notify();
    }

    pub(super) fn refresh_sync(&mut self, cx: &mut Context<Self>) {
        self.start_sync(SyncRequest::Refresh, cx);
    }

    pub(super) fn sync_idle(
        &mut self,
        ids: &[String],
        cx: &mut Context<Self>,
    ) -> Result<HashSet<String>, String> {
        for id in ids {
            if self.status(id, cx).0 {
                return Err("运行中会话不能同步".into());
            }
        }
        omp_core::session_files::leased_sessions(ids)
    }

    pub(super) fn push_sync(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(task) = self
            .model
            .sessions
            .iter()
            .find(|task| task.id == id)
            .cloned()
        else {
            self.sync.error = Some("会话已不在目录中".into());
            cx.notify();
            return;
        };
        match self.sync_idle(std::slice::from_ref(&id), cx) {
            Ok(leases) if leases.is_empty() => {
                self.start_sync(
                    SyncRequest::Push {
                        file: task.file,
                        cwd: task.cwd,
                    },
                    cx,
                );
            }
            Ok(leases) => {
                self.sync.error = Some(format!(
                    "会话仍被运行引擎租用：{}",
                    leases.into_iter().collect::<Vec<_>>().join(", ")
                ));
                cx.notify();
            }
            Err(error) => {
                self.sync.error = Some(error);
                cx.notify();
            }
        }
    }

    pub(super) fn pull_sync(&mut self, meta: omp_core::session_sync::SessionPackMeta, cx: &mut Context<Self>) {
        let Panel::Sync(cwd) = &self.panel else {
            return;
        };
        let cwd = cwd.clone();
        match self.sync_idle(&[meta.session_id.clone()], cx) {
            Ok(leases) if leases.is_empty() => {
                self.start_sync(
                    SyncRequest::Pull {
                        meta,
                        cwd: cwd.clone(),
                    },
                    cx,
                );
            }
            Ok(leases) => {
                self.sync.error = Some(format!(
                    "会话仍被运行引擎租用：{}",
                    leases.into_iter().collect::<Vec<_>>().join(", ")
                ));
                cx.notify();
            }
            Err(error) => {
                self.sync.error = Some(error);
                cx.notify();
            }
        }
    }

    pub(super) fn poll_sync(&mut self, cx: &mut Context<Self>) {
        let Some(receiver) = &self.sync_receiver else {
            return;
        };
        let Ok(result) = receiver.try_recv() else {
            return;
        };
        self.sync_receiver = None;
        self.sync_busy = false;
        match result {
            Ok(SyncResponse::Sessions(sessions)) => {
                self.sync.sessions = sessions;
                if self
                    .sync
                    .remote_id
                    .as_ref()
                    .is_some_and(|id| !self.sync.sessions.iter().any(|meta| &meta.session_id == id))
                {
                    self.sync.remote_id = None;
                }
                self.sync.error = None;
                self.notice = Some(format!("已读取 {} 个远端会话", self.sync.sessions.len()));
            }
            Ok(SyncResponse::Pushed(meta)) => {
                self.notice = Some(format!(
                    "已推送会话 · 版本 {} · {} 字节",
                    meta.revision, meta.bytes
                ));
                self.sync
                    .sessions
                    .retain(|existing| existing.session_id != meta.session_id);
                self.sync.sessions.push(meta);
            }
            Ok(SyncResponse::Pulled(session)) => {
                let mode = match session.mode {
                    omp_core::session_sync::UnpackMode::Created => "新建",
                    omp_core::session_sync::UnpackMode::Replaced => "已替换",
                    omp_core::session_sync::UnpackMode::Forked => "已分叉保留冲突版本",
                };
                self.notice = Some(format!("拉取完成：{mode} · {}", session.session_file));
                self.workbench.update(cx, |wb, cx| wb.refresh(cx));
            }
            Err(error) => self.sync.error = Some(error),
        }
        cx.notify();
    }

    pub(super) fn copy_checked(&mut self, text: String, kind: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        my_gpui_kit::services::copy_text(cx, text.clone());
        let confirmed = cx.read_from_clipboard().and_then(|item| item.text()) == Some(text);
        if confirmed {
            self.notice = Some(format!("已复制{kind}到剪贴板"));
        } else {
            self.error = Some(format!("复制{kind}失败：系统剪贴板未确认写入"));
        }
        cx.notify();
    }

    pub(super) fn copy_session_file(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.status(id, cx).0 {
            self.error = Some("运行中会话不能复制".into());
            cx.notify();
            return;
        }
        let Some(task) = self
            .model
            .sessions
            .iter()
            .find(|task| task.id == id)
            .cloned()
        else {
            self.error = Some("会话已不在目录中".into());
            cx.notify();
            return;
        };
        let dirs = self.workbench.read(cx).dirs.clone();
        match omp_core::session_files::copy_session(&dirs, std::path::Path::new(&task.file)) {
            Ok(copy) => {
                self.workbench.update(cx, |wb, cx| wb.refresh(cx));
                self.notice = Some(format!("已复制会话：{} · {}", copy.id, copy.file));
            }
            Err(error) => self.error = Some(format!("复制会话失败：{error}")),
        }
        cx.notify();
    }

    pub(super) fn delete_archived(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        let busy_ids: HashSet<String> = self
            .workbench
            .read(cx)
            .running
            .iter()
            .filter(|(_, running)| **running)
            .map(|(id, _)| id.clone())
            .collect();
        let files: Vec<String> = self
            .model
            .state
            .archived_sessions
            .iter()
            .filter(|entry| ids.contains(&entry.id))
            .map(|entry| entry.file.clone())
            .collect();
        if files.is_empty() {
            self.error = Some("没有可删除的归档会话".into());
            cx.notify();
            return;
        }
        let result = if ids.iter().any(|id| busy_ids.contains(id)) {
            Err("运行中会话不能删除".into())
        } else {
            match omp_core::session_files::leased_sessions(&ids) {
                Ok(leases) if leases.is_empty() => {
                    omp_core::session_files::delete_sessions(&dirs, &files, &busy_ids)
                }
                Ok(leases) => Err(format!(
                    "会话仍被运行引擎租用：{}",
                    leases.into_iter().collect::<Vec<_>>().join(", ")
                )),
                Err(error) => Err(error),
            }
        };
        match result {
            Ok(_) => {
                self.model
                    .state
                    .archived_sessions
                    .retain(|entry| !ids.contains(&entry.id));
                self.model.sessions.retain(|task| !ids.contains(&task.id));
                self.notice = Some(format!("已永久删除 {} 个会话", ids.len()));
                self.save(cx);
            }
            Err(error) => self.error = Some(format!("永久删除失败：{error}")),
        }
        cx.notify();
    }

    pub(super) fn archive_sessions(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        let ids: HashSet<String> = ids.into_iter().collect();
        let requested: Vec<String> = ids.iter().cloned().collect();
        match omp_core::session_files::leased_sessions(&requested) {
            Ok(leases) => {
                let tasks: Vec<_> = self
                    .model
                    .sessions
                    .iter()
                    .filter(|task| {
                        ids.contains(&task.id)
                            && !self.status(&task.id, cx).0
                            && !leases.contains(&task.id)
                    })
                    .cloned()
                    .collect();
                for task in tasks {
                    if let Err(error) = self.model.archive_session(&dirs, &task) {
                        self.error = Some(format!("归档会话失败：{error}"));
                        cx.notify();
                        return;
                    }
                }
                self.batch = false;
                self.selected.clear();
                self.save(cx);
            }
            Err(error) => self.error = Some(format!("无法确认会话运行态，未归档：{error}")),
        }
    }

    pub(super) fn auto_archive_idle(&mut self, cx: &mut Context<Self>) {
        if !self.model.state.auto_archive_enabled || self.model.state.auto_archive_days == 0 {
            return;
        }
        let cutoff = now_ms() - i64::from(self.model.state.auto_archive_days) * 86_400_000;
        let ids: Vec<String> = self
            .model
            .sessions
            .iter()
            .filter(|task| {
                task.modified * 1000.0 <= cutoff as f64
                    && !self.model.archived_ids.contains(&task.id)
                    && !self.status(&task.id, cx).0
            })
            .map(|task| task.id.clone())
            .collect();
        if !ids.is_empty() {
            self.archive_sessions(ids, cx);
        }
    }

    pub(super) fn refresh_usage(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.usage_loading {
            return;
        }
        self.usage_loading = true;
        self.usage_error = None;
        let dirs = self.workbench.read(cx).dirs.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.usage_receiver = Some(receiver);
        cx.background_executor()
            .spawn(async move {
                let _ = sender.send(omp_core::usage::get_usage_stats(&dirs));
            })
            .detach();
        self.last_usage = Instant::now();
    }

    pub(super) fn refresh_perf(&mut self, cx: &mut Context<Self>) {
        self.last_perf = Instant::now();
        let dirs = self.workbench.read(cx).dirs.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.perf_receiver = Some(receiver);
        cx.background_executor()
            .spawn(async move {
                let _ = sender.send(omp_core::perf::snapshot(&dirs));
            })
            .detach();
    }

    pub fn schedule_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        self.auto_archive_idle(cx);
        self.expire_archived(cx);
        changed |= self.run_due_schedules(cx);
        changed |= self.run_idle_tasks(cx);
        if changed {
            cx.notify();
        }
        changed
    }

    pub fn tick(&mut self, cx: &mut Context<Self>) {
        self.poll_sync(cx);
        let mut changed = self.workbench.update(cx, |wb, cx| wb.tick(cx));
        if changed {
            let workbench = self.workbench.clone();
            let workbench = workbench.read(cx);
            // 流式帧等高频更新不改会话列表：只有列表或 worktree 归属变化时才克隆并刷新过滤。
            let sessions_changed = self.model.sessions != workbench.sessions;
            let owners_changed =
                self.model.worktree_owners.entries() != workbench.worktree_owners.entries();
            if sessions_changed || owners_changed {
                self.model
                    .worktree_owners
                    .hydrate(workbench.worktree_owners.entries());
                self.model.sessions = workbench.sessions.clone();
                self.model.refresh_filters(&workbench.dirs);
            }
        }
        if self
            .workbench
            .update(cx, |wb, _| std::mem::take(&mut wb.management_changed))
        {
            self.load_management(cx);
            self.run_idle_tasks(cx);
            changed = true;
        }
        if let Some(receiver) = &self.perf_receiver {
            if let Ok(snapshot) = receiver.try_recv() {
                self.perf = Some(snapshot);
                self.perf_receiver = None;
                changed = true;
            }
        }
        if self.last_perf.elapsed() >= Duration::from_secs(30) {
            self.refresh_perf(cx);
        }
        if let Some(receiver) = &self.usage_receiver {
            if let Ok(result) = receiver.try_recv() {
                changed = true;
                self.usage_loading = false;
                self.usage_receiver = None;
                match result {
                    Ok(stats) => self.usage = Some(stats),
                    Err(error) => self.usage_error = Some(error),
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(super) fn apply_input(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.input_dialog.take() else {
            return;
        };
        let value = self
            .dialog_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or(dialog.value);
        match dialog.target {
            InputTarget::NewProject => {
                if value.trim().is_empty() {
                    self.error = Some("项目目录不能为空".into());
                } else {
                    let cwd = value.trim().to_string();
                    self.model.state.workspace_aliases.remove(&cwd);
                    self.model.state.projects.insert(
                        cwd.clone(),
                        ProjectMeta {
                            path: cwd.clone(),
                            name: Some(path_label(&cwd).into()),
                            ..Default::default()
                        },
                    );
                    if !self.model.state.project_order.contains(&cwd) {
                        self.model.state.project_order.push(cwd);
                    }
                    self.save(cx);
                    self.new_session(cx);
                }
            }
            InputTarget::NewSession => self.new_session(cx),
            InputTarget::RenameSession(id) => {
                self.workbench
                    .update(cx, |wb, cx| wb.rename(id.clone(), value.trim().into(), cx));
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.rename_session(&dirs, &id, value.trim());
                self.persist_model(result, cx);
            }
            InputTarget::ProjectPrompt(cwd) => {
                self.workbench.update(cx, |wb, cx| wb.new_session(cwd, cx));
                self.workbench.update(cx, |wb, cx| {
                    wb.drafts
                        .insert(wb.active_id.clone().unwrap_or_default(), value);
                });
            }
        }
        self.panel = Panel::None;
        cx.notify();
    }

    pub(super) fn set_label_choice(
        &mut self,
        id: String,
        project: bool,
        color: Option<LabelColor>,
        cx: &mut Context<Self>,
    ) {
        let dirs = self.workbench.read(cx).dirs.clone();
        let result = self.model.set_label(&dirs, &id, project, color);
        self.persist_model(result, cx);
    }
}
