//! 主窗动作白名单的 GPUI 分发桥：把 app-ui-actions 的 48 个动作落到工作台与设置实体。
//! 校验规则集中在 `omp_core::app_ui_actions`；本模块只做状态读取与调用，不改校验口径。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use my_gpui_kit::{App, Entity};
use omp_core::app_ui_actions as schema;
use omp_core::host::AppDirs;
use omp_core::prompt_data;
use omp_core::sidebar_state::ProjectsState;
use serde_json::{json, Value};

use crate::settings::reliability::AutoSwitchRule;
use crate::settings::{state::SettingsState, store as settings_store};
use crate::workbench::Workbench;

fn new_id(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{prefix}-{:x}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn data_root(dirs: &AppDirs) -> PathBuf {
    dirs.data_dir().join("ompdesktop")
}

fn require_bool(args: &Value, key: &str) -> Result<bool, String> {
    args.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("缺少必填参数 {key}"))
}

fn require_number(args: &Value, key: &str) -> Result<f64, String> {
    args.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("缺少必填参数 {key}"))
}

fn require_string_list(args: &Value, key: &str) -> Result<Vec<String>, String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .ok_or_else(|| format!("缺少必填参数 {key}"))
}

/// 执行一个主窗动作。未知动作返回 `未知的主窗动作：<action>`；白名单内但 GPUI 尚未接通的返回明确错误。
pub fn dispatch(
    action: &str,
    args: &Value,
    workbench: &Entity<Workbench>,
    settings: &Entity<SettingsState>,
    cx: &mut App,
) -> Result<Value, String> {
    if !schema::is_known_action(action) {
        return Err(schema::unknown_action_error(action));
    }
    match action {
        "settings.get" => {
            let values = settings.read(cx).values.clone();
            serde_json::to_value(values).map_err(|err| format!("序列化设置失败：{err}"))
        }
        "settings.patch" => {
            let patch = schema::validate_settings_patch(args.get("values").unwrap_or(&Value::Null))?;
            settings.update(cx, |state, cx| state.apply_settings_patch(&patch, cx))?;
            let values = settings.read(cx).values.clone();
            serde_json::to_value(values).map_err(|err| format!("序列化设置失败：{err}"))
        }
        "appearance.get" => {
            let values = settings.read(cx).values.clone();
            serde_json::to_value(values).map_err(|err| format!("序列化外观失败：{err}"))
        }
        "appearance.patch" => {
            let patch = schema::validate_appearance_patch(args.get("values").unwrap_or(&Value::Null))?;
            settings.update(cx, |state, cx| state.apply_appearance_patch(&patch, cx))?;
            let values = settings.read(cx).values.clone();
            serde_json::to_value(values).map_err(|err| format!("序列化外观失败：{err}"))
        }
        "shortcuts.get" => {
            let bindings = settings.read(cx).values.shortcuts.clone();
            Ok(json!({ "bindings": bindings }))
        }
        "shortcuts.set" => {
            let (id, keys) = schema::validate_shortcut_set(args)?;
            settings.update(cx, |state, cx| state.apply_shortcut_set(&id, keys, cx))?;
            let bindings = settings.read(cx).values.shortcuts.clone();
            Ok(json!({ "bindings": bindings }))
        }
        "prompts.list" => {
            let root = data_root(&workbench.read(cx).dirs);
            let state = prompt_data::load_prompts(&root)?;
            Ok(Value::Object(state))
        }
        "prompts.save" => {
            let root = data_root(&workbench.read(cx).dirs);
            let scope = schema::optional_trimmed_string(args, "scope").unwrap_or_else(|| "global".into());
            let label = schema::require_string(args, "label")?;
            let prompt = schema::require_string(args, "prompt")?;
            let id = schema::optional_trimmed_string(args, "id").unwrap_or_else(|| new_id("prompt"));
            let created = schema::optional_trimmed_string(args, "id").is_none();
            let icon = schema::optional_trimmed_string(args, "icon").unwrap_or_else(|| "ChatLineSquare".into());
            let enabled = args.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let entry = prompt_data::PromptEntry {
                id: id.clone(),
                icon,
                label,
                prompt,
                enabled,
            };
            prompt_data::upsert_prompt(&root, &scope, entry)?;
            let mut result = json!({ "id": id, "scope": scope });
            result["created"] = json!(created);
            result["updated"] = json!(!created);
            Ok(result)
        }
        "prompts.delete" => {
            let root = data_root(&workbench.read(cx).dirs);
            let scope = schema::require_string(args, "scope")?;
            let id = schema::require_string(args, "id")?;
            prompt_data::remove_prompt(&root, &scope, &id)?;
            Ok(json!({ "id": id, "scope": scope, "removed": true }))
        }
        "personas.list" => {
            let root = data_root(&workbench.read(cx).dirs);
            let state = prompt_data::load_personas(&root)?;
            Ok(Value::Object(state))
        }
        "personas.save" => {
            let root = data_root(&workbench.read(cx).dirs);
            let name = schema::require_string(args, "name")?;
            let body = schema::require_string(args, "body")?;
            let id = schema::optional_trimmed_string(args, "id").unwrap_or_else(|| new_id("persona"));
            let created = schema::optional_trimmed_string(args, "id").is_none();
            let persona = prompt_data::Persona {
                id: id.clone(),
                name,
                body,
                source: "manual".into(),
                enabled: true,
                summary: schema::optional_trimmed_string(args, "summary"),
                ..Default::default()
            };
            let saved = prompt_data::upsert_persona(&root, persona)?;
            let mut result = json!({ "id": saved.id });
            result["created"] = json!(created);
            result["updated"] = json!(!created);
            Ok(result)
        }
        "personas.delete" => {
            let root = data_root(&workbench.read(cx).dirs);
            let id = schema::require_string(args, "id")?;
            prompt_data::remove_persona(&root, &id)?;
            Ok(json!({ "id": id, "removed": true }))
        }
        "personas.set_enabled" => {
            let root = data_root(&workbench.read(cx).dirs);
            let id = schema::require_string(args, "id")?;
            let enabled = require_bool(args, "enabled")?;
            prompt_data::set_persona_enabled(&root, &id, enabled)?;
            Ok(json!({ "id": id, "enabled": enabled }))
        }
        "personas.set_active" => {
            let root = data_root(&workbench.read(cx).dirs);
            let id = schema::optional_trimmed_string(args, "id").unwrap_or_default();
            prompt_data::set_active_persona(&root, &id)?;
            Ok(json!({ "activeId": id }))
        }
        "memories.list" => {
            let root = data_root(&workbench.read(cx).dirs);
            let state = prompt_data::load_memories(&root)?;
            Ok(Value::Object(state))
        }
        "memories.save" => {
            let root = data_root(&workbench.read(cx).dirs);
            let project = schema::require_string(args, "project")?;
            let name = schema::require_string(args, "name")?;
            let body = schema::require_string(args, "body")?;
            let id = schema::optional_trimmed_string(args, "id").unwrap_or_default();
            let memory = prompt_data::Memory { id, name, body, updated_at: 0 };
            let saved = prompt_data::upsert_memory(&root, &project, memory)?;
            Ok(json!({ "id": saved.id, "project": project }))
        }
        "memories.delete" => {
            let root = data_root(&workbench.read(cx).dirs);
            let project = schema::require_string(args, "project")?;
            let id = schema::require_string(args, "id")?;
            prompt_data::remove_memory(&root, &project, &id)?;
            Ok(json!({ "id": id, "project": project, "removed": true }))
        }
        "memories.clear_project" => {
            let root = data_root(&workbench.read(cx).dirs);
            let project_path = schema::require_string(args, "projectPath")?;
            let state = prompt_data::load_memories(&root)?;
            let ids_of = |field: &str| -> Vec<String> {
                state
                    .get("byProject")
                    .and_then(|by_project| by_project.get(&project_path))
                    .and_then(|entry| entry.get(field))
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let memory_ids = ids_of("memories");
            let guardrail_ids = ids_of("guardrails");
            for id in &memory_ids {
                prompt_data::remove_memory(&root, &project_path, id)?;
            }
            for id in &guardrail_ids {
                prompt_data::remove_guardrail(&root, &project_path, id)?;
            }
            Ok(json!({
                "projectPath": project_path,
                "memories": memory_ids.len(),
                "guardrails": guardrail_ids.len(),
            }))
        }
        "guardrails.save" => {
            let root = data_root(&workbench.read(cx).dirs);
            let project = schema::require_string(args, "project")?;
            let name = schema::require_string(args, "name")?;
            let allow = require_string_list(args, "allow")?;
            let id = schema::optional_trimmed_string(args, "id").unwrap_or_default();
            let guardrail = prompt_data::Guardrail { id, name, allow, updated_at: 0 };
            let saved = prompt_data::upsert_guardrail(&root, &project, guardrail)?;
            Ok(json!({ "id": saved.id, "project": project }))
        }
        "guardrails.delete" => {
            let root = data_root(&workbench.read(cx).dirs);
            let project = schema::require_string(args, "project")?;
            let id = schema::require_string(args, "id")?;
            prompt_data::remove_guardrail(&root, &project, &id)?;
            Ok(json!({ "id": id, "project": project, "removed": true }))
        }
        "sessions.memories.bind" => {
            let root = data_root(&workbench.read(cx).dirs);
            let session_id = schema::optional_trimmed_string(args, "sessionId")
                .unwrap_or_else(|| prompt_data::PENDING_SESSION_ID.to_string());
            if let Some(memory_ids) = args.get("memoryIds").and_then(Value::as_array) {
                let ids: Vec<String> = memory_ids
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect();
                prompt_data::set_session_memories(&root, &session_id, &ids)?;
            }
            if let Some(guardrail_ids) = args.get("guardrailIds").and_then(Value::as_array) {
                let ids: Vec<String> = guardrail_ids
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect();
                prompt_data::set_session_guardrails(&root, &session_id, &ids)?;
            }
            Ok(json!({ "sessionId": session_id, "bound": true }))
        }
        "autoswitch.list" => {
            let dirs = workbench.read(cx).dirs.clone();
            let data = settings_store::load_autoswitch(&dirs)?;
            serde_json::to_value(data).map_err(|err| format!("序列化自动切换失败：{err}"))
        }
        "autoswitch.save" => {
            let dirs = workbench.read(cx).dirs.clone();
            let mut data = settings_store::load_autoswitch(&dirs)?;
            let id = schema::optional_trimmed_string(args, "id").unwrap_or_else(|| new_id("rule"));
            let existing = data.rules.iter().find(|item| item.id == id).cloned();
            let rule = parse_autoswitch_rule(args, id, existing.as_ref())?;
            if let Some(item) = data.rules.iter_mut().find(|item| item.id == rule.id) {
                *item = rule.clone();
            } else {
                data.rules.push(rule.clone());
            }
            data.validate()?;
            settings_store::save_autoswitch(&dirs, &data)?;
            Ok(json!({ "id": rule.id }))
        }
        "autoswitch.delete" => {
            let dirs = workbench.read(cx).dirs.clone();
            let id = schema::require_string(args, "id")?;
            let mut data = settings_store::load_autoswitch(&dirs)?;
            data.rules.retain(|item| item.id != id);
            settings_store::save_autoswitch(&dirs, &data)?;
            Ok(json!({ "id": id, "removed": true }))
        }
        "autoswitch.set_enabled" => {
            let dirs = workbench.read(cx).dirs.clone();
            let id = schema::require_string(args, "id")?;
            let enabled = require_bool(args, "enabled")?;
            let mut data = settings_store::load_autoswitch(&dirs)?;
            if let Some(rule) = data.rules.iter_mut().find(|item| item.id == id) {
                rule.enabled = enabled;
            }
            settings_store::save_autoswitch(&dirs, &data)?;
            Ok(json!({ "id": id, "enabled": enabled }))
        }
        "autoswitch.clear_logs" => {
            let dirs = workbench.read(cx).dirs.clone();
            let mut data = settings_store::load_autoswitch(&dirs)?;
            data.logs.clear();
            settings_store::save_autoswitch(&dirs, &data)?;
            Ok(json!({ "cleared": true }))
        }
        "sessions.active.list" => {
            let workbench = workbench.read(cx);
            let sessions: Vec<Value> = workbench
                .sessions
                .iter()
                .take(50)
                .map(|session| {
                    json!({
                        "id": session.id,
                        "title": session.title,
                        "cwd": session.cwd,
                        "model": session.model,
                        "modified": session.modified,
                    })
                })
                .collect();
            Ok(json!({ "sessions": sessions, "activeId": workbench.active_id }))
        }
        "sessions.active.send" => {
            let message = schema::require_string(args, "message")?;
            let tab_id = active_tab_id(workbench, cx)?;
            workbench.update(cx, |wb, cx| wb.submit_text(&message, cx));
            Ok(json!({ "sent": true, "tabId": tab_id }))
        }
        "sessions.active.stop" => {
            let tab_id = active_tab_id(workbench, cx)?;
            workbench.update(cx, |wb, cx| wb.stop(cx));
            Ok(json!({ "aborted": true, "tabId": tab_id }))
        }
        "sessions.active.set_model" => {
            let selector = schema::require_string(args, "selector")?;
            let tab_id = active_tab_id(workbench, cx)?;
            workbench.update(cx, |wb, cx| {
                wb.set_model(selector.clone());
                cx.notify();
            });
            Ok(json!({ "tabId": tab_id, "model": selector, "requested": selector }))
        }
        "sessions.active.set_thinking" => {
            let level = schema::require_string(args, "level")?;
            let tab_id = active_tab_id(workbench, cx)?;
            let selector = workbench.read(cx).selected_model.clone();
            workbench.update(cx, |wb, cx| {
                wb.thinking = level.clone();
                wb.actor.send(crate::session_actor::Command::SetModel {
                    task_id: tab_id.clone(),
                    selector: selector.clone(),
                    thinking: Some(level.clone()),
                });
                cx.notify();
            });
            Ok(json!({ "tabId": tab_id, "thinking": level }))
        }
        "sessions.active.set_mode" => {
            let mode = schema::require_string(args, "mode")?;
            let code = schema::validate_chat_mode(&mode)?;
            let tab_id = active_tab_id(workbench, cx)?;
            let label = crate::workbench::default_mode_label(code);
            workbench.update(cx, |wb, cx| wb.set_mode(label.to_string(), cx));
            Ok(json!({ "tabId": tab_id, "mode": code, "switched": true }))
        }
        "sessions.active.rename" => {
            let name = schema::require_string(args, "name")?;
            let tab_id = active_tab_id(workbench, cx)?;
            workbench.update(cx, |wb, _| wb.rename(tab_id.clone(), name.clone()));
            Ok(json!({ "tabId": tab_id, "name": name }))
        }
        "sessions.active.continue" => {
            let tab_id = active_tab_id(workbench, cx)?;
            workbench.update(cx, |wb, cx| wb.submit_text("继续", cx));
            Ok(json!({ "sent": true, "tabId": tab_id }))
        }
        "sessions.active.export_html" => {
            let tab_id = active_tab_id(workbench, cx)?;
            let output = schema::require_string(args, "outputPath")?;
            workbench.read(cx).actor.send(crate::session_actor::Command::Rpc {
                task_id: tab_id.clone(),
                command: "export_html".into(),
                params: json!({ "outputPath": output }),
                tag: "app-ui-export-html".into(),
            });
            Ok(json!({ "tabId": tab_id, "outputPath": output, "requested": true }))
        }
        "sessions.queue.list" => {
            let workbench = workbench.read(cx);
            let items: Vec<Value> = workbench
                .active_queue()
                .iter()
                .map(|item| {
                    json!({
                        "id": item.id,
                        "text": item.raw,
                        "preview": item.raw,
                        "summary": crate::workbench::queue_item_summary(item),
                        "attachments": item.attachments,
                        "imageCount": item.images.len(),
                        "behavior": "followUp",
                        "raw": item.raw,
                        "message": item.message,
                    })
                })
                .collect();
            Ok(json!({ "items": items, "activeId": workbench.active_id }))
        }
        "sessions.queue.enqueue" => {
            let text = schema::require_string(args, "text")?;
            let tab_id = active_tab_id(workbench, cx)?;
            workbench.update(cx, |wb, cx| wb.submit_text(&text, cx));
            Ok(json!({ "enqueued": true, "tabId": tab_id }))
        }
        "sessions.queue.remove" => {
            let id = queue_id(args)?;
            let exists = workbench
                .read(cx)
                .active_queue()
                .iter()
                .any(|item| item.id == id);
            if !exists {
                return Err(format!("队列项不存在：{id}"));
            }
            workbench.update(cx, |wb, cx| wb.remove_queued(id, cx));
            Ok(json!({ "id": id, "removed": true }))
        }
        "sessions.queue.clear" => {
            let active = workbench.read(cx).active_id.clone();
            if let Some(id) = active {
                let ids: Vec<u64> = workbench
                    .read(cx)
                    .queues
                    .get(&id)
                    .map(|items| items.iter().map(|item| item.id).collect())
                    .unwrap_or_default();
                workbench.update(cx, |wb, cx| {
                    for item in ids {
                        wb.remove_queued(item, cx);
                    }
                });
            }
            Ok(json!({ "cleared": true }))
        }
        "sessions.queue.update" => {
            let id = queue_id(args)?;
            let text = schema::require_string(args, "text")?;
            let updated = workbench.update(cx, |wb, cx| wb.update_queued_text(id, &text, cx));
            if !updated {
                return Err(format!("队列项不存在：{id}"));
            }
            Ok(json!({ "id": id, "updated": true }))
        }
        "sessions.sync.state" => {
            let dirs = workbench.read(cx).dirs.clone();
            let status = omp_core::session_sync::status(&dirs)?;
            serde_json::to_value(status).map_err(|err| format!("序列化同步状态失败：{err}"))
        }
        "sessions.sync.configure" | "sessions.sync.remote_list" | "sessions.sync.push_project"
        | "sessions.sync.pull" | "sessions.active.branch" | "sessions.active.fork" => {
            Err(format!("主窗动作 {action} 尚未在 GPUI 接通"))
        }
        "flows.run_entry" => flows_run_entry(args, workbench, cx),
        _ => Err(format!("主窗动作 {action} 尚未在 GPUI 接通")),
    }
}

fn active_tab_id(workbench: &Entity<Workbench>, cx: &App) -> Result<String, String> {
    workbench
        .read(cx)
        .active_id
        .clone()
        .ok_or_else(|| "当前没有活动会话".to_string())
}

fn queue_id(args: &Value) -> Result<u64, String> {
    match args.get("id") {
        Some(Value::Number(number)) => number
            .as_u64()
            .ok_or_else(|| "队列项 id 必须是非负整数".to_string()),
        Some(Value::String(text)) => text
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("队列项 id 无效：{text}")),
        _ => Err("缺少必填参数 id".to_string()),
    }
}

