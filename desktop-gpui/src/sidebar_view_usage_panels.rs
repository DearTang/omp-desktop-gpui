use super::*;
use super::events::*;
use super::helpers::*;
use super::helpers2::*;
use super::helpers3::*;

impl SidebarView {
    pub(super) fn render_session(
        &self,
        window: &mut Window,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        task: &omp_core::catalog::SessionMeta,
        project_name: Option<&str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let (running, _) = self.status(&task.id, cx);
        let state = self.run_state(&task.id, cx);
        let active = self.workbench.read(cx).active_id.as_ref() == Some(&task.id);
        let alive = self.workbench.read(cx).alive.contains(&task.id);
        let selected = self.selected.contains(&task.id);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let awaiting = !active
            && !selected
            && self
                .workbench
                .read(cx)
                .is_awaiting_input(&task.id, now_ms);
        let pinned = self
            .model
            .state
            .pinned_sessions
            .get(&task.id)
            .copied()
            .unwrap_or(false);
        let label = self.model.label_color(&task.id, false);
        let id = task.id.clone();
        let select_weak = weak.clone();
        let select_id = id.clone();
        let display_title = self.model.session_title(task);
        let open_label = match project_name {
            Some(name) => format!("{display_title} · {name}"),
            None => display_title.clone(),
        };
        let time = relative_time(task.modified);
        let located = self.located.as_deref() == Some(task.id.as_str());
        let label_color = label.map(label_dot_color);
        let keep_alive = running && self.workbench.read(cx).keep_alive.contains(&task.id);
        let focus = window
            .use_keyed_state(
                my_gpui_kit::ElementId::Name(format!("session-focus-{}", task.id).into()),
                cx,
                |_, cx| cx.focus_handle(),
            )
            .read(cx)
            .clone()
            .tab_stop(true);
        let focused = focus.is_focused(window);
        let row_bg = if active {
            p.accent_subtle
        } else if awaiting {
            my_gpui_kit::with_alpha(p.warning_text, 0.12)
        } else if let Some(color) = label_color {
            my_gpui_kit::with_alpha(color, 0.18)
        } else {
            my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
        };
        let border_color = if active || located || focused {
            p.accent
        } else {
            my_gpui_kit::hsla(0.0, 0.0, 0.0, 0.0)
        };
        let status_mark = match state {
            SessionRunState::Running if keep_alive => Some((p.success_text, true)),
            SessionRunState::Running => Some((p.success_text, false)),
            SessionRunState::Done => Some((p.warning_text, false)),
            SessionRunState::Failed => Some((p.danger_text, false)),
            SessionRunState::Stopped => None,
        };
        let pulse_dot = matches!(state, SessionRunState::Running) && my_gpui_kit::motion_enabled(cx);
        let open_weak = weak.clone();
        let open_id = id.clone();
        let key_weak = weak.clone();
        let key_id = id.clone();
        div()
            .id(format!("session-{}", task.id))
            .test_support()
            .relative()
            .when(project_name.is_some(), |this| {
                this.min_h(px(42.0)).py(px(4.0))
            })
            .when(project_name.is_none(), |this| this.h(px(28.0)))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(border_color)
            .bg(row_bg)
            .when(awaiting, |this| {
                this.child(
                    div()
                        .id(format!("awaiting-stripe-{}", task.id))
                        .test_support()
                        .absolute()
                        .left_0()
                        .top_1()
                        .bottom_1()
                        .w(px(2.0))
                        .rounded(px(999.0))
                        .bg(p.warning_text),
                )
            })
            .hover(move |style| {
                let style = style.bg(if active {
                    p.accent_subtle
                } else if awaiting {
                    my_gpui_kit::with_alpha(p.warning_text, 0.20)
                } else {
                    p.bg_elevated
                });
                if active || located || focused {
                    style.border_color(p.accent)
                } else {
                    style.border_color(p.border_subtle)
                }
            })
            .when_some(label_color, |this, color| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_1()
                        .bottom_1()
                        .w(px(2.0))
                        .rounded(px(999.0))
                        .bg(color),
                )
            })
            .when(self.batch, |this| {
                this.child(
                    my_gpui_kit::MyCheckbox::new(format!("select-{}", task.id))
                        .checked(self.selected.contains(&task.id))
                        .disabled(running || !self.in_batch_scope(&task.id))
                        .on_change({
                            let weak = select_weak;
                            move |_, _, cx| {
                                weak_emit(&weak, SidebarEvent::Select(select_id.clone()), cx)
                            }
                        }),
                )
            })
            .child(
                div()
                    .id(format!("open-{}", task.id))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .track_focus(&focus)
                    .role(Role::Button)
                    .aria_label(if awaiting {
                        format!("{open_label} · 待确认")
                    } else {
                        open_label
                    })
                    .aria_selected(active)
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        weak_emit(
                            &open_weak,
                            SidebarEvent::SessionMenu(open_id.clone(), "open".into()),
                            cx,
                        )
                    })
                    .on_key_down(move |event: &my_gpui_kit::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            weak_emit(
                                &key_weak,
                                SidebarEvent::SessionMenu(key_id.clone(), "open".into()),
                                cx,
                            );
                        }
                    })
                    .child(
                        div()
                            .flex_none()
                            .w(px(12.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(status_mark, |this, (color, ring)| {
                                this.child(status_dot(&task.id, color, ring, pulse_dot))
                            }),
                    )
                    .when(pinned, |this| {
                        this.child(MyIcon::new("Top").size(px(crate::ui_metrics::icon::TINY)).color(p.accent))
                    })
                    .when(awaiting, |this| {
                        this.child(awaiting_marker(task.id.clone(), p.warning_text, cx))
                    })
                    .when(task.lean, |this| {
                        this.child(div().text_xs().text_color(p.accent).child("精简"))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .id(format!("session-title-{}", task.id))
                                    .test_support()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(p.text_primary)
                                    .when(pinned, |this| {
                                        this.font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    })
                                    .child(display_title),
                            )
                            .when_some(project_name, |this, name| {
                                this.child(
                                    div()
                                        .id(format!("session-project-{}", task.id))
                                        .test_support()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(p.text_tertiary)
                                        .child(name.to_string()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(format!("session-time-{}", task.id))
                            .test_support()
                            .flex_none()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .whitespace_nowrap()
                            .child(time),
                    )
                    .when(!running && !alive, |this| {
                        // 无按钮时的 24px 占位留在点击区内，点最右侧仍能打开会话。
                        this.child(
                            div()
                                .id(format!("session-tail-{}", task.id))
                                .test_support()
                                .flex_none()
                                .w(px(24.0))
                                .h(px(24.0)),
                        )
                    }),
            )
            .when(running || alive, |this| {
                this.child(
                    div()
                        .id(format!("session-tail-{}", task.id))
                        .test_support()
                        .flex_none()
                        .w(px(24.0))
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(running, |this| {
                            let weak = weak.clone();
                            let stop_id = task.id.clone();
                            this.child(
                                MyIconButton::new(format!("session-stop-{}", task.id), "Close")
                                    .size(px(crate::ui_metrics::icon::BUTTON))
                                    .hit_size(px(24.0))
                                    .accessibility_label("停止会话")
                                    .tooltip("停止会话")
                                    .on_click(move |_, cx| {
                                        weak_emit(
                                            &weak,
                                            SidebarEvent::SessionMenu(stop_id.clone(), "stop".into()),
                                            cx,
                                        )
                                    }),
                            )
                        })
                        .when(!running && alive, |this| {
                            let weak = weak.clone();
                            let close_id = task.id.clone();
                            this.child(
                                MyIconButton::new(format!("session-close-{}", task.id), "Close")
                                    .size(px(crate::ui_metrics::icon::BUTTON))
                                    .hit_size(px(24.0))
                                    .accessibility_label("关闭会话")
                                    .tooltip("关闭会话，结束后台进程")
                                    .on_click(move |_, cx| {
                                        weak_emit(
                                            &weak,
                                            SidebarEvent::SessionMenu(close_id.clone(), "stop".into()),
                                            cx,
                                        )
                                    }),
                            )
                        }),
                )
            })
            .on_mouse_down(my_gpui_kit::MouseButton::Right, {
                let weak = weak.clone();
                let id = task.id.clone();
                move |event: &my_gpui_kit::MouseDownEvent, _, cx| {
                    weak_emit(
                        &weak,
                        SidebarEvent::OpenContext(
                            id.clone(),
                            event.position.x.as_f32(),
                            event.position.y.as_f32(),
                        ),
                        cx,
                    )
                }
            })
    }

    pub(super) fn render_context_menu(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let Some((id, x, y)) = self.context_menu.clone() else {
            return div().into_any_element();
        };
        let project_group = self
            .model
            .groups()
            .into_iter()
            .find(|group| group.cwd == id);
        let is_project = project_group.is_some() || self.model.state.projects.contains_key(&id);
        let weak_for_select = weak.clone();
        let id_for_select = id.clone();
        let items: Vec<MyMenuItem> = if let Some(group) = project_group {
            let pinned = self
                .model
                .state
                .pinned_projects
                .get(&id)
                .copied()
                .unwrap_or(false);
            let pin = MyMenuItem::new("pin", if pinned { "取消置顶" } else { "置顶" });
            let label = label_submenu_item("project-label", self.model.label_color(&id, true));
            if group.remote {
                grouped_menu_items(vec![
                    vec![pin, label],
                    vec![MyMenuItem::new("remove", "移除登记").danger(true)],
                ])
            } else {
                let mut properties = vec![pin, label];
                if !group.tasks.is_empty() {
                    properties.push(MyMenuItem::new("batch_archive", "批量归档会话"));
                }
                grouped_menu_items(vec![
                    vec![
                        MyMenuItem::new("edit", "修改项目"),
                        MyMenuItem::new("prompt", "项目提示词"),
                        MyMenuItem::new("stats", "会话统计"),
                        MyMenuItem::new("sync", "同步"),
                        MyMenuItem::new("worktree", "Worktree"),
                    ],
                    properties,
                    vec![MyMenuItem::new("archive", "归档项目").danger(true)],
                ])
            }
        } else {
            let task = self.model.sessions.iter().find(|task| task.id == id);
            let running = task.is_some_and(|task| self.status(&task.id, cx).0);
            let failed = task.is_some_and(|task| self.status(&task.id, cx).1);
            let pinned = self
                .model
                .state
                .pinned_sessions
                .get(&id)
                .copied()
                .unwrap_or(false);
            let keep_alive = self.workbench.read(cx).keep_alive.contains(&id);
            let remote = task.is_some_and(|task| task.cwd.starts_with("remote:"));
            let mut runtime = Vec::new();
            if running {
                runtime.push(MyMenuItem::new("stop", "停止会话"));
                runtime.push(MyMenuItem::new(
                    "keep_alive",
                    if keep_alive { "取消保活" } else { "保活" },
                ));
            }
            let mut properties = vec![
                MyMenuItem::new("pin", if pinned { "取消置顶" } else { "置顶" }),
                label_submenu_item("label", self.model.label_color(&id, false)),
            ];
            if failed && !remote {
                properties.push(MyMenuItem::new("clear_abnormal", "清除异常标识"));
            }
            properties.push(MyMenuItem::new("rename", "重命名会话"));
            let mut copy_sync = vec![MyMenuItem::new("copy_id", "复制会话 ID")];
            let mut danger = Vec::new();
            if !remote {
                copy_sync.push(MyMenuItem::new("copy_path", "复制会话路径"));
                copy_sync.push(MyMenuItem::new("copy", "复制会话"));
                copy_sync.push(MyMenuItem::new("sync", "同步会话"));
                danger.push(MyMenuItem::new("archive", "归档会话").danger(true));
            }
            grouped_menu_items(vec![runtime, properties, copy_sync, danger])
        };
        let weak = weak.clone();
        CompactMenu::new("project-context-menu", items)
            .state_key(format!("project-context-menu-{}", self.context_menu_seq))
            .position(x, y)
            .on_close({
                let weak = weak.clone();
                move |_, cx| weak_emit(&weak, SidebarEvent::CloseContext, cx)
            })
            .on_select({
                let weak = weak_for_select;
                let id = id_for_select;
                move |value: my_gpui_kit::SharedString, _, cx| {
                    let value = value.to_string();
                    let event = if is_project {
                        SidebarEvent::ProjectMenu(id.clone(), value)
                    } else {
                        SidebarEvent::SessionMenu(id.clone(), value)
                    };
                    weak_emit(&weak, event, cx);
                }
            })
            .into_any_element()
    }

    pub(super) fn batch_counts(&self, cx: &Context<Self>) -> (usize, usize, usize) {
        let candidates = self.batch_candidates(cx);
        let total = candidates.len();
        let selected = candidates
            .iter()
            .filter(|id| self.selected.contains(*id))
            .count();
        let running_excluded = self
            .model
            .sessions
            .iter()
            .filter(|task| self.in_batch_scope(&task.id) && self.status(&task.id, cx).0)
            .count();
        (selected, total, running_excluded)
    }

    pub(super) fn render_batch_timeline(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let (selected, total, running_excluded) = self.batch_counts(cx);
        let summary = crate::sidebar_actions::batch_summary(selected, total, running_excluded);
        div()
            .id("batch-timeline")
            .test_support()
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_1()
            .border_1()
            .border_color(p.border_subtle)
            .rounded(px(8.0))
            .text_xs()
            .child(
                div()
                    .id("batch-timeline-summary")
                    .flex_1()
                    .child(summary),
            )
            .child(
                MyButton::new("batch-timeline-cancel")
                    .label("取消")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::CancelBatch, cx)
                    }),
            )
            .child(
                MyButton::new("batch-timeline-archive")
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
    }

    pub(super) fn render_batch(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let (selected, total, running_excluded) = self.batch_counts(cx);
        let selection = crate::sidebar_actions::batch_selection_state(selected, total);
        let summary = crate::sidebar_actions::batch_summary(selected, total, running_excluded);
        div()
            .id("batch-bar")
            .test_support()
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_1()
            .border_t_1()
            .border_color(p.border_subtle)
            .text_xs()
            .child(
                my_gpui_kit::MyCheckbox::new("select-all")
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
                            weak_emit(&weak, SidebarEvent::SetBatchSelection(checked), cx)
                        }
                    }),
            )
            .child(
                div()
                    .id("batch-summary")
                    .flex_1()
                    .child(summary),
            )
            .child(
                MyButton::new("batch-cancel")
                    .label("取消")
                    .small()
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::CancelBatch, cx)
                    }),
            )
            .child(
                MyButton::new("batch-archive")
                    .label("归档所选")
                    .small()
                    .danger()
                    .disabled(selected == 0)
                    .on_click({
                        let weak = weak.clone();
                        move |_, cx| weak_emit(&weak, SidebarEvent::BatchArchive, cx)
                    }),
            )
    }

    pub(super) fn render_usage(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let compact = matches!(self.usage_theme, UsageTheme::Compact);
        let p = my_gpui_kit::palette(cx);
        let today = local_today();
        let buckets: Vec<&omp_core::usage::UsageBucket> = self
            .usage
            .as_ref()
            .map(|stats| {
                stats
                    .buckets
                    .iter()
                    .filter(|bucket| bucket.date == today)
                    .collect()
            })
            .unwrap_or_default();
        let total_tokens: u64 = buckets.iter().map(|bucket| bucket.total).sum();
        let messages: u64 = buckets.iter().map(|bucket| bucket.messages).sum();
        // 行：(模型/类型名、渠道、用量、占比%)。
        let rows: Vec<(String, String, u64, f32)> = match self.usage_dim {
            UsageDim::Kinds => {
                let input: u64 = buckets.iter().map(|bucket| bucket.input).sum();
                let output: u64 = buckets.iter().map(|bucket| bucket.output).sum();
                let cache_read: u64 = buckets.iter().map(|bucket| bucket.cache_read).sum();
                let cache_write: u64 = buckets.iter().map(|bucket| bucket.cache_write).sum();
                [
                    ("输入", input),
                    ("输出", output),
                    ("缓存读取", cache_read),
                    ("缓存写入", cache_write),
                ]
                .into_iter()
                .map(|(name, value)| {
                    (
                        name.to_string(),
                        String::new(),
                        value,
                        share_percent(value, total_tokens),
                    )
                })
                .collect()
            }
            UsageDim::Models => {
                let mut map: std::collections::BTreeMap<(String, String), u64> = Default::default();
                for bucket in &buckets {
                    let name = if bucket.model.trim().is_empty() {
                        "未知模型".to_string()
                    } else {
                        model_short_name(&bucket.model)
                    };
                    *map.entry((name, bucket.provider.clone())).or_default() += bucket.total;
                }
                let mut rows: Vec<_> = map
                    .into_iter()
                    .map(|((name, provider), value)| {
                        (name, provider, value, share_percent(value, total_tokens))
                    })
                    .collect();
                rows.sort_by(|a, b| b.2.cmp(&a.2));
                rows
            }
        };
        let bar_rows: Vec<(String, u64)> = rows
            .iter()
            .map(|(name, provider, value, _)| {
                (
                    if provider.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} · {provider}")
                    },
                    *value,
                )
            })
            .collect();
        div()
            .id("today-usage")
            .test_support()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(p.border_subtle)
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
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("今日用量"),
                    )
                    .child(usage_dim_tab(
                        "usage-kinds",
                        "类型",
                        matches!(self.usage_dim, UsageDim::Kinds),
                        UsageDim::Kinds,
                        weak,
                        cx,
                    ))
                    .child(usage_dim_tab(
                        "usage-models",
                        "模型",
                        matches!(self.usage_dim, UsageDim::Models),
                        UsageDim::Models,
                        weak,
                        cx,
                    )),
            )
            .child(if let Some(error) = &self.usage_error {
                div()
                    .text_xs()
                    .text_color(p.danger_text)
                    .child(error.clone())
                    .into_any_element()
            } else if self.usage.is_none() {
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(if self.usage_loading {
                        "正在读取本地会话用量…"
                    } else {
                        "暂无用量数据"
                    })
                    .into_any_element()
            } else if compact {
                // 紧凑档（默认）：总量一行 → 一条按占比分段的横向比例条 → 最多 3 行明细（超出内滚）。
                let mut children: Vec<my_gpui_kit::AnyElement> = vec![div()
                    .flex()
                    .items_baseline()
                    .gap_1()
                    .child(
                        div()
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_size(px(20.0))
                            .font_weight(my_gpui_kit::FontWeight::BOLD)
                            .child(token_count(total_tokens)),
                    )
                    .child(div().text_xs().text_color(p.text_tertiary).child("tokens"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(format!("{messages} 条对话")),
                    )
                    .into_any_element()];
                children.push(
                    div()
                        .flex()
                        .gap(px(2.0))
                        .h(px(6.0))
                        .rounded(px(999.0))
                        .bg(p.bg_elevated)
                        .when(total_tokens > 0, |this| {
                            this.children(rows.iter().enumerate().map(
                                |(index, (_, _, value, _))| {
                                    div()
                                        .h_full()
                                        .flex_basis(px(0.0))
                                        .flex_grow(share(*value, total_tokens))
                                        .min_w(px(2.0))
                                        .rounded(px(999.0))
                                        .bg(chart_color(index))
                                },
                            ))
                        })
                        .into_any_element(),
                );
                if !self.usage_hide_details {
                    children.push(
                        div()
                            .id("usage-details")
                            .test_support()
                            // 3 行 × 16px + 2 × 1px 间距：多出的第 4 行不露头。
                            .max_h(px(50.0))
                            .overflow_y_scrollbar()
                            // 滚动条是 16px 悬浮轨道（滑块悬停/拖动时占右侧 12px），整轨留空避免遮住用量数字。
                            .pr(px(16.0))
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .children(rows.iter().enumerate().map(
                                |(index, (name, provider, value, percent))| {
                                    usage_row(
                                        index,
                                        name,
                                        provider,
                                        *value,
                                        *percent,
                                        self.usage_dim,
                                        p,
                                    )
                                },
                            ))
                            .into_any_element(),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(children)
                    .into_any_element()
            } else {
                // 经典档：顶部总量与维度切换一行；下方 56px 环形图 + 右侧明细列表。
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child("今日用量"),
                            )
                            .child(
                                div()
                                    .font_family(crate::MONO_FONT_FAMILY)
                                    .text_size(px(18.0))
                                    .font_weight(my_gpui_kit::FontWeight::BOLD)
                                    .child(token_count(total_tokens)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_tertiary)
                                    .child("tokens"),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(format!("{messages} 条对话")),
                            )
                            .child(
                                div()
                                    .ml_1()
                                    .flex_none()
                                    .flex()
                                    .child(usage_dim_tab(
                                        "usage-kinds",
                                        "类型",
                                        matches!(self.usage_dim, UsageDim::Kinds),
                                        UsageDim::Kinds,
                                        weak,
                                        cx,
                                    ))
                                    .child(usage_dim_tab(
                                        "usage-models",
                                        "模型",
                                        matches!(self.usage_dim, UsageDim::Models),
                                        UsageDim::Models,
                                        weak,
                                        cx,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("usage-classic-side")
                            .test_support()
                            .w_full()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(56.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_1()
                                    .child(usage_ring(&bar_rows, p)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .when(!self.usage_hide_details, |this| {
                                        this.child(
                                            div()
                                                .id("usage-details")
                                                .test_support()
                                                .max_h(px(70.0))
                                                .overflow_y_scrollbar()
                                                .pr(px(16.0))
                                                .flex()
                                                .flex_col()
                                                .gap(px(1.0))
                                                .children(rows.iter().enumerate().map(
                                                    |(index, (name, provider, value, percent))| {
                                                        usage_row(
                                                            index,
                                                            name,
                                                            provider,
                                                            *value,
                                                            *percent,
                                                            self.usage_dim,
                                                            p,
                                                        )
                                                    },
                                                )),
                                        )
                                    }),
                            ),
                    )
                    .into_any_element()
            })
    }

    pub(super) fn render_footer(
        &self,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        div()
            .id("sidebar-footer")
            .test_support()
            .min_h(px(40.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            // 默认 260px 侧栏要容纳版本号、性能读数与四个图标按钮；4px 间距会挤掉最右侧反馈按钮。
            .gap(px(2.0))
            .px_2()
            .py_2()
            .border_t_1()
            .border_color(p.border_subtle)
            .text_xs()
            .child(
                // 紧凑版本号：默认 270px 侧栏里要和 4 个图标按钮 + 读数一起放下，
                // 用 MyButton.small 的内边距会挤掉最右侧的“远程访问 / 反馈”。
                div()
                    .id("footer-about")
                    .test_support()
                    .flex()
                    .items_center()
                    .h(px(24.0))
                    .px_1()
                    .rounded(px(6.0))
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .cursor_pointer()
                    .hover(|style| style.bg(p.bg_elevated).text_color(p.accent))
                    .child(format!("v{}", self.workbench.read(cx).status.app_version))
                    .on_click({
                        let weak = weak.clone();
                        move |_, _, cx| weak_emit(&weak, SidebarEvent::OpenAbout, cx)
                    }),
            )
            .child({
                let (sidebar_width, font_scale) = {
                    let values = &self.settings.read(cx).values;
                    (values.sidebar_width, values.font_size_scale)
                };
                let app_version = self.workbench.read(cx).status.app_version;
                let reading_mode = crate::perf_panel::footer_reading_mode(
                    sidebar_width,
                    app_version,
                    font_scale,
                );
                let perf_labels = crate::perf_panel::session_labels(
                    &self.model.sessions,
                    Some(&self.model.state),
                    self.workbench.read(cx).session_id_aliases(),
                );
                let perf_head = self
                    .perf
                    .as_ref()
                    .map(|perf| format!("资源占用 · {} 个进程", perf.process_count))
                    .unwrap_or_else(|| "资源占用".into());
                let perf_trigger = div()
                    .id("footer-perf")
                    .test_support()
                    .flex()
                    .items_center()
                    .h(px(24.0))
                    .px_1()
                    .rounded(px(6.0))
                    .font_family(crate::MONO_FONT_FAMILY)
                    .text_color(p.text_tertiary)
                    .cursor_pointer()
                    .aria_label(perf_head)
                    .when(
                        // 与 omp desktop 一致：侧栏窄时收起读数，够宽时带回 Cpu / Odometer 图标；
                        // 阈值按版本号长度与字号缩放算，避免挤掉右侧功能按钮。
                        reading_mode != crate::perf_panel::FooterReadingMode::Hidden,
                        |this| {
                            this.child(crate::perf_panel::footer_reading_element(
                                self.perf.as_ref(),
                                reading_mode
                                    == crate::perf_panel::FooterReadingMode::NumbersWithIcons,
                            ))
                        },
                    )
                    .on_click({
                        let weak = weak.clone();
                        move |_, _, cx| weak_emit(&weak, SidebarEvent::OpenPerf, cx)
                    });
                MyPopover::new("footer-perf-tip")
                    .placement(my_gpui_kit::PopoverPlacement::TopStart)
                    .hover()
                    .width(px(320.0))
                    .trigger(perf_trigger)
                    .content(
                        div()
                            .id("footer-perf-panel")
                            .max_h(px(420.0))
                            .overflow_y_scrollbar()
                            .child(crate::perf_panel::render_panel(
                                self.perf.as_ref(),
                                &perf_labels,
                                self.settings.read(cx).values.memory_threshold_gb,
                                &p,
                            )),
                    )
            })
            .child(sidebar_icon_button(
                "footer-release",
                "Brush",
                "释放空闲会话",
                {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::ReleaseIdle, cx)
                },
            ))
            .child(div().flex_1())
            .child(
                sidebar_icon_button("footer-usage", "Histogram", "显示 / 隐藏今日用量", {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::UsageToggle, cx)
                })
                .active(self.usage_open),
            )
            .child(sidebar_icon_button(
                "footer-remote",
                "Monitor",
                "远程访问",
                {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::OpenRemoteAccess, cx)
                },
            ))
            .child(sidebar_icon_button(
                "sidebar-feedback",
                "Postcard",
                "反馈",
                {
                    let weak = weak.clone();
                    move |_, cx| weak_emit(&weak, SidebarEvent::OpenFeedback, cx)
                },
            ))
    }
}
