use super::*;
use super::events::*;
use super::schedule::*;

impl SidebarView {
    pub(super) fn recycle_panel(
        &mut self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &mut Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx).clone();
        let input: Entity<my_gpui_kit::component::input::InputState> =
            window.use_keyed_state("recycle-search-input", cx, |window, cx| {
                let mut state = my_gpui_kit::component::input::InputState::new(window, cx);
                state.set_placeholder("搜索会话标题或 ID", window, cx);
                state
            });
        if self.recycle_search_input.as_ref().map(Entity::entity_id) != Some(input.entity_id()) {
            let query = self.recycle_query.clone();
            window.defer(cx, {
                let input = input.clone();
                move |window, cx| {
                    input.update(cx, |input, cx| input.set_value(query, window, cx));
                }
            });
            self.recycle_search_input = Some(input.clone());
            let input_for_subscription = input.clone();
            self.recycle_search_subscription = Some(cx.subscribe(
                &input,
                move |this: &mut SidebarView,
                      _: Entity<my_gpui_kit::component::input::InputState>,
                      _: &my_gpui_kit::component::input::InputEvent,
                      cx: &mut Context<SidebarView>| {
                    this.recycle_query = input_for_subscription.read(cx).value().to_string();
                    cx.notify();
                },
            ));
        }

        let now = now_ms();
        let retention = self.model.state.recycle_retention_days;
        let enabled = self.model.state.recycle_bin_enabled;
        let total_sessions = self.model.state.archived_sessions.len();
        let total_projects = self
            .model
            .state
            .projects
            .values()
            .filter(|meta| meta.archived_at.is_some())
            .count();
        let available_projects = crate::sidebar_actions::recycle_projects(
            &self.model.state.archived_sessions,
            &self.model.state.projects,
        );
        let selected_project = self.recycle_project.as_deref().filter(|path| {
            crate::sidebar_actions::recycle_project_available(&available_projects, path)
        });
        let sessions = crate::sidebar_actions::filter_recycle_sessions(
            &self.model.state.archived_sessions,
            self.recycle_kind,
            selected_project,
            &self.recycle_query,
        );
        let projects = crate::sidebar_actions::filter_recycle_projects(
            &self.model.state.projects,
            self.recycle_kind,
            selected_project,
        );
        let selected_index = selected_project
            .and_then(|path| available_projects.iter().position(|item| item == path))
            .map(|index| index + 1)
            .unwrap_or(0);