fn parse_autoswitch_rule(
    args: &Value,
    id: String,
    existing: Option<&AutoSwitchRule>,
) -> Result<AutoSwitchRule, String> {
    let kind = schema::require_string(args, "kind")?;
    schema::validate_autoswitch_kind(&kind)?;
    let kind = match kind.as_str() {
        "quotaDrain" => crate::settings::reliability::AutoSwitchKind::QuotaDrain,
        "schedule" => crate::settings::reliability::AutoSwitchKind::Schedule,
        _ => crate::settings::reliability::AutoSwitchKind::AppStart,
    };
    let name = schema::require_string(args, "name")?;
    let weekdays = args
        .get("weekdays")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_u64().filter(|d| (1..=7).contains(d)).map(|d| d as u8))
                .collect()
        })
        .unwrap_or_else(|| existing.map(|rule| rule.weekdays.clone()).unwrap_or_default());
    Ok(AutoSwitchRule {
        id,
        name,
        kind,
        enabled: args
            .get("enabled")
            .and_then(Value::as_bool)
            .or_else(|| existing.map(|rule| rule.enabled))
            .unwrap_or(true),
        time: schema::optional_trimmed_string(args, "time")
            .or_else(|| existing.map(|rule| rule.time.clone()))
            .unwrap_or_default(),
        weekdays,
        from_selector: schema::optional_trimmed_string(args, "fromSelector")
            .or_else(|| existing.map(|rule| rule.from_selector.clone()))
            .unwrap_or_default(),
        to_selector: schema::optional_trimmed_string(args, "toSelector")
            .or_else(|| existing.map(|rule| rule.to_selector.clone()))
            .unwrap_or_default(),
        switch_primary: args
            .get("switchPrimary")
            .and_then(Value::as_bool)
            .or_else(|| existing.map(|rule| rule.switch_primary))
            .unwrap_or(false),
    })
}

