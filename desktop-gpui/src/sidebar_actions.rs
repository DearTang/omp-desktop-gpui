use std::collections::{BTreeSet, HashMap};

use omp_core::sidebar_state::{ArchivedSession, LabelColor, ProjectMeta};

use crate::sidebar_model::path_label;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionAction {
    Stop,
    Rename,
    CopyId,
    CopyPath,
    Copy,
    Sync,
    Pin,
    Label,
    Archive,
}

impl SessionAction {
    pub const ALL: [Self; 9] = [
        Self::Stop,
        Self::Rename,
        Self::CopyId,
        Self::CopyPath,
        Self::Copy,
        Self::Sync,
        Self::Pin,
        Self::Label,
        Self::Archive,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Rename => "rename",
            Self::CopyId => "copy_id",
            Self::CopyPath => "copy_path",
            Self::Copy => "copy",
            Self::Sync => "sync",
            Self::Pin => "pin",
            Self::Label => "label",
            Self::Archive => "archive",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stop => "停止",
            Self::Rename => "改名",
            Self::CopyId => "复制 ID",
            Self::CopyPath => "复制路径",
            Self::Copy => "复制会话文件",
            Self::Sync => "同步",
            Self::Pin => "置顶 / 取消置顶",
            Self::Label => "标注",
            Self::Archive => "归档",
        }
    }

    pub fn definition(self, running: bool) -> ActionDefinition {
        ActionDefinition {
            key: self.key(),
            label: self.label(),
            danger: self == Self::Archive,
            hidden: self == Self::Stop && !running,
            disabled: matches!(self, Self::Copy | Self::Sync) && running,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionDefinition {
    pub key: &'static str,
    pub label: &'static str,
    pub danger: bool,
    pub hidden: bool,
    pub disabled: bool,
}

pub fn session_actions(running: bool) -> Vec<ActionDefinition> {
    SessionAction::ALL
        .into_iter()
        .map(|action| action.definition(running))
        .filter(|action| !action.hidden)
        .collect()
}

pub const LABEL_COLORS: [LabelColor; 8] = [
    LabelColor::Red,
    LabelColor::Orange,
    LabelColor::Amber,
    LabelColor::Green,
    LabelColor::Teal,
    LabelColor::Blue,
    LabelColor::Violet,
    LabelColor::Pink,
];

pub fn set_label(
    labels: &mut std::collections::HashMap<String, LabelColor>,
    id: &str,
    color: Option<LabelColor>,
) {
    if let Some(color) = color {
        labels.insert(id.to_string(), color);
    } else {
        labels.remove(id);
    }
}

pub fn retention_days_left(archived_at: i64, retention_days: u32, now: i64) -> i64 {
    if archived_at <= 0 {
        return 0;
    }
    ((archived_at + i64::from(retention_days) * 86_400_000 - now) / 86_400_000)
        .clamp(0, i64::from(retention_days))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecycleKind {
    #[default]
    All,
    Sessions,
    Projects,
}

impl RecycleKind {
    pub fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Sessions => 1,
            Self::Projects => 2,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Sessions,
            2 => Self::Projects,
            _ => Self::All,
        }
    }
}

pub fn project_display_name(projects: &HashMap<String, ProjectMeta>, path: &str) -> String {
    projects
        .get(path)
        .and_then(|meta| meta.name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| path_label(path).to_string())
}

/// 有归档内容的项目：归档会话的 cwd 与归档项目路径的并集，按显示名排序。
pub fn recycle_projects(
    sessions: &[ArchivedSession],
    projects: &HashMap<String, ProjectMeta>,
) -> Vec<String> {
    let mut paths = BTreeSet::new();
    for entry in sessions {
        if !entry.cwd.trim().is_empty() {
            paths.insert(entry.cwd.clone());
        }
    }
    for (path, meta) in projects {
        if meta.archived_at.is_some() && !path.trim().is_empty() {
            paths.insert(path.clone());
        }
    }
    let mut paths: Vec<String> = paths.into_iter().collect();
    paths.sort_by(|a, b| {
        project_display_name(projects, a)
            .cmp(&project_display_name(projects, b))
            .then_with(|| a.cmp(b))
    });
    paths
}

pub fn filter_recycle_sessions<'a>(
    sessions: &'a [ArchivedSession],
    kind: RecycleKind,
    project: Option<&str>,
    query: &str,
) -> Vec<&'a ArchivedSession> {
    if kind == RecycleKind::Projects {
        return Vec::new();
    }
    let query = query.trim().to_lowercase();
    sessions
        .iter()
        .filter(|entry| {
            project.is_none_or(|cwd| entry.cwd == cwd)
                && (query.is_empty()
                    || entry.title.to_lowercase().contains(&query)
                    || entry.id.to_lowercase().contains(&query))
        })
        .collect()
}

pub fn filter_recycle_projects<'a>(
    projects: &'a HashMap<String, ProjectMeta>,
    kind: RecycleKind,
    project: Option<&str>,
) -> Vec<(&'a String, &'a ProjectMeta)> {
    if kind == RecycleKind::Sessions {
        return Vec::new();
    }
    let mut rows: Vec<_> = projects
        .iter()
        .filter(|(path, meta)| {
            meta.archived_at.is_some() && project.is_none_or(|selected| selected == path.as_str())
        })
        .collect();
    rows.sort_by(|(a, _), (b, _)| {
        project_display_name(projects, a)
            .cmp(&project_display_name(projects, b))
            .then_with(|| a.cmp(b))
    });
    rows
}

