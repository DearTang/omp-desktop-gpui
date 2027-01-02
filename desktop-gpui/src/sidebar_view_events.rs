use super::*;
use super::schedule::*;

pub(super) fn weak_emit(
    weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
    event: SidebarEvent,
    cx: &mut my_gpui_kit::App,
) {
    let weak = weak.clone();
    cx.defer(move |cx| {
        if let Some(entity) = weak.upgrade() {
            entity.update(cx, |view, cx| view.on_event(event, cx));
        }
    });
}

#[derive(Clone)]
pub(super) enum SidebarEvent {
    OpenPanel(Panel),
    SaveProject(String),
    ProjectKindChange(String),
    ProjectTagToggle(String),
    ProjectTagAdd,
    ProjectExtraDirAdd(String),
    ProjectExtraDirRemove(usize),
    RepathProject(String),
    PickFolder(PickTarget, String),
    CancelBatch,
    WorktreeRefresh,
    WorktreeReveal(usize),
    WorktreeEnter(usize),
    WorktreeRemove(usize),
    OpenProject(String),
    New,
    View(View),
    Filter(Filter),
    Search(String),
    Dialog(InputTarget, String),
    Confirm,
    ToggleExpand(String),
    ToggleGroup(String),
    ToggleTag(String),
    ToggleBatch,
    Select(String),
    SelectAll,
    SetBatchSelection(bool),
    BatchArchive,
    SessionMenu(String, String),
    ProjectMenu(String, String),
    More(String),
    UsageToggle,
    UsageDim(UsageDim),
    UsageTheme(UsageTheme),
    CloseInput,
    CloseConfirm,
    PinSession(String),
    Label(String, bool),
    SetLabel(String, bool, Option<LabelColor>),
    SessionCopy(String),
    SyncRefresh,
    SyncPush(String),
    SyncPull(omp_core::session_sync::SessionPackMeta),
    SyncSelectLocal(String),
    SyncSelectRemote(String),
    DeleteArchived(Vec<String>),
    ExpireArchived,
    RecycleKind(RecycleKind),
    RecycleProject(Option<String>),
    MoveProject(String, String),
    MoveTagProject(String, String, String),
    UsageRefresh,
    OpenContext(String, f32, f32),
    CancelInput,
    ReleaseIdle,
    CloseContext,
    ToggleSidebar,
    ManagementLoad,
    NewSchedule,
    CancelSchedule,
    ScheduleDraftChange(usize, String),
    SchedulePromptChange(String),
    ScheduleEnabledChange(bool),
    ScheduleCwdChange(String),
    ScheduleModelChange(String),
    ScheduleThinkingChange(String),
    ScheduleModeChange(String),
    ScheduleCronPresetChange(usize),
    ScheduleCronWeekdayChange(String),
    ScheduleAttachmentsAdd(Vec<String>),
    ScheduleAttachmentRemove(usize),
    OptimizeSchedulePrompt,
    ToggleSchedule(String, bool),
    OpenScheduleHistory(String),
    CloseScheduleHistory,
    OpenScheduleSession(String),
    EditSchedule(String),
    DeleteSchedule(String),
    SaveSchedule,
    RunSchedule(String),
    TaskTab(TaskTab),
    IdlePage(usize),
    IdleHistoryPage(usize),
    OpenIdleHistory,
    CloseIdleHistory,
    ToggleIdlePaused(String, bool),
    RunIdleTask(String),
    ViewIdleResult(String),
    CloseIdleResult,
    DeleteIdleTask(String),
    ArchiveIdleTask(String),
    /// 打开全局命令面板（侧栏「搜索 Ctrl+K」入口）。
    OpenPalette,
    /// 定位当前活动会话：展开分组并滚到那一行。
    Locate,
    /// 全部收起 / 全部展开（按当前视图作用于项目或标签分组）。
    FoldAll,
    /// 顶排「用量统计」：刷新用量并跳到设置中心的使用统计页。
    OpenUsagePage,
    /// 组头的项目文件树入口：打开副窗口的文件树标签。
    OpenFileTree,
    /// 页脚「远程访问」。
    OpenRemoteAccess,
    /// 页脚「反馈」。
    OpenFeedback,
    /// 页脚版本号：打开关于对话框。
    OpenAbout,
    /// 页脚性能读数：打开进程性能面板。
    OpenPerf,
    /// 项目抽屉：切换某个专家团的绑定。
    ToggleExpertTeam(String, String),
    /// 项目抽屉：清空项目绑定的专家团成员。
    ClearExpertTeams(String),
}