fn flows_run_entry(
    args: &Value,
    workbench: &Entity<Workbench>,
    cx: &mut App,
) -> Result<Value, String> {
    use omp_core::flow_library::FlowKind;

    let entry_id = schema::require_string(args, "entryId")?;
    let dirs = workbench.read(cx).dirs.clone();
    let entries = crate::management::list_flows(&dirs)?;
    let entry = entries
        .into_iter()
        .find(|entry| entry.id == entry_id)
        .ok_or_else(|| format!("流程库条目不存在：{entry_id}"))?;
    if entry.missing {
        return Err("流程条目对应的技能或命令已不存在".into());
    }
    let prefix = match entry.kind {
        FlowKind::Skill => format!("/skill:{}", entry.name),
        FlowKind::Command => format!("/{}", entry.name),
        FlowKind::Workflow => {
            return Err(format!(
                "该流程类型请使用对应动作：workflow（{}）",
                entry.id
            ))
        }
        FlowKind::Schedule => {
            return Err(format!(
                "该流程类型请使用对应动作：schedule（{}）",
                entry.id
            ))
        }
    };
    let mode = match args.get("mode").and_then(Value::as_str) {
        Some("prefill") => "prefill",
        _ => "send",
    };
    let extra = args
        .get("args")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let text = if extra.is_empty() {
        prefix
    } else {
        format!("{prefix} {extra}")
    };
    let cwd = schema::optional_trimmed_string(args, "cwd")
        .or_else(|| {
            let cwd = entry.cwd.trim();
            (!cwd.is_empty()).then(|| cwd.to_string())
        })
        .or_else(|| workbench.read(cx).active_cwd.clone())
        .ok_or_else(|| "缺少工作区 cwd".to_string())?;
    workbench.update(cx, |wb, cx| {
        wb.new_session(cwd.clone(), cx);
        if mode == "send" {
            wb.submit_text(&text, cx);
        } else {
            wb.set_draft(text.clone(), cx);
        }
    });
    Ok(json!({ "entryId": entry.id, "text": text, "cwd": cwd, "mode": mode }))
}

