use super::*;
use super::events::*;
use super::schedule::*;

impl SidebarView {
    pub(super) fn schedule_cards_view(
        &self,
        tasks: &[crate::management::ScheduleTask],
        runs: &[crate::management::ScheduleRunRecord],
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        if self.management.schedules.is_none() {
            return div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("暂无定时任务数据")
                .into_any_element();
        }
        if tasks.is_empty() {
            return my_gpui_kit::MyEmpty::new("还没有定时任务，点击「新建定时任务」创建一个")
                .compact(true)
                .into_any_element();
        }
        let dirs = self.workbench.read(cx).dirs.clone();
        let now = now_ms();
        let cards: Vec<_> = tasks
            .iter()
            .map(|task| {
                let running = runs.iter().any(|run| {
                    run.schedule_id == task.id
                        && run.status == crate::management::ScheduleRunStatus::Running
                });
                let next = if task.enabled {
                    match crate::management::cron_next(&dirs, &task.cron, now) {
                        Ok(next) => format!("下次 {}", format_time(next)),
                        Err(error) => format!("cron 错误：{error}"),
                    }
                } else {
                    "已停用".into()
                };
                let dim = !task.enabled;
                div()
                    .id(format!("schedule-card-{}", task.id))
                    .h(px(152.0))
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .border_1()
                    .border_color(p.border_subtle)
                    .rounded(px(8.0))
                    .bg(p.bg_elevated)
                    .hover(|style| style.border_color(p.border_strong))
                    .test_support()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .when(dim, |this| this.opacity(0.6))
                                    .child(task.name.clone()),
                            )
                            .when(running, |this| {
                                this.child(
                                    my_gpui_kit::MyStatusTag::new("运行中")
                                        .tone(my_gpui_kit::MyTone::Info),
                                )
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .line_clamp(2)
                            .when(dim, |this| this.opacity(0.6))
                            .child(task.prompt.clone()),
                    )
                    .child(
                        div()
                            .id(format!("schedule-meta-{}", task.id))
                            .test_support()
                            .mt_auto()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .when(dim, |this| this.opacity(0.6))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .child(crate::management::cron_describe(&task.cron)),
                            )
                            .child(
                                div()
                                    .id(format!("schedule-next-{}", task.id))
                                    .test_support()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id(format!("schedule-next-label-{}", task.id))
                                            .test_support()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(p.text_tertiary)
                                            .child(next),
                                    )
                                    .child(
                                        div()
                                            .id(format!("schedule-project-{}", task.id))
                                            .test_support()
                                            .flex_none()
                                            .max_w(gpui::relative(0.4))
                                            .min_w_0()
                                            .truncate()
                                            .text_right()
                                            .child(self.model.project_name(&task.cwd)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                my_gpui_kit::MyToggle::new(format!(
                                    "schedule-toggle-{}",
                                    task.id
                                ))
                                .checked(task.enabled)
                                .size(my_gpui_kit::ControlSize::Small)
                                .on_change({
                                    let weak = weak.clone();
                                    let id = task.id.clone();
                                    move |value, _, cx| {
                                        weak_emit(
                                            &weak,
                                            SidebarEvent::ToggleSchedule(id.clone(), value),
                                            cx,
                                        )
                                    }
                                }),
                            )
                            .child(div().flex_1())
                            .child(schedule_icon_action(
                                weak,
                                format!("run-{}", task.id),
                                "VideoPlay",
                                "立即执行",
                                running,
                                SidebarEvent::RunSchedule(task.id.clone()),
                            ))
                            .child(schedule_icon_action(
                                weak,
                                format!("history-{}", task.id),
                                "Clock",
                                "执行记录",
                                false,
                                SidebarEvent::OpenScheduleHistory(task.id.clone()),
                            ))
                            .child(schedule_icon_action(
                                weak,
                                format!("edit-{}", task.id),
                                "EditPen",
                                "编辑",
                                false,
                                SidebarEvent::EditSchedule(task.id.clone()),
                            ))
                            .child(schedule_icon_action(
                                weak,
                                format!("delete-{}", task.id),
                                "Delete",
                                "删除",
                                false,
                                SidebarEvent::DeleteSchedule(task.id.clone()),
                            )),
                    )
            })
            .collect();
        div()
            .grid()
            .grid_cols(3)
            .gap_2()
            .w_full()
            .children(cards)
            .into_any_element()
    }