impl SidebarView {
    pub(super) fn on_event(&mut self, event: SidebarEvent, cx: &mut Context<Self>) {
        match event {
            SidebarEvent::OpenPanel(panel) => {
                self.open_panel(panel, cx);
                if let Panel::Prompt(cwd) = &self.panel {
                    let cwd = cwd.clone();
                    self.settings.update(cx, |settings, cx| {
                        settings.domain = "model".into();
                        settings.page = "model.prompts".into();
                        settings.set_workspace(cwd, cx);
                    });
                }
                let management_panel = matches!(self.panel, Panel::Schedules | Panel::Flows);
                if management_panel {
                    self.load_management(cx);
                }
            }
            SidebarEvent::OpenPalette => {
                self.workbench.update(cx, |_, cx| {
                    cx.emit(crate::workbench::UiEvent::OpenCommandPalette)
                });
            }
            SidebarEvent::Locate => self.locate_active(cx),
            SidebarEvent::FoldAll => self.toggle_fold_all(cx),
            SidebarEvent::OpenUsagePage => {
                self.pending_usage = true;
                self.settings.update(cx, |settings, cx| {
                    settings.domain = "data".into();
                    settings.page = "data.usage".into();
                    settings.selected_field = None;
                    cx.notify();
                });
                self.workbench
                    .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenSettings));
            }
            SidebarEvent::OpenFileTree => {
                self.workbench.update(cx, |_, cx| {
                    cx.emit(crate::workbench::UiEvent::OpenFileTree)
                });
            }
            SidebarEvent::OpenRemoteAccess => {
                self.panel = Panel::Remote;
            }
            SidebarEvent::OpenFeedback => {
                self.workbench
                    .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenFeedback));
            }
            SidebarEvent::OpenAbout => {
                self.workbench
                    .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenAbout));
            }
            SidebarEvent::OpenPerf => {
                self.workbench
                    .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenPerf));
            }
            SidebarEvent::ToggleExpertTeam(cwd, team_id) => {
                let Some(team) = self
                    .expert_teams
                    .iter()
                    .find(|team| team.id == team_id)
                    .cloned()
                else {
                    return;
                };
                let meta = self
                    .model
                    .state
                    .projects
                    .entry(cwd.clone())
                    .or_insert_with(|| ProjectMeta {
                        path: cwd.clone(),
                        ..Default::default()
                    });
                let bound = meta.expert_agent_names.clone().unwrap_or_default();
                meta.expert_agent_names =
                    omp_core::expert_teams::toggle_team_binding(&bound, &team);
                self.save(cx);
                cx.notify();
            }
            SidebarEvent::ClearExpertTeams(cwd) => {
                if let Some(meta) = self.model.state.projects.get_mut(&cwd) {
                    meta.expert_agent_names = None;
                }
                self.save(cx);
                cx.notify();
            }
            SidebarEvent::SaveProject(cwd) => self.save_project(cwd, cx),
            SidebarEvent::ProjectKindChange(kind) => self.project_kind = kind,
            SidebarEvent::ProjectTagToggle(tag) => {
                crate::sidebar_actions::toggle_tag(&mut self.project_tags, &tag);
            }
            SidebarEvent::ProjectTagAdd => {
                let query = self.tags_input.as_ref().map_or_else(String::new, |input| {
                    my_gpui_kit::input_state::value(input, cx)
                });
                for tag in crate::sidebar_actions::split_tag_input(&query) {
                    if !self.project_tags.iter().any(|item| item == &tag) {
                        self.project_tags.push(tag);
                    }
                }
            }
            SidebarEvent::ProjectExtraDirAdd(cwd) => {
                self.pending_pick = Some(PickTarget::ExtraDir(cwd));
            }
            SidebarEvent::ProjectExtraDirRemove(index) => {
                if index < self.project_extra_dirs.len() {
                    self.project_extra_dirs.remove(index);
                }
            }
            SidebarEvent::RepathProject(cwd) => {
                let alive = self.workbench.read(cx).alive.clone();
                let old_norm = omp_core::worktree_owners::normalize_owner_path(&cwd);
                let live = self
                    .model
                    .sessions
                    .iter()
                    .filter(|task| {
                        omp_core::worktree_owners::normalize_owner_path(
                            &self.model.owner_path(&task.cwd),
                        ) == old_norm
                            && !self.model.archived_ids.contains(&task.id)
                            && (alive.contains(&task.id) || self.status(&task.id, cx).0)
                    })
                    .count();
                if live > 0 {
                    self.error = Some(format!("项目仍有 {live} 个活动会话，不能修改地址"));
                    cx.notify();
                    return;
                }
                self.pending_pick = Some(PickTarget::RepathProject(cwd));
            }
            SidebarEvent::PickFolder(target, path) => {
                match target {
                    PickTarget::ExtraDir(cwd) => {
                        let _ = cwd;
                        let path = path.trim().to_string();
                        if !path.is_empty()
                            && !self.project_extra_dirs.iter().any(|dir| dir == &path)
                        {
                            self.project_extra_dirs.push(path);
                        }
                    }
                    PickTarget::RepathProject(old) => {
                        let new = path.trim().trim_end_matches(['/', '\\']).to_string();
                        let new_norm =
                            omp_core::worktree_owners::normalize_owner_path(&new);
                        if new.is_empty()
                            || new_norm
                                == omp_core::worktree_owners::normalize_owner_path(&old)
                        {
                            return;
                        }
                        if self.model.state.projects.keys().any(|project| {
                            project != &old
                                && omp_core::worktree_owners::normalize_owner_path(project)
                                    == new_norm
                        }) {
                            self.error = Some(format!("目标目录已登记为项目：{new}"));
                            cx.notify();
                            return;
                        }
                        let name = self.model.project_name(&old);
                        self.confirm = Some(Confirm {
                            kind: ConfirmKind::RepathProject {
                                old,
                                new: new.clone(),
                            },
                            title: "修改项目地址".into(),
                            message: format!("将项目「{name}」改到 {new}？历史会话将跟随新地址显示。"),
                        });
                    }
                }
            }
            SidebarEvent::CancelBatch => {
                self.batch = false;
                self.selected.clear();
                self.batch_scope = None;
            }
            SidebarEvent::WorktreeRefresh => {
                if let Some(cwd) = self.worktree_cwd.clone() {
                    self.refresh_worktrees(cwd, cx);
                }
            }
            SidebarEvent::WorktreeReveal(index) => {
                if let Some(worktree) = self.worktrees.get(index).cloned() {
                    if let Err(error) = crate::app::open_path(&worktree.path) {
                        self.error = Some(error);
                    }
                }
            }
            SidebarEvent::WorktreeEnter(index) => {
                if let Some(worktree) = self.worktrees.get(index).cloned() {
                    let cwd = worktree.path.to_string_lossy().to_string();
                    let source = self.worktree_cwd.clone().unwrap_or_default();
                    self.panel = Panel::None;
                    self.reset_schedule_panels_if_closed();
                    self.workbench.update(cx, |wb, cx| {
                        if !worktree.is_main && !source.trim().is_empty() {
                            wb.remember_worktree_owner(&cwd, &source);
                        }
                        wb.new_session(cwd, cx);
                    });
                }
            }
            SidebarEvent::WorktreeRemove(index) => {
                if let Some(worktree) = self.worktrees.get(index).cloned() {
                    let path = worktree.path.to_string_lossy().to_string();
                    let live_sessions = self.live_worktree_sessions(&worktree.path, cx);
                    match crate::sidebar_actions::worktree_removal_check(&worktree, live_sessions)
                    {
                        crate::sidebar_actions::WorktreeRemovalCheck::Blocked(message) => {
                            self.error = Some(message);
                        }
                        crate::sidebar_actions::WorktreeRemovalCheck::Confirm(message) => {
                            self.confirm = Some(Confirm {
                                kind: ConfirmKind::RemoveWorktree {
                                    workspace: self.worktree_cwd.clone().unwrap_or(path),
                                    worktree,
                                },
                                title: "移除工作树".into(),
                                message,
                            });
                        }
                    }
                }
            }
            SidebarEvent::OpenProject(cwd) => self.pending_project = Some(cwd),
            SidebarEvent::New => self.new_session(cx),
            SidebarEvent::View(view) => self.set_view(view, cx),
            SidebarEvent::Filter(filter) => self.filter = filter,
            SidebarEvent::Search(text) => self.model.search = text,
            SidebarEvent::Dialog(target, value) => {
                self.input_dialog = Some(InputDialog {
                    title: match &target {
                        InputTarget::NewProject => "新建项目",
                        InputTarget::NewSession => "新建会话",
                        InputTarget::RenameSession(_) => "重命名会话",
                        InputTarget::ProjectPrompt(_) => "项目提示词",
                    }
                    .into(),
                    value,
                    target,
                });
                self.pending_input_reset = true;
            }
            SidebarEvent::Confirm => {
                if let Some(confirm) = self.confirm.take() {
                    match confirm.kind {
                        ConfirmKind::Archive(ids) => self.archive_sessions(ids, cx),
                        ConfirmKind::Delete(ids) => self.delete_archived(ids, cx),
                        ConfirmKind::RemoveSchedule(id) => self.remove_schedule(&id, cx),
                        ConfirmKind::RemoveIdleTask(id) => self.remove_idle_task(&id, cx),
                        ConfirmKind::RemoveProject(cwd) => {
                            self.model.state.projects.remove(&cwd);
                            self.model.state.project_order.retain(|path| path != &cwd);
                            self.save(cx);
                        }
                        ConfirmKind::ArchiveProject(cwd) => {
                            let ids = self
                                .model
                                .sessions
                                .iter()
                                .filter(|task| {
                                    self.task_belongs_to_project(&task.cwd, &cwd)
                                        && !self.status(&task.id, cx).0
                                })
                                .map(|task| task.id.clone())
                                .collect();
                            self.archive_sessions(ids, cx);
                            if self
                                .model
                                .sessions
                                .iter()
                                .any(|task| {
                                    self.task_belongs_to_project(&task.cwd, &cwd)
                                        && self.status(&task.id, cx).0
                                })
                            {
                                self.error = Some(
                                    "项目仍有运行中会话，已归档非忙碌会话但保留项目可见。".into(),
                                );
                            } else if let Some(meta) = self.model.state.projects.get_mut(&cwd) {
                                meta.archived_at = Some(now_ms());
                                self.save(cx);
                            }
                        }
                        ConfirmKind::RemoveWorktree {
                            workspace,
                            worktree,
                        } => {
                            let live_sessions = self.live_worktree_sessions(&worktree.path, cx);
                            let conditions = crate::sidebar_actions::worktree_conditions(
                                &worktree,
                                live_sessions > 0,
                            );
                            match crate::project_ops::remove_worktree(
                                &workspace,
                                &worktree.path,
                                conditions,
                            ) {
                                Ok(()) => {
                                    self.error = None;
                                    self.notice = Some(format!(
                                        "已移除工作树「{}」",
                                        worktree.path.display()
                                    ));
                                    self.refresh_worktrees(workspace, cx);
                                    self.workbench.update(cx, |workbench, cx| {
                                        workbench.refresh_git_force();
                                        cx.notify();
                                    });
                                }
                                Err(error) => self.error = Some(error),
                            }
                        }
                        ConfirmKind::ReleaseIdle => {
                            let released = self
                                .workbench
                                .update(cx, |wb, _| wb.release_idle_sessions());
                            if released > 0 {
                                my_gpui_kit::services::toast_success(cx, format!("已结束 {released} 个空闲会话进程"));
                            } else {
                                let message = self.release_nothing_message(cx);
                                my_gpui_kit::services::toast_info(cx, message);
                            }
                            // 侧栏不观察 workbench：主动重绘，否则行内状态要等下一次 tick。
                            cx.notify();
                        }
                        ConfirmKind::RepathProject { old, new } => {
                            let rekeyed = crate::sidebar_actions::rekey_project_state(
                                &mut self.model.state,
                                &old,
                                &new,
                            );
                            if rekeyed {
                                let dirs = self.workbench.read(cx).dirs.clone();
                                let root = dirs.data_dir().join("ompdesktop");
                                if let Err(error) =
                                    omp_core::prompt_data::rekey_project(&root, &old, &new)
                                {
                                    self.error = Some(error);
                                }
                                if self.model.worktree_owners.rekey(&old, &new) {
                                    if let Err(error) = self.model.worktree_owners.save(&dirs) {
                                        self.error = Some(error);
                                    }
                                    let entries = self.model.worktree_owners.entries().clone();
                                    self.workbench.update(cx, |wb, cx| {
                                        wb.worktree_owners.hydrate(&entries);
                                        cx.notify();
                                    });
                                }
                                self.save(cx);
                                self.workbench.update(cx, |wb, cx| wb.refresh(cx));
                                if self.error.is_none() {
                                    self.notice = Some(format!("项目地址已改到 {new}"));
                                }
                            } else {
                                self.error =
                                    Some("项目地址未修改：目标地址已登记或原地址不存在".into());
                            }
                        }
                    }
                }
                if !matches!(
                    self.panel,
                    Panel::Schedules | Panel::Flows | Panel::Worktree(_)
                ) {
                    self.panel = Panel::None;
                }
            }
            SidebarEvent::ToggleExpand(id) => {
                if !self.expanded.remove(&id) {
                    self.expanded.insert(id);
                }
            }
            SidebarEvent::ToggleGroup(cwd) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.toggle_group(&dirs, &cwd);
                self.expanded.remove(&cwd);
                self.persist_model(result, cx);
            }
            SidebarEvent::ToggleTag(tag) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.toggle_tag(&dirs, &tag);
                self.persist_model(result, cx);
            }
            SidebarEvent::ToggleBatch => {
                self.batch = !self.batch;
                self.selected.clear();
                self.batch_scope = if self.batch && !matches!(self.view, View::Time) {
                    self.model.groups().first().map(|group| group.cwd.clone())
                } else {
                    None
                };
            }
            SidebarEvent::Select(id) => {
                if self.batch && self.in_batch_scope(&id) && !self.status(&id, cx).0 {
                    if !self.selected.remove(&id) {
                        self.selected.insert(id);
                    }
                }
            }
            SidebarEvent::SelectAll => {
                if self.batch {
                    let candidates = self.batch_candidates(cx);
                    let all_selected = !candidates.is_empty()
                        && candidates.iter().all(|id| self.selected.contains(id));
                    if all_selected {
                        self.selected.clear();
                    } else {
                        self.selected = candidates.into_iter().collect();
                    }
                }
            }
            SidebarEvent::SetBatchSelection(selected) => {
                if self.batch {
                    if selected {
                        self.selected = self.batch_candidates(cx).into_iter().collect();
                    } else {
                        self.selected.clear();
                    }
                }
            }
            SidebarEvent::BatchArchive => {
                let ids = self.selected.iter().cloned().collect();
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::Archive(ids),
                    title: "批量归档".into(),
                    message: "归档仅隐藏所选会话，不删除磁盘记录。".into(),
                });
            }
            SidebarEvent::SessionMenu(id, action) => self.session_action(&id, &action, cx),
            SidebarEvent::ProjectMenu(cwd, action) => self.project_action(&cwd, &action, cx),
            SidebarEvent::More(action) => {
                if action == "refresh" {
                    self.workbench
                        .update(cx, |workbench, cx| workbench.refresh(cx));
                    cx.notify();
                    return;
                }
                if action == "settings" {
                    self.workbench
                        .update(cx, |_, cx| cx.emit(crate::workbench::UiEvent::OpenSettings));
                    return;
                }
                self.panel = match action.as_str() {
                    "recycle" => Panel::Recycle,
                    "flows" => {
                        self.open_panel(Panel::Flows, cx);
                        return;
                    }
                    "schedules" => Panel::Schedules,
                    _ => Panel::None,
                };
                if matches!(self.panel, Panel::Schedules) {
                    self.load_management(cx);
                }
                cx.notify();
            }
            SidebarEvent::ManagementLoad => self.load_management(cx),
            SidebarEvent::ToggleSidebar => {
                // 桌面宽度：真正折叠并持久化；窄窗：抽屉开合。
                let collapsed = self.settings.read(cx).values.sidebar_collapsed;
                self.settings.update(cx, |settings, cx| {
                    settings.on_event(
                        crate::settings::state::SettingsEvent::SidebarCollapsed(!collapsed),
                        cx,
                    );
                });
                self.workbench.update(cx, |wb, cx| {
                    wb.sidebar_open = !wb.sidebar_open;
                    cx.notify();
                });
            }
            SidebarEvent::NewSchedule => self.new_schedule(cx),
            SidebarEvent::ScheduleDraftChange(index, value) => {
                if let Some(editor) = &mut self.management.editor {
                    match index {
                        0 => editor.name = value,
                        1 => editor.cron_time = value,
                        2 => editor.cron_month_day = value,
                        3 => editor.cron_every_n = value,
                        4 => editor.cron_minute = value,
                        5 => editor.cron = value,
                        _ => {}
                    }
                }
            }
            SidebarEvent::SchedulePromptChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.prompt = value;
                }
            }
            SidebarEvent::ScheduleEnabledChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.enabled = value;
                }
            }
            SidebarEvent::ScheduleCwdChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.cwd = value;
                }
            }
            SidebarEvent::ScheduleModelChange(value) => {
                let levels = self.workbench.read(cx).thinking_options_for(&value);
                if let Some(editor) = &mut self.management.editor {
                    editor.model = value;
                    if !editor.thinking.trim().is_empty()
                        && !levels.is_empty()
                        && !levels
                            .iter()
                            .any(|level| level.eq_ignore_ascii_case(editor.thinking.trim()))
                    {
                        editor.thinking = levels.last().cloned().unwrap_or_default();
                    }
                }
            }
            SidebarEvent::ScheduleThinkingChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.thinking = value;
                }
            }
            SidebarEvent::ScheduleModeChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.mode = value;
                }
            }
            SidebarEvent::ScheduleCronPresetChange(index) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.cron_preset = index.min(SCHEDULE_CRON_PRESETS.len() - 1);
                }
            }
            SidebarEvent::ScheduleCronWeekdayChange(value) => {
                if let Some(editor) = &mut self.management.editor {
                    editor.cron_weekday = value;
                }
            }
            SidebarEvent::ScheduleAttachmentsAdd(paths) => {
                if let Some(editor) = &mut self.management.editor {
                    for path in paths {
                        if !editor.attachments.contains(&path) {
                            editor.attachments.push(path);
                        }
                    }
                }
            }
            SidebarEvent::ScheduleAttachmentRemove(index) => {
                if let Some(editor) = &mut self.management.editor {
                    if index < editor.attachments.len() {
                        editor.attachments.remove(index);
                    }
                }
            }
            SidebarEvent::OptimizeSchedulePrompt => self.optimize_schedule_prompt(cx),
            SidebarEvent::ToggleSchedule(id, enabled) => self.toggle_schedule(id, enabled, cx),
            SidebarEvent::OpenScheduleHistory(id) => {
                self.management.editor = None;
                self.management.history_for = Some(id);
            }
            SidebarEvent::CloseScheduleHistory => self.management.history_for = None,
            SidebarEvent::OpenScheduleSession(id) => {
                self.panel = Panel::None;
                self.reset_schedule_panels_if_closed();
                self.workbench
                    .update(cx, |wb, cx| wb.open_session_by_id(&id, cx));
            }
            SidebarEvent::EditSchedule(id) => self.edit_schedule(id, cx),
            SidebarEvent::DeleteSchedule(id) => {
                let name = self
                    .management
                    .schedules
                    .as_ref()
                    .and_then(|state| state.tasks.iter().find(|task| task.id == id))
                    .map(|task| task.name.clone())
                    .unwrap_or_else(|| id.clone());
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::RemoveSchedule(id.clone()),
                    title: "删除定时任务".into(),
                    message: format!("将删除任务「{name}」及其运行记录；此操作不可撤销。"),
                })
            }
            SidebarEvent::SaveSchedule => self.save_schedule(cx),
            SidebarEvent::CancelSchedule => {
                self.management.editor = None;
                self.management.input_subscriptions.clear();
                self.management.inputs.clear();
                self.management.prompt = None;
            }
            SidebarEvent::RunSchedule(id) => self.run_schedule(id, cx),
            SidebarEvent::TaskTab(tab) => {
                self.management.task_tab = tab;
                self.management.idle_history = false;
                self.management.idle_result_for = None;
                self.management.editor = None;
                self.management.history_for = None;
            }
            SidebarEvent::IdlePage(page) => self.management.idle_page = page.max(1),
            SidebarEvent::IdleHistoryPage(page) => {
                self.management.idle_history_page = page.max(1)
            }
            SidebarEvent::OpenIdleHistory => {
                self.management.idle_history = true;
                self.management.idle_history_page = 1;
                self.management.idle_result_for = None;
            }
            SidebarEvent::CloseIdleHistory => {
                self.management.idle_history = false;
                self.management.idle_result_for = None;
            }
            SidebarEvent::ToggleIdlePaused(id, paused) => self.toggle_idle_paused(id, paused, cx),
            SidebarEvent::RunIdleTask(id) => self.run_idle_task(id, cx),
            SidebarEvent::ViewIdleResult(id) => self.management.idle_result_for = Some(id),
            SidebarEvent::CloseIdleResult => self.management.idle_result_for = None,
            SidebarEvent::DeleteIdleTask(id) => {
                let name = self
                    .management
                    .schedules
                    .as_ref()
                    .and_then(|state| state.idle_tasks.iter().find(|task| task.id == id))
                    .map(|task| task.name.clone())
                    .unwrap_or_else(|| id.clone());
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::RemoveIdleTask(id.clone()),
                    title: "删除闲时任务".into(),
                    message: format!("将删除闲时任务「{name}」；可在回收站恢复。"),
                })
            }
            SidebarEvent::ArchiveIdleTask(id) => self.archive_idle_task(id, cx),
            SidebarEvent::UsageToggle => {
                self.usage_open = !self.usage_open;
                self.sync_usage(cx);
            }
            SidebarEvent::UsageDim(dim) => self.usage_dim = dim,
            SidebarEvent::UsageTheme(theme) => {
                self.usage_theme = theme;
                self.sync_usage(cx);
            }
            SidebarEvent::CloseInput => self.apply_input(cx),
            SidebarEvent::CancelInput => self.input_dialog = None,
            SidebarEvent::CloseConfirm => self.confirm = None,
            SidebarEvent::PinSession(id) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.pin_session(&dirs, &id);
                self.persist_model(result, cx);
            }
            SidebarEvent::Label(id, project) => self.cycle_label(&id, project, cx),
            SidebarEvent::SetLabel(id, project, color) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.set_label(&dirs, &id, project, color);
                self.persist_model(result, cx);
            }
            SidebarEvent::SessionCopy(id) => self.copy_session_file(&id, cx),
            SidebarEvent::SyncRefresh => self.refresh_sync(cx),
            SidebarEvent::SyncPush(id) => self.push_sync(id, cx),
            SidebarEvent::SyncPull(meta) => self.pull_sync(meta, cx),
            SidebarEvent::SyncSelectLocal(id) => self.sync.local_id = Some(id),
            SidebarEvent::SyncSelectRemote(id) => self.sync.remote_id = Some(id),
            SidebarEvent::DeleteArchived(ids) => {
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::Delete(ids),
                    title: "永久删除会话".into(),
                    message: "将从磁盘永久删除会话文件和历史记录，无法恢复。".into(),
                });
            }
            SidebarEvent::ExpireArchived => self.expire_archived(cx),
            SidebarEvent::RecycleKind(kind) => self.recycle_kind = kind,
            SidebarEvent::RecycleProject(project) => {
                self.recycle_project = project.filter(|path| !path.is_empty());
            }
            SidebarEvent::MoveProject(dragged, target) => self.move_project(dragged, target, cx),
            SidebarEvent::MoveTagProject(tag, project, target) => {
                self.move_tag_project(&tag, project, target, cx)
            }
            SidebarEvent::UsageRefresh => {
                self.pending_usage = true;
            }
            SidebarEvent::OpenContext(id, x, y) => {
                self.context_menu_seq = self.context_menu_seq.wrapping_add(1);
                self.context_menu = Some((id, x, y));
            }
            SidebarEvent::ReleaseIdle => self.release_idle(cx),
            SidebarEvent::CloseContext => self.context_menu = None,
        }
        self.reset_schedule_panels_if_closed();
        self.normalize_recycle_project();
        cx.notify();
    }

    pub(super) fn normalize_recycle_project(&mut self) {
        let Some(project) = self.recycle_project.as_deref() else {
            return;
        };
        let available = crate::sidebar_actions::recycle_projects(
            &self.model.state.archived_sessions,
            &self.model.state.projects,
        );
        if !crate::sidebar_actions::recycle_project_available(&available, project) {
            self.recycle_project = None;
        }
    }

    pub(super) fn in_batch_scope(&self, id: &str) -> bool {
        self.model
            .sessions
            .iter()
            .find(|task| task.id == id)
            .is_some_and(|task| {
                !self.model.archived_ids.contains(id)
                    && self.batch_scope.as_ref().is_none_or(|cwd| cwd == &task.cwd)
            })
    }

    pub(super) fn batch_candidates(&self, cx: &Context<Self>) -> Vec<String> {
        self.model
            .sessions
            .iter()
            .filter(|task| self.in_batch_scope(&task.id) && !self.status(&task.id, cx).0)
            .map(|task| task.id.clone())
            .collect()
    }

    pub(super) fn release_idle(&mut self, cx: &mut Context<Self>) {
        let candidates = self.workbench.read(cx).idle_session_ids().len();
        if candidates == 0 {
            let message = self.release_nothing_message(cx);
            my_gpui_kit::services::toast_info(cx, message);
            return;
        }
        self.confirm = Some(Confirm {
            kind: ConfirmKind::ReleaseIdle,
            title: "释放内存".into(),
            message: format!(
                "将结束 {candidates} 个空闲的后台会话进程，释放它们占用的内存。会话记录保留，重新点开即恢复。正在运行的会话不受影响。"
            ),
        });
        cx.notify();
    }

    /// 没有可释放候选时指出占用最大的会话，避免按钮看起来像坏了。
    pub(super) fn release_nothing_message(&self, cx: &Context<Self>) -> String {
        let labels = crate::perf_panel::session_labels(
            &self.model.sessions,
            Some(&self.model.state),
            self.workbench.read(cx).session_id_aliases(),
        );
        let top = self
            .perf
            .as_ref()
            .and_then(|perf| perf.sessions.iter().max_by_key(|s| s.working_set_bytes));
        let Some(top) = top else {
            return "没有空闲的后台会话可释放".into();
        };
        let name = labels
            .get(&top.tab_id)
            .map(|label| label.title.trim())
            .filter(|title| !title.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| top.tab_id.clone());
        format!(
            "没有空闲的后台会话可释放。当前占用最大的是正在跑的会话：{name} {}——它跑完或你手动停止后才会释放。",
            crate::perf_panel::format_usage(top.working_set_bytes)
        )
    }

    pub(super) fn expire_archived(&mut self, cx: &mut Context<Self>) {
        if !self.model.state.recycle_bin_enabled {
            return;
        }
        let now = now_ms();
        let retention = i64::from(self.model.state.recycle_retention_days) * 86_400_000;
        let ids: Vec<String> = self
            .model
            .state
            .archived_sessions
            .iter()
            .filter(|entry| entry.archived_at > 0 && now >= entry.archived_at + retention)
            .map(|entry| entry.id.clone())
            .collect();
        if !ids.is_empty() {
            self.delete_archived(ids, cx);
        }
    }

    pub(super) fn move_project(&mut self, dragged: String, target: String, cx: &mut Context<Self>) {
        let mut visible: Vec<String> = self
            .model
            .groups()
            .into_iter()
            .map(|group| group.cwd)
            .collect();
        if let (Some(from), Some(to)) = (
            visible.iter().position(|path| path == &dragged),
            visible.iter().position(|path| path == &target),
        ) {
            if from == to {
                return;
            }
            let value = visible.remove(from);
            visible.insert(to, value);
            self.model.state.project_order = omp_core::sidebar_order::merge_project_order(
                &self.model.state.project_order,
                &visible,
            );
            // 跨置顶/非置顶段拖动：让项目跟随目标段，否则分段排序会把落点弹回原位。
            let target_pinned = self.model.is_project_pinned(&target);
            if self.model.is_project_pinned(&dragged) != target_pinned {
                if target_pinned {
                    self.model
                        .state
                        .pinned_projects
                        .insert(dragged.clone(), true);
                } else {
                    self.model.state.pinned_projects.remove(&dragged);
                }
            }
            self.save(cx);
        }
    }

    pub(super) fn move_tag_project(
        &mut self,
        tag: &str,
        project: String,
        target: String,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self
            .model
            .tag_groups()
            .into_iter()
            .find(|group| group.tag == tag)
        else {
            return;
        };
        let mut visible: Vec<String> = group.projects.into_iter().map(|item| item.cwd).collect();
        if let (Some(from), Some(to)) = (
            visible.iter().position(|path| path == &project),
            visible.iter().position(|path| path == &target),
        ) {
            if from == to {
                return;
            }
            let value = visible.remove(from);
            visible.insert(to, value);
            let existing = self
                .model
                .state
                .tag_project_order
                .get(tag)
                .cloned()
                .unwrap_or_default();
            let merged = omp_core::sidebar_order::merge_project_order(&existing, &visible);
            self.model.state.tag_project_order.insert(tag.to_string(), merged);
            self.save(cx);
        }
    }

    pub(super) fn session_action(&mut self, id: &str, action: &str, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(task) = self
            .model
            .sessions
            .iter()
            .find(|task| task.id == id)
            .cloned()
        else {
            self.error = Some("会话已不在目录中".into());
            return;
        };
        match action {
            "open" => self.open_session(&task, cx),
            "stop" => {
                self.workbench.update(cx, |wb, cx| {
                    wb.shutdown_session(id);
                    cx.notify();
                });
                // 侧栏不观察 workbench，需主动重绘，否则关闭按钮要等下一次 tick 才消失。
                cx.notify();
            }
            "restore" => {
                if self.status(&id, cx).0 {
                    self.error = Some("运行中会话不能从回收站恢复".into());
                    return;
                }
                self.model
                    .state
                    .archived_sessions
                    .retain(|entry| entry.id != id);
                self.model.archived_ids.remove(id);
                self.save(cx);
                self.notice = Some("会话已恢复到侧栏".into());
            }
            "rename" => {
                self.input_dialog = Some(InputDialog {
                    title: "重命名会话".into(),
                    value: self.model.session_title(&task),
                    target: InputTarget::RenameSession(id.into()),
                });
                self.pending_input_reset = true;
            }
            "copy_id" => self.copy_checked(id.into(), "ID", cx),
            "copy_path" => {
                if task.file.trim().is_empty() {
                    self.error = Some("会话路径为空，无法复制".into());
                } else {
                    self.copy_checked(task.file.clone(), "路径", cx);
                }
            }
            "copy" => self.copy_session_file(&id, cx),
            "sync" => {
                if self.status(&id, cx).0 {
                    self.error = Some("运行中会话不能同步".into());
                    return;
                }
                self.open_panel(Panel::Sync(task.cwd.clone()), cx);
                self.sync.local_id = Some(id.to_string());
            }
            "archive" => {
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::Archive(vec![id.to_string()]),
                    title: "归档会话".into(),
                    message: "归档仅隐藏会话，不删除磁盘记录。".into(),
                })
            }
            "pin" => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.pin_session(&dirs, id);
                self.persist_model(result, cx);
            }
            "keep_alive" => {
                self.workbench.update(cx, |wb, cx| {
                    if !wb.keep_alive.remove(id) {
                        wb.keep_alive.insert(id.to_string());
                    }
                    cx.notify();
                });
            }
            "clear_abnormal" => {
                self.workbench.update(cx, |wb, cx| {
                    wb.failures.remove(id);
                    wb.acknowledge_session(id);
                    cx.notify();
                });
            }
            "label" => self.cycle_label(id, false, cx),
            "label:clear" | "label-clear" => self.set_label_choice(id.to_string(), false, None, cx),
            "label:0" | "label-0" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Red), cx)
            }
            "label:1" | "label-1" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Orange), cx)
            }
            "label:2" | "label-2" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Amber), cx)
            }
            "label:3" | "label-3" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Green), cx)
            }
            "label:4" | "label-4" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Teal), cx)
            }
            "label:5" | "label-5" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Blue), cx)
            }
            "label:6" | "label-6" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Violet), cx)
            }
            "label:7" | "label-7" => {
                self.set_label_choice(id.to_string(), false, Some(LabelColor::Pink), cx)
            }
            _ => self.error = Some(format!("不支持的操作：{action}")),
        }
    }

    pub(super) fn project_action(&mut self, cwd: &str, action: &str, cx: &mut Context<Self>) {
        self.context_menu = None;
        match action {
            "new" => self
                .workbench
                .update(cx, |wb, cx| wb.show_welcome(Some(cwd.into()), cx)),
            "files" => self.open_panel(Panel::Worktree(cwd.into()), cx),
            "toggle-tag" => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.toggle_tag(&dirs, cwd);
                self.persist_model(result, cx);
            }
            "restore" => {
                if let Some(meta) = self.model.state.projects.get_mut(cwd) {
                    meta.archived_at = None;
                }
                self.save(cx);
            }
            "edit" => self.pending_project = Some(cwd.into()),
            "prompt" => {
                self.input_dialog = Some(InputDialog {
                    title: "项目提示词".into(),
                    value: String::new(),
                    target: InputTarget::ProjectPrompt(cwd.to_string()),
                });
                self.pending_input_reset = true;
            }
            "stats" => self
                .workbench
                .update(cx, |wb, cx| wb.open_stats_for(Some(cwd.into()), cx)),
            "sync" => self.open_panel(Panel::Sync(cwd.into()), cx),
            "worktree" => self.open_panel(Panel::Worktree(cwd.into()), cx),
            "pin" => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let result = self.model.pin_project(&dirs, cwd);
                self.persist_model(result, cx);
            }
            "label" => self.cycle_label(cwd, true, cx),
            "project-label:clear" | "project-label-clear" => {
                self.set_label_choice(cwd.to_string(), true, None, cx)
            }
            "project-label:0" | "project-label-0" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Red), cx)
            }
            "project-label:1" | "project-label-1" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Orange), cx)
            }
            "project-label:2" | "project-label-2" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Amber), cx)
            }
            "project-label:3" | "project-label-3" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Green), cx)
            }
            "project-label:4" | "project-label-4" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Teal), cx)
            }
            "project-label:5" | "project-label-5" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Blue), cx)
            }
            "project-label:6" | "project-label-6" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Violet), cx)
            }
            "project-label:7" | "project-label-7" => {
                self.set_label_choice(cwd.to_string(), true, Some(LabelColor::Pink), cx)
            }
            "archive_all" | "batch_archive" => {
                // 批量归档会话：进入勾选模式，由组内批量条完成选择与归档。
                self.batch = true;
                self.selected.clear();
                self.batch_scope = Some(cwd.to_string());
            }
            "archive" => {
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::ArchiveProject(cwd.into()),
                    title: "归档项目".into(),
                    message: "项目将从当前列表隐藏，可在回收站恢复。".into(),
                })
            }
            "remove" => {
                self.confirm = Some(Confirm {
                    kind: ConfirmKind::RemoveProject(cwd.into()),
                    title: "移除登记".into(),
                    message: "只移除侧栏登记，不删除磁盘项目。".into(),
                })
            }
            _ => self.error = Some(format!("不支持的操作：{action}")),
        }
    }
}
