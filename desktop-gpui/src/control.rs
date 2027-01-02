//! 控制服务宿主：把 HTTP 请求路由到统一执行入口，并由 GPUI 主线程安全落盘与改状态。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use my_gpui_kit::{App, Entity};
use omp_core::app_control;
use omp_core::app_ui_actions as schema;
use omp_core::control::{self, Access};
use omp_core::control_http::{CallRequest, ControlServer};
use omp_core::control_store;
use omp_core::host::AppDirs;
use serde_json::{json, Value};

use crate::settings::state::SettingsState;
use crate::workbench::Workbench;

pub struct ControlEnvelope {
    pub request: CallRequest,
    pub response: SyncSender<Result<Value, String>>,
}

pub struct ControlRuntime {
    pub server: ControlServer,
    rx: Receiver<ControlEnvelope>,
}

impl ControlRuntime {
    pub fn start(dirs: AppDirs) -> Result<Self, String> {
        let (tx, rx) = sync_channel::<ControlEnvelope>(32);
        let server = ControlServer::start(
            dirs.clone(),
            std::sync::Arc::new(move |request| {
                let (response, wait) = sync_channel(1);
                tx.send(ControlEnvelope { request, response })
                    .map_err(|_| "应用主窗口未就绪".to_string())?;
                wait.recv_timeout(Duration::from_secs(125))
                    .map_err(|_| "等待桌面处理超时".to_string())?
            }),
        )?;
        let _ = control_store::jobs_recover_interrupted(&dirs);
        Ok(Self { server, rx })
    }

    pub fn try_recv(&self) -> Option<ControlEnvelope> {
        self.rx.try_recv().ok()
    }
}

struct PendingJob {
    job_id: String,
    request: CallRequest,
    access: Access,
}

struct JobWait {
    job_id: String,
    tab_id: String,
    access: Access,
    observed_busy: bool,
    started: Instant,
}

static PENDING_JOBS: LazyLock<Mutex<Vec<PendingJob>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static EDITOR_BUSY: LazyLock<Mutex<std::collections::HashSet<String>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

pub fn set_editor_busy(domain: &str, busy: bool) {
    let mut busy_domains = EDITOR_BUSY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if busy {
        busy_domains.insert(domain.to_string());
    } else {
        busy_domains.remove(domain);
    }
}

pub(crate) fn editor_busy(domain: &str) -> bool {
    EDITOR_BUSY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(domain)
}

fn draft_conflict(action: &str) -> Option<String> {
    let (domain, label) = match action {
        "models.providers.save"
        | "models.providers.delete"
        | "models.providers.set_enabled"
        | "models.providers.reorder" => ("provider", "供应商表单"),
        "schedules.save" | "schedules.delete" | "schedules.set_enabled" => ("schedule", "定时任务编辑器"),
        "flows.save" | "flows.delete" => ("flow", "流程编辑器"),
        _ => return None,
    };
    editor_busy(domain).then(|| format!("{label}存在未保存草稿，请先保存或关闭后再通过控制接口修改"))
}
static JOB_WAITS: LazyLock<Mutex<Vec<JobWait>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn is_job_action(action: &str) -> bool {
    matches!(
        action,
        "sessions.active.send"
            | "sessions.active.continue"
            | "sessions.queue.enqueue"
            | "sessions.active.set_model"
            | "flows.run_entry"
            | "schedules.run"
            | "idle_tasks.run"
    )
}

struct RpcWait {
    job_id: String,
    tag: String,
    tab_id: String,
    access: Access,
    started: Instant,
}

static RPC_WAITS: LazyLock<Mutex<Vec<RpcWait>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn require_string(args: &Value, key: &str) -> Result<String, String> {
    schema::require_string(args, key)
}

fn file_revision(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    Some(format!("{hash:016x}"))
}

fn models_revision(dirs: &AppDirs) -> Option<String> {
    omp_core::model_catalog::models_path(dirs)
        .ok()
        .and_then(|path| file_revision(&path))
}

fn schedules_revision(dirs: &AppDirs) -> Option<String> {
    omp_core::app_state::domain_path(dirs, "schedules")
        .ok()
        .and_then(|path| file_revision(&path))
}

fn check_expected_revision(
    current: Option<String>,
    args: &Value,
    label: &str,
) -> Result<(), String> {
    let Some(expected) = args
        .get("expectedRevision")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(());
    };
    match current {
        Some(actual) if actual == expected => Ok(()),
        Some(actual) => Err(format!("{label}版本已冲突：期望 {expected}，当前 {actual}")),
        None => Err(format!("{label}版本已冲突：目标不存在或已被删除")),
    }
}

fn public_provider(provider: &omp_core::model_catalog::ProviderEntry) -> Value {
    let mut value = serde_json::to_value(provider).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.remove("apiKey");
        if let Some(headers) = object.get_mut("headers").and_then(Value::as_object_mut) {
            for header in headers.values_mut() {
                *header = json!("[REDACTED]");
            }
        }
    }
    let mut value = control::redact_value(&value);
    if let Some(object) = value.as_object_mut() {
        object.insert("hasApiKey".into(), json!(!provider.api_key.trim().is_empty()));
    }
    value
}

fn flow_scope(args: &Value) -> omp_core::flow_library::FlowScope {
    match args.get("scope").and_then(Value::as_str) {
        Some("project") => omp_core::flow_library::FlowScope::Project,
        _ => omp_core::flow_library::FlowScope::User,
    }
}

/// 路径比较键：Windows 大小写不敏感，统一小写与正斜杠，去掉尾部分隔符。
fn path_key(raw: &str) -> String {
    raw.trim()
        .trim_end_matches(['/', '\\'])
        .replace('\\', "/")
        .to_lowercase()
}

/// 流程 cwd 白名单：活动工作区或已注册项目；防止控制接口对任意目录读写 `.pi/workflows`。
fn is_allowed_flow_cwd(dirs: &AppDirs, cwd: &str, active_cwd: &str) -> bool {
    let key = path_key(cwd);
    if key.is_empty() {
        return false;
    }
    if !active_cwd.trim().is_empty() && path_key(active_cwd) == key {
        return true;
    }
    omp_core::sidebar_state::ProjectsState::load(dirs)
        .map(|state| state.projects.keys().any(|path| path_key(path) == key))
        .unwrap_or(false)
}

fn is_settings_write_action(action: &str) -> bool {
    matches!(
        action,
        "settings.patch"
            | "appearance.patch"
            | "shortcuts.set"
            | "autoswitch.save"
            | "autoswitch.delete"
            | "autoswitch.set_enabled"
    )
}

