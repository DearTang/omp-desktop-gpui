//! 专家团：从已保存的工作流定义中识别专家团，并提供项目绑定切换。
//!
//! 移植自 Tauri 版 `ExpertTeamPicker.vue` / `use-workbench-remote.ts` 的团队解析规则：
//! id 以 `team-` 开头、步骤中有 `kind == "agent"` 且带 `agent` 成员的工作流即专家团。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::host::AppDirs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpertTeam {
    pub id: String,
    pub name: String,
    pub description: String,
    /// 按步骤顺序去重后的成员 agent 名。
    pub members: Vec<String>,
    /// 收口主理人：最后一个成员。
    pub lead: String,
}

/// 解析单个已保存工作流条目；不是专家团时返回 `None`。
/// 兼容 `{ id, name, definition: {...} }` 包装与裸 definition 两种落盘形态。
pub fn parse_team_entry(entry: &Value, fallback_id: &str) -> Option<ExpertTeam> {
    let definition = entry.get("definition").unwrap_or(entry);
    let id = entry
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| definition.get("id").and_then(Value::as_str))
        .unwrap_or(fallback_id)
        .trim()
        .to_string();
    if !id.starts_with("team-") {
        return None;
    }
    let steps = definition.get("steps")?.as_array()?;
    let mut members: Vec<String> = Vec::new();
    for step in steps {
        if step.get("kind").and_then(Value::as_str) != Some("agent") {
            continue;
        }
        let Some(agent) = step
            .get("agent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        if !members.iter().any(|item| item == agent) {
            members.push(agent.to_string());
        }
    }
    let lead = members.last()?.clone();
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| definition.get("name").and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&id)
        .to_string();
    let description = entry
        .get("description")
        .and_then(Value::as_str)
        .or_else(|| definition.get("description").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();
    Some(ExpertTeam {
        id,
        name,
        description,
        members,
        lead,
    })
}

fn workflow_dirs(dirs: &AppDirs, cwd: Option<&str>) -> Vec<PathBuf> {
    let mut list = Vec::new();
    if let Some(cwd) = cwd.filter(|value| !value.is_empty()) {
        list.push(Path::new(cwd).join(".omp").join("workflows"));
    }
    if let Ok(omp) = dirs.omp_dir() {
        list.push(omp.join("workflows"));
    }
    list
}

fn read_json_file(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// 扫描项目与用户级工作流目录，返回按名称排序的专家团列表（同 id 去重，项目优先）。
pub fn list_expert_teams(dirs: &AppDirs, cwd: Option<&str>) -> Vec<ExpertTeam> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut teams = Vec::new();
    for dir in workflow_dirs(dirs, cwd) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|item| item.path()))
            .filter(|path| {
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("json"))
                    .unwrap_or(false)
            })
            .collect();
        files.sort();
        for file in files {
            let Some(value) = read_json_file(&file) else {
                continue;
            };
            let stem = file
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_string();
            if let Some(team) = parse_team_entry(&value, &stem) {
                if seen.insert(team.id.clone()) {
                    teams.push(team);
                }
            }
        }
    }
    teams.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    teams
}

/// 切换某个专家团的绑定：已绑定（含主理人）则移除全部成员，否则补齐全部成员；空列表返回 `None`。
pub fn toggle_team_binding(bound: &[String], team: &ExpertTeam) -> Option<Vec<String>> {
    let mut next: Vec<String> = bound.to_vec();
    if next.iter().any(|name| name == &team.lead) {
        next.retain(|name| !team.members.iter().any(|member| member == name));
    } else {
        for member in &team.members {
            if !next.iter().any(|name| name == member) {
                next.push(member.clone());
            }
        }
    }
    if next.is_empty() {
        None
    } else {
        Some(next)
    }
}

