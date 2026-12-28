//! 会话记忆面板：管理当前项目的「会话记忆」与「路径护栏」条目。
//!
//! 数据真相在 `omp_core::prompt_data`（`byProject` / `bySession` 两段）；面板只做增删改。

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};

use crate::workbench::{UiEvent, Workbench};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Memories,
    Guards,
}

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Memories => "会话记忆",
            Self::Guards => "路径护栏",
        }
    }
}

/// 一条条目在界面上的视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryView {
    pub id: String,
    pub name: String,
    /// 记忆是正文，护栏是允许的路径（逐行）。
    pub detail: String,
}

pub struct MemoriesPanel {
    workbench: Entity<Workbench>,
    tab: Tab,
    /// 正在编辑的条目 id；空串表示新建。
    editing: Option<String>,
    error: Option<String>,
    _sub: Subscription,
}

impl MemoriesPanel {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this, _, event: &UiEvent, cx| {
            if matches!(event, UiEvent::OpenMemoriesPanel) {
                this.editing = None;
                this.error = None;
                cx.notify();
            }
        });
        Self {
            workbench,
            tab: Tab::Memories,
            editing: None,
            error: None,
            _sub: sub,
        }
    }

    fn root(&self, cx: &App) -> Option<std::path::PathBuf> {
        self.workbench
            .read(cx)
            .dirs
            .data_dir()
            .join("ompdesktop")
            .canonicalize()
            .ok()
    }

    fn project(&self, cx: &App) -> String {
        let workbench = self.workbench.read(cx);
        workbench
            .active_cwd
            .clone()
            .or_else(|| {
                workbench
                    .active_session()
                    .map(|session| session.cwd.clone())
            })
            .unwrap_or_default()
    }

    fn entries(&self, cx: &App) -> Vec<EntryView> {
        let Some(root) = self.root(cx) else {
            return Vec::new();
        };
        let project = self.project(cx);
        let Ok(state) = omp_core::prompt_data::load_memories(&root) else {
            return Vec::new();
        };
        let Some(scope) = state
            .get("byProject")
            .and_then(|projects| projects.get(&project))
        else {
            return Vec::new();
        };
        let field = match self.tab {
            Tab::Memories => "memories",
            Tab::Guards => "guardrails",
        };
        let Some(items) = scope.get(field).and_then(serde_json::Value::as_array) else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?.to_owned();
                let name = item
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let detail = match self.tab {
                    Tab::Memories => item
                        .get("body")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    Tab::Guards => item
                        .get("allow")
                        .and_then(serde_json::Value::as_array)
                        .map(|paths| {
                            paths
                                .iter()
                                .filter_map(serde_json::Value::as_str)
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default(),
                };
                Some(EntryView { id, name, detail })
            })
            .collect()
    }

    /// 保存一条条目；`id` 为空表示新建。
    fn save(&mut self, id: &str, name: &str, detail: &str, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            self.error = Some("数据目录不可用".into());
            cx.notify();
            return;
        };
        let project = self.project(cx);
        if project.is_empty() {
            self.error = Some("当前没有打开的项目".into());
            cx.notify();
            return;
        }
        if name.trim().is_empty() {
            self.error = Some("名称不能为空".into());
            cx.notify();
            return;
        }
        let result = match self.tab {
            Tab::Memories => omp_core::prompt_data::upsert_memory(
                &root,
                &project,
                omp_core::prompt_data::Memory {
                    id: id.to_owned(),
                    name: name.trim().to_owned(),
                    body: detail.to_owned(),
                    updated_at: 0,
                },
            )
            .map(|memory| memory.id),
            Tab::Guards => omp_core::prompt_data::upsert_guardrail(
                &root,
                &project,
                omp_core::prompt_data::Guardrail {
                    id: id.to_owned(),
                    name: name.trim().to_owned(),
                    allow: detail
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    updated_at: 0,
                },
            )
            .map(|guard| guard.id),
        };
        match result {
            Ok(new_id) => {
                self.editing = Some(new_id);
                self.error = None;
                my_gpui_kit::services::toast(
                    cx,
                    "已保存",
                    my_gpui_kit::ToastOptions {
                        kind: Some(my_gpui_kit::FeedbackKind::Success),
                        ..Default::default()
                    },
                );
            }
            Err(error) => self.error = Some(format!("保存失败：{error}")),
        }
        cx.notify();
    }

    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            return;
        };
        let project = self.project(cx);
        let result = match self.tab {
            Tab::Memories => omp_core::prompt_data::remove_memory(&root, &project, id),
            Tab::Guards => omp_core::prompt_data::remove_guardrail(&root, &project, id),
        };
        match result {
            Ok(true) => {
                self.editing = None;
                self.error = None;
            }
            Ok(false) => self.error = Some("条目已不存在".into()),
            Err(error) => self.error = Some(format!("删除失败：{error}")),
        }
        cx.notify();
    }

    /// 把勾选的条目写入当前会话绑定。
    fn bind(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            return;
        };
        let session = self
            .workbench
            .read(cx)
            .active_id
            .clone()
            .unwrap_or_else(|| "@pending".into());
        let field = match self.tab {
            Tab::Memories => "memories",
            Tab::Guards => "guardrails",
        };
        let result = if field == "memories" {
            omp_core::prompt_data::set_session_memories(&root, &session, &[id.to_owned()])
        } else {
            omp_core::prompt_data::set_session_guardrails(&root, &session, &[id.to_owned()])
        };
        if let Err(error) = result {
            self.error = Some(format!("写入会话失败：{error}"));
            cx.notify();
        }
    }
}