/// 数据域动作执行入口：模型、定时任务、流程库与回收站。界面与模型共用这里。
pub fn execute_data(dirs: &AppDirs, action: &str, args: &Value, default_cwd: &str) -> Result<Value, String> {
    match action {
        "models.providers.list" => {
            let list: Vec<Value> = omp_core::model_catalog::load_providers(dirs)?
                .iter()
                .map(public_provider)
                .collect();
            Ok(json!({ "providers": list, "revision": models_revision(dirs) }))
        }
        "models.providers.get" => {
            let id = require_string(args, "id")?;
            let provider = omp_core::model_catalog::load_providers(dirs)?
                .into_iter()
                .find(|item| item.id == id)
                .ok_or_else(|| format!("供应商不存在：{id}"))?;
            let mut value = public_provider(&provider);
            if let Some(object) = value.as_object_mut() {
                object.insert("revision".into(), json!(models_revision(dirs)));
            }
            Ok(value)
        }
        "models.providers.save" => {
            check_expected_revision(models_revision(dirs), args, "模型配置")?;
            // 扁平形式（无 provider 包装）时去掉控制层元字段，避免 expectedRevision/tabId 落进 extra 持久化。
            let provider_value = match args.get("provider").cloned() {
                Some(value) => value,
                None => {
                    let mut value = args.clone();
                    if let Some(object) = value.as_object_mut() {
                        for key in ["expectedRevision", "tabId", "tab_id"] {
                            object.remove(key);
                        }
                    }
                    value
                }
            };
            let mut provider: omp_core::model_catalog::ProviderEntry =
                serde_json::from_value(provider_value)
                    .map_err(|error| format!("供应商参数无效：{error}"))?;
            if provider.api_key.trim().is_empty() {
                if let Some(existing) = omp_core::model_catalog::load_providers(dirs)?
                    .into_iter()
                    .find(|item| item.id == provider.id)
                {
                    provider.api_key = existing.api_key;
                }
            }
            let id = provider.id.clone();
            omp_core::model_catalog::save_provider(dirs, provider)?;
            Ok(json!({ "id": id, "saved": true, "revision": models_revision(dirs) }))
        }
        "models.providers.delete" => {
            check_expected_revision(models_revision(dirs), args, "模型配置")?;
            let id = require_string(args, "id")?;
            let provider = omp_core::model_catalog::load_providers(dirs)?
                .into_iter()
                .find(|item| item.id == id)
                .ok_or_else(|| format!("供应商不存在：{id}"))?;
            let payload = serde_json::to_value(&provider)
                .map_err(|error| format!("序列化供应商失败：{error}"))?;
            omp_core::model_catalog::delete_provider(dirs, &id)?;
            let trash = control_store::trash_push(dirs, "provider", &id, payload)?;
            Ok(json!({ "id": id, "removed": true, "trashId": trash.id, "revision": models_revision(dirs) }))
        }
        "models.providers.set_enabled" => {
            check_expected_revision(models_revision(dirs), args, "模型配置")?;
            let id = require_string(args, "id")?;
            let enabled = args.get("enabled").and_then(Value::as_bool).ok_or("缺少必填参数 enabled")?;
            omp_core::model_catalog::set_provider_enabled(dirs, &id, enabled)?;
            Ok(json!({ "id": id, "enabled": enabled, "revision": models_revision(dirs) }))
        }
        "models.providers.reorder" => {
            check_expected_revision(models_revision(dirs), args, "模型配置")?;
            let ids: Vec<String> = args
                .get("ids")
                .and_then(Value::as_array)
                .ok_or("缺少必填参数 ids")?
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect();
            omp_core::model_catalog::reorder_providers(dirs, &ids)?;
            Ok(json!({ "ids": ids, "revision": models_revision(dirs) }))
        }
        "schedules.list" => {
            let state = crate::management::load_schedules(dirs)?;
            let mut value = serde_json::to_value(state)
                .map_err(|error| format!("序列化定时任务失败：{error}"))?;
            if let Some(object) = value.as_object_mut() {
                object.insert("revision".into(), json!(schedules_revision(dirs)));
            }
            Ok(value)
        }
        "schedules.save" => {
            check_expected_revision(schedules_revision(dirs), args, "定时任务")?;
            let value = args.get("task").cloned().unwrap_or_else(|| args.clone());
            let has_enabled = value.get("enabled").is_some();
            let mut task: crate::management::ScheduleTask = serde_json::from_value(value)
                .map_err(|error| format!("定时任务参数无效：{error}"))?;
            if task.id.trim().is_empty() {
                task.id = crate::management::new_schedule_id();
            }
            let id = task.id.clone();
            // created_at / last_fired_at 是服务端字段：控制接口更新时保留旧值，
            // 否则 last_fired_at 归零会让 90 秒迟到窗口内重复触发；未显式传 enabled
            // 时也保留原开关状态，避免更新描述顺手把任务停掉。
            if let Ok(state) = crate::management::load_schedules(dirs) {
                if let Some(existing) = state.tasks.iter().find(|item| item.id == id) {
                    task.created_at = existing.created_at;
                    task.last_fired_at = existing.last_fired_at;
                    if !has_enabled {
                        task.enabled = existing.enabled;
                    }
                }
            }
            crate::management::upsert_schedule(dirs, task)?;
            Ok(json!({ "id": id, "saved": true, "revision": schedules_revision(dirs) }))
        }
        "schedules.delete" => {
            check_expected_revision(schedules_revision(dirs), args, "定时任务")?;
            let id = require_string(args, "id")?;
            let state = crate::management::load_schedules(dirs)?;
            let task = state
                .tasks
                .iter()
                .find(|task| task.id == id)
                .cloned()
                .ok_or_else(|| format!("定时任务不存在：{id}"))?;
            let runs: Vec<_> = state
                .runs
                .iter()
                .filter(|run| run.schedule_id == id)
                .cloned()
                .collect();
            let payload = json!({ "task": task, "runs": runs });
            crate::management::remove_schedule(dirs, &id)?;
            let trash = control_store::trash_push(dirs, "schedule", &task.name, payload)?;
            Ok(json!({ "id": id, "removed": true, "trashId": trash.id, "revision": schedules_revision(dirs) }))
        }
        "schedules.set_enabled" => {
            check_expected_revision(schedules_revision(dirs), args, "定时任务")?;
            let id = require_string(args, "id")?;
            let enabled = args.get("enabled").and_then(Value::as_bool).ok_or("缺少必填参数 enabled")?;
            crate::management::set_schedule_enabled(dirs, &id, enabled)?;
            Ok(json!({ "id": id, "enabled": enabled, "revision": schedules_revision(dirs) }))
        }
        "idle_tasks.save" => {
            check_expected_revision(schedules_revision(dirs), args, "任务")?;
            let value = args.get("task").cloned().unwrap_or_else(|| args.clone());
            let mut task: crate::management::IdleTask = serde_json::from_value(value)
                .map_err(|error| format!("闲时任务参数无效：{error}"))?;
            if task.id.trim().is_empty() {
                task.id = crate::management::new_idle_task_id();
            }
            if task.cwd.trim().is_empty() || task.prompt.trim().is_empty() {
                return Err("闲时任务缺少项目或执行内容".into());
            }
            let id = task.id.clone();
            crate::management::upsert_idle_task(dirs, task)?;
            Ok(json!({ "id": id, "saved": true, "revision": schedules_revision(dirs) }))
        }
        "idle_tasks.delete" => {
            check_expected_revision(schedules_revision(dirs), args, "任务")?;
            let id = require_string(args, "id")?;
            let state = crate::management::load_schedules(dirs)?;
            let task = state
                .idle_tasks
                .iter()
                .find(|task| task.id == id)
                .cloned()
                .ok_or_else(|| format!("闲时任务不存在：{id}"))?;
            crate::management::remove_idle_task(dirs, &id)?;
            let trash = control_store::trash_push(dirs, "idle-task", &task.name, json!({ "task": task }))?;
            Ok(json!({ "id": id, "removed": true, "trashId": trash.id, "revision": schedules_revision(dirs) }))
        }
        "flows.list" => {
            let cwd = schema::optional_trimmed_string(args, "cwd")
                .unwrap_or_else(|| default_cwd.to_string());
            if !cwd.trim().is_empty() && !is_allowed_flow_cwd(dirs, &cwd, default_cwd) {
                return Err(format!("流程目录不在已注册项目范围内：{cwd}"));
            }
            let entries = crate::management::list_flows(dirs)?;
            let workflows = omp_core::flow_library::list_workflows(dirs, &cwd)?
                .into_iter()
                .map(|file| {
                    let path = Path::new(&file.path);
                    let mut value = serde_json::to_value(&file)
                        .map_err(|error| format!("序列化流程文件失败：{error}"))?;
                    value["revision"] = json!(file_revision(path));
                    Ok::<Value, String>(value)
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({ "entries": entries, "workflows": workflows }))
        }
        "flows.save" => {
            let name = require_string(args, "name")?;
            let scope = flow_scope(args);
            let cwd = schema::optional_trimmed_string(args, "cwd")
                .unwrap_or_else(|| default_cwd.to_string());
            if matches!(scope, omp_core::flow_library::FlowScope::Project)
                && !is_allowed_flow_cwd(dirs, &cwd, default_cwd)
            {
                return Err(format!("流程目录不在已注册项目范围内：{cwd}"));
            }
            let safe_name = omp_core::flow_library::sanitize_workflow_name(&name)?;
            let target = omp_core::flow_library::workflow_dir(dirs, scope, &cwd)?
                .join(format!("{safe_name}.json"));
            check_expected_revision(file_revision(&target), args, "流程")?;
            // 扁平形式时剔除控制层字段，避免它们经 WorkflowDefinition 的 flatten extra 写进流程文件。
            let definition = match args.get("definition") {
                Some(value) => value.clone(),
                None => {
                    let mut value = args.clone();
                    if let Some(object) = value.as_object_mut() {
                        for key in ["cwd", "scope", "expectedRevision", "tabId", "tab_id"] {
                            object.remove(key);
                        }
                    }
                    value
                }
            };
            let path = omp_core::flow_library::save_workflow(dirs, scope, &cwd, &name, &definition)?;
            Ok(json!({ "name": name, "path": path.display().to_string(), "revision": file_revision(&path) }))
        }
        "flows.delete" => {
            let name = require_string(args, "name")?;
            let scope = flow_scope(args);
            let cwd = schema::optional_trimmed_string(args, "cwd")
                .unwrap_or_else(|| default_cwd.to_string());
            if matches!(scope, omp_core::flow_library::FlowScope::Project)
                && !is_allowed_flow_cwd(dirs, &cwd, default_cwd)
            {
                return Err(format!("流程目录不在已注册项目范围内：{cwd}"));
            }
            let scope_name = match scope {
                omp_core::flow_library::FlowScope::User => "user",
                omp_core::flow_library::FlowScope::Project => "project",
            };
            let files = omp_core::flow_library::list_workflows(dirs, &cwd)?;
            let file = files
                .iter()
                .find(|file| file.name == name && file.scope == scope_name)
                .ok_or_else(|| format!("流程不存在：{name}"))?;
            check_expected_revision(file_revision(Path::new(&file.path)), args, "流程")?;
            let text = std::fs::read_to_string(&file.path)
                .map_err(|error| format!("读取流程文件失败：{error}"))?;
            let definition: Value = serde_json::from_str(&text)
                .map_err(|error| format!("解析流程定义失败：{error}"))?;
            omp_core::flow_library::delete_workflow_in(dirs, scope, &cwd, &name)?;
            let payload = json!({
                "name": name,
                "scope": scope_name,
                "cwd": cwd,
                "definition": definition,
            });
            let trash = control_store::trash_push(dirs, "flow", &name, payload)?;
            Ok(json!({ "name": name, "removed": true, "trashId": trash.id }))
        }
        "control.trash.list" => Ok(json!({ "entries": control_store::trash_list(dirs)? })),
        "control.trash.purge" => {
            let id = require_string(args, "id")?;
            control_store::trash_purge(dirs, &id)?;
            Ok(json!({ "id": id, "purged": true }))
        }
        "control.trash.restore" => restore_trash(dirs, &require_string(args, "id")?),
        _ => Err(format!("数据域不支持动作：{action}")),
    }
}

fn restore_trash(dirs: &AppDirs, id: &str) -> Result<Value, String> {
    let entry = control_store::trash_take(dirs, id)?;
    let result = match entry.kind.as_str() {
        "provider" => {
            let provider: omp_core::model_catalog::ProviderEntry =
                serde_json::from_value(entry.payload.clone())
                    .map_err(|error| format!("回收站供应商数据无效：{error}"))?;
            if omp_core::model_catalog::load_providers(dirs)?
                .iter()
                .any(|item| item.id == provider.id)
            {
                Err(format!("供应商已存在，无法恢复：{}", provider.id))
            } else {
                let restored_id = provider.id.clone();
                omp_core::model_catalog::save_provider(dirs, provider)?;
                Ok(json!({ "restored": true, "kind": "provider", "id": restored_id }))
            }
        }
        "schedule" => {
            let task: crate::management::ScheduleTask =
                serde_json::from_value(entry.payload.get("task").cloned().unwrap_or(Value::Null))
                    .map_err(|error| format!("回收站定时任务数据无效：{error}"))?;
            let mut state = crate::management::load_schedules(dirs)?;
            if state.tasks.iter().any(|item| item.id == task.id) {
                Err(format!("定时任务已存在，无法恢复：{}", task.id))
            } else {
                let runs: Vec<crate::management::ScheduleRunRecord> = serde_json::from_value(
                    entry.payload.get("runs").cloned().unwrap_or_else(|| json!([])),
                )
                .map_err(|error| format!("回收站定时运行记录无效：{error}"))?;
                state.tasks.push(task.clone());
                state.runs.extend(runs);
                crate::management::save_schedules(dirs, &state)?;
                Ok(json!({ "restored": true, "kind": "schedule", "id": task.id }))
            }
        }
        "idle-task" => {
            let mut task: crate::management::IdleTask =
                serde_json::from_value(entry.payload.get("task").cloned().unwrap_or(Value::Null))
                    .map_err(|error| format!("回收站闲时任务数据无效：{error}"))?;
            if task.id.trim().is_empty() {
                Err("回收站闲时任务数据无效：缺少 id".into())
            } else {
                let mut state = crate::management::load_schedules(dirs)?;
                if state.idle_tasks.iter().any(|item| item.id == task.id) {
                    Err(format!("闲时任务已存在，无法恢复：{}", task.id))
                } else {
                    if task.status == crate::management::IdleTaskStatus::Running {
                        task.status = crate::management::IdleTaskStatus::Failed;
                        task.error = "应用退出时中断".into();
                    }
                    state.idle_tasks.push(task.clone());
                    crate::management::save_schedules(dirs, &state)?;
                    Ok(json!({ "restored": true, "kind": "idle-task", "id": task.id }))
                }
            }
        }
        "flow" => {
            let name = entry
                .payload
                .get("name")
                .and_then(Value::as_str)
                .ok_or("回收站流程缺少名称")?
                .to_string();
            let scope = match entry.payload.get("scope").and_then(Value::as_str) {
                Some("project") => omp_core::flow_library::FlowScope::Project,
                _ => omp_core::flow_library::FlowScope::User,
            };
            let cwd = entry
                .payload
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let definition = entry
                .payload
                .get("definition")
                .cloned()
                .ok_or("回收站流程缺少定义")?;
            let dir = omp_core::flow_library::workflow_dir(dirs, scope, &cwd)?;
            let path = dir.join(format!("{name}.json"));
            if path.exists() {
                Err(format!("流程文件已存在，无法恢复：{}", path.display()))
            } else {
                omp_core::flow_library::save_workflow(dirs, scope, &cwd, &name, &definition)?;
                Ok(json!({ "restored": true, "kind": "flow", "name": name }))
            }
        }
        other => Err(format!("未知的回收站条目类型：{other}")),
    };
    if result.is_err() {
        let _ = control_store::trash_push(dirs, &entry.kind, &entry.name, entry.payload);
    }
    result
}

fn snapshot_roots(dirs: &AppDirs, args: &Value, active_cwd: &str) -> Vec<PathBuf> {
    let mut roots = vec![dirs.data_dir().to_path_buf(), dirs.config_dir().to_path_buf()];
    if let Ok(state) = omp_core::app_state::state_dir(dirs) {
        roots.push(state);
    }
    if let Ok(omp) = dirs.omp_dir() {
        roots.push(omp.join("workflows"));
    }
    if let Ok(prefs) = omp_core::model_preferences::path(dirs) {
        roots.push(prefs);
    }
    let mut push_cwd = |roots: &mut Vec<PathBuf>, cwd: &str| {
        if !cwd.trim().is_empty() {
            roots.push(Path::new(cwd).join(".pi").join("workflows"));
        }
    };
    push_cwd(&mut roots, active_cwd);
    if let Some(cwd) = args.get("cwd").and_then(Value::as_str) {
        push_cwd(&mut roots, cwd);
    }
    if let Some(calls) = args.get("calls").and_then(Value::as_array) {
        for call in calls {
            if let Some(cwd) = call
                .get("args")
                .and_then(|args| args.get("cwd"))
                .and_then(Value::as_str)
            {
                push_cwd(&mut roots, cwd);
            }
        }
    }
    roots
}

fn collect_files(root: &Path, out: &mut Vec<PathBuf>) {
    // root 也可以是单个文件（如共享模型偏好文件）。
    if root.is_file() {
        out.push(root.to_path_buf());
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    // 运行时目录/文件由后台线程持续写入（工具输出、注入文件、审批覆盖、遥测状态、审计日志）：
    // 批次回滚不能把执行期间并发产生的数据当成「批次新建的文件」删掉。
    const VOLATILE: &[&str] = &[
        "writer.lock",
        control::SERVICE_FILE,
        "telemetry-consent.json",
        "app-control-audit.jsonl",
        "tool-outputs",
        "session-injects",
        "approval-overlays",
    ];
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if VOLATILE.contains(&name) {
            continue;
        }
        if path.is_dir() {
            collect_files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

struct BatchSnapshot {
    roots: Vec<PathBuf>,
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
    models_path: PathBuf,
    models_bytes: Option<Vec<u8>>,
    models_existed: bool,
}

fn take_snapshot(dirs: &AppDirs, args: &Value, active_cwd: &str) -> BatchSnapshot {
    let roots = snapshot_roots(dirs, args, active_cwd);
    let mut paths = Vec::new();
    for root in &roots {
        collect_files(root, &mut paths);
    }
    paths.sort();
    paths.dedup();
    let files = paths
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(&path).ok();
            (path, bytes)
        })
        .collect();
    let models_path = omp_core::model_catalog::models_path(dirs).unwrap_or_else(|_| PathBuf::new());
    let models_existed = !models_path.as_os_str().is_empty() && models_path.exists();
    let models_bytes = if models_path.as_os_str().is_empty() {
        None
    } else {
        std::fs::read(&models_path).ok()
    };
    BatchSnapshot { roots, files, models_path, models_bytes, models_existed }
}

fn restore_snapshot(snapshot: &BatchSnapshot) {
    let mut current = Vec::new();
    for root in &snapshot.roots {
        collect_files(root, &mut current);
    }
    let known: std::collections::HashSet<&PathBuf> =
        snapshot.files.iter().map(|(path, _)| path).collect();
    for path in current {
        if !known.contains(&path) {
            let _ = std::fs::remove_file(path);
        }
    }
    for (path, bytes) in &snapshot.files {
        match bytes {
            Some(bytes) => {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = omp_core::file_storage::atomic_write(path, bytes);
            }
            // collect_files 列出的文件当时必然存在：读到 None 说明读取失败，
            // 不能当「原本不存在」删掉用户文件，跳过该文件。
            None => {}
        }
    }
    if !snapshot.models_path.as_os_str().is_empty() {
        match &snapshot.models_bytes {
            Some(bytes) => {
                let _ = omp_core::file_storage::atomic_write(&snapshot.models_path, bytes);
            }
            None if !snapshot.models_existed => {
                let _ = std::fs::remove_file(&snapshot.models_path);
            }
            None => {}
        }
    }
}

fn rollback_batch(
    snapshot: &BatchSnapshot,
    settings: &Entity<SettingsState>,
    cx: &mut App,
    reload_settings: bool,
) {
    restore_snapshot(snapshot);
    if reload_settings {
        settings.update(cx, |state, cx| state.reload_from_disk(cx));
    }
}

fn execute_batch(
    args: &Value,
    workbench: &Entity<Workbench>,
    settings: &Entity<SettingsState>,
    cx: &mut App,
) -> Result<Value, String> {
    let calls = args
        .get("calls")
        .and_then(Value::as_array)
        .ok_or("缺少必填参数 calls（请求数组）")?;
    let dirs = workbench.read(cx).dirs.clone();
    let control_settings = app_control::settings_get(&dirs)?;
    // 设置页有未保存草稿且批量含设置写入：整批拒绝，避免失败回滚清掉用户草稿。
    let has_settings_write = calls.iter().any(|call| {
        call.get("action")
            .and_then(Value::as_str)
            .is_some_and(is_settings_write_action)
    });
    if has_settings_write && settings.read(cx).has_unsaved_changes() {
        return Err("设置页存在未保存草稿，请先保存或放弃后再通过控制接口修改".into());
    }
    let active_cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
    let snapshot = take_snapshot(&dirs, args, &active_cwd);
    let mut results = Vec::with_capacity(calls.len());
    let mut settings_touched = false;
    for (index, call) in calls.iter().enumerate() {
        let Some(action) = call.get("action").and_then(Value::as_str) else {
            rollback_batch(&snapshot, settings, cx, settings_touched);
            return Err(format!("批量第 {} 项缺少 action", index + 1));
        };
        if action == "control.batch" || is_job_action(action) {
            rollback_batch(&snapshot, settings, cx, settings_touched);
            return Err(format!("批量第 {} 项不支持嵌套批量或异步作业：{action}", index + 1));
        }
        if let Some(error) = draft_conflict(action) {
            rollback_batch(&snapshot, settings, cx, settings_touched);
            return Err(format!("批量第 {} 项被草稿冲突阻止（{action}）：{error}", index + 1));
        }
        let call_args = call.get("args").cloned().unwrap_or_else(|| json!({}));
        if let Err(error) = control::authorize(action, &control_settings) {
            rollback_batch(&snapshot, settings, cx, settings_touched);
            return Err(format!("批量第 {} 项权限不足（{action}）：{error}", index + 1));
        }
        match execute_action(action, &call_args, workbench, settings, cx, false) {
            Ok(value) => {
                if is_settings_write_action(action) {
                    settings_touched = true;
                }
                results.push(json!({ "action": action, "result": value }));
            }
            Err(error) => {
                rollback_batch(&snapshot, settings, cx, settings_touched);
                return Err(format!("批量第 {} 项失败（{action}）：{error}", index + 1));
            }
        }
    }
    Ok(json!({ "results": results }))
}

fn execute_action(
    action: &str,
    args: &Value,
    workbench: &Entity<Workbench>,
    settings: &Entity<SettingsState>,
    cx: &mut App,
    wrap_job: bool,
) -> Result<Value, String> {
    if action == "control.batch" {
        return execute_batch(args, workbench, settings, cx);
    }
    if wrap_job {
        if let Some(error) = draft_conflict(action) {
            return Err(error);
        }
    }
    if wrap_job && is_job_action(action) {
        let dirs = workbench.read(cx).dirs.clone();
        let tab_id = args
            .get("tabId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let job = control_store::job_create(&dirs, action, args, tab_id.as_deref())?;
        let access = control::capability(action)
            .map(|item| item.access)
            .unwrap_or(Access::Write);
        PENDING_JOBS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PendingJob {
                job_id: job.id.clone(),
                request: CallRequest {
                    action: action.into(),
                    args: args.clone(),
                    tab_id,
                    version: control::PROTOCOL_VERSION,
                },
                access,
            });
        return Ok(json!({ "jobId": job.id, "status": "queued" }));
    }
    match action {
        "control.capabilities" => Ok(control::capabilities_json()),
        "control.status" => {
            let dirs = workbench.read(cx).dirs.clone();
            let current = app_control::settings_get(&dirs)?;
            Ok(json!({
                "protocolVersion": control::PROTOCOL_VERSION,
                "settings": current,
                "service": control::read_service(&dirs).map(|info| json!({"port": info.port, "pid": info.pid})).ok(),
            }))
        }
        "control.audit.list" => {
            let dirs = workbench.read(cx).dirs.clone();
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
            let entries = app_control::audit_tail(&dirs, limit)?;
            Ok(json!({ "entries": entries }))
        }
        "control.jobs.list" => {
            let dirs = workbench.read(cx).dirs.clone();
            Ok(json!({ "jobs": control_store::jobs_list(&dirs)? }))
        }
        "control.jobs.get" => {
            let dirs = workbench.read(cx).dirs.clone();
            let id = require_string(args, "id")?;
            Ok(serde_json::to_value(control_store::job_get(&dirs, &id)?).unwrap_or(Value::Null))
        }
        "control.jobs.cancel" => {
            let dirs = workbench.read(cx).dirs.clone();
            let id = require_string(args, "id")?;
            let job = control_store::job_cancel(&dirs, &id)?;
            PENDING_JOBS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .retain(|pending| pending.job_id != id);
            Ok(serde_json::to_value(job).unwrap_or(Value::Null))
        }
        "control.trash.list" | "control.trash.restore" | "control.trash.purge" => {
            let dirs = workbench.read(cx).dirs.clone();
            let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
            execute_data(&dirs, action, args, &cwd)
        }
        "models.providers.list"
        | "models.providers.get"
        | "models.providers.save"
        | "models.providers.delete"
        | "models.providers.set_enabled"
        | "models.providers.reorder"
        | "schedules.list"
        | "schedules.save"
        | "schedules.delete"
        | "schedules.set_enabled"
        | "idle_tasks.save"
        | "idle_tasks.delete"
        | "flows.list"
        | "flows.save"
        | "flows.delete" => {
            let dirs = workbench.read(cx).dirs.clone();
            let cwd = workbench.read(cx).active_cwd.clone().unwrap_or_default();
            execute_data(&dirs, action, args, &cwd)
        }
        "apps.open_url" => {
            let url = require_string(args, "url")?;
            omp_core::external_open::open_url(&url).map(|url| json!({ "ok": true, "url": url }))
        }
        "schedules.run" => {
            let dirs = workbench.read(cx).dirs.clone();
            let id = require_string(args, "id")?;
            let command = crate::management::run_schedule_now(&dirs, &id)?;
            workbench.update(cx, |wb, cx| wb.open_management_command(command, cx))?;
            let tab = workbench.read(cx).active_id.clone();
            Ok(json!({ "id": id, "started": true, "tabId": tab }))
        }
        "idle_tasks.run" => {
            let dirs = workbench.read(cx).dirs.clone();
            let id = require_string(args, "id")?;
            let command = crate::management::run_idle_task_now(&dirs, &id)?;
            workbench.update(cx, |wb, cx| wb.open_management_command(command, cx))?;
            let tab = workbench.read(cx).active_id.clone();
            Ok(json!({ "id": id, "started": true, "tabId": tab }))
        }
        _ => {
            let settings_write = matches!(
                action,
                "settings.patch"
                    | "appearance.patch"
                    | "shortcuts.set"
                    | "autoswitch.save"
                    | "autoswitch.delete"
                    | "autoswitch.set_enabled"
            );
            if settings_write && settings.read(cx).has_unsaved_changes() {
                return Err("设置页存在未保存草稿，请先保存或放弃后再通过控制接口修改".into());
            }
            crate::app_ui_actions::dispatch(action, args, workbench, settings, cx)
        }
    }
}

/// 同步执行入口：供界面按钮直接调用，不包装为异步作业。
pub fn execute_sync(
    action: &str,
    args: &Value,
    workbench: &Entity<Workbench>,
    settings: &Entity<SettingsState>,
    cx: &mut App,
) -> Result<Value, String> {
    execute_action(action, args, workbench, settings, cx, false)
}

/// 统一执行入口：界面动作桥、模型控制请求与确认弹窗都调用这里。
pub fn execute(
    action: &str,
    args: &Value,
    workbench: &Entity<Workbench>,
    settings: &Entity<SettingsState>,
    cx: &mut App,
) -> Result<Value, String> {
    execute_action(action, args, workbench, settings, cx, true)
}

/// 已通过权限判定后执行并写审计；`tab_id` 记录来源会话并作为默认目标会话。
pub fn execute_audited(
    request: &CallRequest,
    access: Access,
    workbench: &Entity<Workbench>,
    settings: &Entity<SettingsState>,
    cx: &mut App,
) -> Result<Value, String> {
    let dirs = workbench.read(cx).dirs.clone();
    let started = Instant::now();
    let mut args = request.args.clone();
    if let Some(tab_id) = request.tab_id.as_deref().filter(|value| !value.trim().is_empty()) {
        let exists = workbench.read(cx).active_id.as_deref() == Some(tab_id)
            || workbench.read(cx).sessions.iter().any(|session| session.id == tab_id);
        if !exists {
            let error = format!("来源会话不存在：{tab_id}");
            control::record_audit(&dirs, tab_id, &request.action, access, &args, "error", Some(&error), 0);
            return Err(error);
        }
        if let Some(object) = args.as_object_mut() {
            object.entry("tabId").or_insert_with(|| json!(tab_id));
        }
    }
    let result = execute_action(&request.action, &args, workbench, settings, cx, true);
    let duration = started.elapsed().as_millis() as u64;
    let tab_id = request.tab_id.clone().unwrap_or_else(|| "control".into());
    match &result {
        Ok(_) => control::record_audit(&dirs, &tab_id, &request.action, access, &args, "ok", None, duration),
        Err(error) => control::record_audit(&dirs, &tab_id, &request.action, access, &args, "error", Some(error), duration),
    }
    result
}

/// 每个控制循环周期推进排队作业并轮询运行中作业的会话状态。
pub fn advance_jobs(
    workbench: &Entity<Workbench>,
    settings: &Entity<SettingsState>,
    cx: &mut App,
) {
    let dirs = workbench.read(cx).dirs.clone();
    let pending: Vec<PendingJob> = {
        let mut queue = PENDING_JOBS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::take(&mut *queue)
    };
    for item in pending {
        let Ok(job) = control_store::job_get(&dirs, &item.job_id) else {
            continue;
        };
        if job.status != "queued" {
            continue;
        }
        let started = Instant::now();
        let capability = match app_control::settings_get(&dirs)
            .and_then(|current| control::authorize(&item.request.action, &current))
        {
            Ok(capability) => capability,
            Err(error) => {
                let _ = control_store::job_finish(&dirs, &item.job_id, "failed", None, Some(error));
                continue;
            }
        };
        let _ = control_store::job_update(&dirs, &item.job_id, |job| {
            job.status = "running".into();
            job.started_at = Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_millis() as i64)
                    .unwrap_or_default(),
            );
        });
        let args = item.request.args.clone();
        match execute_action(&item.request.action, &args, workbench, settings, cx, false) {
            Ok(result) => {
                let duration = started.elapsed().as_millis() as u64;
                control::record_audit(
                    &dirs,
                    item.request.tab_id.as_deref().unwrap_or("control"),
                    &item.request.action,
                    capability.access,
                    &args,
                    "ok",
                    None,
                    duration,
                );
                if let Some(tag) = result.get("requestTag").and_then(Value::as_str) {
                    let _ = control_store::job_update(&dirs, &item.job_id, |job| {
                        job.result = Some(result.clone());
                    });
                    RPC_WAITS
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push(RpcWait {
                            job_id: item.job_id,
                            tag: tag.to_string(),
                            tab_id: item
                                .request
                                .tab_id
                                .clone()
                                .unwrap_or_else(|| "control".into()),
                            access: item.access,
                            started: Instant::now(),
                        });
                    continue;
                }
                let target = result
                    .get("tabId")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| workbench.read(cx).active_id.clone());
                if let Some(tab_id) = target {
                    let _ = control_store::job_update(&dirs, &item.job_id, |job| {
                        job.result = Some(json!({ "tabId": tab_id, "started": true }));
                    });
                    JOB_WAITS
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push(JobWait {
                            job_id: item.job_id,
                            tab_id,
                            access: item.access,
                            observed_busy: false,
                            started: Instant::now(),
                        });
                } else {
                    let _ = control_store::job_finish(&dirs, &item.job_id, "succeeded", Some(result), None);
                }
            }
            Err(error) => {
                let duration = started.elapsed().as_millis() as u64;
                control::record_audit(
                    &dirs,
                    item.request.tab_id.as_deref().unwrap_or("control"),
                    &item.request.action,
                    capability.access,
                    &args,
                    "error",
                    Some(&error),
                    duration,
                );
                let _ = control_store::job_finish(&dirs, &item.job_id, "failed", None, Some(error));
            }
        }
    }
    let mut waits = JOB_WAITS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut keep = Vec::new();
    for mut wait in waits.drain(..) {
        let Ok(job) = control_store::job_get(&dirs, &wait.job_id) else {
            continue;
        };
        if job.status != "running" {
            continue;
        }
        let busy = workbench.read(cx).is_session_busy(&wait.tab_id);
        if busy {
            wait.observed_busy = true;
        }
        let elapsed = wait.started.elapsed();
        if (wait.observed_busy && !busy) || (!wait.observed_busy && elapsed > Duration::from_secs(2) && !busy) {
            let result = json!({ "tabId": wait.tab_id, "completed": true });
            let _ = control_store::job_finish(&dirs, &wait.job_id, "succeeded", Some(result), None);
            control::record_audit(
                &dirs,
                &wait.tab_id,
                &job.action,
                wait.access,
                &job.args,
                "ok",
                None,
                elapsed.as_millis() as u64,
            );
        } else if elapsed > Duration::from_secs(30 * 60) {
            let _ = control_store::job_finish(
                &dirs,
                &wait.job_id,
                "failed",
                None,
                Some("作业执行超时（30 分钟）".into()),
            );
        } else {
            keep.push(wait);
        }
    }
    *waits = keep;
    drop(waits);
    let rpc_results: Vec<(String, Result<Value, String>)> =
        workbench.update(cx, |wb, _| wb.take_control_rpc_results());
    let mut rpc_waits = RPC_WAITS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut keep_rpc = Vec::new();
    for wait in rpc_waits.drain(..) {
        let Ok(job) = control_store::job_get(&dirs, &wait.job_id) else {
            continue;
        };
        if job.status != "running" {
            continue;
        }
        if let Some((_, result)) = rpc_results.iter().find(|(tag, _)| tag == &wait.tag) {
            match result {
                Ok(value) => {
                    let _ = control_store::job_finish(
                        &dirs,
                        &wait.job_id,
                        "succeeded",
                        Some(json!({ "requested": job.args, "result": value })),
                        None,
                    );
                }
                Err(error) => {
                    let _ = control_store::job_finish(
                        &dirs,
                        &wait.job_id,
                        "failed",
                        None,
                        Some(error.clone()),
                    );
                }
            }
            control::record_audit(
                &dirs,
                &wait.tab_id,
                &job.action,
                wait.access,
                &job.args,
                if result.is_ok() { "ok" } else { "error" },
                result.as_ref().err().map(String::as_str),
                wait.started.elapsed().as_millis() as u64,
            );
        } else if wait.started.elapsed() > Duration::from_secs(30 * 60) {
            let _ = control_store::job_finish(
                &dirs,
                &wait.job_id,
                "failed",
                None,
                Some("等待会话回包超时（30 分钟）".into()),
            );
        } else {
            keep_rpc.push(wait);
        }
    }
    *rpc_waits = keep_rpc;
}

