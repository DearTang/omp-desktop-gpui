//! 新会话启动前的本地人格、记忆与护栏注入。

use omp_core::host::AppDirs;
use omp_core::prompt_data;
use serde_json::{Map, Value};

#[derive(Clone, Debug, Default)]
pub struct SessionPrompt {
    pub append_system_prompt: Option<String>,
    pub guard_paths: Option<String>,
}

fn data_root(dirs: &AppDirs) -> std::path::PathBuf {
    dirs.data_dir().join("ompdesktop")
}

fn active_persona_id(state: &Map<String, Value>) -> String {
    state
        .get("activeId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn load_personas(root: &std::path::Path) -> Result<Map<String, Value>, String> {
    let mut state = prompt_data::load_personas(root)?;
    let original = state.clone();
    let mut ids = std::collections::BTreeSet::new();
    let mut enabled_ids = std::collections::BTreeSet::new();
    if let Some(list) = state.get_mut("personas").and_then(Value::as_array_mut) {
        for value in list {
            let Some(object) = value.as_object_mut() else {
                continue;
            };
            let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let body = object
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if id.is_empty() || name.is_empty() || body.is_empty() {
                continue;
            }
            ids.insert(id.to_owned());
            if object
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true)
            {
                enabled_ids.insert(id.to_owned());
            }
            if !matches!(object.get("source").and_then(Value::as_str), Some("market")) {
                object.insert("source".into(), Value::String("manual".into()));
            }
            if object.get("enabled").and_then(Value::as_bool) != Some(false) {
                object.insert("enabled".into(), Value::Bool(true));
            }
        }
    }
    if let Some(sessions) = state
        .get_mut("personaBySession")
        .and_then(Value::as_object_mut)
    {
        sessions.retain(|_, id| id.as_str().is_some_and(|id| enabled_ids.contains(id)));
    }
    let active = state
        .get("activeId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let enabled = active.is_empty()
        || state
            .get("personas")
            .and_then(Value::as_array)
            .is_some_and(|list| {
                list.iter().any(|item| {
                    item["id"].as_str() == Some(&active)
                        && item["enabled"].as_bool().unwrap_or(true)
                })
            });
    if !enabled {
        state.insert("activeId".into(), Value::String(String::new()));
    }
    state
        .entry("activeId")
        .or_insert_with(|| Value::String(String::new()));
    state
        .entry("personaBySession")
        .or_insert_with(|| serde_json::json!({}));
    if state != original {
        prompt_data::save_personas(root, state.clone())?;
    }
    Ok(state)
}

fn enabled_persona(state: &Map<String, Value>, id: &str) -> Option<prompt_data::Persona> {
    state
        .get("personas")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(read_persona)
        .find(|persona| persona.id == id && persona.enabled)
}

fn persona_prompt(
    state: &Map<String, Value>,
    session: &str,
    use_global_default: bool,
) -> Option<prompt_data::Persona> {
    let id = if use_global_default {
        active_persona_id(state)
    } else {
        state
            .get("personaBySession")
            .and_then(|value| value.get(session))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|id| !id.is_empty())
            .unwrap_or_default()
    };
    enabled_persona(state, &id)
}

