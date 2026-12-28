use std::collections::{BTreeSet, HashMap};

use omp_core::sidebar_state::{ArchivedSession, LabelColor, ProjectMeta, ProjectsState};

use crate::project_ops::{WorktreeInfo, WorktreeRemovalConditions};
use crate::sidebar_model::path_label;

/// 项目业务类型档位（值、显示名），与 Tauri 版 `DEFAULT_BUSINESS_TYPES` 对齐。
pub const BUSINESS_TYPES: [(&str, &str); 3] = [("dev", "开发"), ("design", "设计"), ("daily", "日常")];

pub fn business_type_label(kind: &str) -> &str {
    let kind = kind.trim();
    if kind.is_empty() {
        return "开发";
    }
    BUSINESS_TYPES
        .iter()
        .find(|(value, _)| *value == kind)
        .map(|(_, label)| *label)
        .unwrap_or(kind)
}

/// 业务类型下拉选项：三档内置 + 当前值若为自定义类型则追加保留。
pub fn business_type_choices(current: &str) -> Vec<(String, String)> {
    let current = current.trim();
    let mut choices: Vec<(String, String)> = BUSINESS_TYPES
        .iter()
        .map(|(value, label)| ((*value).to_owned(), (*label).to_owned()))
        .collect();
    if !current.is_empty() && !BUSINESS_TYPES.iter().any(|(value, _)| *value == current) {
        choices.push((current.to_owned(), current.to_owned()));
    }
    choices
}

/// 项目显示名：自定义名称优先，否则路径末段。
pub fn project_display(meta: &ProjectMeta, path: &str) -> String {
    meta.name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| path_label(path).to_owned())
}

/// 业务类型保存前校验：非空且不含控制/分隔空白。
pub fn validate_project_kind(kind: &str) -> Result<String, String> {
    let trimmed = kind.trim();
    if trimmed.is_empty() {
        return Err("项目名称与业务类型不能为空".into());
    }
    if trimmed.chars().count() > 32 || trimmed.chars().any(char::is_whitespace) {
        return Err("业务类型不能包含空白且不超过 32 个字符".into());
    }
    Ok(trimmed.to_owned())
}

/// 同名项目提示（仅警告，不阻止保存）：排除当前项目自身与已归档项目。
pub fn project_name_conflict(
    projects: &HashMap<String, ProjectMeta>,
    cwd: &str,
    name: &str,
) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    for (key, meta) in projects {
        let other_path = if meta.path.is_empty() {
            key.as_str()
        } else {
            meta.path.as_str()
        };
        if other_path == cwd || key == cwd || meta.archived_at.is_some() {
            continue;
        }
        if project_display(meta, other_path).to_lowercase() == lower {
            return Some(format!(
                "已存在同名项目「{}」（{}），保存后将无法仅凭名称区分",
                trimmed, other_path
            ));
        }
    }
    None
}

/// 标签输入拆分：半角/全角逗号分隔，去空白、去重保序。
pub fn split_tag_input(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for part in raw.split([',', '，', '、']) {
        let trimmed = part.trim();
        if !trimmed.is_empty() && !tags.iter().any(|tag| tag == trimmed) {
            tags.push(trimmed.to_owned());
        }
    }
    tags
}

/// 切换标签 chip；返回切换后是否存在。
pub fn toggle_tag(tags: &mut Vec<String>, tag: &str) -> bool {
    let tag = tag.trim();
    if tag.is_empty() {
        return false;
    }
    if let Some(position) = tags.iter().position(|item| item == tag) {
        tags.remove(position);
        false
    } else {
        tags.push(tag.to_owned());
        true
    }
}

fn normalize_list(items: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for item in items {
        let trimmed = item.trim();
        if !trimmed.is_empty() && !result.iter().any(|seen| seen == trimmed) {
            result.push(trimmed.to_owned());
        }
    }
    result
}

/// 应用项目设置对话框的字段到 ProjectMeta；空列表写回 None，保持旧数据形态。
pub fn apply_project_settings(
    meta: &mut ProjectMeta,
    name: &str,
    kind: &str,
    tags: &[String],
    extra_dirs: &[String],
) {
    let name = name.trim();
    meta.name = if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    };
    meta.r#type = kind.trim().to_owned();
    meta.type_chosen = Some(true);
    let tags = normalize_list(tags);
    meta.tags = if tags.is_empty() { None } else { Some(tags) };
    let extra_dirs = normalize_list(extra_dirs);
    meta.extra_dirs = if extra_dirs.is_empty() {
        None
    } else {
        Some(extra_dirs)
    };
}

/// 批量选择态：按可选项总数与已选数推导全选/半选/未选。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchSelectionState {
    Empty,
    Indeterminate,
    All,
}

