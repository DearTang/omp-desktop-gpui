use super::*;
use super::events::*;
use super::helpers::*;
use super::helpers3::*;

impl SidebarView {
    pub(super) fn render_top(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let width = self.settings.read(cx).values.sidebar_width;
        let (idle_pending, idle_done) = self.workbench.read(cx).idle_badges;
        let idle_badges = [
            (idle_pending, my_gpui_kit::MyTone::Info),
            (idle_done, my_gpui_kit::MyTone::Success),
        ];
        div()
            .w(px(width))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .when(width >= 240.0, |this| {
                        this.child(
                            my_gpui_kit::img(app_icon_image().clone())
                                .w(px(crate::ui_metrics::icon::HERO))
                                .h(px(crate::ui_metrics::icon::HERO))
                                .object_fit(ObjectFit::Contain),
                        )
                    })
                    .child(div().flex_1())
                    .child(tool_button(
                        "sidebar-theme",
                        "Sunny",
                        "切换主题",
                        {
                            let settings = self.settings.clone();
                            move |_, cx| {
                                let next = if settings.read(cx).values.theme == "dark" {
                                    "light"
                                } else {
                                    "dark"
                                };
                                settings.update(cx, |state, cx| {
                                    state.on_event(
                                        crate::settings::state::SettingsEvent::Theme(next.into()),
                                        cx,
                                    );
                                });
                            }
                        },
                    ))
                    .child(tool_button(
                        "sidebar-workflow",
                        "Collection",
                        "工作流中心",
                        {
                            let weak = weak.clone();
                            move |_, cx| weak_emit(&weak, SidebarEvent::More("flows".into()), cx)
                        },
                    ))
                    .child(tool_button("sidebar-help", "Guide", "帮助", {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::OpenPanel(Panel::Help), cx)
                    }))
                    .child(tool_button("sidebar-usage", "DataLine", "用量统计", {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::OpenUsagePage, cx)
                    }))
                    .child(tool_button("sidebar-recycle", "Delete", "回收站", {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::More("recycle".into()), cx)
                    }))
                    .child(tool_button("sidebar-settings", "Settings", "设置", {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::More("settings".into()), cx)
                    }))
                    .child(tool_button(
                        "sidebar-collapse",
                        "PanelLeftClose",
                        "收起侧栏",
                        {
                            let weak = weak.clone();
                            move |_, cx| weak_emit(&weak, SidebarEvent::ToggleSidebar, cx)
                        },
                    )),
            )
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(sidebar_action(
                        "sidebar-new",
                        "Plus",
                        "新建会话",
                        "Ctrl+N",
                        &[],
                        p,
                        {
                            let weak = weak.clone();
                            move |_, _, cx| weak_emit(&weak, SidebarEvent::New, cx)
                        },
                    ))
                    .child(sidebar_action(
                        "sidebar-search",
                        "Search",
                        "搜索",
                        "Ctrl+K",
                        &[],
                        p,
                        {
                            let weak = weak.clone();
                            move |_, _, cx| weak_emit(&weak, SidebarEvent::OpenPalette, cx)
                        },
                    ))
                    .child(sidebar_action(
                        "sidebar-flows",
                        "Collection",
                        "流程库",
                        "",
                        &[],
                        p,
                        {
                            let weak = weak.clone();
                            move |_, _, cx| weak_emit(&weak, SidebarEvent::More("flows".into()), cx)
                        },
                    ))
                    .child(sidebar_action(
                        "sidebar-schedules",
                        "AlarmClock",
                        "任务",
                        "",
                        &idle_badges,
                        p,
                        {
                            let weak = weak.clone();
                            move |_, _, cx| {
                                weak_emit(&weak, SidebarEvent::More("schedules".into()), cx)
                            }
                        },
                    )),
            )
    }

    pub(super) fn render_filters(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let selected = match self.view {
            View::Project => 0,
            View::Time => 1,
            View::Tag => 2,
        };
        // 全部收起 / 展开只在项目与标签视图、且确有分组时出现。
        let fold_visible = match self.view {
            View::Project => !self.model.groups().is_empty(),
            View::Tag => !self.model.tag_groups().is_empty(),
            View::Time => false,
        };
        let fold_collapsed = self.fold_all_collapsed();
        div()
            .id("sidebar-filters")
            .test_support()
            .px_2()
            .pt_3()
            .pb_1()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div().flex_1().min_w_0().child(
                    my_gpui_kit::MySegmented::new("sidebar-view", ["项目", "时间", "标签"])
                        .selected(selected)
                        .size(my_gpui_kit::ControlSize::Small)
                        .fill()
                        .on_change({
                            let weak = weak.clone();
                            move |index, _, cx| {
                                weak_emit(
                                    &weak,
                                    SidebarEvent::View(match index {
                                        1 => View::Time,
                                        2 => View::Tag,
                                        _ => View::Project,
                                    }),
                                    cx,
                                )
                            }
                        }),
                ),
            )
            .child(tool_button("sidebar-locate", "Aim", "定位当前会话", {
                let weak = weak.clone();
                move |_, cx| weak_emit(&weak, SidebarEvent::Locate, cx)
            }))
            .child(tool_button(
                "sidebar-refresh",
                "Refresh",
                "刷新会话目录",
                {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::More("refresh".into()), cx)
                },
            ))
            .when(fold_visible, |this| {
                this.child(tool_button(
                    "sidebar-fold-all",
                    if fold_collapsed {
                        "ChevronRight"
                    } else {
                        "ChevronDown"
                    },
                    if fold_collapsed {
                        "全部展开"
                    } else {
                        "全部收起"
                    },
                    {
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::FoldAll, cx)
                    },
                ))
            })
    }

    pub(super) fn render_list(
        &mut self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &mut Context<Self>,
    ) -> Vec<my_gpui_kit::AnyElement> {
        let p = my_gpui_kit::palette(cx);
        let mut children: Vec<my_gpui_kit::AnyElement> = Vec::new();
        if let Some(error) = self.error.clone() {
            children.push(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error)
                    .into_any_element(),
            );
        }
        if let Some(notice) = self.notice.clone() {
            children.push(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(p.success_text)
                    .child(notice)
                    .into_any_element(),
            );
        }
        let scroll_target = self.pending_scroll.take();
        let target_cwd = scroll_target.as_ref().and_then(|target| {
            self.model
                .groups()
                .into_iter()
                .find(|group| group.tasks.iter().any(|task| task.id == *target))
                .map(|group| group.cwd)
        });
        match self.view {
            View::Project => {
                let groups = self.model.groups();
                if groups.is_empty() {
                    children.push(empty_list_text("暂无项目，点击 + 新建项目", p));
                }
                for group in &groups {
                    if scroll_target
                        .as_ref()
                        .is_some_and(|target| group.tasks.iter().any(|task| task.id == *target))
                    {
                        self.list_scroll.scroll_to_item(children.len());
                    }
                    children.push(
                        self.render_group(window, weak, group, None, cx)
                            .into_any_element(),
                    );
                }
            }
            View::Time => {
                let all = self.model.time_entries();
                let visible: Vec<_> = all
                    .iter()
                    .filter(|(_, task)| {
                        self.visible_tasks(
                            &crate::sidebar_model::ProjectGroup {
                                cwd: task.cwd.clone(),
                                project: String::new(),
                                project_type: String::new(),
                                tags: vec![],
                                pinned: false,
                                fresh: false,
                                remote: false,
                                tasks: vec![(*task).clone()],
                            },
                            cx,
                        )
                        .len()
                            > 0
                    })
                    .take(if self.batch || self.expanded.contains("time") {
                        all.len()
                    } else {
                        30
                    })
                    .collect();
                if all.is_empty() {
                    children.push(empty_list_text("暂无会话，新建会话后会按时间显示在这里", p));
                }
                let visible_count = visible.len();
                if self.batch {
                    children.push(self.render_batch_timeline(weak, cx));
                }
                for (cwd, task) in visible {
                    if scroll_target
                        .as_ref()
                        .is_some_and(|target| task.id == *target)
                    {
                        self.list_scroll.scroll_to_item(children.len());
                    }
                    let project_name = self.model.project_name(&cwd);
                    children.push(
                        self.render_session(window, weak, &task, Some(&project_name), cx)
                            .into_any_element(),
                    );
                }
                if !self.batch && all.len() > 30 {
                    children.push(more_button(
                        weak,
                        "time",
                        all.len(),
                        30,
                        self.expanded.contains("time"),
                    ));
                }
            }
            View::Tag => {
                let tag_groups = self.model.tag_groups();
                if tag_groups.is_empty() {
                    children.push(empty_list_text(
                        "暂无标签项目，在项目中添加标签后会显示在这里",
                        p,
                    ));
                }
                for tag_group in tag_groups {
                    if target_cwd
                        .as_ref()
                        .is_some_and(|cwd| tag_group.projects.iter().any(|item| item.cwd == *cwd))
                    {
                        self.list_scroll.scroll_to_item(children.len());
                    }
                    let tag = tag_group.tag;
                    let projects = tag_group.projects;
                    let collapsed = self
                        .model
                        .state
                        .collapsed_tags
                        .get(&tag)
                        .copied()
                        .unwrap_or(false);
                    let click_weak = weak.clone();
                    let tag_for_click = tag.clone();
                    let display_tag = tag_label(&tag).to_string();
                    let mut group_column = div().flex().flex_col().gap_1().child(
                        MyButton::new(format!("tag-{tag}"))
                            .accessibility_label(display_tag.clone())
                            .small()
                            .ghost()
                            .block()
                            .child(
                                div()
                                    .id(format!("tag-label-{tag}"))
                                    .test_support()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_start()
                                    .gap_1()
                                    .child(
                                        MyIcon::new(if collapsed {
                                            "ChevronRight"
                                        } else {
                                            "ChevronDown"
                                        })
                                        .size(px(crate::ui_metrics::icon::INLINE))
                                        .color(p.text_tertiary),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .child(display_tag),
                                    ),
                            )
                            .on_click(move |_, cx| {
                                weak_emit(
                                    &click_weak,
                                    SidebarEvent::ToggleTag(tag_for_click.clone()),
                                    cx,
                                )
                            }),
                    );
                    if !collapsed {
                        group_column =
                            group_column.child(div().flex().flex_col().gap_1().children(
                                projects.iter().map(|group| {
                                    self.render_group(window, weak, group, Some(&tag), cx)
                                }),
                            ));
                    }
                    children.push(group_column.into_any_element());
                }
            }
        }
        children
    }

    pub(super) fn render_group(
        &self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        group: &crate::sidebar_model::ProjectGroup,
        _tag: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let tasks = self.visible_tasks(group, cx);
        // 三档与行内状态点同源：绿=回合运行中、黄=存活且已跑过回合、红=未查看的异常（进程不在也保留）；其余只进灰色总数。
        let (mut busy, mut idle, mut failed) = (0usize, 0usize, 0usize);
        let mut active = Vec::with_capacity(tasks.len());
        for task in &tasks {
            let state = self.run_state(&task.id, cx);
            match state {
                SessionRunState::Running => busy += 1,
                SessionRunState::Failed => failed += 1,
                SessionRunState::Done => idle += 1,
                SessionRunState::Stopped => {}
            }
            active.push(matches!(state, SessionRunState::Running));
        }
        let total = tasks.len();
        let collapsed = self
            .model
            .state
            .collapsed_groups
            .get(&group.cwd)
            .copied()
            .unwrap_or(false);
        let expanded = self.expanded.contains(&group.cwd);
        let header_weak = weak.clone();
        let header_cwd = group.cwd.clone();
        let context_weak = weak.clone();
        let context_cwd = group.cwd.clone();
        let header = div()
                    .id(format!("group-{}", group.cwd))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(
                        MyIcon::new("Grip")
                            .size(px(crate::ui_metrics::icon::TINY))
                            .color(p.text_tertiary),
                    )
                    .on_mouse_down(
                        my_gpui_kit::MouseButton::Right,
                        move |event: &my_gpui_kit::MouseDownEvent, _, cx| {
                            weak_emit(
                                &context_weak,
                                SidebarEvent::OpenContext(
                                    context_cwd.clone(),
                                    event.position.x.as_f32(),
                                    event.position.y.as_f32(),
                                ),
                                cx,
                            )
                        },
                    )
                    .child(group_icon_button(
                        format!("caret-{}", group.cwd),
                        if collapsed {
                            "ChevronRight"
                        } else {
                            "ChevronDown"
                        },
                        "折叠项目",
                        p.text_tertiary,
                        cx,
                        {
                            let weak = header_weak.clone();
                            let cwd = header_cwd.clone();
                            move |_, cx| {
                                weak_emit(&weak, SidebarEvent::ToggleGroup(cwd.clone()), cx)
                            }
                        },
                    ))
                    .child(
                        my_gpui_kit::MyBadge::new()
                            .label(project_type_label(&group.project_type))
                            .tone(my_gpui_kit::MyTone::Info),
                    )
                    .when(group.remote, |this| {
                        this.child(MyIcon::new("Cloud").size(px(crate::ui_metrics::icon::INLINE)))
                    })
                    .when(group.pinned, |this| {
                        this.child(MyIcon::new("Top").size(px(crate::ui_metrics::icon::INLINE)).color(p.accent))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(p.text_secondary)
                            .child(group.project.clone()),
                    )
                    .when(
                        self.model
                            .state
                            .projects
                            .get(&group.cwd)
                            .and_then(|meta| meta.expert_agent_names.as_ref())
                            .is_some_and(|names| !names.is_empty()),
                        |this| this.child(MyIcon::new("Users").size(px(crate::ui_metrics::icon::INLINE))),
                    )
                    .child(div().when(busy > 0, |this| {
                        this.child(state_metric(busy.to_string(), p.success_text))
                    }))
                    .child(div().when(idle > 0, |this| {
                        this.child(state_metric(idle.to_string(), p.warning_text))
                    }))
                    .child(div().when(failed > 0, |this| {
                        this.child(state_metric(failed.to_string(), p.danger_text))
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .min_w(px(20.0))
                            .h(px(16.0))
                            .px(px(5.0))
                            .rounded_full()
                            .border_1()
                            .border_color(p.border_subtle)
                            .bg(p.bg_elevated)
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(total.to_string()),
                    )
                    .child(group_icon_button(
                        format!("project-files-{}", group.cwd),
                        "FileTree",
                        "打开项目文件树",
                        p.text_tertiary,
                        cx,
                        {
                            let weak = weak.clone();
                            move |_, cx| weak_emit(&weak, SidebarEvent::OpenFileTree, cx)
                        },
                    ))
                    .child(group_icon_button(
                        format!("project-new-{}", group.cwd),
                        "Plus",
                        "项目新建会话",
                        p.text_tertiary,
                        cx,
                        {
                            let weak = weak.clone();
                            let cwd = group.cwd.clone();
                            move |_, cx| {
                                weak_emit(
                                    &weak,
                                    SidebarEvent::ProjectMenu(cwd.clone(), "new".into()),
                                    cx,
                                )
                            }
                        },
                    ));
        // 整行都可拖：手柄只是视觉提示，拖项目名/空白处同样能起拖。
        let header = if let Some(tag) = _tag {
            Draggable::new(
                TagProjectDrag {
                    tag: tag.into(),
                    project: group.cwd.clone(),
                },
                header,
            )
            .id(format!("tag-drag-{}", group.cwd))
            .label(group.project.clone())
            .into_any_element()
        } else {
            Draggable::new(ProjectDrag(group.cwd.clone()), header)
                .id(format!("project-drag-{}", group.cwd))
                .label(group.project.clone())
                .into_any_element()
        };
        let batch_bar: my_gpui_kit::AnyElement =
            if self.batch && self.batch_scope.as_deref() == Some(group.cwd.as_str()) {
                let selectable: Vec<&omp_core::catalog::SessionMeta> = tasks
                    .iter()
                    .filter(|task| self.in_batch_scope(&task.id) && !self.status(&task.id, cx).0)
                    .collect();
                let total = selectable.len();
                let selected = selectable
                    .iter()
                    .filter(|task| self.selected.contains(&task.id))
                    .count();
                let running_excluded = tasks
                    .iter()
                    .filter(|task| self.in_batch_scope(&task.id) && self.status(&task.id, cx).0)
                    .count();
                let selection = crate::sidebar_actions::batch_selection_state(selected, total);
                let summary =
                    crate::sidebar_actions::batch_summary(selected, total, running_excluded);
                div()
                    .id(format!("group-batch-{}", group.cwd))
                    .test_support()
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .child(
                        my_gpui_kit::MyCheckbox::new(format!("group-select-all-{}", group.cwd))
                            .checked(matches!(
                                selection,
                                crate::sidebar_actions::BatchSelectionState::All
                            ))
                            .indeterminate(matches!(
                                selection,
                                crate::sidebar_actions::BatchSelectionState::Indeterminate
                            ))
                            .on_change({
                                let weak = weak.clone();
                                move |checked, _, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::SetBatchSelection(checked),
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(div().flex_1().child(summary))
                    .child(
                        MyButton::new(format!("group-batch-cancel-{}", group.cwd))
                            .label("取消")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::CancelBatch, cx)
                            }),
                    )
                    .child(
                        MyButton::new(format!("group-batch-archive-{}", group.cwd))
                            .label("归档所选")
                            .small()
                            .danger()
                            .disabled(selected == 0)
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| weak_emit(&weak, SidebarEvent::BatchArchive, cx)
                            }),
                    )
                    .into_any_element()
            } else {
                div().into_any_element()
            };
        let group_el: my_gpui_kit::AnyElement = div()
            .id(format!("group-body-{}", group.cwd))
            .flex()
            .flex_col()
            .gap_0p5()
            .child(header)
            .child(batch_bar)
            .child(if collapsed {
                div().into_any_element()
            } else if tasks.is_empty() {
                if group.fresh {
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("这个项目还没有会话")
                        .child(
                            MyButton::new(format!("project-empty-new-{}", group.cwd))
                                .label("新建会话")
                                .small()
                                .ghost()
                                .on_click({
                                    let weak = weak.clone();
                                    let cwd = group.cwd.clone();
                                    move |_, cx| {
                                        weak_emit(
                                            &weak,
                                            SidebarEvent::ProjectMenu(cwd.clone(), "new".into()),
                                            cx,
                                        )
                                    }
                                }),
                        )
                        .into_any_element()
                } else {
                    div()
                        .px_2()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("全部会话已归档")
                        .child(
                            MyButton::new(format!("project-empty-recycle-{}", group.cwd))
                                .label("回收站")
                                .small()
                                .ghost()
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, cx| {
                                        weak_emit(&weak, SidebarEvent::More("recycle".into()), cx)
                                    }
                                }),
                        )
                        .into_any_element()
                }
            } else {
                let mut children: Vec<my_gpui_kit::AnyElement> = Vec::new();
                if !group.tags.is_empty() {
                    children.push(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .px_1()
                            .children(
                                group
                                    .tags
                                    .iter()
                                    .map(|tag| my_gpui_kit::MyTag::new(tag.clone())),
                            )
                            .into_any_element(),
                    );
                }
                let shown = preview_tasks(&tasks, &active, expanded, self.batch);
                let mut sessions: Vec<my_gpui_kit::AnyElement> = shown
                    .iter()
                    .map(|task| {
                        self.render_session(window, weak, task, None, cx)
                            .into_any_element()
                    })
                    .collect();
                let hidden = tasks.len() > shown.len();
                if !self.batch && tasks.len() > 6 && (expanded || hidden) {
                    sessions.push(more_button(weak, &group.cwd, tasks.len(), 6, expanded));
                }
                children.extend(sessions);
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(children)
                    .into_any_element()
            })
            .into_any_element();
        if _tag.is_some() {
            let drop_weak = weak.clone();
            let drop_target = group.cwd.clone();
            div()
                .id(format!("tag-drop-{}", group.cwd))
                .rounded(px(6.0))
                .drag_over::<TagProjectDrag>(move |style, _, _, _| style.bg(p.accent_subtle))
                .can_drop(|payload, _, _| payload.is::<TagProjectDrag>())
                .on_drop::<TagProjectDrag>(move |dragged: &TagProjectDrag, _, cx| {
                    weak_emit(
                        &drop_weak,
                        SidebarEvent::MoveTagProject(
                            dragged.tag.clone(),
                            dragged.project.clone(),
                            drop_target.clone(),
                        ),
                        cx,
                    )
                })
                .child(group_el)
                .into_any_element()
        } else {
            let drop_weak = weak.clone();
            let drop_cwd = group.cwd.clone();
            div()
                .id(format!("project-drop-{}", group.cwd))
                .rounded(px(6.0))
                .drag_over::<ProjectDrag>(move |style, _, _, _| style.bg(p.accent_subtle))
                .can_drop(|payload, _, _| payload.is::<ProjectDrag>())
                .on_drop::<ProjectDrag>(move |dragged: &ProjectDrag, _, cx| {
                    weak_emit(
                        &drop_weak,
                        SidebarEvent::MoveProject(dragged.0.clone(), drop_cwd.clone()),
                        cx,
                    )
                })
                .child(group_el)
                .into_any_element()
        }
    }
}