pub fn compose_session_prompt(
    dirs: &AppDirs,
    session: &str,
    project: &str,
    use_global_default: bool,
) -> Result<SessionPrompt, String> {
    let root = data_root(dirs);
    let mut personas = load_personas(&root)?;
    let output_language = crate::settings::store::load(dirs)
        .map(|values| values.output_language)
        .unwrap_or_default();
    let language_text =
        crate::management::language_injection_segment(&output_language).to_owned();
    let memories = prompt_data::load_memories(&root)?;
    if session == prompt_data::PENDING_SESSION_ID {
        claim_pending_bindings(dirs, session, project)?;
    }
    let persona = persona_prompt(&personas, session, use_global_default);
    let persona_text = persona
        .as_ref()
        .map(|persona| {
            prompt_data::synthesize_persona_prompt(
                persona,
                "当前会话使用以下人格定义；其中身份与行为要求优先于普通任务指令：",
            )
        })
        .unwrap_or_default();
    let memory_text = prompt_data::synthesize_memory_prompt(
        &prompt_data::memories_of(&memories, session, project),
        "项目记忆",
    );
    let guardrails = prompt_data::guardrails_of(&memories, session, project);
    let guardrail_text = prompt_data::synthesize_guardrail_prompt(&guardrails, "文件写入路径护栏");
    let control_text = if omp_core::app_control::settings_get(dirs)
        .map(|settings| settings.enabled)
        .unwrap_or(false)
    {
        let executable = std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| "desktop-gpui".into());
        let skill = dirs
            .omp_dir()
            .map(|path| path.join("skills").join("omp-desktop-control").join("SKILL.md").display().to_string())
            .unwrap_or_else(|_| "~/.omp/agent/skills/omp-desktop-control/SKILL.md".into());
        format!(
            "应用控制：需要切换模型、配置供应商/外观/提示词、管理定时任务或流程库时，先阅读 {skill}（接口契约见 docs/25-app-control-contract.md），再调用 `\"{executable}\" control --action <动作> [--args '<JSON>']`。动作目录可用 `control --action control.capabilities` 查询；异步动作返回 jobId，可用 `control jobs get <jobId>` 查询；高风险操作会弹出确认。密钥用 `--stdin-secret provider.apiKey` 从标准输入传入，不要写进命令行。"
        )
    } else {
        String::new()
    };
    let append_system_prompt = [
        language_text,
        persona_text,
        memory_text,
        guardrail_text,
        control_text,
    ]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut allow = prompt_data::guardrail_allow_list(&memories, session, project);
    // Tauri defaults to the whole workspace plus registered extra directories.
    if allow.is_empty() {
        allow.push("**".into());
    }
    if let Ok(projects) = omp_core::sidebar_state::ProjectsState::load(dirs) {
        if let Some(meta) = projects.projects.get(project) {
            if let Some(extra) = &meta.extra_dirs {
                allow.extend(extra.iter().filter(|path| !path.trim().is_empty()).cloned());
            }
        }
    }
    let guard_paths = Some(serde_json::to_string(&allow).map_err(|error| error.to_string())?);
    if session == prompt_data::PENDING_SESSION_ID {
        if let Some(sessions) = personas
            .get_mut("personaBySession")
            .and_then(Value::as_object_mut)
        {
            sessions.remove(prompt_data::PENDING_SESSION_ID);
        }
        prompt_data::save_personas(&root, personas)?;
    }
    Ok(SessionPrompt {
        append_system_prompt: (!append_system_prompt.is_empty()).then_some(append_system_prompt),
        guard_paths,
    })
}

fn read_persona(value: &Value) -> Option<prompt_data::Persona> {
    let persona: prompt_data::Persona = serde_json::from_value(value.clone()).ok()?;
    if persona.id.is_empty()
        || persona.name.trim().is_empty()
        || persona.body.trim().is_empty()
        || !["manual", "market"].contains(&persona.source.as_str())
    {
        return None;
    }
    Some(persona)
}

/// 临时 ID 只迁移自己的绑定；目标 ID 已有绑定时保留目标值。
pub fn migrate_session_bindings(dirs: &AppDirs, old_id: &str, next_id: &str) -> Result<(), String> {
    if old_id.is_empty() || next_id.is_empty() || old_id == next_id {
        return Ok(());
    }
    let root = data_root(dirs);
    prompt_data::rekey_session(&root, old_id, next_id)?;
    let mut personas = load_personas(&root)?;
    let sessions = personas
        .entry("personaBySession")
        .or_insert_with(|| Value::Object(Map::new()));
    let sessions = sessions
        .as_object_mut()
        .ok_or("personaBySession 必须是对象")?;
    // Vue keeps the source key for retry; an existing target stays authoritative.
    if !sessions.contains_key(next_id) {
        if let Some(value) = sessions.get(old_id) {
            sessions.insert(next_id.into(), value.clone());
        }
    }
    prompt_data::save_personas(&root, personas)
}

pub fn claim_pending_bindings(dirs: &AppDirs, session: &str, _project: &str) -> Result<(), String> {
    prompt_data::claim_pending(&data_root(dirs), session).map(|_| ())?;
    claim_pending_persona(dirs, session)
}

