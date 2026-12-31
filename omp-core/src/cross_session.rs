//! 跨会话协作：本机项目收集、同步配置组装与事件解析（对应 Tauri `cross-session.ts`）。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::{json, Value};

pub const EVENT_STARTED: &str = "cross-session://started";
pub const EVENT_AWAITING_UI: &str = "cross-session://awaiting-ui";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalProjectCandidate {
    pub path: String,
    /// 自定义名称；空则回退到目录名。
    pub name: String,
    pub archived: bool,
    pub remote: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossSessionProject {
    pub path: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossSessionSyncConfig {
    pub enabled: bool,
    pub default_mode: String,
    pub output_language: String,
    pub projects: Vec<CrossSessionProject>,
}

pub fn normalize_project_key(path: &str) -> String {
    path.replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

fn project_name_of(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

/// 收集本机项目：跳过归档与远程项目，按归一化路径去重；顺序为项目列表 → 当前工作区 → 最近工作区。
pub fn collect_local_projects(
    projects: &[LocalProjectCandidate],
    active_workspace: Option<&str>,
    recent_workspaces: &[String],
) -> Vec<CrossSessionProject> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<CrossSessionProject> = Vec::new();
    let mut push = |path: &str, name: Option<&str>| {
        let key = normalize_project_key(path);
        if key.is_empty() || !seen.insert(key) {
            return;
        }
        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| project_name_of(path));
        out.push(CrossSessionProject {
            path: path.to_string(),
            name,
        });
    };
    for project in projects {
        if project.archived || project.remote {
            continue;
        }
        push(&project.path, Some(&project.name));
    }
    let is_archived = |path: &str| {
        let key = normalize_project_key(path);
        projects
            .iter()
            .any(|project| normalize_project_key(&project.path) == key && project.archived)
    };
    if let Some(active) = active_workspace.map(str::trim).filter(|path| !path.is_empty()) {
        if !is_archived(active) {
            push(active, None);
        }
    }
    for recent in recent_workspaces {
        let recent = recent.trim();
        if recent.is_empty() || is_archived(recent) {
            continue;
        }
        push(recent, None);
    }
    out
}

/// 同步给后端的配置载荷（`crossSessionSyncConfig` 参数）。
pub fn sync_payload(config: &CrossSessionSyncConfig) -> Value {
    json!({
        "enabled": config.enabled,
        "defaultMode": config.default_mode,
        "outputLanguage": config.output_language,
        "projects": config
            .projects
            .iter()
            .map(|project| json!({"path": project.path, "name": project.name}))
            .collect::<Vec<_>>(),
    })
}

/// 关闭开关时的清空载荷。
pub fn disabled_payload(output_language: &str) -> Value {
    sync_payload(&CrossSessionSyncConfig {
        enabled: false,
        default_mode: "default".to_string(),
        output_language: output_language.to_string(),
        projects: Vec::new(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossSessionEvent {
    pub tab_id: String,
    pub cwd: String,
    pub title: String,
    pub request_id: String,
    pub method: String,
}

/// 解析 `cross-session://started` / `cross-session://awaiting-ui` 载荷；缺 tabId 或 cwd 返回 None。
pub fn parse_event(payload: &Value) -> Option<CrossSessionEvent> {
    let tab_id = payload.get("tabId").and_then(Value::as_str)?.trim();
    let cwd = payload.get("cwd").and_then(Value::as_str)?.trim();
    if tab_id.is_empty() || cwd.is_empty() {
        return None;
    }
    let title = payload
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    Some(CrossSessionEvent {
        tab_id: tab_id.to_string(),
        cwd: cwd.to_string(),
        title,
        request_id: payload
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        method: payload
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

/// 等待确认通知的（标题，正文），与 Tauri i18n 文案一致。
pub fn awaiting_ui_notice(event: &CrossSessionEvent, project: &str) -> (String, String) {
    let title = if event.title.is_empty() {
        project.to_string()
    } else {
        event.title.clone()
    };
    let body = if event.method == "plan" {
        format!("「{title}」在项目「{project}」产出了待确认计划，点击打开该会话查看并确认。")
    } else {
        format!("「{title}」在项目「{project}」触发了审批或提问弹窗，点击打开该会话完成确认后继续。")
    };
    ("跨项目协作会话等待确认".to_string(), body)
}

/// 跨会话扩展读取的配置环境变量（JSON `CrossSessionSyncConfig`）。
pub const CROSS_SESSION_ENV_KEY: &str = "OMP_DESKTOP_CROSS_SESSION";

const EXTENSION_SOURCE: &str = include_str!("ompdesktop_cross_session.js");

static EXTENSION_SOURCE_LF: LazyLock<String> =
    LazyLock::new(|| EXTENSION_SOURCE.replace("\r\n", "\n"));

fn extension_source() -> &'static str {
    &EXTENSION_SOURCE_LF
}

fn extension_file() -> &'static str {
    "omp/cross-session.js"
}

/// app_data/omp/cross-session.js 的绝对路径。
pub fn extension_path() -> Result<PathBuf, String> {
    crate::host::try_host()
        .map(|host| host.dirs().data_file(extension_file()))
        .ok_or_else(|| "共享运行时宿主尚未初始化".to_string())
}

/// 把内嵌的跨会话扩展写到 app_data 下，返回绝对路径。
pub fn ensure_extension() -> Result<PathBuf, String> {
    let path = extension_path()?;
    let dir = path
        .parent()
        .ok_or("跨会话扩展路径缺少父目录")?
        .to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|err| format!("创建跨会话扩展目录失败：{err}"))?;
    if std::fs::read_to_string(&path)
        .map(|old| old == extension_source())
        .unwrap_or(false)
    {
        return Ok(path);
    }
    crate::file_storage::atomic_write(&path, extension_source().as_bytes())
        .map_err(|err| format!("写入跨会话扩展失败：{err}"))?;
    Ok(path)
}

/// 挂载跨会话扩展时传给 omp 进程的环境变量。
pub fn attachment_env(config: &CrossSessionSyncConfig) -> Vec<(String, String)> {
    attachment_env_with_bridge(config, &[])
}

/// 兼容原 JSON 配置，并附加桥注入的 Tauri 风格五变量。
pub fn attachment_env_with_bridge(
    config: &CrossSessionSyncConfig,
    bridge_env: &[(String, String)],
) -> Vec<(String, String)> {
    let payload =
        serde_json::to_string(&sync_payload(config)).unwrap_or_else(|_| "{}".to_string());
    let mut env = vec![(CROSS_SESSION_ENV_KEY.to_string(), payload)];
    env.extend(
        bridge_env
            .iter()
            .filter(|(key, _)| {
                matches!(
                    key.as_str(),
                    crate::cross_session_bridge::URL_ENV_KEY
                        | crate::cross_session_bridge::TOKEN_ENV_KEY
                        | crate::cross_session_bridge::SOURCE_TAB_ENV_KEY
                        | crate::cross_session_bridge::DEPTH_ENV_KEY
                        | crate::cross_session_bridge::MAX_DEPTH_ENV_KEY
                )
            })
            .cloned(),
    );
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn attachment_env_carries_enabled_config_and_projects() {
        let config = CrossSessionSyncConfig {
            enabled: true,
            default_mode: "plan".into(),
            output_language: "zh-CN".into(),
            projects: vec![CrossSessionProject {
                path: "D:/work/a".into(),
                name: "A".into(),
            }],
        };
        let env = attachment_env(&config);
        assert_eq!(env.len(), 1);
        assert_eq!(env[0].0, CROSS_SESSION_ENV_KEY);
        let parsed: Value = serde_json::from_str(&env[0].1).unwrap();
        assert_eq!(parsed["enabled"], true);
        assert_eq!(parsed["defaultMode"], "plan");
        assert_eq!(parsed["projects"][0]["path"], "D:/work/a");
    }

    #[test]
    fn collect_skips_archived_and_remote_and_dedups() {
        let projects = vec![
            LocalProjectCandidate {
                path: "D:/work/a".into(),
                name: "A".into(),
                archived: false,
                remote: false,
            },
            LocalProjectCandidate {
                path: "D:/work/b".into(),
                name: "".into(),
                archived: true,
                remote: false,
            },
            LocalProjectCandidate {
                path: "remote:host:/x".into(),
                name: "X".into(),
                archived: false,
                remote: true,
            },
            LocalProjectCandidate {
                path: "D:/work/c".into(),
                name: "C".into(),
                archived: false,
                remote: false,
            },
        ];
        let collected = collect_local_projects(
            &projects,
            Some("D:/work/a/"),
            &["D:/work/d".to_string(), "D:/work/c".to_string(), " ".to_string()],
        );
        let pairs: Vec<(&str, &str)> = collected
            .iter()
            .map(|p| (p.path.as_str(), p.name.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("D:/work/a", "A"),
                ("D:/work/c", "C"),
                ("D:/work/d", "d"),
            ]
        );
    }

    #[test]
    fn active_workspace_archived_is_skipped() {
        let projects = vec![LocalProjectCandidate {
            path: "D:/work/a".into(),
            name: "A".into(),
            archived: true,
            remote: false,
        }];
        let collected = collect_local_projects(&projects, Some("D:/work/a"), &[]);
        assert!(collected.is_empty());
    }

    #[test]
    fn payload_and_disabled_payload_shape() {
        let payload = sync_payload(&CrossSessionSyncConfig {
            enabled: true,
            default_mode: "full".into(),
            output_language: "zh".into(),
            projects: vec![CrossSessionProject {
                path: "D:/a".into(),
                name: "A".into(),
            }],
        });
        assert_eq!(
            payload,
            json!({"enabled": true, "defaultMode": "full", "outputLanguage": "zh", "projects": [{"path": "D:/a", "name": "A"}]})
        );
        let off = disabled_payload("zh");
        assert_eq!(off["enabled"], false);
        assert_eq!(off["projects"], json!([]));
    }

    #[test]
    fn event_parsing_and_notice() {
        assert!(parse_event(&json!({"tabId": "t"})).is_none());
        assert!(parse_event(&json!({"tabId": " ", "cwd": "D:/a"})).is_none());
        let event = parse_event(&json!({"tabId": "t1", "cwd": "D:/a", "title": "任务"})).unwrap();
        assert_eq!(event.tab_id, "t1");
        let (title, body) = awaiting_ui_notice(&event, "项目A");
        assert_eq!(title, "跨项目协作会话等待确认");
        assert!(body.contains("「任务」在项目「项目A」"));
        let plan = CrossSessionEvent {
            method: "plan".into(),
            ..event
        };
        let (_, body) = awaiting_ui_notice(&plan, "项目A");
        assert!(body.contains("待确认计划"));
        let untitled = CrossSessionEvent {
            tab_id: "t".into(),
            cwd: "D:/a".into(),
            title: String::new(),
            request_id: String::new(),
            method: String::new(),
        };
        let (_, body) = awaiting_ui_notice(&untitled, "项目A");
        assert!(body.starts_with("「项目A」在项目「项目A」"));
    }
}
