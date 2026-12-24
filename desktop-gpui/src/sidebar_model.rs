use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use omp_core::catalog::SessionMeta;
use omp_core::sidebar_order::{
    flatten_by_time, merge_registered_projects, order_projects, Unlisted,
};
use omp_core::sidebar_state::{LabelColor, ProjectMeta, ProjectsState, SidebarViewMode};

#[derive(Clone, Debug)]
pub struct ProjectGroup {
    pub cwd: String,
    pub project: String,
    pub project_type: String,
    pub tags: Vec<String>,
    pub pinned: bool,
    pub fresh: bool,
    pub remote: bool,
    pub tasks: Vec<SessionMeta>,
}

impl omp_core::sidebar_order::ProjectGroup for ProjectGroup {
    fn cwd(&self) -> &str {
        &self.cwd
    }
}

impl omp_core::sidebar_order::OrderableGroup for ProjectGroup {
    type Task = SessionMeta;
    fn tasks(&self) -> &[Self::Task] {
        &self.tasks
    }
}

impl omp_core::sidebar_order::TaggedProject for ProjectGroup {
    fn tags(&self) -> &[String] {
        &self.tags
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Filter {
    All,
    Busy,
    Idle,
    Failed,
}

#[derive(Clone, Debug)]
pub struct SidebarModel {
    pub state: ProjectsState,
    pub sessions: Vec<SessionMeta>,
    pub archived_ids: std::collections::HashSet<String>,
    pub search: String,
    pub filter: Filter,
    pub show_count: usize,
    pub worktree_owners: omp_core::worktree_owners::WorktreeOwners,
    pub desktop_filter_active: bool,
}

impl Default for SidebarModel {
    fn default() -> Self {
        Self {
            state: ProjectsState::default(),
            sessions: Vec::new(),
            archived_ids: Default::default(),
            search: String::new(),
            filter: Filter::All,
            show_count: 6,
            worktree_owners: Default::default(),
            desktop_filter_active: false,
        }
    }
}

impl SidebarModel {
    pub fn from_state(state: ProjectsState, sessions: Vec<SessionMeta>) -> Self {
        let archived_ids = state
            .archived_sessions
            .iter()
            .map(|entry| entry.id.clone())
            .collect();
        Self {
            state,
            sessions,
            archived_ids,
            ..Self::default()
        }
    }

    pub fn filtered(&self) -> Vec<&SessionMeta> {
        self.sessions
            .iter()
            .filter(|session| {
                !self.archived_ids.contains(&session.id)
                    && !session.title.trim_start().starts_with("omp-subagent:")
                    && (!self.desktop_filter_active || session.owned)
                    && session_title(&self.state, session)
                        .to_lowercase()
                        .contains(&self.search.to_lowercase())
            })
            .collect()
    }

    pub fn refresh_filters(&mut self, dirs: &omp_core::host::AppDirs) {
        let desktop = omp_core::desktop_sessions::load(dirs).ok();
        let desktop_active = self.state.only_desktop_sessions
            && desktop.as_ref().is_some_and(|file| file.baseline_at > 0.0);
        self.desktop_filter_active = desktop_active;
        let paths: Vec<String> = self
            .sessions
            .iter()
            .filter(|session| {
                (!desktop_active || session.owned) && !self.archived_ids.contains(&session.id)
            })
            .map(|session| session.cwd.clone())
            .collect();
        if let Ok(mut owners) = omp_core::worktree_owners::WorktreeOwners::load(dirs) {
            if owners.resolve(dirs, &paths).is_ok() {
                self.worktree_owners = owners;
            }
        }
    }

    pub fn owner_path(&self, cwd: &str) -> String {
        self.worktree_owners
            .lookup(cwd)
            .unwrap_or_else(|| cwd.to_string())
    }

    pub fn groups(&self) -> Vec<ProjectGroup> {
        let registered: Vec<String> = self
            .state
            .projects
            .keys()
            .filter(|path| {
                !path_archived(&self.state, path) && !self.state.projects[*path].remote.is_some()
            })
            .cloned()
            .collect();
        // 同一 cwd 只查一次 worktree 归属：lookup 每次都要归一化全部账本键，
        // 上千条会话逐条查会在每次渲染里烧掉几百毫秒。
        let mut owner_memo: HashMap<String, String> = HashMap::new();
        for session in &self.sessions {
            owner_memo
                .entry(session.cwd.clone())
                .or_insert_with(|| self.owner_path(&session.cwd));
        }
        let owner_of = |cwd: &str| -> String {
            owner_memo
                .get(cwd)
                .cloned()
                .unwrap_or_else(|| cwd.to_string())
        };
        let tasks_by_path: BTreeMap<String, Vec<SessionMeta>> =
            self.filtered()
                .iter()
                .fold(BTreeMap::new(), |mut map, session| {
                    map.entry(owner_of(&session.cwd))
                        .or_default()
                        .push((*session).clone());
                    map
                });
        let mut groups: Vec<ProjectGroup> = order_projects(
            &tasks_by_path
                .iter()
                .map(|(cwd, tasks)| ProjectGroup {
                    cwd: cwd.clone(),
                    project: self.project_name(cwd),
                    project_type: project_type(&self.state, cwd),
                    tags: self
                        .state
                        .projects
                        .get(cwd)
                        .and_then(|meta| meta.tags.clone())
                        .unwrap_or_default(),
                    pinned: self.state.pinned_projects.contains_key(cwd),
                    fresh: false,
                    remote: false,
                    tasks: tasks.clone(),
                })
                .collect::<Vec<_>>(),
            &self.state.project_order,
            Unlisted::First,
        )
        .into_owned();
        if self.state.pinned_projects.values().any(|value| *value) {
            let mut pinned = Vec::new();
            let mut rest = Vec::new();
            for group in groups.iter() {
                if group.pinned {
                    pinned.push(group.clone());
                } else {
                    rest.push(group.clone());
                }
            }
            pinned.extend(rest);
            groups = pinned;
        }
        let empty = merge_registered_projects(
            &groups,
            &registered,
            |path| path_archived(&self.state, path),
            |cwd| ProjectGroup {
                cwd: cwd.into(),
                project: self.project_name(cwd),
                project_type: project_type(&self.state, cwd),
                tags: self
                    .state
                    .projects
                    .get(cwd)
                    .and_then(|meta| meta.tags.clone())
                    .unwrap_or_default(),
                pinned: self.state.pinned_projects.contains_key(cwd),
                fresh: !self.sessions.iter().any(|session| {
                    !self.archived_ids.contains(&session.id)
                        && owner_of(&session.cwd).as_str() == cwd
                        && !session.title.trim_start().starts_with("omp-subagent:")
                }),
                remote: false,
                tasks: Vec::new(),
            },
        );
        groups =
            order_projects(empty.as_ref(), &self.state.project_order, Unlisted::First).into_owned();
        for group in &mut groups {
            group.tasks.sort_by(|a, b| {
                self.state
                    .pinned_sessions
                    .get(&b.id)
                    .copied()
                    .unwrap_or(false)
                    .cmp(
                        &self
                            .state
                            .pinned_sessions
                            .get(&a.id)
                            .copied()
                            .unwrap_or(false),
                    )
                    .then_with(|| b.modified.total_cmp(&a.modified))
            });
        }
        groups
    }

    pub fn project_name(&self, path: &str) -> String {
        project_name(&self.state, path)
    }

    pub fn session_title(&self, session: &SessionMeta) -> String {
        let title = session_title(&self.state, session);
        if title.trim().is_empty() {
            format!(
                "未命名会话 · {}",
                session.timestamp.chars().take(10).collect::<String>()
            )
        } else {
            title
        }
    }

    pub fn time_entries(&self) -> Vec<(String, SessionMeta)> {
        flatten_by_time(&self.groups())
            .into_iter()
            .map(|entry| (entry.cwd.to_string(), entry.task.clone()))
            .collect()
    }

    pub fn tag_groups(&self) -> Vec<omp_core::sidebar_order::TagGroup<ProjectGroup>> {
        let orders: std::collections::BTreeMap<String, Vec<String>> = self
            .state
            .tag_project_order
            .iter()
            .map(|(tag, order)| (tag.clone(), order.clone()))
            .collect();
        omp_core::sidebar_order::build_tag_groups(&self.groups(), &self.state.tag_order, &orders)
    }

    pub fn set_view(
        &mut self,
        dirs: &omp_core::host::AppDirs,
        view: SidebarViewMode,
    ) -> Result<(), String> {
        self.state.sidebar_view = view;
        self.state.save(dirs)
    }

    pub fn toggle_group(
        &mut self,
        dirs: &omp_core::host::AppDirs,
        cwd: &str,
    ) -> Result<(), String> {
        let collapsed = self
            .state
            .collapsed_groups
            .get(cwd)
            .copied()
            .unwrap_or(false);
        set_bool(&mut self.state.collapsed_groups, cwd, !collapsed);
        self.state.save(dirs)
    }

    pub fn toggle_tag(&mut self, dirs: &omp_core::host::AppDirs, tag: &str) -> Result<(), String> {
        let collapsed = self.state.collapsed_tags.get(tag).copied().unwrap_or(false);
        set_bool(&mut self.state.collapsed_tags, tag, !collapsed);
        self.state.save(dirs)
    }

    pub fn archive_session(
        &mut self,
        dirs: &omp_core::host::AppDirs,
        session: &SessionMeta,
    ) -> Result<(), String> {
        self.state
            .archived_sessions
            .retain(|entry| entry.id != session.id);
        self.state
            .archived_sessions
            .push(omp_core::sidebar_state::ArchivedSession {
                id: session.id.clone(),
                title: self.session_title(session),
                cwd: session.cwd.clone(),
                file: session.file.clone(),
                archived_at: now_ms(),
            });
        self.archived_ids.insert(session.id.clone());
        self.state.save(dirs)
    }

    pub fn rename_session(
        &mut self,
        dirs: &omp_core::host::AppDirs,
        id: &str,
        name: &str,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            self.state.session_names.remove(id);
        } else {
            self.state.session_names.insert(id.into(), name.into());
        }
        self.state.save(dirs)
    }

    pub fn pin_session(&mut self, dirs: &omp_core::host::AppDirs, id: &str) -> Result<(), String> {
        let pinned = self.state.pinned_sessions.get(id).copied().unwrap_or(false);
        set_bool(&mut self.state.pinned_sessions, id, !pinned);
        self.state.save(dirs)
    }

    pub fn pin_project(&mut self, dirs: &omp_core::host::AppDirs, cwd: &str) -> Result<(), String> {
        let pinned = self
            .state
            .pinned_projects
            .get(cwd)
            .copied()
            .unwrap_or(false);
        set_bool(&mut self.state.pinned_projects, cwd, !pinned);
        self.state.save(dirs)
    }

    pub fn set_project_name(
        &mut self,
        dirs: &omp_core::host::AppDirs,
        cwd: &str,
        name: &str,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            if let Some(meta) = self.state.projects.get_mut(cwd) {
                meta.name = None;
            }
        } else if let Some(meta) = self.state.projects.get_mut(cwd) {
            meta.name = Some(name.into());
        }
        self.state.save(dirs)
    }