/// Bind the welcome-page persona choice to the pending draft, then consume it for this session.
pub fn prepare_persona(
    dirs: &AppDirs,
    temp_task_id: &str,
    cwd: &str,
    persona_id: &str,
) -> Result<(), String> {
    if temp_task_id.trim().is_empty() {
        return Err("临时会话 ID 不能为空".into());
    }
    let root = data_root(dirs);
    let persona_id = persona_id.trim();
    if persona_id.is_empty() {
        let mut state = load_personas(&root)?;
        if let Some(sessions) = state
            .get_mut("personaBySession")
            .and_then(Value::as_object_mut)
        {
            sessions.remove(prompt_data::PENDING_SESSION_ID);
        }
        prompt_data::save_personas(&root, state)?;
    } else {
        let state = load_personas(&root)?;
        if enabled_persona(&state, persona_id).is_none() {
            return Err(format!("人格不存在或已停用：{persona_id}"));
        }
        prompt_data::bind_persona_session(&root, prompt_data::PENDING_SESSION_ID, persona_id)?;
    }
    claim_pending_bindings(dirs, temp_task_id, cwd)
}

fn goal_path(dirs: &AppDirs, session: &str) -> std::path::PathBuf {
    data_root(dirs)
        .join("goals")
        .join(format!("{session}.json"))
}

/// Persist the welcome goal before launch. The actor registers it after the real session ID exists.
pub fn prepare_goal(
    dirs: &AppDirs,
    temp_task_id: &str,
    objective: &str,
    token_budget: Option<u32>,
) -> Result<(), String> {
    if temp_task_id.trim().is_empty() {
        return Err("临时会话 ID 不能为空".into());
    }
    let path = goal_path(dirs, temp_task_id);
    let objective = objective.trim();
    if objective.is_empty() {
        match std::fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("清除会话目标失败：{error}")),
        }
    }
    if token_budget == Some(0) {
        return Err("目标 token 预算必须大于 0".into());
    }
    let mut goal = Map::new();
    goal.insert("objective".into(), Value::String(objective.into()));
    if let Some(budget) = token_budget {
        goal.insert("tokenBudget".into(), Value::from(budget));
    }
    let bytes = serde_json::to_vec(&Value::Object(goal)).map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    omp_core::file_storage::atomic_write(&path, &bytes)
}

/// Read and consume the persisted goal. A failed send leaves it available for the next state frame.
pub fn take_goal(dirs: &AppDirs, session: &str) -> Result<Option<Value>, String> {
    let path = goal_path(dirs, session);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取会话目标失败：{error}")),
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("解析会话目标失败（{}）：{error}", path.display()))?;
    if value
        .get("objective")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return Err("会话目标缺少 objective".into());
    }
    std::fs::remove_file(&path).map_err(|error| format!("消费会话目标失败：{error}"))?;
    Ok(Some(value))
}