        let kind = my_gpui_kit::MySegmented::new("recycle-kind", ["全部", "会话", "项目"])
            .selected(self.recycle_kind.index())
            .size(my_gpui_kit::ControlSize::Small)
            .fill()
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    weak_emit(
                        &weak,
                        SidebarEvent::RecycleKind(RecycleKind::from_index(index)),
                        cx,
                    )
                }
            });

        let project_options = available_projects.clone();
        let mut project_select = my_gpui_kit::MySelect::new("recycle-project")
            .placeholder("全部项目")
            .option("", "全部项目")
            .selected(Some(selected_index))
            .size(my_gpui_kit::ControlSize::Small)
            .max_height(240.0)
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    let value = if index == 0 {
                        None
                    } else {
                        project_options.get(index - 1).cloned()
                    };
                    weak_emit(&weak, SidebarEvent::RecycleProject(value), cx);
                }
            });
        for path in &available_projects {
            project_select = project_select.option(path.clone(), self.model.project_name(path));
        }

        let search = my_gpui_kit::MyInput::new(&input)
            .id("recycle-search-input")
            .clearable(true)
            .size(my_gpui_kit::ControlSize::Small)
            .disabled(self.recycle_kind == RecycleKind::Projects)
            .accessibility_label("搜索归档会话");

        let shown_sessions = sessions.len();
        let shown_projects = projects.len();
        let summary = format!(
            "显示 {shown_sessions} / {total_sessions} 个归档会话 · {shown_projects} / {total_projects} 个归档项目"
        );
        let remaining_label = |archived_at: i64| {
            let remaining =
                crate::sidebar_actions::retention_days_left(archived_at, retention, now);
            if remaining > 0 {
                format!("剩余 {remaining} 天")
            } else {
                "已到期".into()
            }
        };

        let mut list = div()
            .id("recycle-list")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(320.0))
            .overflow_y_scrollbar();
        if shown_sessions == 0 && shown_projects == 0 {
            list = list.child(
                div()
                    .py_6()
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("没有匹配的归档条目"),
            );
        }
        for entry in &sessions {
            let weak = weak.clone();
            let id = entry.id.clone();
            let title = if entry.title.trim().is_empty() {
                entry.id.clone()
            } else {
                entry.title.clone()
            };
            let project = self.model.project_name(entry.cwd.as_str());
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_xs().truncate().child(title))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .truncate()
                                    .child(project),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(remaining_label(entry.archived_at)),
                    )
                    .child(
                        MyButton::new(format!("restore-{}", entry.id))
                            .label("恢复")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::SessionMenu(id.clone(), "restore".into()),
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(
                        MyButton::new(format!("delete-{}", entry.id))
                            .label("永久删除")
                            .small()
                            .ghost_danger()
                            .on_click({
                                let weak = weak.clone();
                                let id = id.clone();
                                move |_, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::DeleteArchived(vec![id.clone()]),
                                        cx,
                                    )
                                }
                            }),
                    ),
            );
        }
        for (cwd, meta) in &projects {
            let weak = weak.clone();
            let cwd = (*cwd).clone();
            let label = self.model.project_name(&cwd);
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .child(div().flex_1().min_w_0().text_xs().truncate().child(label))
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(remaining_label(meta.archived_at.unwrap_or(0))),
                    )
                    .child(
                        MyButton::new(format!("restore-project-{cwd}"))
                            .label("恢复项目")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                let cwd = cwd.clone();
                                move |_, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::ProjectMenu(cwd.clone(), "restore".into()),
                                        cx,
                                    )
                                }
                            }),
                    ),
            );
        }

        div()
            .id("recycle-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(summary),
                    )
                    .child(
                        MyButton::new("expire-archived")
                            .label("清理过期会话")
                            .small()
                            .disabled(!enabled)
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::ExpireArchived, cx)
                            }),
                    ),
            )
            .when(!enabled, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.warning_text)
                        .child("回收站已关闭，自动清理已停用"),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(150.0)).child(kind))
                    .child(div().w(px(180.0)).child(project_select))
                    .child(div().flex_1().min_w_0().child(search)),
            )
            .child(list)
            .into_any_element()
    }

    pub(super) fn render_panels(
        &mut self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        crate::control::set_editor_busy(
            "schedule",
            matches!(&self.panel, Panel::Schedules) && self.management.editor.is_some(),
        );
        let p = my_gpui_kit::palette(cx).clone();
        let close = {
            let weak = weak.clone();
            move |_: &mut Window, cx: &mut my_gpui_kit::App| {
                weak_emit(&weak, SidebarEvent::OpenPanel(Panel::None), cx)
            }
        };
        let body: my_gpui_kit::AnyElement = match self.panel.clone() {
            Panel::None => div().into_any_element(),
            Panel::Project(cwd) => self.project_drawer(cwd.clone(), weak, cx),
            Panel::Help => div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                        .child("快捷键"),
                )
                .children(
                    [
                        "Enter　　　　　发送",
                        "Shift + Enter　换行",
                        "Ctrl + Enter　 打断并发送",
                        "Ctrl + V　　　 粘贴图片",
                        "/　　　　　　　斜杠命令",
                        "@　　　　　　　文件引用",
                        "Ctrl + K　　　 搜索",
                        "Ctrl + N　　　 新建会话",
                    ]
                    .into_iter()
                    .map(|line| div().text_xs().child(line)),
                )
                .into_any_element(),
            Panel::Sync(cwd) => self.render_sync_panel(&cwd, weak, cx),
            Panel::Recycle => self.recycle_panel(window, weak, cx),
            Panel::Flows => div().into_any_element(),
            Panel::Schedules => self.schedules_panel(weak, cx),
            Panel::Worktree(cwd) => self.worktree_panel(cwd.clone(), weak, cx),
            Panel::Prompt(_) => self.settings.clone().into_any_element(),
            Panel::Remote => {
                let dirs = self.workbench.read(cx).dirs.clone();
                crate::remote_access::render_panel(&dirs, cx).into_any_element()
            }
        };
        let (title, id, size, open) = match &self.panel {
            Panel::None => ("", "sidebar-panel", my_gpui_kit::DialogSize::Md, false),
            Panel::Project(_) => (
                "修改项目",
                "sidebar-project-dialog",
                my_gpui_kit::DialogSize::Md,
                true,
            ),
            Panel::Help => (
                "帮助",
                "sidebar-help-dialog",
                my_gpui_kit::DialogSize::Md,
                true,
            ),
            Panel::Recycle => (
                "回收站",
                "sidebar-recycle-dialog",
                my_gpui_kit::DialogSize::Lg,
                true,
            ),
            Panel::Flows => (
                "流程库",
                "sidebar-flows-dialog",
                my_gpui_kit::DialogSize::Lg,
                true,
            ),
            Panel::Schedules => (
                if self.management.history_for.is_some() {
                    "执行记录"
                } else if self.management.editor.is_some() {
                    if matches!(
                        self.management.editor.as_ref().map(|editor| &editor.target),
                        Some(ScheduleEditorTarget::New)
                    ) {
                        "新建定时任务"
                    } else {
                        "编辑定时任务"
                    }
                } else {
                    "任务"
                },
                "sidebar-schedules-dialog",
                my_gpui_kit::DialogSize::Lg,
                true,
            ),
            Panel::Sync(_) => (
                "同步",
                "sidebar-sync-dialog",
                my_gpui_kit::DialogSize::Md,
                true,
            ),
            Panel::Worktree(_) => (
                "文件与 Worktree",
                "sidebar-worktree-dialog",
                my_gpui_kit::DialogSize::Lg,
                true,
            ),
            Panel::Prompt(_) => (
                "项目提示词",
                "sidebar-prompt-dialog",
                my_gpui_kit::DialogSize::Xl,
                true,
            ),
            Panel::Remote => (
                "远程访问",
                "sidebar-remote-dialog",
                my_gpui_kit::DialogSize::Md,
                true,
            ),
        };
        let confirm = self
            .confirm
            .as_ref()
            .map(|confirm| {
                let weak = weak.clone();
                let weak_cancel = weak.clone();
                my_gpui_kit::MyDialog::new("sidebar-confirm-dialog", confirm.title.clone())
                    .open(true)
                    .size(my_gpui_kit::DialogSize::Md)
                    .danger(true)
                    .confirm_text("确认")
                    .cancel_text("取消")
                    .on_confirm(move |_, cx| weak_emit(&weak, SidebarEvent::Confirm, cx))
                    .on_close(move |_, cx| weak_emit(&weak_cancel, SidebarEvent::CloseConfirm, cx))
                    .child(div().text_sm().child(confirm.message.clone()))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());
        let input = self
            .input_dialog
            .as_ref()
            .map(|dialog| {
                let weak = weak.clone();
                let weak_cancel = weak.clone();
                let title = dialog.title.clone();
                let input = self.dialog_input.clone().map(|input| {
                    my_gpui_kit::MyTextArea::new(&input)
                        .rows(5)
                        .accessibility_label("输入内容")
                });
                let footer_weak = weak.clone();
                my_gpui_kit::MyDialog::new("sidebar-input-dialog", title)
                    .open(true)
                    .size(my_gpui_kit::DialogSize::Md)
                    .confirm_text("确定")
                    .cancel_text("取消")
                    .on_confirm(move |_, cx| weak_emit(&weak, SidebarEvent::CloseInput, cx))
                    .child(if let Some(input) = input {
                        input.into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .on_close(move |_, cx| weak_emit(&footer_weak, SidebarEvent::CancelInput, cx))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());
        let body = div()
            .max_h(px(if matches!(size, my_gpui_kit::DialogSize::Xl) {
                720.0
            } else {
                560.0
            }))
            .overflow_y_scrollbar()
            .child(body);
        let mut panel_dialog = my_gpui_kit::MyDialog::new(id, title)
            .open(open)
            .size(size)
            .hide_footer(true)
            .child(body);
        if id == "sidebar-schedules-dialog" {
            let list_state = self.management.editor.is_none()
                && self.management.history_for.is_none()
                && self.management.idle_result_for.is_none();
            panel_dialog = panel_dialog.custom_width(px(860.0));
            if list_state {
                let extra: Option<my_gpui_kit::AnyElement> = match self.management.task_tab {
                    TaskTab::Schedules => Some(
                        MyButton::new("new-schedule")
                            .label("新建定时任务")
                            .icon("Plus")
                            .small()
                            .primary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::NewSchedule, cx)
                            })
                            .into_any_element(),
                    ),
                    TaskTab::Idle if self.management.idle_history => Some(
                        MyButton::new("idle-history-back")
                            .label("返回列表")
                            .small()
                            .secondary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    weak_emit(&weak, SidebarEvent::CloseIdleHistory, cx)
                                }
                            })
                            .into_any_element(),
                    ),
                    TaskTab::Idle => Some(
                        MyButton::new("idle-history-open")
                            .label("查询历史")
                            .small()
                            .secondary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::OpenIdleHistory, cx)
                            })
                            .into_any_element(),
                    ),
                };
                if let Some(extra) = extra {
                    panel_dialog = panel_dialog
                        .header_extra(div().flex().items_center().gap_2().child(extra));
                }
            }
            if self.management.editor.is_some() && self.management.history_for.is_none() {
                let cancel_weak = weak.clone();
                let save_weak = weak.clone();
                panel_dialog = panel_dialog.hide_footer(false).footer(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(div().flex_1())
                        .child(
                            MyButton::new("cancel-schedule")
                                .label("取消")
                                .secondary()
                                .on_click(move |_, cx| {
                                    weak_emit(&cancel_weak, SidebarEvent::CancelSchedule, cx)
                                }),
                        )
                        .child(
                            MyButton::new("save-schedule")
                                .label("保存")
                                .primary()
                                .on_click(move |_, cx| {
                                    weak_emit(&save_weak, SidebarEvent::SaveSchedule, cx)
                                }),
                        ),
                );
            }
        }
        div()
            .child(panel_dialog.on_close(close))
            .child(confirm)
            .child(input)
    }

    pub(super) fn management_messages(&self, cx: &Context<Self>) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .when_some(self.management.error.clone(), |this, error| {
                this.child(
                    div()
                        .p_2()
                        .rounded(px(6.0))
                        .text_xs()
                        .text_color(p.danger_text)
                        .child(error),
                )
            })
            .when_some(self.management.notice.clone(), |this, notice| {
                this.child(
                    div()
                        .p_2()
                        .text_xs()
                        .text_color(p.success_text)
                        .child(notice),
                )
            })
            .when(self.management.loading, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("正在读取本地数据…"),
                )
            })
            .into_any_element()
    }

    pub(super) fn schedules_panel(
        &mut self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let tasks = self
            .management
            .schedules
            .as_ref()
            .map(|state| state.tasks.clone())
            .unwrap_or_default();
        let runs = self
            .management
            .schedules
            .as_ref()
            .map(|state| state.runs.clone())
            .unwrap_or_default();
        let idle_tasks = self
            .management
            .schedules
            .as_ref()
            .map(|state| state.idle_tasks.clone())
            .unwrap_or_default();
        let show_tabs = self.management.history_for.is_none()
            && self.management.editor.is_none()
            && self.management.idle_result_for.is_none();
        let content = if let Some(id) = self.management.history_for.clone() {
            self.schedule_history_view(&id, &tasks, &runs, weak, cx)
        } else if let Some(editor) = self.management.editor.clone() {
            self.schedule_editor_view(&editor, weak, cx)
        } else if let Some(id) = self.management.idle_result_for.clone() {
            self.idle_result_view(&id, &idle_tasks, weak, cx)
        } else if self.management.task_tab == TaskTab::Idle {
            self.idle_tasks_view(&idle_tasks, weak, cx)
        } else {
            self.schedule_cards_view(&tasks, &runs, weak, cx)
        };
        let has_messages = self.management.error.is_some()
            || self.management.notice.is_some()
            || self.management.loading;
        let mut panel = div().flex().flex_col().gap_3().w_full();
        if show_tabs {
            let weak_tabs = weak.clone();
            let selected = match self.management.task_tab {
                TaskTab::Schedules => 0,
                TaskTab::Idle => 1,
            };
            panel = panel.child(
                my_gpui_kit::MySegmented::new("task-tabs", ["定时任务", "闲时任务"])
                    .selected(selected)
                    .size(my_gpui_kit::ControlSize::Small)
                    .fill()
                    .on_change(move |index, _, cx| {
                        weak_emit(
                            &weak_tabs,
                            SidebarEvent::TaskTab(if index == 1 {
                                TaskTab::Idle
                            } else {
                                TaskTab::Schedules
                            }),
                            cx,
                        )
                    }),
            );
        }
        if has_messages {
            panel = panel.child(self.management_messages(cx));
        }
        panel.child(content).into_any_element()
    }

    pub(super) fn idle_tasks_view(
        &self,
        tasks: &[crate::management::IdleTask],
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        if self.management.schedules.is_none() {
            return div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("暂无闲时任务数据")
                .into_any_element();
        }
        let history = self.management.idle_history;
        let mut items: Vec<&crate::management::IdleTask> = tasks
            .iter()
            .filter(|task| task.archived == history)
            .collect();
        items.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
        let total = items.len();
        let page_size = 10usize;
        let pages = total.div_ceil(page_size).max(1);
        let raw_page = if history {
            self.management.idle_history_page
        } else {
            self.management.idle_page
        };
        let page = raw_page.clamp(1, pages);
        let start = (page - 1) * page_size;
        let slice: Vec<&crate::management::IdleTask> =
            items.into_iter().skip(start).take(page_size).collect();
        let mut list = div().flex().flex_col().gap_1().w_full();
        if total == 0 {
            let empty_label = if history {
                "还没有归档的闲时任务"
            } else {
                "还没有闲时任务；可在新建会话输入框点「发起闲时」，或在会话问题旁点「保存为闲时」"
            };
            list = list.child(my_gpui_kit::MyEmpty::new(empty_label).compact(true));
        } else {
            list = list
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(div().flex_1().min_w_0().child("任务"))
                        .child(idle_fixed_col(IDLE_COL_PROJECT, "项目"))
                        .child(idle_fixed_col(IDLE_COL_TIME, "发起时间"))
                        .child(idle_fixed_col(IDLE_COL_TIME, "执行时间"))
                        .child(idle_fixed_col(IDLE_COL_STATUS, "状态"))
                        .child(div().flex_shrink_0().child("操作")),
                )
                .children(
                    slice
                        .iter()
                        .map(|task| self.idle_task_row(task, history, weak, cx)),
                );
        }
        let pagination = (total > page_size).then(|| {
            let weak_page = weak.clone();
            let history_flag = history;
            my_gpui_kit::MyPagination::new(
                if history {
                    "idle-history-pagination"
                } else {
                    "idle-pagination"
                },
                page,
                page_size,
                total,
            )
            .on_change(move |next, _, cx| {
                let event = if history_flag {
                    SidebarEvent::IdleHistoryPage(next)
                } else {
                    SidebarEvent::IdlePage(next)
                };
                weak_emit(&weak_page, event, cx);
            })
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .child(list)
            .when_some(pagination, |this, pagination| {
                this.child(
                    div()
                        .id(if history {
                            "idle-history-pagination"
                        } else {
                            "idle-pagination"
                        })
                        .test_support()
                        .child(pagination),
                )
            })
            .into_any_element()
    }

    pub(super) fn idle_task_row(
        &self,
        task: &crate::management::IdleTask,
        history: bool,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let status = task.status;
        let terminal = matches!(
            status,
            crate::management::IdleTaskStatus::Succeeded
                | crate::management::IdleTaskStatus::Failed
        );
        let mut actions = div().flex().items_center().gap_1();
        if !history
            && matches!(
                status,
                crate::management::IdleTaskStatus::Pending
                    | crate::management::IdleTaskStatus::Failed
            )
        {
            actions = actions.child(
                MyButton::new(format!("idle-run-{}", task.id))
                    .label("运行")
                    .small()
                    .ghost_primary()
                    .on_click({
                        let weak = weak.clone();
                        let id = task.id.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::RunIdleTask(id.clone()), cx)
                    }),
            );
        }
        if terminal && !task.session_id.is_empty() {
            actions = actions.child(
                MyButton::new(format!("idle-continue-{}", task.id))
                    .label("继续对话")
                    .small()
                    .ghost()
                    .on_click({
                        let weak = weak.clone();
                        let session_id = task.session_id.clone();
                        move |_, cx| {
                            weak_emit(
                                &weak,
                                SidebarEvent::OpenScheduleSession(session_id.clone()),
                                cx,
                            )
                        }
                    }),
            );
        }
        if terminal {
            actions = actions.child(
                MyButton::new(format!("idle-result-{}", task.id))
                    .label("查看结果")
                    .small()
                    .ghost()
                    .on_click({
                        let weak = weak.clone();
                        let id = task.id.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::ViewIdleResult(id.clone()), cx)
                    }),
            );
        }
        actions = actions.child(
            MyButton::new(format!("idle-delete-{}", task.id))
                .label("删除")
                .small()
                .ghost()
                .on_click({
                    let weak = weak.clone();
                    let id = task.id.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::DeleteIdleTask(id.clone()), cx)
                }),
        );
        if !history && status != crate::management::IdleTaskStatus::Running {
            actions = actions.child(
                MyButton::new(format!("idle-archive-{}", task.id))
                    .label("归档")
                    .small()
                    .ghost()
                    .on_click({
                        let weak = weak.clone();
                        let id = task.id.clone();
                        move |_, cx| {
                            weak_emit(&weak, SidebarEvent::ArchiveIdleTask(id.clone()), cx)
                        }
                    }),
            );
        }
        let paused_toggle = (!history).then(|| {
            // 开=有效（参与闲时自动发起），关=闲置；数据字段 paused 与此相反。
            my_gpui_kit::MyToggle::new(format!("idle-paused-{}", task.id))
                .checked(!task.paused)
                .size(my_gpui_kit::ControlSize::Small)
                .on_change({
                    let weak = weak.clone();
                    let id = task.id.clone();
                    move |value, _, cx| {
                        weak_emit(&weak, SidebarEvent::ToggleIdlePaused(id.clone(), !value), cx)
                    }
                })
        });
        div()
            .id(format!("idle-task-{}", task.id))
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_elevated)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(paused_toggle, |this, toggle| this.child(toggle))
                    .child(div().min_w_0().truncate().text_sm().child(task.name.clone())),
            )
            .child(idle_fixed_col(
                IDLE_COL_PROJECT,
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(self.model.project_name(&task.cwd)),
            ))
            .child(idle_fixed_col(
                IDLE_COL_TIME,
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format_time(task.created_at)),
            ))
            .child(idle_fixed_col(
                IDLE_COL_TIME,
                div().text_xs().text_color(p.text_secondary).child(if task.started_at > 0 {
                    format_time(task.started_at)
                } else {
                    "—".into()
                }),
            ))
            .child(idle_fixed_col(
                IDLE_COL_STATUS,
                my_gpui_kit::MyStatusTag::new(idle_status_label(status))
                    .tone(idle_status_tone(status)),
            ))
            .child(actions.flex_shrink_0())
            .into_any_element()
    }

    pub(super) fn idle_result_view(
        &self,
        id: &str,
        tasks: &[crate::management::IdleTask],
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let Some(task) = tasks.iter().find(|task| task.id == id) else {
            return my_gpui_kit::MyEmpty::new("闲时任务不存在或已删除")
                .compact(true)
                .into_any_element();
        };
        let failed = task.status == crate::management::IdleTaskStatus::Failed;
        let body = if failed {
            if task.error.trim().is_empty() {
                "任务执行失败，无错误信息".to_string()
            } else {
                task.error.clone()
            }
        } else if task.result.trim().is_empty() {
            "（无输出）".to_string()
        } else {
            task.result.clone()
        };
        let text_color = if failed { p.danger_text } else { p.text_primary };
        div()
            .id("idle-result-view")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .child(task.name.clone()),
                    )
                    .child(
                        MyButton::new("idle-result-back")
                            .label("返回")
                            .small()
                            .secondary()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::CloseIdleResult, cx)
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!(
                        "{} · {} · {}",
                        self.model.project_name(&task.cwd),
                        format_time(task.started_at),
                        idle_status_label(task.status)
                    )),
            )
            .child(
                div()
                    .p_3()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_surface)
                    .max_h(px(360.0))
                    .overflow_y_scrollbar()
                    .text_sm()
                    .text_color(text_color)
                    .whitespace_normal()
                    .child(body),
            )
            .into_any_element()
    }
}