    pub(super) fn schedule_editor_view(
        &self,
        editor: &ScheduleDraft,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let inputs = &self.management.inputs;
        let mut project_options: Vec<String> = Vec::new();
        for cwd in &self.model.state.project_order {
            if self
                .model
                .state
                .projects
                .get(cwd)
                .is_some_and(|meta| meta.remote.is_none() && meta.archived_at.is_none())
                && !project_options.contains(cwd)
            {
                project_options.push(cwd.clone());
            }
        }
        for (cwd, meta) in &self.model.state.projects {
            if meta.remote.is_none()
                && meta.archived_at.is_none()
                && !project_options.contains(cwd)
            {
                project_options.push(cwd.clone());
            }
        }
        if !editor.cwd.trim().is_empty() && !project_options.contains(&editor.cwd) {
            project_options.push(editor.cwd.clone());
        }
        let project_label = if editor.cwd.trim().is_empty() {
            "选择归属项目".to_string()
        } else {
            self.model.project_name(&editor.cwd)
        };
        let mut project_select = my_gpui_kit::MyDropdown::new(
            "schedule-project-select",
            "归属项目",
        )
        .width(px(360.0))
        .placement(my_gpui_kit::DropdownPlacement::BottomStart)
        .searchable("筛选项目")
        .trigger(schedule_select_trigger(p, project_label));
        for cwd in &project_options {
            let weak = weak.clone();
            let value = cwd.clone();
            project_select = project_select.item(
                my_gpui_kit::MyDropdownItem::new(self.model.project_name(cwd))
                    .value(cwd.clone())
                    .on_click(move |_, cx| {
                        weak_emit(&weak, SidebarEvent::ScheduleCwdChange(value.clone()), cx)
                    }),
            );
        }
        let pick_folder = MyButton::new("schedule-pick-folder")
            .label("选择文件夹…")
            .small()
            .on_click({
                let weak = weak.clone();
                let start = (!editor.cwd.trim().is_empty())
                    .then(|| std::path::PathBuf::from(editor.cwd.trim()));
                move |window: &mut Window, cx: &mut my_gpui_kit::App| {
                    let mut options = my_gpui_kit::ext::file_dialog::PickFolderOptions::new();
                    options.prompt = Some("选择归属项目文件夹".into());
                    options.directory = start.clone();
                    let weak = weak.clone();
                    my_gpui_kit::ext::file_dialog::pick_folder(
                        window,
                        cx,
                        options,
                        move |path, _, cx| {
                            if let my_gpui_kit::ext::FileDialogOutcome::Picked(path) = path {
                                weak_emit(
                                    &weak,
                                    SidebarEvent::ScheduleCwdChange(
                                        path.to_string_lossy().to_string(),
                                    ),
                                    cx,
                                );
                            }
                        },
                    );
                }
            });
        let preset_select = div()
            .id("schedule-cron-preset-group")
            .test_support()
            .w_full()
            .child(
                my_gpui_kit::MySegmented::new(
                    "schedule-cron-preset",
                    SCHEDULE_CRON_PRESETS.iter().map(|(_, label)| *label),
                )
                .selected(editor.cron_preset.min(SCHEDULE_CRON_PRESETS.len() - 1))
                .size(my_gpui_kit::ControlSize::Small)
                .fill()
                .on_change({
                    let weak = weak.clone();
                    move |index, _, cx| {
                        weak_emit(&weak, SidebarEvent::ScheduleCronPresetChange(index), cx)
                    }
                }),
            );
        let mut weekday_select = my_gpui_kit::MySelect::new("schedule-cron-weekday")
            .selected_value(Some(editor.cron_weekday.clone().into()))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some((value, _)) = SCHEDULE_WEEKDAYS.get(index) {
                        weak_emit(
                            &weak,
                            SidebarEvent::ScheduleCronWeekdayChange((*value).to_string()),
                            cx,
                        );
                    }
                }
            });
        for (value, label) in SCHEDULE_WEEKDAYS {
            weekday_select = weekday_select.option(value, label);
        }
        let cron_fields: my_gpui_kit::AnyElement = match editor.cron_preset {
            0 | 1 => schedule_sub_input(p, "时间（HH:mm）", inputs.get(1)),
            2 => div()
                .grid()
                .grid_cols(2)
                .gap_2()
                .child(schedule_sub_input(p, "时间（HH:mm）", inputs.get(1)))
                .child(schedule_sub_field(p, "星期", weekday_select))
                .into_any_element(),
            3 => div()
                .grid()
                .grid_cols(2)
                .gap_2()
                .child(schedule_sub_input(p, "时间（HH:mm）", inputs.get(1)))
                .child(schedule_sub_input(p, "每月几号（1–31）", inputs.get(2)))
                .into_any_element(),
            4 => schedule_sub_input(p, "每小时第几分钟（0–59）", inputs.get(4)),
            5 => schedule_sub_input(p, "间隔分钟（1–59）", inputs.get(3)),
            _ => schedule_sub_input(p, "cron 表达式", inputs.get(5)),
        };
        let preview: my_gpui_kit::AnyElement = match editor.effective_cron() {
            Ok(cron) => {
                let dirs = self.workbench.read(cx).dirs.clone();
                let times = crate::management::cron_next_n(&dirs, &cron, now_ms(), 5);
                if times.is_empty() {
                    div()
                        .text_xs()
                        .text_color(p.danger_text)
                        .child("cron 表达式不合法（标准 5 字段：分 时 日 月 周）")
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .w_full()
                        .p_2()
                        .rounded(px(6.0))
                        .bg(p.bg_elevated)
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child(format!(
                                    "{} · 接下来 5 次",
                                    crate::management::cron_describe(&cron)
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .children(times.into_iter().map(|time| {
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(format_time(time))
                                })),
                        )
                        .into_any_element()
                }
            }
            Err(error) => div()
                .text_xs()
                .text_color(p.danger_text)
                .child(error)
                .into_any_element(),
        };
        let (selected_model, mut levels) = {
            let wb = self.workbench.read(cx);
            let model_key = if editor.model.trim().is_empty() {
                wb.selected_model.clone()
            } else {
                editor.model.clone()
            };
            (model_key.clone(), wb.thinking_options_for(&model_key))
        };
        if !editor.thinking.trim().is_empty() && !levels.contains(&editor.thinking) {
            levels.push(editor.thinking.clone());
        }
        let model_label = if selected_model.is_empty() {
            "跟随默认".to_string()
        } else {
            selected_model.clone()
        };
        let model_data = crate::model_picker::ModelMenuData::from_workbench(&self.workbench.read(cx));
        let Some(model_search) = self.management.model_search.clone() else {
            return div().into_any_element();
        };
        let model_query = self.management.model_query.trim().to_string();
        let model_active = self.management.model_picker_active.clone();
        let model_width = if !model_query.is_empty() {
            px(360.0)
        } else if model_active.is_some() {
            px(500.0)
        } else {
            px(270.0)
        };
        let select_weak = weak.clone();
        let provider_weak = weak.clone();
        let manage_weak = weak.clone();
        let model_hooks = crate::model_picker::ModelMenuHooks {
            on_select: Rc::new(move |selector, _window, cx| {
                weak_emit(&select_weak, SidebarEvent::ScheduleModelChange(selector), cx)
            }),
            on_provider: Rc::new(move |provider_id, cx| {
                if let Some(entity) = provider_weak.upgrade() {
                    entity.update(cx, |this, cx| {
                        if this.management.model_picker_active.as_deref() != Some(provider_id) {
                            this.management.model_picker_active = Some(provider_id.to_string());
                            cx.notify();
                        }
                    });
                }
            }),
            on_manage: Rc::new(move |_window, cx| {
                if let Some(entity) = manage_weak.upgrade() {
                    entity.update(cx, |this, cx| {
                        this.workbench.update(cx, |_wb, cx| {
                            cx.emit(crate::workbench::UiEvent::ManageModels)
                        });
                        cx.notify();
                    });
                }
            }),
            // 定时任务编辑器下拉不做预设切换/管理：空钩子。
            on_preset: Rc::new(|_, _, _| {}),
            on_manage_presets: Rc::new(|_, _| {}),
        };
        let schedule_menu_weak = weak.clone();
        let model_select = my_gpui_kit::MyDropdown::new("schedule-model-select", "模型")
            .width(model_width)
            .placement(my_gpui_kit::DropdownPlacement::BottomStart)
            .trigger(schedule_select_trigger(p, model_label))
            .body(move |window, cx, close, menu_focus| {
                crate::model_picker::render_model_menu(
                    window,
                    cx,
                    &model_data,
                    &model_search,
                    &model_query,
                    &selected_model,
                    model_active.as_deref(),
                    "schedule-model-select",
                    menu_focus,
                    model_hooks.clone(),
                    close,
                )
            })
            .on_open_change(move |open, _window, cx| {
                if open {
                    return;
                }
                if let Some(entity) = schedule_menu_weak.upgrade() {
                    entity.update(cx, |this, cx| {
                        if this.management.model_picker_active.take().is_some() {
                            cx.notify();
                        }
                    });
                }
            });
        let thinking_label = if editor.thinking.trim().is_empty() {
            "跟随默认".to_string()
        } else {
            editor.thinking.clone()
        };
        let reset_weak = weak.clone();
        let mut thinking_select = my_gpui_kit::MyDropdown::new("schedule-thinking-select", "思考强度")
            .width(px(200.0))
            .placement(my_gpui_kit::DropdownPlacement::BottomStart)
            .trigger(schedule_select_trigger(p, thinking_label))
            .item(
                my_gpui_kit::MyDropdownItem::new("跟随默认")
                    .value("")
                    .on_click(move |_, cx| {
                        weak_emit(
                            &reset_weak,
                            SidebarEvent::ScheduleThinkingChange(String::new()),
                            cx,
                        )
                    }),
            );
        for level in &levels {
            let weak = weak.clone();
            let value = level.clone();
            thinking_select = thinking_select.item(
                my_gpui_kit::MyDropdownItem::new(level.clone())
                    .value(level.clone())
                    .on_click(move |_, cx| {
                        weak_emit(&weak, SidebarEvent::ScheduleThinkingChange(value.clone()), cx)
                    }),
            );
        }
        let mut mode_select = my_gpui_kit::MySelect::new("schedule-mode-select")
            .selected_value(Some(editor.mode.clone().into()))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some((_, label)) = SCHEDULE_MODES.get(index) {
                        weak_emit(
                            &weak,
                            SidebarEvent::ScheduleModeChange((*label).to_string()),
                            cx,
                        );
                    }
                }
            });
        for (value, label) in SCHEDULE_MODES {
            mode_select = mode_select.option(value, label);
        }
        let attachments = div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        MyButton::new("schedule-add-attachment")
                            .label("添加附件")
                            .icon("Paperclip")
                            .small()
                            .on_click({
                                let weak = weak.clone();
                                let start = (!editor.cwd.trim().is_empty())
                                    .then(|| std::path::PathBuf::from(editor.cwd.trim()));
                                move |window: &mut Window, cx: &mut my_gpui_kit::App| {
                                    let mut options =
                                        my_gpui_kit::ext::file_dialog::OpenFileOptions::new();
                                    options.multiple = true;
                                    options.directory = start.clone();
                                    let weak = weak.clone();
                                    my_gpui_kit::ext::file_dialog::open_file(
                                        window,
                                        cx,
                                        options,
                                        move |paths, _, cx| {
                                            let my_gpui_kit::ext::FileDialogOutcome::Picked(paths) =
                                                paths
                                            else {
                                                return;
                                            };
                                            let paths: Vec<String> = paths
                                                .into_iter()
                                                .map(|path| path.to_string_lossy().to_string())
                                                .collect();
                                            if !paths.is_empty() {
                                                weak_emit(
                                                    &weak,
                                                    SidebarEvent::ScheduleAttachmentsAdd(paths),
                                                    cx,
                                                );
                                            }
                                        },
                                    );
                                }
                            }),
                    ),
            )
            .children(editor.attachments.iter().enumerate().map(|(index, path)| {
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
                            .truncate()
                            .child(path.clone()),
                    )
                    .child(schedule_icon_action(
                        weak,
                        format!("schedule-attachment-{index}"),
                        "X",
                        "移除附件",
                        false,
                        SidebarEvent::ScheduleAttachmentRemove(index),
                    ))
            }));
        let Some(prompt) = self.management.prompt.as_ref() else {
            return div().into_any_element();
        };
        let optimizing = self.management.optimizing;
        let optimize_weak = weak.clone();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(schedule_input_row("任务标题", inputs.first()))
            .child(
                my_gpui_kit::MyFieldRow::new("归属项目").child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(project_select))
                        .child(pick_folder),
                ),
            )
            .child(
                my_gpui_kit::MyFieldRow::new("触发规则").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w_full()
                        .child(preset_select)
                        .child(cron_fields)
                        .child(preview),
                ),
            )
            .child(
                my_gpui_kit::MyFieldRow::new("执行内容").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w_full()
                        .child(
                            my_gpui_kit::MyTextArea::new(prompt)
                                .rows(5)
                                .placeholder("留空可点击下方「优化提示词」自动生成执行内容")
                                .accessibility_label("定时任务执行内容"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .w_full()
                                .child(
                                    MyButton::new("optimize-schedule-prompt")
                                        .label(if optimizing {
                                            "优化中…"
                                        } else {
                                            "优化提示词"
                                        })
                                        .icon("MagicStick")
                                        .small()
                                        .secondary()
                                        .disabled(optimizing)
                                        .on_click(move |_, cx| {
                                            weak_emit(
                                                &optimize_weak,
                                                SidebarEvent::OptimizeSchedulePrompt,
                                                cx,
                                            )
                                        }),
                                )
                                .when(optimizing, |this| {
                                    this.child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_tertiary)
                                            .child("正在根据已填写信息生成并优化"),
                                    )
                                }),
                        ),
                ),
            )
            .child(my_gpui_kit::MyFieldRow::new("模型").child(model_select))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_2()
                    .child(my_gpui_kit::MyFieldRow::new("思考强度").child(thinking_select))
                    .child(my_gpui_kit::MyFieldRow::new("模式").child(mode_select)),
            )
            .child(my_gpui_kit::MyFieldRow::new("附件").child(attachments))
            .child(
                my_gpui_kit::MyToggle::new("schedule-enabled")
                    .label("启用任务")
                    .checked(editor.enabled)
                    .on_change({
                        let weak = weak.clone();
                        move |value, _, cx| {
                            weak_emit(&weak, SidebarEvent::ScheduleEnabledChange(value), cx)
                        }
                    }),
            )
            .into_any_element()
    }

    pub(super) fn schedule_history_view(
        &self,
        id: &str,
        tasks: &[crate::management::ScheduleTask],
        runs: &[crate::management::ScheduleRunRecord],
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let task = tasks.iter().find(|task| task.id == id).cloned();
        let mut records: Vec<&crate::management::ScheduleRunRecord> =
            runs.iter().filter(|run| run.schedule_id == id).collect();
        records.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        records.truncate(crate::management::RUNS_PER_SCHEDULE);
        let meta = task
            .as_ref()
            .map(|task| {
                let next = if task.enabled {
                    let dirs = self.workbench.read(cx).dirs.clone();
                    match crate::management::cron_next(&dirs, &task.cron, now_ms()) {
                        Ok(next) => format!("下次 {}", format_time(next)),
                        Err(error) => format!("cron 错误：{error}"),
                    }
                } else {
                    "已停用".into()
                };
                format!(
                    "{} · {} · {}",
                    crate::management::cron_describe(&task.cron),
                    self.model.project_name(&task.cwd),
                    next
                )
            })
            .unwrap_or_default();
        let head = div()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(
                                task.as_ref()
                                    .map(|task| task.name.clone())
                                    .unwrap_or_else(|| id.to_string()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .truncate()
                            .child(meta),
                    ),
            )
            .child(
                MyButton::new("schedule-history-run")
                    .label("立即执行")
                    .small()
                    .secondary()
                    .on_click({
                        let weak = weak.clone();
                        let id = id.to_string();
                        move |_, cx| {
                            weak_emit(&weak, SidebarEvent::RunSchedule(id.clone()), cx)
                        }
                    }),
            )
            .child(
                MyButton::new("schedule-history-back")
                    .label("返回列表")
                    .small()
                    .secondary()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::CloseScheduleHistory, cx)
                    }),
            );
        let list: my_gpui_kit::AnyElement = if records.is_empty() {
            my_gpui_kit::MyEmpty::new("还没有执行记录")
                .compact(true)
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child(format!("共 {} 次执行", records.len())),
                )
                .children(records.into_iter().map(|run| {
                    let duration = if run.ended_at > 0 {
                        format!("{} 秒", (run.ended_at - run.started_at).max(0) / 1000)
                    } else {
                        "—".into()
                    };
                    let trigger = match run.trigger {
                        crate::management::ScheduleTrigger::Cron => "定时触发",
                        crate::management::ScheduleTrigger::Manual => "手动触发",
                    };
                    div()
                        .id(format!("schedule-run-{}", run.id))
                        .test_support()
                        .p_3()
                        .border_1()
                        .border_color(p.border_subtle)
                        .rounded(px(8.0))
                        .bg(p.bg_elevated)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    my_gpui_kit::MyStatusTag::new(schedule_status(run.status))
                                        .tone(schedule_run_tone(run.status)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_secondary)
                                        .child(format_time(run.started_at)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(trigger),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(format!("耗时 {duration}")),
                                )
                                .child(div().flex_1())
                                .when(!run.session_id.is_empty(), |this| {
                                    this.child(
                                        MyButton::new(format!(
                                            "schedule-open-session-{}",
                                            run.id
                                        ))
                                        .label("打开会话")
                                        .small()
                                        .ghost_primary()
                                        .on_click({
                                            let weak = weak.clone();
                                            let session_id = run.session_id.clone();
                                            move |_, cx| {
                                                weak_emit(
                                                    &weak,
                                                    SidebarEvent::OpenScheduleSession(
                                                        session_id.clone(),
                                                    ),
                                                    cx,
                                                )
                                            }
                                        }),
                                    )
                                }),
                        )
                        .when(!run.error.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(p.danger_text)
                                    .truncate()
                                    .child(run.error.clone()),
                            )
                        })
                }))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(head)
            .child(list)
            .into_any_element()
    }

    pub(super) fn render_sync_panel(
        &self,
        cwd: &str,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let status = self.sync.status.as_ref();
        let hosts = if self.sync.hosts.is_empty() {
            "无已保存连接".to_string()
        } else {
            self.sync
                .hosts
                .iter()
                .map(|host| format!("{} ({})", host.name, host.host))
                .collect::<Vec<_>>()
                .join("、")
        };
        div()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("会话同步"),
            )
            .child(div().text_xs().child(format!("项目：{cwd}")))
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(format!("远程主机：{hosts}")),
            )
            .when_some(status, |this, status| {
                this.child(div().text_xs().child(format!(
                    "Relay：{}",
                    if status.relay_host.is_empty() {
                        "未配置"
                    } else {
                        &status.relay_host
                    }
                )))
                .child(div().text_xs().child(format!(
                    "设备凭据：{}",
                    if status.configured {
                        "已配置"
                    } else {
                        "缺失"
                    }
                )))
                .child(div().text_xs().child(format!(
                    "同步密钥：{}",
                    if status.key_set {
                        "已设置"
                    } else {
                        "未设置"
                    }
                )))
            })
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("本地会话"),
            )
            .child(if self.model.sessions.is_empty() {
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("暂无本地会话")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(px(180.0))
                    .overflow_y_scrollbar()
                    .children(
                        self.model
                            .sessions
                            .iter()
                            .filter(|task| task.cwd == cwd)
                            .map(|task| {
                                let running = self.status(&task.id, cx).0;
                                let selected = self.sync.local_id.as_ref() == Some(&task.id);
                                let weak = weak.clone();
                                let id = task.id.clone();
                                div()
                                    .id(format!("sync-local-{}", task.id))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.0))
                                    .bg(if selected {
                                        p.accent_subtle
                                    } else {
                                        my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .truncate()
                                            .child(self.model.session_title(task)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_tertiary)
                                            .child(if running { "运行中" } else { "空闲" }),
                                    )
                                    .child(
                                        MyButton::new(format!("sync-select-local-{}", task.id))
                                            .label(if selected { "已选择" } else { "选择" })
                                            .small()
                                            .disabled(running || self.sync_busy)
                                            .on_click(move |_, cx| {
                                                weak_emit(
                                                    &weak,
                                                    SidebarEvent::SyncSelectLocal(id.clone()),
                                                    cx,
                                                )
                                            }),
                                    )
                            }),
                    )
                    .into_any_element()
            })
            .child(
                MyButton::new("sync-push")
                    .label("推送所选会话")
                    .small()
                    .primary()
                    .disabled(self.sync_busy || self.sync.local_id.is_none())
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| {
                            if let Some(id) = weak
                                .upgrade()
                                .and_then(|entity| entity.read(cx).sync.local_id.clone())
                            {
                                weak_emit(&weak, SidebarEvent::SyncPush(id), cx);
                            }
                        }
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                    .child("Relay 会话"),
            )
            .child(if self.sync.sessions.is_empty() {
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("暂无远端会话")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(px(220.0))
                    .overflow_y_scrollbar()
                    .children(self.sync.sessions.iter().map(|meta| {
                        let selected = self.sync.remote_id.as_ref() == Some(&meta.session_id);
                        let weak = weak.clone();
                        let meta = meta.clone();
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(6.0))
                            .bg(if selected {
                                p.accent_subtle
                            } else {
                                my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_xs().truncate().child(
                                        if meta.title.is_empty() {
                                            meta.session_id.clone()
                                        } else {
                                            meta.title.clone()
                                        },
                                    ))
                                    .child(div().text_xs().text_color(p.text_tertiary).child(
                                        format!(
                                            "{} · 版本 {} · {} 字节",
                                            meta.project_name, meta.revision, meta.bytes
                                        ),
                                    )),
                            )
                            .child(
                                MyButton::new(format!("sync-select-remote-{}", meta.session_id))
                                    .label(if selected { "已选择" } else { "选择" })
                                    .small()
                                    .disabled(self.sync_busy)
                                    .on_click({
                                        let weak = weak.clone();
                                        let meta = meta.clone();
                                        move |_, cx| {
                                            weak_emit(
                                                &weak,
                                                SidebarEvent::SyncSelectRemote(
                                                    meta.session_id.clone(),
                                                ),
                                                cx,
                                            )
                                        }
                                    }),
                            )
                            .child(
                                MyButton::new(format!("sync-pull-{}", meta.session_id))
                                    .label("拉取")
                                    .small()
                                    .disabled(self.sync_busy)
                                    .on_click({
                                        let weak = weak.clone();
                                        let meta = meta.clone();
                                        move |_, cx| {
                                            weak_emit(
                                                &weak,
                                                SidebarEvent::SyncPull(meta.clone()),
                                                cx,
                                            )
                                        }
                                    }),
                            )
                    }))
                    .into_any_element()
            })
            .when_some(self.sync.error.clone(), |this, error| {
                this.child(div().text_xs().text_color(p.danger_text).child(error))
            })
            .when_some(self.notice.clone(), |this, notice| {
                this.child(div().text_xs().text_color(p.success_text).child(notice))
            })
            .child(
                MyButton::new("sync-refresh")
                    .label("刷新状态")
                    .small()
                    .disabled(self.sync_busy)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::SyncRefresh, cx)
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("拉取冲突时由 core 返回新建、替换或分叉结果；不会静默覆盖。"),
            )
            .when(self.sync_busy, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child("同步处理中…"),
                )
            })
            .into_any_element()
    }
}