/// 已绑定团队的主理人列表（用于勾选状态），以及不在任何团队里的孤儿成员数。
pub fn bound_team_leads(bound: &[String], teams: &[ExpertTeam]) -> (Vec<String>, usize) {
    let leads: Vec<String> = teams
        .iter()
        .filter(|team| bound.iter().any(|name| name == &team.lead))
        .map(|team| team.lead.clone())
        .collect();
    let orphan = bound
        .iter()
        .filter(|name| !teams.iter().any(|team| team.members.iter().any(|member| member == *name)))
        .count();
    (leads, orphan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(root: &Path) -> AppDirs {
        let home = root.join("home");
        AppDirs::new(
            "test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(home),
        )
    }

    fn write_json(path: &Path, value: &Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_string(value).unwrap()).unwrap();
    }

    fn sample_team(id: &str, name: &str, agents: &[&str]) -> Value {
        let steps: Vec<Value> = agents
            .iter()
            .map(|agent| serde_json::json!({"id": agent, "kind": "agent", "agent": agent}))
            .collect();
        serde_json::json!({
            "id": id,
            "name": name,
            "description": "说明",
            "definition": {"id": id, "name": name, "steps": steps}
        })
    }

    #[test]
    fn lists_teams_from_project_and_user_dirs_sorted_and_filtered() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let project = temp.path().join("proj");
        let user_workflows = dirs.omp_dir().unwrap().join("workflows");
        write_json(
            &project.join(".omp/workflows/b.json"),
            &sample_team("team-beta", "乙团", &["m1", "lead-b"]),
        );
        write_json(
            &user_workflows.join("a.json"),
            &sample_team("team-alpha", "甲团", &["m2", "m2", "lead-a"]),
        );
        // 非专家团：id 不以 team- 开头 / 没有 agent 步骤
        write_json(
            &user_workflows.join("plain.json"),
            &serde_json::json!({"id": "release-review", "steps": [{"kind": "agent", "agent": "x"}]}),
        );
        write_json(
            &user_workflows.join("noagent.json"),
            &serde_json::json!({"id": "team-empty", "steps": [{"kind": "report"}]}),
        );
        // 同 id 项目优先
        write_json(
            &user_workflows.join("dup.json"),
            &sample_team("team-alpha", "甲团(用户)", &["other-lead"]),
        );

        let teams = list_expert_teams(&dirs, Some(project.to_str().unwrap()));
        assert_eq!(teams.len(), 2);
        // 按名称排序：乙(U+4E59) 在 甲(U+7532) 之前
        assert_eq!(teams[0].id, "team-beta");
        assert_eq!(teams[0].members, vec!["m1", "lead-b"]);
        assert_eq!(teams[0].lead, "lead-b");
        assert_eq!(teams[1].id, "team-alpha");
        assert_eq!(teams[1].name, "甲团");
        assert_eq!(teams[1].members, vec!["m2", "lead-a"]);
        assert_eq!(teams[1].lead, "lead-a");
    }

    #[test]
    fn toggle_binding_adds_and_removes_all_members_and_tracks_orphans() {
        let team = ExpertTeam {
            id: "team-x".into(),
            name: "X".into(),
            description: String::new(),
            members: vec!["m1".into(), "lead".into()],
            lead: "lead".into(),
        };
        let bound = vec!["m1".to_string(), "lead".to_string()];
        assert_eq!(toggle_team_binding(&bound, &team), None);
        let added = toggle_team_binding(&["orphan".to_string()], &team).unwrap();
        assert_eq!(added, vec!["orphan", "m1", "lead"]);
        let removed = toggle_team_binding(&added, &team).unwrap();
        assert_eq!(removed, vec!["orphan"]);

        let (leads, orphan) = bound_team_leads(&added, std::slice::from_ref(&team));
        assert_eq!(leads, vec!["lead"]);
        assert_eq!(orphan, 1);
    }

    #[test]
    fn parse_accepts_bare_definition_and_rejects_non_teams() {
        let bare = serde_json::json!({
            "id": "team-bare",
            "steps": [{"kind": "agent", "agent": " a "}, {"kind": "report"}]
        });
        let team = parse_team_entry(&bare, "ignored").unwrap();
        assert_eq!(team.name, "team-bare");
        assert_eq!(team.members, vec!["a"]);
        assert!(parse_team_entry(&serde_json::json!({"id": "other"}), "x").is_none());
    }
}