impl Render for MemoriesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let open = self.workbench.read(cx).memories_open;
        let session_bound = self.workbench.read(cx).memories_for_session;
        let entries = self.entries(cx);
        let tab = self.tab;
        let error = self.error.clone();
        let editing = self.editing.clone();
        let workbench = self.workbench.clone();
        let view = cx.entity();
        let mut body = div().flex().flex_col().gap_2().p_1().w_full().min_w_0();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .children([Tab::Memories, Tab::Guards].into_iter().map(|item| {
                    let view = view.clone();
                    let active = item == tab;
                    div()
                        .id(SharedString::from(format!("memories-tab-{}", item.label())))
                        .px_2()
                        .py_1()
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .text_xs()
                        .bg(if active {
                            p.accent_subtle
                        } else {
                            p.bg_elevated
                        })
                        .text_color(if active { p.accent } else { p.text_secondary })
                        .child(item.label())
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.tab = item;
                                this.editing = None;
                                cx.notify();
                            });
                        })
                }))
                .child(div().flex_1())
                .child(
                    my_gpui_kit::MyButton::new("memories-new")
                        .label("新建")
                        .ghost()
                        .small()
                        .on_click({
                            let view = view.clone();
                            move |_, cx| {
                                view.update(cx, |this, cx| {
                                    this.editing = Some(String::new());
                                    cx.notify();
                                });
                            }
                        }),
                ),
        );
        if let Some(error) = error {
            body = body.child(
                my_gpui_kit::MyAlert::new("memories-error", error)
                    .tone(my_gpui_kit::MyTone::Danger),
            );
        }
        if entries.is_empty() && editing.is_none() {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(match tab {
                        Tab::Memories => "当前项目还没有会话记忆条目。",
                        Tab::Guards => "当前项目还没有路径护栏条目。",
                    }),
            );
        }
        for entry in entries.clone() {
            let view_edit = view.clone();
            let view_delete = view.clone();
            let view_bind = view.clone();
            let id_delete = entry.id.clone();
            let id_bind = entry.id.clone();
            let entry_id = entry.id.clone();
            body = body.child(
                div()
                    .id(SharedString::from(format!("memories-entry-{}", entry.id)))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.bg_surface)
                    .p_2()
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
                                    .truncate()
                                    .text_xs()
                                    .font_weight(my_gpui_kit::FontWeight::SEMIBOLD)
                                    .child(entry.name.clone()),
                            )
                            .when(session_bound, |this| {
                                this.child(
                                    my_gpui_kit::MyButton::new(SharedString::from(format!(
                                        "memories-bind-{}",
                                        entry.id
                                    )))
                                    .label("写入会话")
                                    .ghost()
                                    .small()
                                    .on_click(
                                        move |_, cx| {
                                            let id = id_bind.clone();
                                            view_bind.update(cx, |this, cx| this.bind(&id, cx));
                                        },
                                    ),
                                )
                            })
                            .child(
                                my_gpui_kit::MyIconButton::new(
                                    SharedString::from(format!("memories-edit-{}", entry.id)),
                                    "Edit",
                                )
                                .size(px(crate::ui_metrics::icon::BUTTON))
                                .accessibility_label("编辑")
                                .tooltip("编辑")
                                .on_click(move |_, cx| {
                                    let id = entry_id.clone();
                                    view_edit.update(cx, |this, cx| {
                                        this.editing = Some(id);
                                        cx.notify();
                                    });
                                }),
                            )
                            .child(
                                my_gpui_kit::MyIconButton::new(
                                    SharedString::from(format!("memories-delete-{}", entry.id)),
                                    "Delete",
                                )
                                .size(px(crate::ui_metrics::icon::BUTTON))
                                .accessibility_label("删除")
                                .tooltip("删除")
                                .on_click(move |_, cx| {
                                    let id = id_delete.clone();
                                    view_delete.update(cx, |this, cx| this.remove(&id, cx));
                                }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .whitespace_normal()
                            .child(entry.detail.clone()),
                    ),
            );
        }
        if let Some(id) = editing {
            let current = entries
                .iter()
                .find(|entry| entry.id == id)
                .cloned()
                .unwrap_or(EntryView {
                    id: id.clone(),
                    name: String::new(),
                    detail: String::new(),
                });
            let name_state: Entity<gpui_component::input::InputState> = window.use_keyed_state(
                SharedString::from(format!("memories-name-{id}")),
                cx,
                |window, cx| gpui_component::input::InputState::new(window, cx),
            );
            let detail_state: Entity<gpui_component::input::TextareaState> = window
                .use_keyed_state(
                    SharedString::from(format!("memories-detail-{id}")),
                    cx,
                    |window, cx| gpui_component::input::TextareaState::new(window, cx),
                );
            if name_state.read(cx).value().is_empty() && !current.name.is_empty() {
                name_state.update(cx, |input, cx| {
                    input.set_value(current.name.clone(), window, cx)
                });
            }
            if detail_state.read(cx).value().is_empty() && !current.detail.is_empty() {
                detail_state.update(cx, |input, cx| {
                    input.set_value(current.detail.clone(), window, cx)
                });
            }
            let view_save = view.clone();
            let id_save = current.id.clone();
            let name_read = name_state.clone();
            let detail_read = detail_state.clone();
            body = body.child(
                div()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(p.accent)
                    .bg(p.bg_surface)
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(p.text_secondary).child("名称"))
                    .child(name_state)
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child(match tab {
                                Tab::Memories => "内容",
                                Tab::Guards => "允许的路径（每行一条）",
                            }),
                    )
                    .child(detail_state)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                my_gpui_kit::MyButton::new("memories-editor-save")
                                    .label("保存到项目")
                                    .primary()
                                    .small()
                                    .on_click(move |_, cx| {
                                        let name = name_read.read(cx).value().to_string();
                                        let detail = detail_read.read(cx).value().to_string();
                                        let id = id_save.clone();
                                        view_save.update(cx, |this, cx| {
                                            this.save(&id, &name, &detail, cx)
                                        });
                                    }),
                            )
                            .child(
                                my_gpui_kit::MyButton::new("memories-editor-cancel")
                                    .label("取消")
                                    .ghost()
                                    .small()
                                    .on_click({
                                        let view = view.clone();
                                        move |_, cx| {
                                            view.update(cx, |this, cx| {
                                                this.editing = None;
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    ),
            );
        }
        my_gpui_kit::MyDialog::new("memories-dialog", "会话记忆")
            .size(my_gpui_kit::DialogSize::Lg)
            .hide_footer(true)
            .open(open)
            .body_max_height(620.0)
            .on_close({
                let workbench = workbench.clone();
                move |_, cx| {
                    workbench.update(cx, |wb, cx| {
                        wb.memories_open = false;
                        cx.notify();
                    });
                }
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_labels_are_distinct() {
        assert_eq!(Tab::Memories.label(), "会话记忆");
        assert_eq!(Tab::Guards.label(), "路径护栏");
    }
}