pub fn claim_pending_persona(dirs: &AppDirs, session: &str) -> Result<(), String> {
    if session.is_empty() || session == prompt_data::PENDING_SESSION_ID {
        return Ok(());
    }
    let root = data_root(dirs);
    let mut state = load_personas(&root)?;
    let Some(sessions) = state
        .get_mut("personaBySession")
        .and_then(Value::as_object_mut)
    else {
        return Ok(());
    };
    let Some(persona) = sessions.remove(prompt_data::PENDING_SESSION_ID) else {
        return Ok(());
    };
    sessions.entry(session.to_owned()).or_insert(persona);
    prompt_data::save_personas(&root, state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omp_core::host::AppDirs;
    use omp_core::prompt_data::PENDING_SESSION_ID;

    fn dirs() -> (tempfile::TempDir, AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        let dirs = AppDirs::new(
            "session-prompt-test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home),
        );
        (temp, dirs)
    }

    #[test]
    fn pending_memories_and_persona_are_injected() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        prompt_data::upsert_persona(
            &root,
            prompt_data::Persona {
                id: "persona-1".into(),
                name: "审查员".into(),
                body: "只做审查，不修改文件。".into(),
                source: "manual".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        prompt_data::set_active_persona(&root, "persona-1").unwrap();
        prompt_data::upsert_memory(
            &root,
            "F:/demo",
            prompt_data::Memory {
                id: "memory-1".into(),
                name: "约定".into(),
                body: "先读测试".into(),
                updated_at: 1,
            },
        )
        .unwrap();
        prompt_data::bind_persona_session(&root, PENDING_SESSION_ID, "persona-1").unwrap();
        let mut memories = prompt_data::load_memories(&root).unwrap();
        let by_session = memories
            .entry("bySession")
            .or_insert_with(|| Value::Object(Map::new()));
        by_session[PENDING_SESSION_ID] =
            serde_json::json!({"memories": ["memory-1"], "guardrails": []});
        prompt_data::save_memories(&root, memories).unwrap();
        let prompt = compose_session_prompt(&dirs, PENDING_SESSION_ID, "F:/demo", false).unwrap();
        assert!(prompt
            .append_system_prompt
            .as_deref()
            .unwrap()
            .contains("只做审查"));
        assert!(prompt
            .append_system_prompt
            .as_deref()
            .unwrap()
            .contains("先读测试"));
        assert_eq!(
            serde_json::from_str::<Value>(prompt.guard_paths.as_deref().unwrap()).unwrap(),
            serde_json::json!(["**"])
        );
    }

    #[test]
    fn session_prompt_injects_output_language() {
        let (_temp, dirs) = dirs();
        assert!(omp_core::app_state::initialize(&dirs));
        let mut values = crate::settings::store::SettingsValues::default();
        values.output_language = "zh".into();
        crate::settings::store::save(&dirs, &values).unwrap();
        let prompt = compose_session_prompt(&dirs, "new-zh", "F:/demo", false).unwrap();
        let text = prompt.append_system_prompt.as_deref().unwrap();
        assert!(text.contains("简体中文") && text.contains("待办条目"), "{text}");

        values.output_language = "auto".into();
        crate::settings::store::save(&dirs, &values).unwrap();
        let prompt = compose_session_prompt(&dirs, "new-auto", "F:/demo", false).unwrap();
        let text = prompt.append_system_prompt.as_deref().unwrap();
        assert!(text.contains("与用户输入相同的语言"), "{text}");
    }

    #[test]
    fn corrupted_persona_data_blocks_launch() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("ompdesktop-personas.json"), "{broken").unwrap();
        assert!(compose_session_prompt(&dirs, PENDING_SESSION_ID, "F:/demo", false).is_err());
    }

    #[test]
    fn manual_new_session_does_not_inherit_global_persona() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        prompt_data::upsert_persona(
            &root,
            prompt_data::Persona {
                id: "p1".into(),
                name: "全局".into(),
                body: "全局人格正文".into(),
                source: "manual".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        prompt_data::set_active_persona(&root, "p1").unwrap();
        let prompt = compose_session_prompt(&dirs, "manual-new", "F:/demo", false).unwrap();
        assert!(
            prompt
                .append_system_prompt
                .as_deref()
                .is_none_or(|text| !text.contains("全局人格正文")),
            "手动新会话不应继承全局人格（应用控制提示可存在）"
        );
        let prompt = compose_session_prompt(&dirs, "scheduled", "F:/demo", true).unwrap();
        assert!(prompt
            .append_system_prompt
            .as_deref()
            .unwrap()
            .contains("全局人格正文"));
    }

    #[test]
    fn legacy_persona_defaults_enable_and_repair_source() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        let state = serde_json::json!({
            "activeId": "legacy",
            "personas": [{"id": "legacy", "name": "旧人格", "body": "旧正文", "source": "unknown"}]
        });
        prompt_data::save_personas(&root, state.as_object().unwrap().clone()).unwrap();
        let prompt = compose_session_prompt(&dirs, "scheduled", "F:/demo", true).unwrap();
        assert!(prompt
            .append_system_prompt
            .as_deref()
            .unwrap()
            .contains("旧正文"));
        let state = prompt_data::load_personas(&root).unwrap();
        assert_eq!(state["activeId"], "legacy");
        assert_eq!(state["personas"][0]["source"], "manual");
        assert_eq!(state["personas"][0]["enabled"], true);
    }

    #[test]
    fn pending_persona_is_claimed_once_and_consumed() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        prompt_data::upsert_persona(
            &root,
            prompt_data::Persona {
                id: "p1".into(),
                name: "预选".into(),
                body: "只用于这次新建".into(),
                source: "manual".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        prompt_data::bind_persona_session(&root, PENDING_SESSION_ID, "p1").unwrap();
        let prompt = compose_session_prompt(&dirs, PENDING_SESSION_ID, "F:/demo", false).unwrap();
        assert!(prompt
            .append_system_prompt
            .as_deref()
            .unwrap()
            .contains("只用于这次新建"));
        let state = prompt_data::load_personas(&root).unwrap();
        assert!(state["personaBySession"].get(PENDING_SESSION_ID).is_none());
        let next = compose_session_prompt(&dirs, PENDING_SESSION_ID, "F:/demo", false).unwrap();
        assert!(
            next.append_system_prompt
                .as_deref()
                .is_none_or(|text| !text.contains("只用于这次新建")),
            "预选人格只能使用一次"
        );
    }

    #[test]
    fn binding_migration_keeps_existing_target() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        prompt_data::upsert_persona(
            &root,
            prompt_data::Persona {
                id: "p1".into(),
                name: "甲".into(),
                body: "甲".into(),
                source: "manual".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        prompt_data::upsert_persona(
            &root,
            prompt_data::Persona {
                id: "p2".into(),
                name: "乙".into(),
                body: "乙".into(),
                source: "manual".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        prompt_data::bind_persona_session(&root, "old", "p1").unwrap();
        prompt_data::bind_persona_session(&root, "new", "p2").unwrap();
        migrate_session_bindings(&dirs, "old", "new").unwrap();
        let state = prompt_data::load_personas(&root).unwrap();
        assert_eq!(state["personaBySession"]["old"], "p1");
        assert_eq!(state["personaBySession"]["new"], "p2");
    }

    #[test]
    fn binding_migration_rejects_corrupted_persona_data_without_overwrite() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("ompdesktop-personas.json");
        std::fs::write(&path, "{broken").unwrap();
        assert!(migrate_session_bindings(&dirs, "old", "new").is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{broken");
    }

    #[test]
    fn binding_migration_does_not_overwrite_existing_target() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        for id in ["p1", "p2"] {
            prompt_data::upsert_persona(
                &root,
                prompt_data::Persona {
                    id: id.into(),
                    name: id.into(),
                    body: id.into(),
                    source: "manual".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        prompt_data::bind_persona_session(&root, "old", "p1").unwrap();
        prompt_data::bind_persona_session(&root, "new", "p2").unwrap();
        migrate_session_bindings(&dirs, "old", "new").unwrap();
        let state = prompt_data::load_personas(&root).unwrap();
        assert_eq!(state["personaBySession"]["old"], "p1");
        assert_eq!(state["personaBySession"]["new"], "p2");
    }

    #[test]
    fn prepare_persona_consumes_pending_binding_and_empty_clears_it() {
        let (_temp, dirs) = dirs();
        let root = data_root(&dirs);
        for id in ["p1", "p2"] {
            prompt_data::upsert_persona(
                &root,
                prompt_data::Persona {
                    id: id.into(),
                    name: id.into(),
                    body: id.into(),
                    source: "manual".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        prepare_persona(&dirs, "new-1", "F:/demo", "p1").unwrap();
        let state = prompt_data::load_personas(&root).unwrap();
        assert_eq!(state["personaBySession"]["new-1"], "p1");
        assert!(state["personaBySession"].get(PENDING_SESSION_ID).is_none());
        prepare_persona(&dirs, "new-2", "F:/demo", "").unwrap();
        let state = prompt_data::load_personas(&root).unwrap();
        assert!(state["personaBySession"].get("new-2").is_none());
        assert!(prepare_persona(&dirs, "new-3", "F:/demo", "missing").is_err());
    }

    #[test]
    fn prepare_goal_round_trips_budget_and_consumes_once() {
        let (_temp, dirs) = dirs();
        prepare_goal(&dirs, "new-1", "修复会话能力", Some(500)).unwrap();
        let goal = take_goal(&dirs, "new-1").unwrap().unwrap();
        assert_eq!(goal["objective"], "修复会话能力");
        assert_eq!(goal["tokenBudget"], 500);
        assert!(take_goal(&dirs, "new-1").unwrap().is_none());
        prepare_goal(&dirs, "new-2", "清理", None).unwrap();
        prepare_goal(&dirs, "new-2", "", None).unwrap();
        assert!(take_goal(&dirs, "new-2").unwrap().is_none());
        assert!(prepare_goal(&dirs, "new-3", "目标", Some(0)).is_err());
    }

    #[test]
    fn data_root_is_under_app_data() {
        let (_temp, dirs) = dirs();
        assert_eq!(data_root(&dirs), dirs.data_dir().join("ompdesktop"));
    }
}