pub fn recycle_project_available(available: &[String], project: &str) -> bool {
    available.iter().any(|path| path == project)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archived(id: &str, title: &str, cwd: &str) -> ArchivedSession {
        ArchivedSession {
            id: id.into(),
            title: title.into(),
            cwd: cwd.into(),
            file: format!("{id}.jsonl"),
            archived_at: 1_000,
        }
    }

    fn project(name: Option<&str>, archived: bool) -> ProjectMeta {
        ProjectMeta {
            path: String::new(),
            name: name.map(str::to_string),
            archived_at: archived.then_some(1_000),
            ..Default::default()
        }
    }

    #[test]
    fn recycle_filters_by_kind_project_and_query() {
        let sessions = vec![
            archived("abc-1", "修复登录 Bug", "F:/alpha"),
            archived("def-2", "写文档", "F:/beta"),
        ];
        let mut projects = HashMap::new();
        projects.insert("F:/alpha".to_string(), project(Some("Alpha"), true));
        projects.insert("F:/gamma".to_string(), project(None, true));
        projects.insert("F:/live".to_string(), project(None, false));

        assert_eq!(
            filter_recycle_sessions(&sessions, RecycleKind::All, None, "").len(),
            2
        );
        assert_eq!(
            filter_recycle_sessions(&sessions, RecycleKind::Sessions, None, "").len(),
            2
        );
        assert!(filter_recycle_sessions(&sessions, RecycleKind::Projects, None, "").is_empty());

        let scoped = filter_recycle_sessions(&sessions, RecycleKind::All, Some("F:/beta"), "");
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].id, "def-2");
        assert!(
            filter_recycle_sessions(&sessions, RecycleKind::All, Some("F:/missing"), "").is_empty()
        );

        assert_eq!(
            filter_recycle_sessions(&sessions, RecycleKind::All, None, "BUG").len(),
            1
        );
        assert_eq!(
            filter_recycle_sessions(&sessions, RecycleKind::All, None, "abc").len(),
            1
        );
        assert_eq!(
            filter_recycle_sessions(&sessions, RecycleKind::All, None, "不存在").len(),
            0
        );
        assert_eq!(
            filter_recycle_sessions(&sessions, RecycleKind::Sessions, Some("F:/alpha"), "登录")
                .len(),
            1
        );

        assert_eq!(
            filter_recycle_projects(&projects, RecycleKind::All, None).len(),
            2
        );
        assert_eq!(
            filter_recycle_projects(&projects, RecycleKind::Projects, None).len(),
            2
        );
        assert!(filter_recycle_projects(&projects, RecycleKind::Sessions, None).is_empty());
        let scoped = filter_recycle_projects(&projects, RecycleKind::All, Some("F:/gamma"));
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].0, "F:/gamma");
        assert!(filter_recycle_projects(&projects, RecycleKind::All, Some("F:/live")).is_empty());
    }

    #[test]
    fn recycle_projects_union_dedupes_and_sorts_by_display_name() {
        let sessions = vec![
            archived("1", "a", "F:/zeta"),
            archived("2", "b", "F:/alpha"),
            archived("3", "c", "F:/alpha"),
        ];
        let mut projects = HashMap::new();
        projects.insert("F:/alpha".to_string(), project(Some("Alpha"), true));
        projects.insert("F:/gamma".to_string(), project(None, true));
        projects.insert("F:/live".to_string(), project(None, false));

        let available = recycle_projects(&sessions, &projects);
        assert_eq!(available, vec!["F:/alpha", "F:/gamma", "F:/zeta"]);
        assert!(recycle_project_available(&available, "F:/alpha"));
        assert!(!recycle_project_available(&available, "F:/live"));
    }

    #[test]
    fn actions_follow_running_state() {
        assert!(!session_actions(false).iter().any(|item| item.key == "stop"));
        let running = session_actions(true);
        assert_eq!(running[0].key, "stop");
        assert!(!running[0].disabled);
        for key in ["copy", "sync"] {
            assert!(
                running
                    .iter()
                    .find(|item| item.key == key)
                    .unwrap()
                    .disabled
            );
            assert!(
                !session_actions(false)
                    .iter()
                    .find(|item| item.key == key)
                    .unwrap()
                    .disabled
            );
        }
        for key in ["pin", "label", "rename"] {
            assert!(
                !running
                    .iter()
                    .find(|item| item.key == key)
                    .unwrap()
                    .disabled
            );
        }
        assert!(
            running
                .iter()
                .find(|item| item.key == "archive")
                .unwrap()
                .danger
        );
    }

    #[test]
    fn recycle_kind_round_trips_index() {
        for kind in [
            RecycleKind::All,
            RecycleKind::Sessions,
            RecycleKind::Projects,
        ] {
            assert_eq!(RecycleKind::from_index(kind.index()), kind);
        }
        assert_eq!(RecycleKind::from_index(99), RecycleKind::All);
    }

    #[test]
    fn clearing_label_removes_the_key() {
        let mut labels = std::collections::HashMap::new();
        for color in LABEL_COLORS {
            set_label(&mut labels, "s", Some(color));
            assert_eq!(labels.get("s"), Some(&color));
        }
        set_label(&mut labels, "s", None);
        assert!(!labels.contains_key("s"));
    }
}