pub fn deny_request(env: ControlEnvelope, error: String) {
    let _ = env.response.send(Err(error));
}

pub fn authorize_request(
    request: &CallRequest,
    dirs: &AppDirs,
) -> Result<omp_core::control::Capability, String> {
    let settings = app_control::settings_get(dirs)?;
    control::authorize(&request.action, &settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn dirs(root: &std::path::Path) -> AppDirs {
        let dirs = AppDirs::new(
            "test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(root.join("home")),
        );
        assert!(omp_core::app_state::initialize(&dirs));
        dirs
    }

    #[test]
    fn 数据域供应商能力保存脱敏删除进回收站并恢复() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert_eq!(
            execute_data(&dirs, "models.providers.list", &json!({}), "").unwrap()["providers"],
            json!([])
        );
        execute_data(
            &dirs,
            "models.providers.save",
            &json!({"provider": {"id": "p1", "baseUrl": "https://example.test/v1", "api": "openai-completions", "apiKey": "sk-secret", "models": [{"id": "m1"}]}}),
            "",
        )
        .unwrap();
        let got = execute_data(&dirs, "models.providers.get", &json!({"id": "p1"}), "").unwrap();
        assert_eq!(got["hasApiKey"], json!(true));
        assert!(!got.to_string().contains("sk-secret"));
        execute_data(&dirs, "models.providers.set_enabled", &json!({"id": "p1", "enabled": false}), "").unwrap();
        execute_data(&dirs, "models.providers.reorder", &json!({"ids": ["p1"]}), "").unwrap();
        let removed = execute_data(&dirs, "models.providers.delete", &json!({"id": "p1"}), "").unwrap();
        let trash_id = removed["trashId"].as_str().unwrap().to_string();
        assert!(execute_data(&dirs, "models.providers.list", &json!({}), "").unwrap()["providers"]
            .as_array()
            .unwrap()
            .is_empty());
        let listed = execute_data(&dirs, "control.trash.list", &json!({}), "").unwrap();
        assert_eq!(listed["entries"].as_array().unwrap().len(), 1);
        assert!(!listed.to_string().contains("sk-secret"));
        let restored = execute_data(&dirs, "control.trash.restore", &json!({"id": trash_id}), "").unwrap();
        assert_eq!(restored["restored"], json!(true));
        let got = execute_data(&dirs, "models.providers.get", &json!({"id": "p1"}), "").unwrap();
        assert_eq!(got["hasApiKey"], json!(true));
        let removed = execute_data(&dirs, "models.providers.delete", &json!({"id": "p1"}), "").unwrap();
        let trash_id = removed["trashId"].as_str().unwrap().to_string();
        execute_data(&dirs, "control.trash.purge", &json!({"id": trash_id}), "").unwrap();
        assert!(execute_data(&dirs, "control.trash.restore", &json!({"id": trash_id}), "").is_err());
    }

    #[test]
    fn 数据域定时任务能力删除进回收站并恢复() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let saved = execute_data(
            &dirs,
            "schedules.save",
            &json!({"task": {"id": "s1", "name": "每日总结", "cwd": "F:/demo", "cron": "0 9 * * *", "prompt": "总结", "enabled": true}}),
            "",
        )
        .unwrap();
        assert_eq!(saved["id"], json!("s1"));
        assert_eq!(
            execute_data(&dirs, "schedules.list", &json!({}), "").unwrap()["tasks"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        execute_data(&dirs, "schedules.set_enabled", &json!({"id": "s1", "enabled": false}), "").unwrap();
        let removed = execute_data(&dirs, "schedules.delete", &json!({"id": "s1"}), "").unwrap();
        let trash_id = removed["trashId"].as_str().unwrap().to_string();
        assert!(execute_data(&dirs, "schedules.list", &json!({}), "").unwrap()["tasks"]
            .as_array()
            .unwrap()
            .is_empty());
        execute_data(&dirs, "control.trash.restore", &json!({"id": trash_id}), "").unwrap();
        let state = execute_data(&dirs, "schedules.list", &json!({}), "").unwrap();
        assert_eq!(state["tasks"][0]["id"], json!("s1"));
    }

    #[test]
    fn 数据域闲时任务能力保存删除进回收站并恢复() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(is_job_action("idle_tasks.run"));
        let saved = execute_data(
            &dirs,
            "idle_tasks.save",
            &json!({"task": {"name": "修复登录", "cwd": "F:/demo", "prompt": "修复登录问题"}}),
            "",
        )
        .unwrap();
        let id = saved["id"].as_str().unwrap().to_string();
        assert!(id.starts_with("idle-"));
        let state = execute_data(&dirs, "schedules.list", &json!({}), "").unwrap();
        assert_eq!(state["idleTasks"][0]["name"], json!("修复登录"));
        let removed = execute_data(&dirs, "idle_tasks.delete", &json!({"id": id}), "").unwrap();
        let trash_id = removed["trashId"].as_str().unwrap().to_string();
        assert!(execute_data(&dirs, "schedules.list", &json!({}), "").unwrap()["idleTasks"]
            .as_array()
            .unwrap()
            .is_empty());
        execute_data(&dirs, "control.trash.restore", &json!({"id": trash_id}), "").unwrap();
        let state = execute_data(&dirs, "schedules.list", &json!({}), "").unwrap();
        assert_eq!(state["idleTasks"][0]["id"], json!(id));
    }

    #[test]
    fn 数据域流程能力保存删除进回收站并恢复() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let project = temp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let cwd = project.display().to_string();
        let definition = json!({"name": "f1", "schemaVersion": 1, "steps": [{"id": "step1", "name": "步骤", "kind": "agent", "prompt": "执行"}]});
        execute_data(
            &dirs,
            "flows.save",
            &json!({"name": "f1", "scope": "project", "cwd": cwd, "definition": definition}),
            &cwd,
        )
        .unwrap();
        let listed = execute_data(&dirs, "flows.list", &json!({"cwd": cwd}), &cwd).unwrap();
        assert_eq!(listed["workflows"].as_array().unwrap().len(), 1);
        // 未注册且非活动工作区的目录不能经控制接口读写流程
        let other = temp.path().join("other").display().to_string();
        assert!(
            execute_data(&dirs, "flows.list", &json!({"cwd": other}), "").is_err(),
            "白名单外目录必须被拒绝"
        );
        let removed = execute_data(
            &dirs,
            "flows.delete",
            &json!({"name": "f1", "scope": "project", "cwd": cwd}),
            &cwd,
        )
        .unwrap();
        let trash_id = removed["trashId"].as_str().unwrap().to_string();
        assert!(execute_data(&dirs, "flows.list", &json!({"cwd": cwd}), &cwd).unwrap()["workflows"]
            .as_array()
            .unwrap()
            .is_empty());
        execute_data(&dirs, "control.trash.restore", &json!({"id": trash_id}), "").unwrap();
        assert_eq!(
            execute_data(&dirs, "flows.list", &json!({"cwd": cwd}), &cwd).unwrap()["workflows"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn 数据域写入校验期望版本并拒绝冲突() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(execute_data(&dirs, "schedules.list", &json!({}), "").is_ok());
        let saved = execute_data(
            &dirs,
            "schedules.save",
            &json!({"task": {"id": "s1", "name": "任务", "cwd": "F:/demo", "cron": "0 9 * * *", "prompt": "执行", "enabled": true}}),
            "",
        )
        .unwrap();
        let revision = saved["revision"].as_str().unwrap().to_string();
        execute_data(
            &dirs,
            "schedules.save",
            &json!({"task": {"id": "s2", "name": "任务2", "cwd": "F:/demo", "cron": "0 8 * * *", "prompt": "执行", "enabled": true}}),
            "",
        )
        .unwrap();
        let error = execute_data(
            &dirs,
            "schedules.save",
            &json!({"task": {"id": "s1", "name": "任务", "cwd": "F:/demo", "cron": "0 9 * * *", "prompt": "执行", "enabled": true}, "expectedRevision": revision}),
            "",
        )
        .unwrap_err();
        assert!(error.contains("版本已冲突"), "{error}");

        execute_data(
            &dirs,
            "models.providers.save",
            &json!({"provider": {"id": "p1", "baseUrl": "https://example.test/v1", "api": "openai-completions", "models": [{"id": "m1"}]}}),
            "",
        )
        .unwrap();
        let got = execute_data(&dirs, "models.providers.get", &json!({"id": "p1"}), "").unwrap();
        let revision = got["revision"].as_str().unwrap().to_string();
        execute_data(
            &dirs,
            "models.providers.set_enabled",
            &json!({"id": "p1", "enabled": false}),
            "",
        )
        .unwrap();
        let error = execute_data(
            &dirs,
            "models.providers.save",
            &json!({"provider": {"id": "p1", "baseUrl": "https://example.test/v1", "api": "openai-completions", "models": [{"id": "m1"}]}, "expectedRevision": revision}),
            "",
        )
        .unwrap_err();
        assert!(error.contains("版本已冲突"), "{error}");
    }

    #[test]
    fn 打开链接能力校验协议并记录为写权限() {
        let capability = omp_core::control::capability("apps.open_url").unwrap();
        assert_eq!(capability.access, omp_core::control::Access::Write);
        assert!(!capability.confirmation);
        assert!(omp_core::external_open::open_url("file:///C:/x").is_err());
        assert!(omp_core::external_open::validate_url("https://example.com").is_ok());
    }
}
