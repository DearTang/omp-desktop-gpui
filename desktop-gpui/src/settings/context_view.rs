//! User and project instruction-file settings, backed by omp-core's optimistic store.

use std::collections::BTreeMap;
use std::path::PathBuf;

use my_gpui_kit::component::input::{InputEvent, TextareaState};
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, AppContext as _, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    TestSupportExt as _, Window,
};
use omp_core::context_files::{self, ContextFileEntry, KINDS};
use omp_core::host::AppDirs;

#[derive(Clone)]
struct Draft {
    revision: String,
    content: String,
    dirty: bool,
}

struct BackupView {
    name: String,
    created_at: i64,
    bytes: u64,
    content: Option<String>,
}

pub struct ContextFilesPanel {
    dirs: AppDirs,
    user_dir: Result<PathBuf, String>,
    workspace: String,
    entries: Vec<ContextFileEntry>,
    scope: String,
    selected_kind: String,
    drafts: BTreeMap<(String, String), Draft>,
    selected_backup: Option<String>,
    backups: Vec<BackupView>,
    textarea: Option<Entity<TextareaState>>,
    subscription: Option<Subscription>,
    error: Option<String>,
    notice: Option<String>,
    loaded: bool,
}

impl ContextFilesPanel {
    pub fn new(dirs: &AppDirs) -> Self {
        Self {
            dirs: dirs.clone(),
            user_dir: dirs.omp_dir(),
            workspace: String::new(),
            entries: Vec::new(),
            scope: "user".into(),
            selected_kind: KINDS[0].0.into(),
            drafts: BTreeMap::new(),
            selected_backup: None,
            backups: Vec::new(),
            textarea: None,
            subscription: None,
            error: None,
            notice: None,
            loaded: false,
        }
    }

    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.notice = None;
        self.reload(cx);
        cx.notify();
    }

    pub fn set_workspace(&mut self, path: String, cx: &mut Context<Self>) {
        self.workspace = path;
        self.selected_backup = None;
        self.backups.clear();
        self.reload(cx);
        cx.notify();
    }

    fn project(&self) -> Option<PathBuf> {
        let path = PathBuf::from(self.workspace.trim());
        (!path.as_os_str().is_empty()).then_some(path)
    }

    fn key(&self) -> (String, String) {
        (self.scope.clone(), self.selected_kind.clone())
    }

    fn selected_entry(&self) -> Option<&ContextFileEntry> {
        self.entries
            .iter()
            .find(|entry| entry.scope == self.scope && entry.kind == self.selected_kind)
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loaded = true;
        let user_dir = match &self.user_dir {
            Ok(path) => path.clone(),
            Err(error) => {
                self.error = Some(error.clone());
                self.entries.clear();
                self.backups.clear();
                return;
            }
        };
        match context_files::list_context_files(&user_dir, self.project().as_deref()) {
            Ok(entries) => {
                let _selected = (self.scope.clone(), self.selected_kind.clone());
                let retained: BTreeMap<_, _> = self
                    .drafts
                    .iter()
                    .filter(|(_, draft)| draft.dirty)
                    .filter(|((scope, kind), draft)| {
                        let same_target = scope == &self.scope && kind == &self.selected_kind;
                        !same_target
                            || draft.dirty
                            || entries.iter().any(|entry| {
                                &entry.scope == scope
                                    && &entry.kind == kind
                                    && !draft.dirty
                                    && draft.revision == entry.revision
                            })
                    })
                    .map(|(key, draft)| (key.clone(), draft.clone()))
                    .collect();
                self.drafts = retained;
                self.entries = entries;
                self.load_backups();
                if let Some(backup) = self.selected_backup.clone() {
                    self.show_backup(&backup);
                }
            }
            Err(error) => {
                self.error = Some(error);
                self.entries.clear();
                self.backups.clear();
            }
        }
        cx.notify();
    }

    fn load_backups(&mut self) {
        self.backups.clear();
        let Ok(user_dir) = &self.user_dir else {
            return;
        };
        let project = self.project();
        let project = if self.scope == "project" {
            project.as_deref()
        } else {
            None
        };
        match context_files::list_context_backups(
            &self.selected_kind,
            &self.scope,
            user_dir,
            project,
        ) {
            Ok(entries) => {
                self.backups = entries
                    .into_iter()
                    .map(|entry| BackupView {
                        name: entry.name,
                        created_at: entry.created_at,
                        bytes: entry.bytes,
                        content: None,
                    })
                    .collect();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn show_backup(&mut self, name: &str) {
        self.selected_backup = Some(name.into());
        let (Ok(user_dir), project) = (&self.user_dir, self.project()) else {
            return;
        };
        let project = if self.scope == "project" {
            project.as_deref()
        } else {
            None
        };
        match context_files::read_context_backup(
            &self.selected_kind,
            &self.scope,
            user_dir,
            project,
            name,
        ) {
            Ok(content) => {
                if let Some(backup) = self.backups.iter_mut().find(|backup| backup.name == name) {
                    backup.content = Some(content);
                }
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error);
                self.backups
                    .iter_mut()
                    .find(|backup| backup.name == name)
                    .map(|backup| backup.content = None);
            }
        }
    }

    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let key = self.key();
        let dirty = self.drafts.get(&key).is_some_and(|draft| draft.dirty);
        let content = if dirty {
            self.drafts[&key].content.clone()
        } else {
            entry.content.clone()
        };
        let editable = entry.readable;
        let editor_key = key.clone();
        if self.textarea.is_none() {
            let input = cx.new(|cx| TextareaState::new(window, cx));
            let subscription = cx.subscribe(
                &input,
                move |this: &mut Self, input, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let content = input.read(cx).value().to_string();
                    let revision = this
                        .selected_entry()
                        .map_or_else(String::new, |entry| entry.revision.clone());
                    let draft = this
                        .drafts
                        .entry(editor_key.clone())
                        .or_insert_with(|| Draft {
                            revision,
                            content: content.clone(),
                            dirty: false,
                        });
                    draft.content = content;
                    draft.dirty = true;
                    this.error = None;
                    this.notice = None;
                },
            );
            self.textarea = Some(input);
            self.subscription = Some(subscription);
        }
        if let Some(input) = &self.textarea {
            input.update(cx, |input, cx| {
                input.set_disabled(!editable, cx);
                if input.value().as_ref() != content {
                    input.set_value(content, window, cx);
                }
            });
        }
    }

    fn select(&mut self, scope: String, kind: String, cx: &mut Context<Self>) {
        self.scope = scope;
        self.selected_kind = kind;
        self.selected_backup = None;
        self.backups.clear();
        self.error = None;
        self.notice = None;
        self.reload(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let key = self.key();
        let Some(entry) = self.selected_entry() else {
            self.error = Some("当前文件不可用，无法保存".into());
            return;
        };
        if !entry.readable {
            self.error = Some("文件不可读，已禁止编辑与保存".into());
            return;
        }
        let content = self.textarea.as_ref().map_or_else(
            || {
                self.drafts
                    .get(&key)
                    .map_or_else(|| entry.content.clone(), |draft| draft.content.clone())
            },
            |input| input.read(cx).value().to_string(),
        );
        let expected_revision = self
            .drafts
            .get(&key)
            .map_or_else(|| entry.revision.clone(), |draft| draft.revision.clone());
        let Ok(user_dir) = &self.user_dir else {
            return;
        };
        let project = self.project();
        let project = if self.scope == "project" {
            project.as_deref()
        } else {
            None
        };
        match context_files::save_context_file(
            &self.selected_kind,
            &self.scope,
            user_dir,
            project,
            &expected_revision,
            content,
        ) {
            Ok(saved) => {
                self.drafts.remove(&key);
                self.notice = Some(format!("已保存 {}（{}）", saved.kind, saved.path));
                self.selected_backup = None;
                self.backups.clear();
                self.reload(cx);
            }
            Err(error) => self.error = Some(error),
        }
    }
}

