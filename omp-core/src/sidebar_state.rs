use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app_state::{self, merge_known};
use crate::host::AppDirs;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProjectRef {
    #[serde(default)]
    pub host_id: String,
    #[serde(default)]
    pub backend: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMeta {
    #[serde(default)]
    pub path: String,
    #[serde(default = "default_project_type")]
    pub r#type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_chosen: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_dirs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expert_agent_names: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteProjectRef>,
}

fn default_project_type() -> String {
    "dev".to_string()
}

impl ProjectMeta {
    /// 业务类型；空串回落默认值 `dev`（兼容旧数据与手写 JSON）。
    pub fn business_type(&self) -> &str {
        let kind = self.r#type.trim();
        if kind.is_empty() {
            "dev"
        } else {
            kind
        }
    }

    /// 标签列表（去空、去重、保序）。
    pub fn normalized_tags(&self) -> Vec<String> {
        normalize_settings_list(self.tags.as_deref().unwrap_or(&[]))
    }

    /// 附加目录列表（去空、去重、保序）。
    pub fn normalized_extra_dirs(&self) -> Vec<String> {
        normalize_settings_list(self.extra_dirs.as_deref().unwrap_or(&[]))
    }
}

fn normalize_settings_list(items: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for item in items {
        let trimmed = item.trim();
        if !trimmed.is_empty() && !result.iter().any(|seen| seen == trimmed) {
            result.push(trimmed.to_owned());
        }
    }
    result
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedSession {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub archived_at: i64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LabelColor {
    Red,
    Orange,
    Amber,
    Green,
    Teal,
    Blue,
    Violet,
    Pink,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SidebarViewMode {
    #[default]
    Project,
    Time,
    Tag,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsState {
    #[serde(default)]
    pub projects: std::collections::HashMap<String, ProjectMeta>,
    #[serde(default)]
    pub session_names: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub session_personas: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub pinned_sessions: std::collections::HashMap<String, bool>,
    #[serde(default)]
    pub pinned_projects: std::collections::HashMap<String, bool>,
    #[serde(default)]
    pub session_labels: std::collections::HashMap<String, LabelColor>,
    #[serde(default)]
    pub project_labels: std::collections::HashMap<String, LabelColor>,
    #[serde(default)]
    pub collapsed_groups: std::collections::HashMap<String, bool>,
    #[serde(default)]
    pub project_order: Vec<String>,
    #[serde(default)]
    pub sidebar_view: SidebarViewMode,
    #[serde(default)]
    pub tag_order: Vec<String>,
    #[serde(default)]
    pub tag_project_order: std::collections::HashMap<String, Vec<String>>,
    #[serde(default)]
    pub collapsed_tags: std::collections::HashMap<String, bool>,
    #[serde(default)]
    pub archived_sessions: Vec<ArchivedSession>,
    #[serde(default = "default_true")]
    pub recycle_bin_enabled: bool,
    #[serde(default = "default_recycle_retention_days")]
    pub recycle_retention_days: u32,
    #[serde(default)]
    pub auto_archive_enabled: bool,
    #[serde(default = "default_auto_archive_days")]
    pub auto_archive_days: u32,
    #[serde(default = "default_true")]
    pub only_desktop_sessions: bool,
    /// 项目改地址后的「旧路径 → 新路径」账本；会话文件里的 cwd 不改，读取出口统一换算。
    #[serde(default)]
    pub workspace_aliases: std::collections::HashMap<String, String>,
}

impl Default for ProjectsState {
    fn default() -> Self {
        Self {
            projects: Default::default(),
            session_names: Default::default(),
            session_personas: Default::default(),
            pinned_sessions: Default::default(),
            pinned_projects: Default::default(),
            session_labels: Default::default(),
            project_labels: Default::default(),
            collapsed_groups: Default::default(),
            project_order: Vec::new(),
            sidebar_view: SidebarViewMode::Project,
            tag_order: Vec::new(),
            tag_project_order: Default::default(),
            collapsed_tags: Default::default(),
            archived_sessions: Vec::new(),
            recycle_bin_enabled: default_true(),
            recycle_retention_days: default_recycle_retention_days(),
            auto_archive_enabled: false,
            auto_archive_days: default_auto_archive_days(),
            only_desktop_sessions: default_true(),
            workspace_aliases: Default::default(),
        }
    }
}
fn default_true() -> bool {
    true
}
fn default_recycle_retention_days() -> u32 {
    30
}
fn default_auto_archive_days() -> u32 {
    30
}

fn projects_data(text: &str, path: &Path) -> Result<Value, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| format!("解析项目状态失败：{}：{error}", path.display()))?;
    let data = if let Some(data) = value.get("data") {
        if let Some(version) = value.get("schemaVersion") {
            if version.as_u64() != Some(1) {
                return Err(format!("不支持的项目状态版本：{version}"));
            }
        }
        data.clone()
    } else {
        value
    };
    if !data.is_object() {
        return Err(format!("项目状态顶层必须是 JSON 对象：{}", path.display()));
    }
    Ok(data)
}

impl ProjectsState {
    /// 沿别名链取终点（带环保护）；空串原样返回。
    pub fn resolve_workspace_path(&self, path: &str) -> String {
        let mut current = path.trim();
        if current.is_empty() {
            return String::new();
        }
        let mut visited = std::collections::HashSet::new();
        while let Some(next) = self.workspace_aliases.get(current) {
            if !visited.insert(current.to_string()) {
                break;
            }
            current = next.trim();
        }
        current.to_string()
    }

    pub fn projects_path(dirs: &AppDirs) -> Result<std::path::PathBuf, String> {
        crate::app_state::domain_path(dirs, "projects")
    }

    /// 兼容直接 data 与 `{schemaVersion:1,data:<state>}`；损坏文件必须报错，不能回默认值后覆盖。
    pub fn load(dirs: &AppDirs) -> Result<Self, String> {
        let path = Self::projects_path(dirs)?;
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => return Err(format!("读取项目状态失败：{}：{error}", path.display())),
        };
        let data = projects_data(&text, &path)?;
        serde_json::from_value(data)
            .map_err(|error| format!("解析项目状态失败：{}：{error}", path.display()))
    }

    pub fn save(&self, dirs: &AppDirs) -> Result<(), String> {
        let path = Self::projects_path(dirs)?;
        // Reuse the domain lock and wrapped-file validation for both supported shapes.
        let direct = match fs::read_to_string(&path) {
            Ok(text) => {
                let value: Value = serde_json::from_str(&text)
                    .map_err(|error| format!("解析项目状态失败：{}：{error}", path.display()))?;
                let direct = value.get("data").is_none();
                let existing = projects_data(&text, &path)?;
                serde_json::from_value::<Self>(existing)
                    .map_err(|error| format!("解析项目状态失败：{}：{error}", path.display()))?;
                direct
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(format!("读取项目状态失败：{}：{error}", path.display())),
        };
        let incoming =
            serde_json::to_value(self).map_err(|error| format!("序列化项目状态失败：{error}"))?;
        if direct {
            crate::app_state::update_direct_json(dirs, &path, |data| {
                merge_known(data, incoming);
                Ok(())
            })
        } else {
            app_state::update_data(dirs, "projects", |data| {
                merge_known(data, incoming);
                Ok(())
            })
        }
    }
}

/// 远程项目的键前缀：`remote:<hostId>:<workspace>`。
pub const REMOTE_PROJECT_PREFIX: &str = "remote:";

/// 与 Tauri 版一致的远程路径形态校验：`~`、`~/...` 或绝对路径 `/...`。
pub fn is_remote_path_like(path: &str) -> bool {
    let trimmed = path.trim();
    trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with('/')
}

pub fn remote_project_key(host_id: &str, workspace: &str) -> String {
    format!("{REMOTE_PROJECT_PREFIX}{host_id}:{workspace}")
}

/// 登记一个远程项目；已登记时返回 `(key, true)` 且不覆盖既有元数据。
pub fn add_remote_project(
    dirs: &AppDirs,
    host_id: &str,
    workspace: &str,
    backend: &str,
    name: &str,
) -> Result<(String, bool), String> {
    let host_id = host_id.trim();
    let workspace = workspace.trim();
    if host_id.is_empty() {
        return Err("远程主机不能为空".into());
    }
    if !is_remote_path_like(workspace) {
        return Err("远程路径必须以 / 或 ~/ 开头".into());
    }
    let key = remote_project_key(host_id, workspace);
    let mut state = ProjectsState::load(dirs)?;
    if state.projects.contains_key(&key) {
        return Ok((key, true));
    }
    let backend = if backend.trim().is_empty() {
        "omp"
    } else {
        backend.trim()
    };
    let name = name.trim();
    state.projects.insert(
        key.clone(),
        ProjectMeta {
            path: key.clone(),
            name: (!name.is_empty()).then(|| name.to_string()),
            remote: Some(RemoteProjectRef {
                host_id: host_id.to_string(),
                backend: backend.to_string(),
            }),
            ..Default::default()
        },
    );
    if !state.project_order.contains(&key) {
        state.project_order.push(key.clone());
    }
    state.save(dirs)?;
    Ok((key, false))
}

/// 写入项目的专家团绑定名单；空名单等同于清空绑定。
pub fn set_expert_agent_names(
    dirs: &AppDirs,
    path: &str,
    names: Option<Vec<String>>,
) -> Result<(), String> {
    let mut state = ProjectsState::load(dirs)?;
    let meta = state
        .projects
        .get_mut(path)
        .ok_or_else(|| format!("项目未登记：{path}"))?;
    meta.expert_agent_names = names.filter(|list| !list.is_empty());
    let cleared = meta.expert_agent_names.is_none();
    state.save(dirs)?;
    if cleared {
        // merge_known 保留缺失的已知键：清空绑定必须显式移除字段，否则旧值会被合并回来。
        let file = ProjectsState::projects_path(dirs)?;
        let wrapped = fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|value| value.get("data").is_some() && value.get("schemaVersion").is_some())
            .unwrap_or(false);
        let remove = |data: &mut Value| -> Result<(), String> {
            if let Some(meta) = data
                .get_mut("projects")
                .and_then(|projects| projects.get_mut(path))
                .and_then(Value::as_object_mut)
            {
                meta.remove("expertAgentNames");
            }
            Ok(())
        };
        if wrapped {
            app_state::update_data(dirs, "projects", remove)?;
        } else {
            app_state::update_direct_json(dirs, &file, remove)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: &Path) -> AppDirs {
        AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    #[test]
    fn missing_fields_use_sidebar_defaults() {
        let state: ProjectsState = serde_json::from_str("{}").unwrap();
        assert_eq!(state.sidebar_view, SidebarViewMode::Project);
        assert!(state.recycle_bin_enabled);
        assert!(state.only_desktop_sessions);
        assert_eq!(state.recycle_retention_days, 30);
        assert_eq!(state.auto_archive_days, 30);
        assert!(!state.auto_archive_enabled);
        assert!(state.projects.is_empty());
        let state: ProjectsState = serde_json::from_str(
            r#"{"projects":{"F:/demo":{"path":"F:/demo"}},"archivedSessions":[{"id":"s"}]}"#,
        )
        .unwrap();
        assert_eq!(state.projects["F:/demo"].r#type, "dev");
        assert_eq!(state.archived_sessions[0].id, "s");
        assert_eq!(state.archived_sessions[0].archived_at, 0);
    }

    #[test]
    fn projects_round_trip_and_direct_data_load() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        assert!(ProjectsState::load(&dirs).unwrap().recycle_bin_enabled);
        let mut state = ProjectsState::default();
        state.projects.insert(
            "F:/demo".into(),
            ProjectMeta {
                path: "F:/demo".into(),
                r#type: "design".into(),
                type_chosen: Some(true),
                name: Some("演示".into()),
                last_branch: Some("main".into()),
                archived_at: Some(123),
                tags: Some(vec!["工作".into()]),
                extra_dirs: Some(vec!["F:/shared".into()]),
                expert_agent_names: Some(vec!["team-dev".into()]),
                remote: Some(RemoteProjectRef {
                    host_id: "host".into(),
                    backend: "omp".into(),
                }),
            },
        );
        state.session_labels.insert("s".into(), LabelColor::Blue);
        state.sidebar_view = SidebarViewMode::Tag;
        state.save(&dirs).unwrap();
        let path = ProjectsState::projects_path(&dirs).unwrap();
        let stored: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["schemaVersion"], 1);
        assert_eq!(
            ProjectsState::load(&dirs).unwrap().session_labels["s"],
            LabelColor::Blue
        );
        fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(
            ProjectsState::load(&dirs).unwrap().projects["F:/demo"]
                .name
                .as_deref(),
            Some("演示")
        );
    }

    #[test]
    fn corrupted_or_future_state_is_not_silently_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let path = ProjectsState::projects_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{broken").unwrap();
        assert!(ProjectsState::load(&dirs).is_err());
        assert!(ProjectsState::default().save(&dirs).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{broken");
        fs::write(&path, r#"{"schemaVersion":2,"data":{}}"#).unwrap();
        assert!(ProjectsState::load(&dirs).is_err());
        assert!(ProjectsState::default().save(&dirs).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            r#"{"schemaVersion":2,"data":{}}"#
        );
        fs::write(
            &path,
            r#"{"schemaVersion":1,"data":{"projects":{"F:/demo":{"path":3}}}}"#,
        )
        .unwrap();
        assert!(ProjectsState::load(&dirs).is_err());
        assert!(ProjectsState::default().save(&dirs).is_err());
    }

    #[test]
    fn project_settings_persist_and_legacy_meta_defaults() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let path = ProjectsState::projects_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"schemaVersion":1,"data":{"projects":{"F:/old":{"path":"F:/old","futureProject":9}}}}"#,
        )
        .unwrap();
        let mut state = ProjectsState::load(&dirs).unwrap();
        let legacy = state.projects.get("F:/old").unwrap();
        assert_eq!(legacy.business_type(), "dev");
        assert!(legacy.normalized_tags().is_empty());
        assert!(legacy.normalized_extra_dirs().is_empty());
        let meta = state.projects.get_mut("F:/old").unwrap();
        meta.name = Some("旧项目".into());
        meta.r#type = "design".into();
        meta.type_chosen = Some(true);
        meta.tags = Some(vec!["重要".into(), " 重要 ".into(), "".into()]);
        meta.extra_dirs = Some(vec!["F:/shared".into(), " ".into()]);
        state.save(&dirs).unwrap();
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let stored = &raw["data"]["projects"]["F:/old"];
        assert_eq!(stored["futureProject"], 9);
        assert_eq!(stored["name"], "旧项目");
        assert_eq!(stored["type"], "design");
        assert_eq!(stored["typeChosen"], true);
        assert_eq!(stored["tags"], serde_json::json!(["重要", " 重要 ", ""]));
        assert_eq!(stored["extraDirs"], serde_json::json!(["F:/shared", " "]));
        let reloaded = ProjectsState::load(&dirs).unwrap();
        let meta = reloaded.projects.get("F:/old").unwrap();
        assert_eq!(meta.business_type(), "design");
        assert_eq!(meta.normalized_tags(), vec!["重要".to_string()]);
        assert_eq!(meta.normalized_extra_dirs(), vec!["F:/shared".to_string()]);
    }

    #[test]
    fn save_preserves_top_wrapper_project_and_archived_unknown_fields() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let path = ProjectsState::projects_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"schemaVersion":1,"futureWrapper":7,"data":{"futureTop":8,"projects":{"F:/demo":{"path":"F:/demo","futureProject":9}},"archivedSessions":[{"id":"s","futureSession":10}]}}"#).unwrap();
        let mut state = ProjectsState::load(&dirs).unwrap();
        state.projects.get_mut("F:/demo").unwrap().name = Some("改名".into());
        state.archived_sessions[0].title = "归档".into();
        state.save(&dirs).unwrap();
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["futureWrapper"], 7);
        assert_eq!(raw["data"]["futureTop"], 8);
        assert_eq!(raw["data"]["projects"]["F:/demo"]["futureProject"], 9);
        assert_eq!(raw["data"]["projects"]["F:/demo"]["name"], "改名");
        assert_eq!(raw["data"]["archivedSessions"][0]["futureSession"], 10);
        assert_eq!(raw["data"]["archivedSessions"][0]["title"], "归档");
    }

    #[test]
    fn save_persists_archived_removal_and_project_restore() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let path = ProjectsState::projects_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"schemaVersion":1,"data":{"projects":{"F:/demo":{"path":"F:/demo","archivedAt":123}},"archivedSessions":[{"id":"a","futureA":1},{"id":"b","futureB":2}]}}"#,
        )
        .unwrap();
        let mut state = ProjectsState::load(&dirs).unwrap();
        state.archived_sessions.retain(|entry| entry.id != "a");
        state.projects.get_mut("F:/demo").unwrap().archived_at = None;
        state.save(&dirs).unwrap();
        let reloaded = ProjectsState::load(&dirs).unwrap();
        assert_eq!(
            reloaded
                .archived_sessions
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b"]
        );
        assert_eq!(reloaded.projects["F:/demo"].archived_at, None);
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["data"]["archivedSessions"][0]["futureB"], 2);
        assert!(raw["data"]["projects"]["F:/demo"]
            .get("archivedAt")
            .is_none());
    }

    #[test]
    fn save_persists_removed_map_keys_projects_and_cleared_fields() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let path = ProjectsState::projects_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"schemaVersion":1,"data":{"pinnedSessions":{"a":true,"b":true},"pinnedProjects":{"F:/a":true,"F:/b":true},"projects":{"F:/a":{"path":"F:/a","name":"甲","futureA":1},"F:/b":{"path":"F:/b"}}}}"#,
        )
        .unwrap();
        let mut state = ProjectsState::load(&dirs).unwrap();
        state.pinned_sessions.remove("a");
        state.pinned_projects.remove("F:/a");
        state.projects.remove("F:/b");
        state.projects.get_mut("F:/a").unwrap().name = None;
        state.save(&dirs).unwrap();
        let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(raw["data"]["pinnedSessions"].get("a").is_none());
        assert_eq!(raw["data"]["pinnedSessions"]["b"], true);
        assert!(raw["data"]["pinnedProjects"].get("F:/a").is_none());
        assert_eq!(raw["data"]["pinnedProjects"]["F:/b"], true);
        assert!(raw["data"]["projects"].get("F:/b").is_none());
        assert!(raw["data"]["projects"]["F:/a"].get("name").is_none());
        assert_eq!(raw["data"]["projects"]["F:/a"]["futureA"], 1);
        let reloaded = ProjectsState::load(&dirs).unwrap();
        assert!(!reloaded.pinned_sessions.contains_key("a"));
        assert!(!reloaded.pinned_projects.contains_key("F:/a"));
        assert!(!reloaded.projects.contains_key("F:/b"));
        assert_eq!(reloaded.projects["F:/a"].name, None);
    }

    #[test]
    fn remote_project_registration_is_idempotent_and_validated() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        assert!(add_remote_project(&dirs, "h1", "relative/path", "omp", "").is_err());
        assert!(add_remote_project(&dirs, " ", "/srv/app", "omp", "").is_err());
        let (key, existed) = add_remote_project(&dirs, "h1", "/srv/app", "", "演示").unwrap();
        assert_eq!(key, "remote:h1:/srv/app");
        assert!(!existed);
        let state = ProjectsState::load(&dirs).unwrap();
        let meta = &state.projects[&key];
        assert_eq!(meta.remote.as_ref().unwrap().host_id, "h1");
        assert_eq!(meta.remote.as_ref().unwrap().backend, "omp");
        assert_eq!(meta.name.as_deref(), Some("演示"));
        assert!(state.project_order.contains(&key));
        let (again, existed) = add_remote_project(&dirs, "h1", "/srv/app", "hermes", "改名").unwrap();
        assert_eq!(again, key);
        assert!(existed);
        assert_eq!(
            ProjectsState::load(&dirs).unwrap().projects[&key].name.as_deref(),
            Some("演示")
        );
        assert!(is_remote_path_like("~/work"));
        assert!(is_remote_path_like("~"));
        assert!(!is_remote_path_like("C:/work"));
    }

    #[test]
    fn expert_agent_names_can_be_set_and_cleared() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let mut state = ProjectsState::default();
        state.projects.insert(
            "F:/demo".into(),
            ProjectMeta {
                path: "F:/demo".into(),
                ..Default::default()
            },
        );
        state.save(&dirs).unwrap();
        set_expert_agent_names(&dirs, "F:/demo", Some(vec!["team-a-lead".into()])).unwrap();
        assert_eq!(
            ProjectsState::load(&dirs).unwrap().projects["F:/demo"]
                .expert_agent_names
                .as_deref(),
            Some(&["team-a-lead".to_string()][..])
        );
        set_expert_agent_names(&dirs, "F:/demo", Some(vec![])).unwrap();
        assert!(ProjectsState::load(&dirs).unwrap().projects["F:/demo"]
            .expert_agent_names
            .is_none());
        assert!(set_expert_agent_names(&dirs, "F:/missing", None).is_err());
    }
}