    pub fn set_label(
        &mut self,
        dirs: &omp_core::host::AppDirs,
        id: &str,
        project: bool,
        color: Option<LabelColor>,
    ) -> Result<(), String> {
        let map = if project {
            &mut self.state.project_labels
        } else {
            &mut self.state.session_labels
        };
        crate::sidebar_actions::set_label(map, id, color);
        self.state.save(dirs)
    }

    pub fn label_color(&self, id: &str, project: bool) -> Option<LabelColor> {
        if project {
            self.state.project_labels.get(id).copied()
        } else {
            self.state.session_labels.get(id).copied()
        }
    }
}

fn path_archived(state: &ProjectsState, path: &str) -> bool {
    state
        .projects
        .get(path)
        .and_then(|meta| meta.archived_at)
        .is_some()
}

fn project_type(state: &ProjectsState, path: &str) -> String {
    state
        .projects
        .get(path)
        .map(|meta| meta.r#type.clone())
        .unwrap_or_else(|| "dev".into())
}

fn project_name(state: &ProjectsState, path: &str) -> String {
    state
        .projects
        .get(path)
        .and_then(|meta| meta.name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| path_label(path).to_string())
}

fn session_title<'a>(state: &'a ProjectsState, session: &'a SessionMeta) -> String {
    state
        .session_names
        .get(&session.id)
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(&session.title)
        .to_string()
}