pub fn batch_selection_state(selected: usize, total: usize) -> BatchSelectionState {
    if total == 0 || selected == 0 {
        BatchSelectionState::Empty
    } else if selected >= total {
        BatchSelectionState::All
    } else {
        BatchSelectionState::Indeterminate
    }
}

/// 批量条计数文案：已选/总数 + 运行中排除提示。
pub fn batch_summary(selected: usize, total: usize, running_excluded: usize) -> String {
    let base = format!("已选 {selected} / {total} 项");
    if running_excluded > 0 {
        format!("{base}（{running_excluded} 个运行中已排除）")
    } else {
        base
    }
}

/// 工作树移除判断结果：可直接弹确认或给出阻止原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeRemovalCheck {
    Confirm(String),
    Blocked(String),
}

pub fn worktree_conditions(worktree: &WorktreeInfo, has_sessions: bool) -> WorktreeRemovalConditions {
    WorktreeRemovalConditions {
        dirty: worktree.dirty,
        locked: worktree.locked,
        has_sessions: has_sessions || worktree.session_count.unwrap_or(0) > 0,
    }
}

/// 移除前检查：主检出/非托管/锁定直接阻止，其余返回确认文案（与 Tauri 对齐：
/// 未提交改动会在确认后丢弃，运行中的会话只提示不阻止）。
pub fn worktree_removal_check(worktree: &WorktreeInfo, live_sessions: usize) -> WorktreeRemovalCheck {
    if worktree.is_main {
        return WorktreeRemovalCheck::Blocked("不能删除主检出工作树".into());
    }
    if !worktree.managed {
        return WorktreeRemovalCheck::Blocked(
            "只有 ~/.omp/wt 下的工作树可以移除；其他路径仅作展示".into(),
        );
    }
    if worktree.locked {
        return WorktreeRemovalCheck::Blocked("工作树已锁定，拒绝删除".into());
    }
    let label = worktree
        .branch
        .as_deref()
        .filter(|branch| !branch.trim().is_empty())
        .unwrap_or("游离 HEAD");
    let path = worktree.path.display();
    if live_sessions > 0 {
        WorktreeRemovalCheck::Confirm(format!(
            "将移除 {label} 的工作树（{path}）。该工作树还有 {live_sessions} 个运行中的会话，建议先关闭会话再删除，否则文件被占用时可能失败。未提交的改动会丢失，分支本身保留。"
        ))
    } else {
        WorktreeRemovalCheck::Confirm(format!(
            "将移除 {label} 的工作树（{path}）。未提交的改动会丢失，分支本身保留。"
        ))
    }
}

/// 工作树徽标文案：分支/游离、主检出、锁定、脏、可清理、会话数。
pub fn worktree_badges(worktree: &WorktreeInfo) -> Vec<String> {
    let mut badges = Vec::new();
    match worktree.branch.as_deref() {
        Some(branch) if !branch.trim().is_empty() => badges.push(branch.to_owned()),
        _ => badges.push("游离 HEAD".into()),
    }
    if worktree.is_main {
        badges.push("主检出".into());
    }
    if worktree.locked {
        badges.push("锁定".into());
    }
    if worktree.dirty {
        badges.push("有未提交修改".into());
    }
    if worktree.prunable {
        badges.push("可清理".into());
    }
    if let Some(count) = worktree.session_count.filter(|count| *count > 0) {
        badges.push(format!("会话 {count}"));
    }
    badges
}

/// 附加目录不可用（磁盘上不存在）时阻止保存项目设置。
pub fn extra_dirs_blocked(dirs: &[String]) -> bool {
    dirs.iter()
        .any(|dir| dir.trim().is_empty() || !std::path::Path::new(dir.trim()).exists())
}

pub fn rekey_project_state(state: &mut ProjectsState, old: &str, new: &str) -> bool {
    let old_norm = omp_core::worktree_owners::normalize_owner_path(old);
    let new_norm = omp_core::worktree_owners::normalize_owner_path(new);
    if old_norm == new_norm
        || state
            .projects
            .keys()
            .any(|path| omp_core::worktree_owners::normalize_owner_path(path) == new_norm)
    {
        return false;
    }
    let Some(mut meta) = state.projects.remove(old) else {
        return false;
    };
    meta.path = new.to_string();
    state.projects.insert(new.to_string(), meta);
    // 会话文件里的旧 cwd 经别名账本换算到新地址；指向 old 的旧别名改指 new，避免链越结越长。
    for value in state.workspace_aliases.values_mut() {
        if value == old {
            *value = new.to_string();
        }
    }
    state.workspace_aliases.remove(new);
    state.workspace_aliases.insert(old.to_string(), new.to_string());
    for entry in &mut state.archived_sessions {
        if omp_core::worktree_owners::normalize_owner_path(&entry.cwd)
            == omp_core::worktree_owners::normalize_owner_path(old)
        {
            entry.cwd = new.to_string();
        }
    }
    for path in state.project_order.iter_mut() {
        if path == old {
            *path = new.to_string();
        }
    }
    state.project_order.dedup();
    for paths in state.tag_project_order.values_mut() {
        for path in paths.iter_mut() {
            if path == old {
                *path = new.to_string();
            }
        }
        paths.dedup();
    }
    if let Some(value) = state.pinned_projects.remove(old) {
        state.pinned_projects.insert(new.to_string(), value);
    }
    if let Some(value) = state.project_labels.remove(old) {
        state.project_labels.insert(new.to_string(), value);
    }
    if let Some(value) = state.collapsed_groups.remove(old) {
        state.collapsed_groups.insert(new.to_string(), value);
    }
    true
}