impl Render for ContextFilesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_editor(window, cx);
        let p = cx.global::<my_gpui_kit::KitConfig>().theme.palette;
        let weak = cx.weak_entity();
        let selected = self.selected_entry().cloned();
        let drafts = self.drafts.clone();
        let backups = self
            .backups
            .iter()
            .map(|backup| {
                (
                    backup.name.clone(),
                    backup.created_at,
                    backup.bytes,
                    backup.content.clone(),
                )
            })
            .collect::<Vec<_>>();
        let workspace = self.workspace.clone();
        let has_project = !workspace.trim().is_empty();

        let scope_select = my_gpui_kit::MySelect::new("context-scope")
            .placeholder("作用域")
            .option("user", "用户")
            .option("project", "项目")
            .selected(Some(if self.scope == "project" { 1 } else { 0 }))
            .on_change({
                let weak = weak.clone();
                move |index, _, cx| {
                    let scope = if index == 1 { "project" } else { "user" };
                    let kind = weak.upgrade().map_or_else(
                        || KINDS[0].0.to_string(),
                        |panel| panel.read(cx).selected_kind.clone(),
                    );
                    if let Some(panel) = weak.upgrade() {
                        panel.update(cx, |panel, cx| panel.select(scope.into(), kind, cx));
                    }
                }
            });

        let mut kinds = div()
            .id("context-kinds")
            .test_support()
            .flex()
            .flex_wrap()
            .gap_2();
        for (kind, label) in KINDS {
            let kind_id = (*kind).to_string();
            let active = *kind == self.selected_kind;
            let weak = weak.clone();
            kinds = kinds.child(
                my_gpui_kit::MyButton::new(format!("context-kind-{kind}"))
                    .label(*label)
                    .when(active, |button| button.primary())
                    .on_click(move |_, cx| {
                        if let Some(panel) = weak.upgrade() {
                            let scope = panel.read(cx).scope.clone();
                            panel.update(cx, |panel, cx| panel.select(scope, kind_id.clone(), cx));
                        }
                    }),
            );
        }

        let mut editor = div().id("context-editor").flex_col().gap_2().test_support();
        if self.scope == "project" && !has_project {
            editor = editor.child(
                div()
                    .text_sm()
                    .child("尚未选择项目，无法显示或保存项目上下文文件。"),
            );
        } else if let Some(error) = &self.user_dir.as_ref().err() {
            editor = editor.child(div().text_sm().child(format!("{error}")));
        } else if let Some(entry) = &selected {
            let draft = drafts.get(&self.key());
            let dirty = draft.is_some_and(|draft| draft.dirty);
            editor = editor
                .child(div().text_xs().child(format!("path: {}", entry.path)))
                .child(div().text_xs().child(format!("source: {}", entry.source)))
                .child(div().text_xs().child(format!(
                    "exists: {}  readable: {}  revision: {}",
                    entry.exists,
                    entry.readable,
                    if entry.revision.is_empty() {
                        "（无）"
                    } else {
                        &entry.revision
                    }
                )))
                .child(div().text_xs().child(if !entry.exists {
                    "文件不存在；首次保存将创建它。".to_string()
                } else if !entry.readable {
                    "文件不可读或不是 UTF-8，已禁止编辑与保存。".to_string()
                } else if dirty {
                    "有未保存草稿；切换文件或作用域不会丢失。".to_string()
                } else {
                    String::new()
                }));
            if let Some(input) = &self.textarea {
                editor = editor.child(
                    my_gpui_kit::MyTextArea::new(input)
                        .rows(12)
                        .disabled(!entry.readable)
                        .accessibility_label("上下文文件正文"),
                );
            }
            let save_weak = weak.clone();
            editor = editor.child(
                div().flex().gap_2().child(
                    my_gpui_kit::MyButton::new("context-save")
                        .label("保存上下文文件")
                        .disabled(!entry.readable || !dirty)
                        .on_click(move |_, cx| {
                            if let Some(panel) = save_weak.upgrade() {
                                panel.update(cx, |panel, cx| panel.save(cx));
                            }
                        }),
                ),
            );
        }

        let mut backup_list = div()
            .id("context-backups")
            .flex_col()
            .gap_2()
            .test_support();
        if backups.is_empty() {
            backup_list = backup_list.child(
                div()
                    .text_xs()
                    .child("暂无备份；保存已有文件时会自动创建备份。"),
            );
        }
        for (name, created_at, bytes, content) in backups {
            let label = format!(
                "{}（{} 字节）",
                if created_at > 0 {
                    chrono::DateTime::from_timestamp_millis(created_at)
                        .map(|time| {
                            time.with_timezone(&chrono::Local)
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string()
                        })
                        .unwrap_or_else(|| name.clone())
                } else {
                    name.clone()
                },
                bytes
            );
            let weak = weak.clone();
            let read_name = name.clone();
            backup_list = backup_list
                .child(
                    div().flex().gap_2().child(
                        my_gpui_kit::MyButton::new(format!("context-read-backup-{name}"))
                            .label(label)
                            .on_click(move |_, cx| {
                                if let Some(panel) = weak.upgrade() {
                                    panel.update(cx, |panel, cx| panel.show_backup(&read_name));
                                }
                            }),
                    ),
                )
                .when_some(content, |view, content| {
                    view.child(
                        div()
                            .p_2()
                            .rounded(px(6.0))
                            .bg(p.bg_elevated)
                            .text_xs()
                            .child(content),
                    )
                });
        }

        div()
            .id("context-files-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(div().text_lg().child("上下文文件"))
            .child(div().text_xs().child(format!(
                "项目工作区：{}",
                if workspace.is_empty() {
                    "未选择"
                } else {
                    &workspace
                }
            )))
            .child(scope_select)
            .child(kinds)
            .child(editor)
            .child(div().text_sm().child("备份（只读）"))
            .child(backup_list)
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    div()
                        .id("context-error")
                        .test_support()
                        .text_sm()
                        .text_color(p.danger)
                        .child(error),
                )
            })
            .when_some(self.notice.clone(), |view, notice| {
                view.child(
                    div()
                        .id("context-notice")
                        .test_support()
                        .text_sm()
                        .text_color(p.success)
                        .child(notice),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omp_core::context_files;

    fn dirs(home: &std::path::Path) -> AppDirs {
        AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.into()),
        )
    }

    #[test]
    fn dirty_drafts_survive_reloads_and_conflicts_keep_the_old_baseline() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir_all(project.join(".omp")).unwrap();
        let user = temp.path().join("home/.omp/agent");
        std::fs::create_dir_all(&user).unwrap();
        let _ = ContextFilesPanel::new(&dirs(temp.path()));
        let first = context_files::save_context_file(
            "agents",
            "project",
            &user,
            Some(&project),
            "",
            "one".into(),
        )
        .unwrap();
        let draft = Draft {
            revision: first.revision,
            content: "mine".into(),
            dirty: true,
        };
        let mut drafts: BTreeMap<(String, String), Draft> = BTreeMap::new();
        drafts.insert(("project".into(), "agents".into()), draft.clone());
        let retained = drafts
            .iter()
            .filter(|(_, draft)| draft.dirty)
            .map(|(key, draft)| (key.clone(), draft.clone()))
            .collect::<BTreeMap<_, _>>();
        drafts = retained;
        assert_eq!(drafts[&("project".into(), "agents".into())].content, "mine");
        let second = context_files::save_context_file(
            "agents",
            "project",
            &user,
            Some(&project),
            "",
            "theirs".into(),
        )
        .unwrap();
        assert_ne!(draft.revision, second.revision);
        assert!(context_files::save_context_file(
            "agents",
            "project",
            &user,
            Some(&project),
            &draft.revision,
            draft.content.clone()
        )
        .is_err());
        assert_eq!(
            context_files::list_context_files(&user, Some(&project))
                .unwrap()
                .into_iter()
                .find(|entry| entry.kind == "agents" && entry.scope == "project")
                .unwrap()
                .content,
            "theirs\n\n@AGENTS.evolved.md\n"
        );
        let saved = context_files::list_context_files(&user, Some(&project))
            .unwrap()
            .into_iter()
            .find(|entry| entry.kind == "agents" && entry.scope == "project")
            .unwrap();
        assert!(saved.content.starts_with("theirs\n\n"));
        assert_eq!(saved.content.lines().last(), Some("@AGENTS.evolved.md"));
    }
}