/// 把项目集合整理成跨会话同步载荷（供 `cross_session` 使用）。
pub fn local_project_candidates(dirs: &AppDirs, active_workspace: Option<&str>, recent: &[String]) -> Vec<omp_core::cross_session::LocalProjectCandidate> {
    let state = ProjectsState::load(dirs).unwrap_or_default();
    let mut candidates: Vec<omp_core::cross_session::LocalProjectCandidate> = state
        .projects
        .values()
        .map(|meta| omp_core::cross_session::LocalProjectCandidate {
            path: meta.path.clone(),
            name: meta.name.clone().unwrap_or_default(),
            archived: meta.archived_at.is_some(),
            remote: meta.remote.is_some(),
        })
        .collect();
    if let Some(workspace) = active_workspace {
        let known = candidates.iter().any(|item| item.path == workspace);
        if !known {
            candidates.push(omp_core::cross_session::LocalProjectCandidate {
                path: workspace.to_string(),
                name: String::new(),
                archived: false,
                remote: false,
            });
        }
    }
    for path in recent {
        let known = candidates.iter().any(|item| &item.path == path);
        if !known {
            candidates.push(omp_core::cross_session::LocalProjectCandidate {
                path: path.clone(),
                name: String::new(),
                archived: false,
                remote: false,
            });
        }
    }
    candidates
}