fn set_bool(map: &mut HashMap<String, bool>, key: &str, value: bool) {
    if value {
        map.insert(key.into(), true);
    } else {
        map.remove(key);
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default()
}

pub fn project_type_label(kind: &str) -> &'static str {
    match kind {
        "design" => "设计",
        "daily" => "日常",
        _ => "开发",
    }
}

pub fn path_label(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, cwd: &str, modified: f64) -> SessionMeta {
        SessionMeta {
            id: id.into(),
            title: id.into(),
            cwd: cwd.into(),
            file: format!("{cwd}/{id}.jsonl"),
            modified,
            ..Default::default()
        }
    }

    #[test]
    fn registered_project_without_sessions_is_visible() {
        let mut state = ProjectsState::default();
        state.projects.insert(
            "F:/new".into(),
            ProjectMeta {
                path: "F:/new".into(),
                r#type: "dev".into(),
                ..Default::default()
            },
        );
        let model = SidebarModel::from_state(state, vec![]);
        assert_eq!(
            model
                .groups()
                .iter()
                .map(|group| group.cwd.as_str())
                .collect::<Vec<_>>(),
            ["F:/new"]
        );
        assert!(model.groups()[0].fresh);
    }

    #[test]
    fn desktop_only_filter_requires_a_baseline_and_tracks_the_setting() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "sidebar-filter-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let owned = session("owned", "F:/demo", 1.0);
        let external = session("external", "F:/demo", 2.0);
        let mut state = ProjectsState::default();
        state.only_desktop_sessions = true;
        let mut model = SidebarModel::from_state(state, vec![owned.clone(), external.clone()]);

        model.refresh_filters(&dirs);
        assert!(!model.desktop_filter_active);
        assert_eq!(model.filtered().len(), 2, "基线缺失时不能隐藏历史");

        omp_core::desktop_sessions::enable(&dirs, &[], &[owned.file.clone()]).unwrap();
        omp_core::desktop_sessions::annotate(&dirs, &mut model.sessions);
        model.refresh_filters(&dirs);
        assert!(model.desktop_filter_active);
        assert_eq!(
            model.filtered(),
            vec![&model.sessions[0]],
            "开启且已有基线时只显示 owned 会话"
        );

        model.state.only_desktop_sessions = false;
        model.refresh_filters(&dirs);
        assert!(!model.desktop_filter_active);
        assert_eq!(
            model.filtered(),
            vec![&model.sessions[0], &model.sessions[1]],
            "关闭过滤后 owned 与外部会话都显示"
        );
    }

    #[test]
    fn archived_sessions_disappear_and_can_return() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "sidebar-archive-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let mut state = ProjectsState::default();
        state.projects.insert(
            "F:/demo".into(),
            ProjectMeta {
                path: "F:/demo".into(),
                r#type: "dev".into(),
                ..Default::default()
            },
        );
        let mut model = SidebarModel::from_state(state, vec![session("a", "F:/demo", 1.0)]);
        assert_eq!(model.groups()[0].tasks.len(), 1);
        model
            .archive_session(&dirs, &model.sessions[0].clone())
            .unwrap();
        assert!(model.groups()[0].tasks.is_empty());
        assert!(model.groups()[0].fresh);
    }

    #[test]
    fn recycle_retention_boundaries() {
        assert_eq!(
            crate::sidebar_actions::retention_days_left(1_000, 30, 1_000),
            30
        );
        assert_eq!(crate::sidebar_actions::retention_days_left(0, 30, 2_000), 0);
        assert_eq!(
            crate::sidebar_actions::retention_days_left(1_000, 30, 1_000 + 29 * 86_400_000),
            1
        );
        assert_eq!(
            crate::sidebar_actions::retention_days_left(1_000, 30, 1_000 + 30 * 86_400_000),
            0
        );
    }

    #[test]
    fn unpinning_project_and_session_removes_keys() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "sidebar-pin-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        let mut model = SidebarModel::default();
        model.pin_session(&dirs, "s").unwrap();
        model.pin_project(&dirs, "F:/demo").unwrap();
        assert!(model.state.pinned_sessions.contains_key("s"));
        assert!(model.state.pinned_projects.contains_key("F:/demo"));
        model.pin_session(&dirs, "s").unwrap();
        model.pin_project(&dirs, "F:/demo").unwrap();
        assert!(!model.state.pinned_sessions.contains_key("s"));
        assert!(!model.state.pinned_projects.contains_key("F:/demo"));
    }

    #[test]
    fn failed_delete_keeps_recycle_entry() {
        let mut state = ProjectsState::default();
        state
            .archived_sessions
            .push(omp_core::sidebar_state::ArchivedSession {
                id: "s".into(),
                title: "会话".into(),
                cwd: "F:/demo".into(),
                file: "F:/outside.jsonl".into(),
                archived_at: now_ms(),
            });
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "sidebar-delete-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            None,
        );
        let files = vec![state.archived_sessions[0].file.clone()];
        let result = omp_core::session_files::delete_sessions(&dirs, &files, &Default::default());
        assert!(result.is_err(), "目录外路径必须拒绝");
        assert_eq!(state.archived_sessions.len(), 1, "失败不得移除回收站记录");
    }
}