pub fn model_providers(models: &[(String, String)]) -> Vec<(String, String)> {
    let mut providers: Vec<(String, String)> = Vec::new();
    for (_, selector) in models {
        let Some((provider, _)) = selector.split_once('/') else {
            continue;
        };
        if !providers.iter().any(|(id, _)| id == provider) {
            providers.push((provider.to_string(), provider.to_string()));
        }
    }
    providers
}

pub fn models_for_provider(models: &[(String, String)], provider: &str) -> Vec<(String, String)> {
    if provider.is_empty() {
        return models.to_vec();
    }
    models
        .iter()
        .filter(|(_, selector)| {
            selector
                .split_once('/')
                .is_some_and(|(candidate, _)| candidate == provider)
        })
        .cloned()
        .collect()
}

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
    fn batch_selection_state_covers_empty_indeterminate_all() {
        assert_eq!(batch_selection_state(0, 0), BatchSelectionState::Empty);
        assert_eq!(batch_selection_state(0, 3), BatchSelectionState::Empty);
        assert_eq!(
            batch_selection_state(1, 3),
            BatchSelectionState::Indeterminate
        );
        assert_eq!(batch_selection_state(2, 3), BatchSelectionState::Indeterminate);
        assert_eq!(batch_selection_state(3, 3), BatchSelectionState::All);
        assert_eq!(batch_selection_state(4, 3), BatchSelectionState::All);
        assert_eq!(batch_summary(2, 5, 0), "已选 2 / 5 项");
        assert_eq!(
            batch_summary(2, 5, 2),
            "已选 2 / 5 项（2 个运行中已排除）"
        );
    }

    #[test]
    fn project_settings_helpers_validate_and_apply() {
        let mut projects = HashMap::new();
        projects.insert(
            "F:/a".to_string(),
            ProjectMeta {
                path: "F:/a".into(),
                name: Some("Alpha".into()),
                ..Default::default()
            },
        );
        projects.insert(
            "F:/b".to_string(),
            ProjectMeta {
                path: "F:/b".into(),
                name: Some("Beta".into()),
                archived_at: Some(1),
                ..Default::default()
            },
        );
        assert!(project_name_conflict(&projects, "F:/a", "Alpha").is_none());
        assert!(project_name_conflict(&projects, "F:/a", " ALPHA ").is_none());
        assert!(project_name_conflict(&projects, "F:/c", "alpha")
            .unwrap()
            .contains("同名项目"));
        assert!(project_name_conflict(&projects, "F:/c", "beta").is_none());
        projects.get_mut("F:/b").unwrap().archived_at = None;
        assert!(project_name_conflict(&projects, "F:/c", " BETA ").is_some());
        assert_eq!(
            business_type_label("design"),
            "设计"
        );
        assert_eq!(business_type_label(""), "开发");
        assert_eq!(business_type_label("custom"), "custom");
        assert!(business_type_choices("custom").iter().any(|(value, _)| value == "custom"));
        assert!(business_type_choices("dev").iter().all(|(value, _)| value != ""));
        assert!(validate_project_kind("  ").is_err());
        assert!(validate_project_kind("dev app").is_err());
        assert_eq!(validate_project_kind(" design ").unwrap(), "design");
        assert_eq!(split_tag_input("工作, 重要，工作、"), vec!["工作", "重要"]);
        let mut tags = vec!["工作".to_string()];
        assert!(toggle_tag(&mut tags, "重要"));
        assert!(!toggle_tag(&mut tags, "工作"));
        assert_eq!(tags, vec!["重要"]);
        let mut meta = ProjectMeta::default();
        apply_project_settings(
            &mut meta,
            " 演示 ",
            "design",
            &[" 工作 ".into(), "".into()],
            &[" F:/shared ".into()],
        );
        assert_eq!(meta.name.as_deref(), Some("演示"));
        assert_eq!(meta.r#type, "design");
        assert_eq!(meta.type_chosen, Some(true));
        assert_eq!(meta.tags, Some(vec!["工作".to_string()]));
        assert_eq!(meta.extra_dirs, Some(vec!["F:/shared".to_string()]));
        apply_project_settings(&mut meta, "", "dev", &[], &[]);
        assert!(meta.name.is_none());
        assert!(meta.tags.is_none());
        assert!(meta.extra_dirs.is_none());
    }

    #[test]
    fn worktree_removal_check_blocks_and_confirms() {
        fn worktree(path: &str) -> WorktreeInfo {
            WorktreeInfo {
                path: std::path::PathBuf::from(path),
                branch: Some("feature/x".into()),
                head: "abc123".into(),
                dirty: false,
                is_main: false,
                locked: false,
                prunable: false,
                managed: true,
                session_count: None,
            }
        }
        let clean = worktree("F:/repo-wt");
        assert!(matches!(
            worktree_removal_check(&clean, 0),
            WorktreeRemovalCheck::Confirm(message) if message.contains("feature/x")
        ));
        assert!(matches!(
            worktree_removal_check(&clean, 2),
            WorktreeRemovalCheck::Confirm(message) if message.contains("2 个运行中的会话")
        ));
        let mut main = clean.clone();
        main.is_main = true;
        assert_eq!(
            worktree_removal_check(&main, 0),
            WorktreeRemovalCheck::Blocked("不能删除主检出工作树".into())
        );
        let mut unmanaged = clean.clone();
        unmanaged.managed = false;
        assert!(matches!(
            worktree_removal_check(&unmanaged, 0),
            WorktreeRemovalCheck::Blocked(message) if message.contains("~/.omp/wt")
        ));
        let mut locked = clean.clone();
        locked.locked = true;
        assert!(matches!(
            worktree_removal_check(&locked, 0),
            WorktreeRemovalCheck::Blocked(_)
        ));
        let mut dirty = clean.clone();
        dirty.dirty = true;
        assert!(matches!(
            worktree_removal_check(&dirty, 0),
            WorktreeRemovalCheck::Confirm(message) if message.contains("未提交的改动会丢失")
        ));
        let mut with_sessions = clean.clone();
        with_sessions.session_count = Some(2);
        assert!(matches!(
            worktree_removal_check(&with_sessions, 0),
            WorktreeRemovalCheck::Confirm(_)
        ));
        let mut detached = clean.clone();
        detached.branch = None;
        detached.dirty = true;
        detached.session_count = Some(1);
        assert_eq!(
            worktree_badges(&detached),
            vec!["游离 HEAD", "有未提交修改", "会话 1"]
        );
    }

    #[test]
    fn extra_dirs_blocked_rejects_missing_paths() {
        assert!(!extra_dirs_blocked(&[]));
        assert!(extra_dirs_blocked(&[
            "Z:/omp-desktop-missing-extra-dir".into()
        ]));
    }

    #[test]
    fn rekey_project_state_moves_every_key() {
        let mut state = ProjectsState::default();
        state.projects.insert(
            "F:/old".into(),
            ProjectMeta {
                path: "F:/old".into(),
                name: Some("旧项目".into()),
                ..Default::default()
            },
        );
        state.project_order = vec!["F:/old".into(), "F:/other".into()];
        state
            .tag_project_order
            .insert("工作".into(), vec!["F:/old".into(), "F:/other".into()]);
        state.pinned_projects.insert("F:/old".into(), true);
        state.project_labels.insert("F:/old".into(), LabelColor::Teal);
        state.collapsed_groups.insert("F:/old".into(), true);
        assert!(rekey_project_state(&mut state, "F:/old", "F:/new"));
        let meta = state.projects.get("F:/new").expect("rekeyed project");
        assert_eq!(meta.path, "F:/new");
        assert!(state.projects.get("F:/old").is_none());
        assert_eq!(state.project_order[0], "F:/new");
        assert_eq!(state.tag_project_order["工作"][0], "F:/new");
        assert!(state.pinned_projects.contains_key("F:/new"));
        assert!(state.project_labels.contains_key("F:/new"));
        assert!(state.collapsed_groups.contains_key("F:/new"));
        state.projects.insert("F:/occupied".into(), ProjectMeta::default());
        assert!(!rekey_project_state(&mut state, "F:/new", "F:/occupied"));
        assert!(!rekey_project_state(&mut state, "F:/missing", "F:/x"));
    }

    #[test]
    fn model_cascade_filters_by_provider() {
        let models = vec![
            ("甲".to_string(), "openai/gpt-a".to_string()),
            ("乙".to_string(), "anthropic/claude-b".to_string()),
            ("丙".to_string(), "openai/gpt-c".to_string()),
        ];
        let providers = model_providers(&models);
        assert_eq!(providers.len(), 2);
        assert_eq!(providers[0].0, "openai");
        assert_eq!(models_for_provider(&models, "").len(), 3);
        assert_eq!(models_for_provider(&models, "openai").len(), 2);
        assert!(models_for_provider(&models, "missing").is_empty());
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
