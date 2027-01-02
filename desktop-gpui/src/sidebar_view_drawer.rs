use super::*;
use super::events::*;
use super::schedule::*;

impl SidebarView {
    pub(super) fn project_drawer(
        &mut self,
        cwd: String,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        let Some(name_input) = self.name_input.as_ref() else {
            return div().into_any_element();
        };
        let Some(tags_input) = self.tags_input.as_ref() else {
            return div().into_any_element();
        };
        let name = self
            .name_input
            .as_ref()
            .map(|input| my_gpui_kit::input_state::value(input, cx))
            .unwrap_or_default();
        let conflict = if name.trim().is_empty() {
            None
        } else {
            crate::sidebar_actions::project_name_conflict(&self.model.state.projects, &cwd, &name)
        };
        let choices = crate::sidebar_actions::business_type_choices(&self.project_kind);
        let current_kind = choices
            .iter()
            .position(|(value, _)| value == &self.project_kind)
            .unwrap_or(0);
        let kind_values: Vec<String> = choices.iter().map(|(value, _)| value.clone()).collect();
        let mut kind_select = my_gpui_kit::MySelect::new("project-kind-select")
            .selected(Some(current_kind))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some(kind) = kind_values.get(index) {
                        weak_emit(&weak, SidebarEvent::ProjectKindChange(kind.clone()), cx);
                    }
                }
            });
        for (value, label) in choices {
            kind_select = kind_select.option(value, label);
        }
        let tag_query = self
            .tags_input
            .as_ref()
            .map(|input| my_gpui_kit::input_state::value(input, cx))
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let mut candidates = std::collections::BTreeSet::new();
        for meta in self.model.state.projects.values() {
            for tag in meta.normalized_tags() {
                if !self.project_tags.iter().any(|selected| selected == &tag)
                    && (tag_query.is_empty() || tag.to_lowercase().contains(&tag_query))
                {
                    candidates.insert(tag);
                }
            }
        }
        let selected_tags = self.project_tags.clone();
        let extra_dirs = self.project_extra_dirs.clone();
        let save = MyButton::new("save-project-drawer")
            .label("保存项目")
            .primary()
            .on_click({
                let weak = weak.clone();
                let cwd = cwd.clone();
                move |_, cx| weak_emit(&weak, SidebarEvent::SaveProject(cwd.clone()), cx)
            });
        let mut content = div()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                my_gpui_kit::MyFieldRow::new("名称").child(my_gpui_kit::MyInput::new(
                    name_input,
                )),
            );
        if let Some(warning) = conflict {
            content = content.child(
                div()
                    .id("project-name-conflict")
                    .text_xs()
                    .text_color(p.warning_text)
                    .child(warning),
            );
        }
        content = content
            .child(my_gpui_kit::MyFieldRow::new("业务类型").child(kind_select))
            .child(
                my_gpui_kit::MyFieldRow::new("添加标签").child(my_gpui_kit::MyInput::new(
                    tags_input,
                )),
            );
        if !selected_tags.is_empty() {
            let mut chips = div().id("project-selected-tags").flex().flex_wrap().gap_1();
            for (index, tag) in selected_tags.iter().enumerate() {
                chips = chips.child(
                    div()
                        .id(format!("project-tag-chip-{index}"))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.bg_elevated)
                        .child(div().text_xs().child(tag.clone()))
                        .child(schedule_icon_action(
                            weak,
                            format!("project-tag-remove-{index}"),
                            "X",
                            "移除标签",
                            false,
                            SidebarEvent::ProjectTagToggle(tag.clone()),
                        )),
                );
            }
            content = content.child(chips);
        }
        content = content.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    MyButton::new("project-tag-add")
                        .label("添加标签")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            move |_, cx| weak_emit(&weak, SidebarEvent::ProjectTagAdd, cx)
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("逗号分隔，可创建新标签"),
                ),
        );
        if !candidates.is_empty() {
            let mut candidate_chips = div().id("project-tag-candidates").flex().flex_wrap().gap_1();
            for (index, tag) in candidates.into_iter().enumerate() {
                candidate_chips = candidate_chips.child(
                    MyButton::new(format!("project-tag-candidate-{index}"))
                        .label(tag.clone())
                        .small()
                        .ghost()
                        .on_click({
                            let weak = weak.clone();
                            let tag = tag.clone();
                            move |_, cx| {
                                weak_emit(
                                    &weak,
                                    SidebarEvent::ProjectTagToggle(tag.clone()),
                                    cx,
                                )
                            }
                        }),
                );
            }
            content = content.child(candidate_chips);
        }
        content = content.child(
            div()
                .id("project-main-dir")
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
                                .text_xs()
                                .text_color(p.text_secondary)
                                .child("项目地址"),
                        )
                        .child(
                            div()
                                .id("project-cwd")
                                .text_xs()
                                .text_color(p.text_primary)
                                .truncate()
                                .child(cwd.clone()),
                        ),
                )
                .child(
                    MyButton::new("repath-project-button")
                        .label("修改地址")
                        .small()
                        .on_click({
                            let weak = weak.clone();
                            let cwd = cwd.clone();
                            move |_, cx| {
                                weak_emit(&weak, SidebarEvent::RepathProject(cwd.clone()), cx)
                            }
                        }),
                ),
        );
        let mut extra = div()
            .id("project-extra-dirs")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child("附加目录"),
            );
        for (index, dir) in extra_dirs.iter().enumerate() {
            let unavailable = !std::path::Path::new(dir.trim()).exists();
            extra = extra.child(
                div()
                    .id(format!("project-extra-dir-{index}"))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .child(dir.clone()),
                    )
                    .when(unavailable, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(p.danger_text)
                                .child("不可用"),
                        )
                    })
                    .child(
                        MyButton::new(format!("project-extra-dir-remove-{index}"))
                            .label("移除")
                            .small()
                            .ghost()
                            .on_click({
                                let weak = weak.clone();
                                move |_, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::ProjectExtraDirRemove(index),
                                        cx,
                                    )
                                }
                            }),
                    ),
            );
        }
        extra = extra.child(
            MyButton::new("project-extra-dir-add")
                .label("添加目录")
                .small()
                .on_click({
                    let weak = weak.clone();
                    let cwd = cwd.clone();
                    move |_, cx| {
                        weak_emit(&weak, SidebarEvent::ProjectExtraDirAdd(cwd.clone()), cx)
                    }
                }),
        );
        content = content.child(extra);
        content = content.child(self.expert_team_section(&cwd, weak, cx));
        content.child(save).into_any_element()
    }

    /// 项目抽屉里的专家团绑定（对应 Tauri ExpertTeamPicker）：勾选即收窄该项目会话可用的团队型子智能体。
    pub(super) fn expert_team_section(
        &self,
        cwd: &str,
        weak: &Rc<my_gpui_kit::WeakEntity<SidebarView>>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = my_gpui_kit::palette(cx);
        let bound: Vec<String> = self
            .model
            .state
            .projects
            .get(cwd)
            .and_then(|meta| meta.expert_agent_names.clone())
            .unwrap_or_default();
        let (leads, orphan) =
            omp_core::expert_teams::bound_team_leads(&bound, &self.expert_teams);
        let mut section = div()
            .id("project-expert-teams")
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(p.text_secondary).child("专家团"))
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("勾选后，该项目会话只保留所选专家团的团队型子智能体。"),
            );
        if self.expert_teams.is_empty() {
            section = section.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("未发现已保存的专家团工作流"),
            );
        }
        for team in &self.expert_teams {
            let checked = leads.iter().any(|lead| lead == &team.lead);
            let label = format!("{}（{} 人）", team.name, team.members.len());
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        my_gpui_kit::MyCheckbox::new(format!("project-team-{}", team.id))
                            .checked(checked)
                            .on_change({
                                let weak = weak.clone();
                                let cwd = cwd.to_string();
                                let team_id = team.id.clone();
                                move |_, _, cx| {
                                    weak_emit(
                                        &weak,
                                        SidebarEvent::ToggleExpertTeam(
                                            cwd.clone(),
                                            team_id.clone(),
                                        ),
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_xs().child(label)),
            );
        }
        if !bound.is_empty() {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(format!("已绑定 {} 个成员", bound.len())),
                    )
                    .when(orphan > 0, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(p.warning_text)
                                .child(format!("{orphan} 个孤儿成员")),
                        )
                    })
                    .child(
                        MyButton::new("project-teams-clear")
                            .label("清除")
                            .small()
                            .ghost()
                            .on_click({
                                let weak = weak.clone();
                                let cwd = cwd.to_string();
                                move |_, cx| {
                                    weak_emit(&weak, SidebarEvent::ClearExpertTeams(cwd.clone()), cx)
                                }
                            }),
                    ),
            );
        }
        section
    }

    /// 会话创建/改名后立刻同步侧栏：重读项目状态（含 workbench 写入的会话名）与会话列表。
    pub fn sync_sessions(&mut self, cx: &mut Context<Self>) {
        self.reload_projects(cx);
    }

    pub fn reload_projects(&mut self, cx: &mut Context<Self>) {
        let dirs = self.workbench.read(cx).dirs.clone();
        match ProjectsState::load(&dirs) {
            Ok(state) => {
                self.model.state = state;
                self.model.sessions = self.workbench.read(cx).sessions.clone();
                self.model.refresh_filters(&dirs);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify()
    }
}
