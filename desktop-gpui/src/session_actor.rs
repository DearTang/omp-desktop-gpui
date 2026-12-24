use indexmap::IndexMap;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use omp_core::agent::{send_agent_line, start_agent_process, AgentObservers, AgentStartOptions};
use omp_core::catalog::SessionMeta;
use omp_core::session_transcript::Transcript;
use serde_json::Value;

use crate::events;

fn session_file_from_state(value: &Value) -> Option<String> {
    let state = value.get("state").unwrap_or(value);
    ["sessionFile", "session_file"]
        .iter()
        .find_map(|key| state.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
}

fn session_id_from_state(value: &Value) -> Option<String> {
    let state = value.get("state").unwrap_or(value);
    state
        .get("sessionId")
        .or_else(|| state.get("session_id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            state
                .get("sessionFile")
                .or_else(|| state.get("session_file"))
                .and_then(Value::as_str)
                .and_then(|path| {
                    std::path::Path::new(path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .and_then(|name| name.rsplit('_').next())
                        .and_then(|name| name.strip_suffix(".jsonl"))
                })
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
}

fn local_date(now: i64) -> String {
    chrono::DateTime::from_timestamp_millis(now)
        .map(|value| {
            value
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

fn response_succeeded(value: &Value) -> bool {
    value
        .get("ok")
        .or_else(|| value.get("success"))
        .and_then(Value::as_bool)
        == Some(true)
}

fn response_failed(value: &Value) -> bool {
    value.get("ok").and_then(Value::as_bool) == Some(false)
        || value.get("success").and_then(Value::as_bool) == Some(false)
}

fn response_error(value: &Value, fallback: &str) -> String {
    value
        .get("error")
        .and_then(Value::as_str)
        .filter(|error| !error.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

fn prompt_texts(payload: &Value, keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for key in keys {
        let Some(items) = payload.get(*key).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let text = match item {
                Value::String(text) => text.clone(),
                Value::Object(object) => object
                    .get("message")
                    .or_else(|| object.get("text"))
                    .or_else(|| object.get("content"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                _ => String::new(),
            };
            if !text.trim().is_empty() {
                out.push(text);
            }
        }
    }
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct PromptImage {
    #[serde(rename = "type")]
    pub kind: &'static str,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub data: String,
}

#[derive(Clone, Debug)]
pub enum Command {
    Open {
        task_id: String,
        cwd: String,
        resume: String,
        approval_mode: Option<String>,
        run_id: Option<String>,
        lean: bool,
        max_cost: Option<f64>,
    },
    Prompt {
        task_id: String,
        message: String,
        model: Option<String>,
        thinking: Option<String>,
        images: Vec<PromptImage>,
        max_cost: Option<f64>,
        steer: bool,
    },
    /// 中止当前回合并紧接着发送新消息（队列「立即执行」）。
    AbortAndPrompt {
        task_id: String,
        message: String,
        images: Vec<PromptImage>,
    },
    /// 中止当前回合，把引擎里排队的消息恢复给界面（不杀会话进程）。
    Stop {
        task_id: String,
    },
    /// 关闭会话：结束会话进程并清理本地状态。
    Shutdown {
        task_id: String,
    },
    Rename {
        task_id: String,
        name: String,
    },
    Refresh {
        task_id: String,
    },
    LoadCatalog,
    RespondUi {
        task_id: String,
        request_id: String,
        fields: Value,
    },
    CancelUi {
        task_id: String,
        request_id: String,
    },
    SetMode {
        task_id: String,
        mode: String,
    },
    SetFastMode {
        task_id: String,
        enabled: bool,
    },
    SyncReliability {
        settings: crate::settings::reliability::ReliabilitySettings,
        autoswitch: crate::settings::reliability::AutoSwitchData,
    },
    RecordModelChoice(String),
    RunAutoSwitch(String),
    Goal {
        task_id: String,
        op: String,
    },
    SetModel {
        task_id: String,
        selector: String,
        thinking: Option<String>,
    },
    /// 面板专用的通用 RPC 桥：发任意命令，结果经 `Update::RpcResult` 带 `tag` 回到界面。
    Rpc {
        task_id: String,
        command: String,
        params: Value,
        tag: String,
    },
}

#[derive(Clone, Debug)]
pub enum Update {
    Transcript {
        task_id: String,
        transcript: Transcript,
    },
    QueueRestored {
        task_id: String,
        steering: Vec<String>,
        follow_up: Vec<String>,
    },
    RunState {
        task_id: String,
        running: bool,
        error: Option<String>,
    },
    TurnFinished {
        task_id: String,
    },
    Sessions(Vec<SessionMeta>),
    Closed {
        task_id: String,
    },
    Approval {
        task_id: String,
        request: Value,
    },
    SessionCreated {
        task_id: String,
        session: SessionMeta,
    },
    WorktreeOwners(IndexMap<String, String>),
    Models {
        task_id: String,
        models: Vec<(String, String)>,
        thinking: HashMap<String, Vec<String>>,
    },
    DefaultModelChanged(String),
    FastMode {
        task_id: String,
        enabled: bool,
        supported: bool,
        error: Option<String>,
    },
    ManagementChanged,
    ReliabilityNotice {
        task_id: String,
        text: String,
    },
    RpcResult {
        task_id: String,
        command: String,
        tag: String,
        result: Result<Value, String>,
    },
    /// 面板关心的推送帧（侧问、子智能体），原样转发给界面层。
    Frame {
        task_id: String,
        frame: Value,
    },
    Goal {
        task_id: String,
        state: Value,
    },
}

#[derive(Clone, Debug)]
pub struct PendingApproval {
    pub task_id: String,
    pub request: Value,
}

struct DeferredPrompt {
    task_id: String,
    payload: Value,
    thinking: Option<String>,
}

struct PendingRequest {
    tab_id: String,
    command: String,
    deadline: Instant,
}

struct PendingGoal {
    payload: Value,
    path: std::path::PathBuf,
    request_id: Option<String>,
}

struct Actor {
    dirs: omp_core::host::AppDirs,
    commands: Receiver<Command>,
    updates: Sender<Update>,
    transcripts: HashMap<String, Transcript>,
    tabs: HashMap<String, String>,
    identities: HashMap<String, String>,
    workspaces: HashMap<String, String>,
    running: HashMap<String, bool>,
    active_turns: HashSet<String>,
    pending: HashMap<String, PendingRequest>,
    ready_started: HashMap<String, Instant>,
    restored: HashSet<String>,
    approvals: HashMap<String, PendingApproval>,
    ready_tabs: HashSet<String>,
    management_runs: HashMap<String, String>,
    session_modes: HashMap<String, String>,
    queued_history: HashSet<String>,
    history_waiters: HashMap<String, Vec<(String, Value)>>,
    history_done: HashSet<String>,
    history_cursors: HashMap<String, Option<String>>,
    expecting_history: HashSet<String>,
    model_options: HashMap<String, Vec<(String, String)>>,
    pending_fast_mode: HashMap<String, (String, bool)>,
    fast_mode_latest: HashMap<String, String>,
    after_response: HashMap<String, DeferredPrompt>,
    lean_tabs: HashSet<String>,
    pending_goals: HashMap<String, PendingGoal>,
    goal_states: HashMap<String, Value>,
    max_costs: HashMap<String, f64>,
    reliability: crate::settings::reliability::ReliabilitySettings,
    autoswitch: crate::settings::reliability::AutoSwitchData,
    retry_states: HashMap<String, crate::reliability::RetryState>,
    session_models: HashMap<String, String>,
    selected_models: HashMap<String, String>,
    model_choice_stats: std::collections::BTreeMap<String, (u64, i64)>,
    pending_health: HashMap<String, (String, String)>,
    pending_model_switch: HashMap<String, (String, Option<String>, bool)>,
    restoring_models: HashSet<String>,
    health_receivers: Vec<
        Receiver<(
            String,
            Result<omp_core::model_health::ModelHealthResult, String>,
        )>,
    >,
    /// 通用 RPC 的在途请求：请求 id → (tab_id, command, tag)。
    rpc_waiters: HashMap<String, (String, String, String)>,
    /// 已落盘计划：task_id → (计划文件名键, 正文)。
    saved_plans: HashMap<String, (String, String)>,
    /// 恢复历史完成后需要注入计划提示的会话。
    resume_plan_tabs: HashSet<String>,
    last_autoswitch_tick: i64,
    autoswitch_started: bool,
}

impl Actor {
    fn new(
        dirs: omp_core::host::AppDirs,
        commands: Receiver<Command>,
        updates: Sender<Update>,
    ) -> Self {
        Self {
            dirs: dirs.clone(),
            commands,
            updates,
            transcripts: HashMap::new(),
            tabs: HashMap::new(),
            identities: HashMap::new(),
            workspaces: HashMap::new(),
            running: HashMap::new(),
            active_turns: HashSet::new(),
            pending: HashMap::new(),
            ready_started: HashMap::new(),
            goal_states: HashMap::new(),
            restored: HashSet::new(),
            approvals: HashMap::new(),
            ready_tabs: HashSet::new(),
            management_runs: HashMap::new(),
            session_modes: HashMap::new(),
            queued_history: HashSet::new(),
            history_waiters: HashMap::new(),
            history_done: HashSet::new(),
            history_cursors: HashMap::new(),
            expecting_history: HashSet::new(),
            model_options: HashMap::new(),
            pending_fast_mode: HashMap::new(),
            fast_mode_latest: HashMap::new(),
            after_response: HashMap::new(),
            lean_tabs: HashSet::new(),
            pending_goals: HashMap::new(),
            max_costs: HashMap::new(),
            reliability: crate::settings::store::load(&dirs)
                .map(|values| values.reliability.clone())
                .unwrap_or_default(),
            autoswitch: crate::settings::store::load_autoswitch(&dirs).unwrap_or_default(),
            retry_states: HashMap::new(),
            session_models: HashMap::new(),
            selected_models: HashMap::new(),
            model_choice_stats: crate::settings::store::load(&dirs)
                .map(|values| values.reliability.model_choice_stats)
                .unwrap_or_default(),
            pending_health: HashMap::new(),
            pending_model_switch: HashMap::new(),
            restoring_models: HashSet::new(),
            health_receivers: Vec::new(),
            rpc_waiters: HashMap::new(),
            saved_plans: HashMap::new(),
            resume_plan_tabs: HashSet::new(),
            last_autoswitch_tick: 0,
            autoswitch_started: false,
        }
    }

    fn run(mut self) {
        loop {
            self.tick_reliability();
            self.expire_requests();
            self.expire_ready_tabs();
            match self.commands.recv_timeout(Duration::from_millis(200)) {
                Ok(command) => {
                    if let Err(error) = self.handle(command) {
                        log::warn!("会话命令失败：{error}");
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.drain_events();
        }
    }

    fn drain_events(&mut self) {
        let mut completed = Vec::new();
        self.health_receivers
            .retain(|receiver| match receiver.try_recv() {
                Ok((request_id, result)) => {
                    completed.push((request_id, result));
                    false
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => true,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
            });
        for (request_id, result) in completed {
            if let Some((tab_id, original)) = self.pending_health.remove(&request_id) {
                match result {
                    Ok(result) if result.ok => {
                        if self.running.get(&tab_id).copied().unwrap_or(false) {
                            let _ = self.send(&tab_id, "abort", serde_json::json!({}));
                            let _ = self.send(&tab_id, "abort_retry", serde_json::json!({}));
                            self.restoring_models.insert(tab_id.clone());
                            self.retry_states.remove(&tab_id);
                            self.notice(
                                &tab_id,
                                &format!("原模型 {original} 已恢复，正在中断当前回合并切回"),
                            );
                        } else if let Err(error) =
                            self.switch_model(&tab_id, &original, Some(original.clone()), true)
                        {
                            self.notice(&tab_id, &format!("恢复原模型失败：{error}"));
                        } else {
                            self.notice(&tab_id, &format!("原模型 {original} 已恢复，正在切回"));
                        }
                    }
                    Ok(result) => {
                        self.notice(
                            &tab_id,
                            &format!("原模型 {original} 暂不可用：{}", result.message),
                        );
                        if let Some(state) = self.retry_states.get_mut(&tab_id) {
                            state.schedule_recovery(
                                &original,
                                crate::workbench::now_ms(),
                                &self.reliability,
                            );
                        }
                    }
                    Err(error) => {
                        self.notice(&tab_id, &format!("原模型探测失败：{error}"));
                        if let Some(state) = self.retry_states.get_mut(&tab_id) {
                            state.schedule_recovery(
                                &original,
                                crate::workbench::now_ms(),
                                &self.reliability,
                            );
                        }
                    }
                }
            }
        }
        for event in events::drain() {
            self.apply_event(event);
        }
    }

    fn cancel_user_task(&mut self, task_id: &str) {
        let Some(tab_id) = self.tab_id(task_id) else {
            return;
        };
        self.retry_states
            .entry(tab_id.clone())
            .or_default()
            .new_turn();
        self.restoring_models.remove(&tab_id);
    }

    fn tick_reliability(&mut self) {
        let now = crate::workbench::now_ms();
        let tabs = self.tabs.keys().cloned().collect::<Vec<_>>();
        for tab_id in tabs {
            let settings = self.reliability.clone();
            let running = self.running.get(&tab_id).copied().unwrap_or(false);
            let state = self.retry_states.entry(tab_id.clone()).or_default();
            let actions = state.tick(now, running, &settings);
            for action in actions {
                self.apply_reliability_action(&tab_id, action);
            }
        }
        if now - self.last_autoswitch_tick >= 1000 {
            self.last_autoswitch_tick = now;
            self.tick_autoswitch(now);
        }
    }

    fn apply_reliability_action(
        &mut self,
        tab_id: &str,
        action: crate::reliability::ReliabilityAction,
    ) {
        use crate::reliability::ReliabilityAction;
        match action {
            ReliabilityAction::RetryNow => {
                let _ = self.send(
                    tab_id,
                    "prompt",
                    serde_json::json!({"message": "/retry", "streamingBehavior": "followUp"}),
                );
            }
            ReliabilityAction::NudgeEmptyTurn { .. } => {
                let _ = self.send(
                    tab_id,
                    "prompt",
                    serde_json::json!({"message": "继续", "streamingBehavior": "followUp"}),
                );
                self.notice(tab_id, "模型返回空回合，已自动催促继续（每会话最多 1 次）");
            }
            ReliabilityAction::SwitchModel { selector } => {
                let recovery = (self.reliability.model_fallback_enabled
                    && self.reliability.auto_retry_recover_original
                    && !self.current_model(tab_id).is_empty())
                .then(|| self.current_model(tab_id));
                if let Err(error) = self.switch_model(tab_id, &selector, recovery, false) {
                    self.notice(tab_id, &format!("自动切换模型失败：{error}"));
                }
            }
            ReliabilityAction::ProbeRecovery { original } => {
                let dirs = self.dirs.clone();
                let tab_id = tab_id.to_string();
                let request_id = format!("gpui-health-{}", next_id());
                let (sender, receiver) = mpsc::channel();
                self.health_receivers.push(receiver);
                self.pending_health
                    .insert(request_id.clone(), (tab_id, original.clone()));
                std::thread::spawn(move || {
                    let agent_dir = dirs.omp_dir().unwrap_or_default();
                    let result =
                        omp_core::model_health::probe_model_health_blocking(&agent_dir, &original);
                    let _ = sender.send((request_id, result));
                });
            }
            ReliabilityAction::Notice { text } => self.notice(tab_id, &text),
            ReliabilityAction::ScheduleRetry
            | ReliabilityAction::ScheduleRecovery
            | ReliabilityAction::CancelRetry => {}
        }
    }

    fn notice(&self, tab_id: &str, text: &str) {
        let _ = self.updates.send(Update::ReliabilityNotice {
            task_id: self
                .identities
                .get(tab_id)
                .cloned()
                .unwrap_or_else(|| tab_id.into()),
            text: text.into(),
        });
    }

    fn switch_model(
        &mut self,
        tab_id: &str,
        selector: &str,
        recovery: Option<String>,
        restoring: bool,
    ) -> Result<(), String> {
        let (provider, model_id) = selector
            .split_once('/')
            .ok_or_else(|| format!("模型选择器必须为 provider/id：{selector}"))?;
        let request_id = self.send_request(
            tab_id,
            "set_model",
            serde_json::json!({"provider": provider, "modelId": model_id}),
        )?;
        self.pending_model_switch
            .insert(request_id, (tab_id.into(), recovery, restoring));
        Ok(())
    }

    fn model_candidates(&self, tab_id: &str) -> Vec<crate::reliability::FallbackCandidate> {
        self.model_options
            .get(tab_id)
            .map(|models| {
                models
                    .iter()
                    .map(|(provider, id)| crate::reliability::FallbackCandidate {
                        selector: format!("{provider}/{id}"),
                        provider: provider.clone(),
                        id: id.clone(),
                        available: true,
                        unavailable_windows: self
                            .reliability
                            .custom_fallback_chain
                            .iter()
                            .find(|entry| {
                                crate::reliability::selector_matches(
                                    &entry.selector,
                                    &format!("{provider}/{id}"),
                                )
                            })
                            .map(|entry| entry.windows.clone())
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn current_model(&self, tab_id: &str) -> String {
        self.session_models.get(tab_id).cloned().unwrap_or_default()
    }

    fn sync_model_state(&mut self, tab_id: &str, value: &Value) {
        let state = value.get("state").unwrap_or(value);
        let model = state.get("model").or_else(|| state.get("currentModel"));
        let selector = match model {
            Some(Value::String(selector)) => selector.clone(),
            Some(Value::Object(model)) => {
                let provider = model
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let id = model
                    .get("id")
                    .or_else(|| model.get("modelId"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if provider.is_empty() {
                    id.to_string()
                } else {
                    format!("{provider}/{id}")
                }
            }
            _ => return,
        };
        if !selector.is_empty() {
            self.session_models.insert(tab_id.into(), selector);
        }
    }

    fn tick_autoswitch(&mut self, now: i64) {
        let local = chrono::DateTime::from_timestamp_millis(now)
            .unwrap_or_default()
            .with_timezone(&chrono::Local)
            .naive_local();
        let due = crate::reliability::due_rules(&self.autoswitch, local, !self.autoswitch_started);
        self.autoswitch_started = true;
        for id in due {
            if self.autoswitch.rules.iter().any(|rule| {
                rule.id == id && rule.kind == crate::settings::reliability::AutoSwitchKind::Schedule
            }) {
                self.autoswitch
                    .last_fired
                    .insert(id.clone(), local.format("%Y-%m-%d").to_string());
            }
            self.run_autoswitch(&id, now);
        }
    }

    fn run_autoswitch(&mut self, id: &str, now: i64) {
        let Some(rule) = self
            .autoswitch
            .rules
            .iter()
            .find(|rule| rule.id == id)
            .cloned()
        else {
            return;
        };
        let disk = omp_core::catalog::list_sessions(&self.dirs, 1000, false).unwrap_or_default();
        let live: HashMap<String, String> = self
            .tabs
            .iter()
            .map(|(tab, _wire)| {
                (
                    self.identities
                        .get(tab)
                        .cloned()
                        .unwrap_or_else(|| tab.clone()),
                    tab.clone(),
                )
            })
            .collect();
        let mut sessions = Vec::new();
        for session in disk {
            sessions.push(crate::reliability::AutoSwitchSession {
                id: session.id.clone(),
                current_model: session.model.clone(),
                running: self
                    .running
                    .get(&live.get(&session.id).cloned().unwrap_or_default())
                    .copied()
                    .unwrap_or(false),
            });
        }
        for (task_id, tab_id) in &live {
            if !sessions.iter().any(|session| &session.id == task_id) {
                sessions.push(crate::reliability::AutoSwitchSession {
                    id: task_id.clone(),
                    current_model: self.current_model(tab_id),
                    running: true,
                });
            }
        }
        let trigger = match rule.kind {
            crate::settings::reliability::AutoSwitchKind::AppStart => "app_start",
            crate::settings::reliability::AutoSwitchKind::QuotaDrain => "quota",
            crate::settings::reliability::AutoSwitchKind::Schedule => "schedule",
        };
        let plan = crate::reliability::apply_rule(&rule, trigger, &sessions, now);
        let mut switched = 0u32;
        for (task_id, selector) in plan.live_switches {
            let tab = live.get(&task_id).cloned().unwrap_or(task_id);
            match self.switch_model(&tab, &selector, None, false) {
                Ok(()) => switched += 1,
                Err(error) => self.notice(&tab, &format!("自动切换失败：{error}")),
            }
        }
        self.autoswitch.pending_models.extend(plan.pending_models);
        if let Some(log) = plan.log {
            self.autoswitch.logs.insert(0, log);
            self.autoswitch.logs.truncate(50);
        }
        if let Err(error) = crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch) {
            log::warn!("保存自动切换结果失败：{error}");
        }
        if rule.switch_primary {
            if let Ok(mut values) = crate::settings::store::load(&self.dirs) {
                values.default_model = rule.to_selector.clone();
                if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
                    log::warn!("保存默认模型失败：{error}");
                } else {
                    let _ = self
                        .updates
                        .send(Update::DefaultModelChanged(rule.to_selector.clone()));
                }
            }
        }
        if rule.kind == crate::settings::reliability::AutoSwitchKind::Schedule {
            let today = local_date(now);
            self.autoswitch.last_fired.insert(rule.id.clone(), today);
        }
        if switched > 0 || !self.autoswitch.pending_models.is_empty() {
            if let Err(error) =
                crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch)
            {
                log::warn!("保存自动切换状态失败：{error}");
            }
        }
    }

    fn alias_of(&self, task_id: &str) -> Option<String> {
        if self.tabs.contains_key(task_id) {
            return Some(task_id.into());
        }
        self.identities
            .iter()
            .find(|(_, real)| real.as_str() == task_id)
            .map(|(alias, _)| alias.clone())
    }

    fn tab_id(&self, task_id: &str) -> Option<String> {
        self.alias_of(task_id)
            .and_then(|alias| self.tabs.get(&alias).cloned())
    }

    fn refresh_catalog(&mut self, refresh: bool) -> Result<(), String> {
        let mut sessions = omp_core::catalog::list_sessions(&self.dirs, 1000, refresh)?;
        let lean = omp_core::session_lean::lean_ids(&self.dirs).unwrap_or_default();
        for session in &mut sessions {
            session.lean = lean.contains(&session.id);
        }
        if omp_core::desktop_sessions::needs_rebuild(&self.dirs) {
            let running = self.transcripts.keys().cloned().collect::<Vec<_>>();
            let _ = omp_core::desktop_sessions::enable(&self.dirs, &sessions, &running);
        }
        let paths = sessions
            .iter()
            .map(|session| session.cwd.clone())
            .collect::<Vec<_>>();
        if let Ok(mut owners) = omp_core::worktree_owners::WorktreeOwners::load(&self.dirs) {
            if owners.resolve(&self.dirs, &paths).is_ok() {
                let _ = self
                    .updates
                    .send(Update::WorktreeOwners(owners.entries().clone()));
            }
        }
        let _ = self.updates.send(Update::Sessions(sessions));
        Ok(())
    }

    fn set_run_state(&mut self, task_id: &str, running: bool, error: Option<String>) {
        self.running.insert(task_id.into(), running);
        if !running {
            if let Some(original) = self.restoring_models.take(task_id) {
                if let Err(error) =
                    self.switch_model(task_id, &original.clone(), Some(original), true)
                {
                    self.notice(task_id, &format!("恢复原模型失败：{error}"));
                }
            }
        }
        let _ = self.updates.send(Update::RunState {
            task_id: task_id.into(),
            running,
            error: error.clone(),
        });
        if let Some(real_id) = self.identities.get(task_id) {
            let _ = self.updates.send(Update::RunState {
                task_id: real_id.clone(),
                running,
                error,
            });
        }
    }

    fn set_error(&mut self, task_id: &str, error: String) {
        if let Some(transcript) = self.transcripts.get_mut(task_id) {
            transcript.last_error = Some(error);
            self.publish(task_id);
        }
    }

    fn respond_ui(
        &mut self,
        task_id: &str,
        request_id: &str,
        fields: &Value,
    ) -> Result<(), String> {
        let tab_id = self.tab_id(task_id).ok_or("会话尚未连接")?;
        let response = ui_response(request_id, fields);
        send_agent_line(
            omp_core::agent::shared_registry(),
            &tab_id,
            &response.to_string(),
        )?;
        self.approvals.remove(request_id);
        Ok(())
    }

    fn send(&mut self, task_id: &str, command_type: &str, payload: Value) -> Result<(), String> {
        self.send_request(task_id, command_type, payload)
            .map(|_| ())
    }

    fn send_request(
        &mut self,
        task_id: &str,
        command_type: &str,
        payload: Value,
    ) -> Result<String, String> {
        let tab_id = self.tab_id(task_id).ok_or("会话尚未连接")?;
        let id = format!("gpui-{}", next_id());
        let mut request = serde_json::json!({"id": id, "type": command_type});
        if let Some(fields) = payload.as_object() {
            for (key, value) in fields {
                request[key] = value.clone();
            }
        }
        send_agent_line(
            omp_core::agent::shared_registry(),
            &tab_id,
            &request.to_string(),
        )?;
        self.pending.insert(
            id.clone(),
            PendingRequest {
                tab_id,
                command: command_type.into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        Ok(id)
    }

    fn expire_requests(&mut self) {
        let now = Instant::now();
        let expired = self
            .pending
            .iter()
            .filter_map(|(id, request)| {
                (now >= request.deadline)
                    .then(|| (id.clone(), request.tab_id.clone(), request.command.clone()))
            })
            .collect::<Vec<_>>();
        for (id, tab_id, command) in expired {
            self.pending.remove(&id);
            let error = format!("请求超时：{command}（180 秒）");
            self.after_response.remove(&id);
            if let Some((tab_id, rpc_command, tag)) = self.rpc_waiters.remove(&id) {
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                let _ = self.updates.send(Update::RpcResult {
                    task_id,
                    command: rpc_command,
                    tag,
                    result: Err(error.clone()),
                });
                continue;
            }
            if let Some((task_id, _)) = self.pending_fast_mode.remove(&id) {
                let _ = self.updates.send(Update::FastMode {
                    task_id,
                    enabled: false,
                    supported: true,
                    error: Some(error.clone()),
                });
            }
            if let Some((target, _, _)) = self.pending_model_switch.remove(&id) {
                self.notice(&target, &error);
            }
            if command == "goal" {
                if let Some((_, goal)) = self
                    .pending_goals
                    .iter_mut()
                    .find(|(_, goal)| goal.request_id.as_deref() == Some(id.as_str()))
                {
                    goal.request_id = None;
                }
            }
            if command == "get_messages_page" {
                self.finish_history(&tab_id);
            }
            if matches!(command.as_str(), "prompt" | "get_messages_page" | "goal") {
                self.set_error(&tab_id, error.clone());
            }
            if command == "prompt" {
                self.set_run_state(&tab_id, false, Some(error.clone()));
                self.finish_management_run(&tab_id, false, &error);
            } else if matches!(command.as_str(), "set_model" | "set_thinking_level") {
                self.notice(&tab_id, &error);
            } else if command != "set_event_filter" {
                self.notice(&tab_id, &error);
            }
        }
    }

    fn expire_ready_tabs(&mut self) {
        let now = Instant::now();
        let expired = self
            .ready_started
            .iter()
            .filter_map(|(tab_id, started)| {
                (now.duration_since(*started) >= Duration::from_secs(180)).then(|| tab_id.clone())
            })
            .collect::<Vec<_>>();
        for tab_id in expired {
            let error = "RPC ready 超时（180 秒）".to_owned();
            omp_core::agent::stop_agent_process(omp_core::agent::shared_registry(), &tab_id);
            self.clear_task_state(&tab_id);
            self.tabs.remove(&tab_id);
            self.set_run_state(&tab_id, false, Some(error.clone()));
            self.set_error(&tab_id, error.clone());
            self.finish_management_run(&tab_id, false, &error);
            let _ = self.updates.send(Update::Closed {
                task_id: tab_id.clone(),
            });
            if let Some(real_id) = self.identities.get(&tab_id) {
                let _ = self.updates.send(Update::Closed {
                    task_id: real_id.clone(),
                });
            }
        }
    }

    fn clear_task_state(&mut self, task_id: &str) {
        let tab_id = self.tab_id(task_id).unwrap_or_else(|| task_id.to_owned());
        self.pending.retain(|_, request| request.tab_id != tab_id);
        self.pending_health.retain(|_, (tab, _)| tab != &tab_id);
        self.after_response
            .retain(|_, prompt| prompt.task_id != task_id && prompt.task_id != tab_id);
        self.pending_fast_mode
            .retain(|_, (tab, _)| tab != &task_id && tab != &tab_id);
        self.pending_model_switch
            .retain(|_, (tab, _, _)| tab != &tab_id);
        self.fast_mode_latest.remove(&tab_id);
        self.ready_started.remove(&tab_id);
        self.ready_tabs.remove(&tab_id);
        self.queued_history.remove(&tab_id);
        self.expecting_history.remove(&tab_id);
        self.history_waiters.remove(&tab_id);
        self.history_waiters.remove(task_id);
        self.history_done.remove(&tab_id);
        self.history_cursors.remove(&tab_id);
        self.restored.remove(&tab_id);
        self.goal_states.remove(&tab_id);
    }

    fn goal_task_id(&self, tab_id: &str) -> String {
        self.identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.into())
    }

    fn sync_goal_state(&mut self, tab_id: &str, value: &Value) {
        let state = value
            .get("state")
            .or_else(|| value.get("goal"))
            .unwrap_or(value);
        let task_id = self.goal_task_id(tab_id);
        self.goal_states.insert(tab_id.into(), state.clone());
        let _ = self.updates.send(Update::Goal {
            task_id,
            state: state.clone(),
        });
    }

    fn queue_or_send(&mut self, task_id: &str, payload: Value) -> Result<(), String> {
        let ready = self
            .tab_id(task_id)
            .is_some_and(|tab| self.ready_tabs.contains(&tab));
        if ready
            && (self.history_done.contains(task_id) || !self.expecting_history.contains(task_id))
        {
            self.send(task_id, "prompt", payload)?;
        } else {
            self.history_waiters
                .entry(task_id.into())
                .or_default()
                .push((task_id.into(), payload));
        }
        Ok(())
    }

    fn restore_history(&mut self, task_id: &str) -> Result<(), String> {
        self.restored.insert(task_id.into());
        self.expecting_history.insert(task_id.into());
        self.history_done.remove(task_id);
        self.history_cursors.insert(task_id.into(), None);
        let ready = self
            .tab_id(task_id)
            .is_some_and(|tab| self.ready_tabs.contains(&tab));
        if ready {
            self.request_history_page(task_id)?;
        } else {
            self.queued_history.insert(task_id.into());
        }
        Ok(())
    }

    fn request_history_page(&mut self, task_id: &str) -> Result<(), String> {
        let mut payload = serde_json::json!({"limit": 100});
        if let Some(Some(cursor)) = self.history_cursors.get(task_id) {
            payload["cursor"] = serde_json::Value::String(cursor.clone());
        }
        self.send(task_id, "get_messages_page", payload)
    }

    fn mark_ready(&mut self, tab_id: &str) {
        if !self.ready_tabs.insert(tab_id.to_owned()) {
            return;
        }
        self.ready_started.remove(tab_id);
        for (command, payload) in [
            ("get_available_models", serde_json::json!({})),
            (
                "negotiate_protocol",
                serde_json::json!({"protocolVersion": 2}),
            ),
            ("set_ask_dialog", serde_json::json!({"enabled": true})),
        ] {
            if let Err(error) = self.send(tab_id, command, payload) {
                self.notice(tab_id, &format!("RPC 初始化 {command} 失败：{error}"));
            }
        }
        if let Err(error) = self.send(tab_id, "set_event_filter", serde_json::json!({
            "events": ["agent_start", "agent_end", "turn_end", "message_start", "message_update", "message_end", "tool_execution_start", "tool_execution_update", "tool_execution_end", "session_info_update", "model_changed", "thinking_level_changed", "extension_ui_request", "prompt_result", "session_settled", "notice", "command_output", "btw_delta", "btw_record", "subagent_lifecycle", "subagent_progress", "goal_updated", "queue_update", "auto_retry_start", "auto_retry_end", "auto_compaction_start", "auto_compaction_end", "manual_compaction_start", "manual_compaction_end", "retry_fallback_applied", "retry_fallback_succeeded", "todo_auto_clear", "config_warnings_changed", "advisor_yielded", "advisor_catchup_start", "advisor_catchup_end", "ttsr_triggered"],
            "messageUpdates": "full"
        })) {
            self.notice(tab_id, &format!("事件订阅失败，已降级使用默认事件流：{error}"));
        }
        if let Err(error) = self.send(tab_id, "get_state", serde_json::json!({})) {
            self.notice(tab_id, &format!("读取会话状态失败：{error}"));
        }
        let history = std::mem::take(&mut self.queued_history);
        for task_id in history {
            if let Err(error) = self.request_history_page(&task_id) {
                self.set_error(&task_id, error);
                self.finish_history(&task_id);
            }
        }
        let waiting = std::mem::take(&mut self.history_waiters);
        for (task_id, prompts) in waiting {
            if self.history_done.contains(&task_id) || !self.expecting_history.contains(&task_id) {
                for (id, payload) in prompts {
                    if let Err(error) = self.send(&id, "prompt", payload) {
                        self.set_error(&id, error);
                    }
                }
            } else {
                self.history_waiters.insert(task_id, prompts);
            }
        }
        self.register_goal(tab_id);
    }

    fn finish_history(&mut self, task_id: &str) {
        self.history_done.insert(task_id.into());
        self.expecting_history.remove(task_id);
        if let Some(prompts) = self.history_waiters.remove(task_id) {
            for (id, payload) in prompts {
                if let Err(error) = self.send(&id, "prompt", payload) {
                    self.set_error(&id, error);
                }
            }
        }
        if self.resume_plan_tabs.remove(task_id) {
            self.inject_resume_plan(task_id);
        }
    }

    /// 上下文压缩会改写消息流；历史载入后若落盘计划已不在消息流里，作为提示注入模型。
    fn inject_resume_plan(&mut self, task_id: &str) {
        let session_id = self
            .transcripts
            .get(task_id)
            .map(|transcript| transcript.session_id.clone())
            .filter(|id| !id.is_empty())
            .or_else(|| self.identities.get(task_id).cloned())
            .unwrap_or_else(|| task_id.to_owned());
        let Ok(stored) = omp_core::session_plan::load_plan(&self.dirs, &session_id) else {
            return;
        };
        let stored = stored.trim();
        if stored.is_empty() {
            return;
        }
        let tail: String = {
            let chars = stored.chars().collect::<Vec<_>>();
            chars[chars.len().saturating_sub(80)..].iter().collect()
        };
        let present = self
            .transcripts
            .get(task_id)
            .map(|transcript| {
                omp_core::plan_detect::latest_plan_text(&transcript.messages).contains(&tail)
            })
            .unwrap_or(false);
        if present {
            return;
        }
        let note = format!(
            "以下是本会话之前保存的计划正文；请把它作为继续执行的依据（相关且未完成就继续，陈旧或不相关就忽略）：\n\n{stored}"
        );
        if let Err(error) = self.send(
            task_id,
            "prompt",
            serde_json::json!({"message": note, "streamingBehavior": "followUp"}),
        ) {
            log::warn!("注入恢复计划失败：{error}");
        }
    }

    fn restore_response(&mut self, task_id: &str, payload: &Value) {
        if !self.restored.remove(task_id) {
            return;
        }
        let messages = payload
            .get("messages")
            .and_then(Value::as_array)
            .or_else(|| {
                payload
                    .get("data")
                    .and_then(|data| data.get("messages"))
                    .and_then(Value::as_array)
            });
        if let Some(messages) = messages {
            let mut messages = messages.clone();
            let session_id = self
                .transcripts
                .get(task_id)
                .map(|transcript| transcript.session_id.clone())
                .filter(|id| !id.is_empty())
                .or_else(|| self.identities.get(task_id).cloned())
                .unwrap_or_else(|| task_id.to_owned());
            let spilled = omp_core::tool_output::spill_history_tool_outputs(
                &self.dirs,
                &session_id,
                &mut messages,
            );
            if spilled > 0 {
                log::info!("历史工具输出已落盘：{spilled} 条");
            }
            if let Some(transcript) = self.transcripts.get_mut(task_id) {
                if self
                    .history_cursors
                    .get(task_id)
                    .is_some_and(|cursor| cursor.is_some())
                {
                    transcript.prepend_messages(&messages);
                } else {
                    transcript.restore_messages(&messages);
                }
                self.publish(task_id);
            }
        }
        let next = payload
            .get("nextCursor")
            .or_else(|| payload.get("next_cursor"))
            .and_then(Value::as_str)
            .filter(|cursor| !cursor.is_empty());
        if let Some(cursor) = next {
            self.history_cursors
                .insert(task_id.into(), Some(cursor.into()));
            if let Err(error) = self.request_history_page(task_id) {
                self.set_error(task_id, error);
                self.finish_history(task_id);
            }
        } else {
            self.finish_history(task_id);
        }
    }

    fn finish_management_run(&mut self, task_id: &str, succeeded: bool, error: &str) {
        let Some(run_id) = self.management_runs.remove(task_id) else {
            return;
        };
        let session_id = self
            .identities
            .get(task_id)
            .cloned()
            .unwrap_or_else(|| task_id.into());
        if let Err(error) = crate::management::finish_schedule_run(
            &self.dirs,
            &run_id,
            &session_id,
            succeeded,
            error,
        ) {
            log::warn!("定时任务运行记录收尾失败：{error}");
        }
        let _ = self.updates.send(Update::ManagementChanged);
    }

    fn handle(&mut self, command: Command) -> Result<(), String> {
        match command {
            Command::Rpc {
                task_id,
                command,
                params,
                tag,
            } => {
                let Some(tab_id) = self.tab_id(&task_id) else {
                    let _ = self.updates.send(Update::RpcResult {
                        task_id,
                        command,
                        tag,
                        result: Err("会话尚未连接".into()),
                    });
                    return Ok(());
                };
                match self.send_request(&task_id, &command, params) {
                    Ok(id) => {
                        self.rpc_waiters.insert(id, (tab_id, command, tag));
                    }
                    Err(error) => {
                        let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                        let _ = self.updates.send(Update::RpcResult {
                            task_id,
                            command,
                            tag,
                            result: Err(error),
                        });
                    }
                }
            }
            Command::Open {
                task_id,
                cwd,
                resume,
                approval_mode,
                run_id,
                lean,
                max_cost,
            } => {
                if max_cost.is_some_and(|value| !value.is_finite() || value <= 0.0) {
                    return Err("会话费用上限必须是大于 0 的有限金额（USD）".into());
                }
                if let Some(cost) = max_cost {
                    self.max_costs.insert(task_id.clone(), cost);
                }
                if lean {
                    self.lean_tabs.insert(task_id.clone());
                }
                if let Some(run_id) = run_id {
                    self.management_runs.insert(task_id.clone(), run_id);
                }
                if let Some(mode) = &approval_mode {
                    self.session_modes.insert(task_id.clone(), mode.clone());
                }
                if self.tabs.contains_key(&task_id) || self.alias_of(&task_id).is_some() {
                    return self.restore_history(&task_id);
                }
                let session_model = omp_core::catalog::list_sessions(&self.dirs, 1000, false)
                    .ok()
                    .and_then(|sessions| sessions.into_iter().find(|session| session.id == task_id))
                    .map(|session| session.model)
                    .unwrap_or_default();
                let running = omp_core::agent::shared_registry()
                    .processes()
                    .contains_key(&task_id);
                self.tabs.insert(task_id.clone(), task_id.clone());
                self.workspaces.insert(task_id.clone(), cwd.clone());
                self.transcripts.entry(task_id.clone()).or_default();
                self.publish(&task_id);
                if running {
                    self.ready_started.insert(task_id.clone(), Instant::now());
                    self.set_run_state(&task_id, false, None);
                    return self.restore_history(&task_id);
                }
                let has_resume = !resume.is_empty();
                let result = (|| {
                    if !has_resume && !self.management_runs.contains_key(&task_id) {
                        crate::session_prompt::claim_pending_bindings(&self.dirs, &task_id, &cwd)?;
                    }
                    let pending_model = self.autoswitch.pending_models.remove(&task_id);
                    if pending_model.is_some() {
                        if let Err(error) =
                            crate::settings::store::save_autoswitch(&self.dirs, &self.autoswitch)
                        {
                            log::warn!("消费待切换模型失败：{error}");
                        }
                    }
                    let prompt = crate::session_prompt::compose_session_prompt(
                        &self.dirs,
                        &task_id,
                        &cwd,
                        has_resume || self.management_runs.contains_key(&task_id),
                    )
                    .map_err(|error| format!("读取人格/记忆配置失败：{error}"))?;
                    start_agent_process(
                        omp_core::agent::shared_registry(),
                        AgentStartOptions {
                            tab_id: task_id.clone(),
                            cwd: cwd.clone(),
                            resume: has_resume.then(|| resume),
                            model: pending_model
                                .or_else(|| self.selected_models.get(&task_id).cloned())
                                .or_else(|| (!session_model.is_empty()).then_some(session_model)),
                            approval_mode,
                            thinking: lean.then(|| "medium".to_owned()),
                            max_cost,
                            cli_flags: lean.then(|| lean_cli_flags()),
                            allowed_tools: lean.then(|| lean_allowed_tools()),
                            mcp_allowed: lean.then(Vec::new),
                            append_system_prompt: trim_lean_injections(
                                prompt.append_system_prompt.as_deref().unwrap_or_default(),
                            ),
                            guard_paths: prompt.guard_paths,
                            ..Default::default()
                        },
                        AgentObservers::default(),
                    )
                    .map(|_| ())
                })();
                match result {
                    Ok(()) => {
                        self.ready_started.insert(task_id.clone(), Instant::now());
                        self.set_run_state(&task_id, false, None);
                        self.history_done.insert(task_id.clone());
                        if has_resume {
                            self.resume_plan_tabs.insert(task_id.clone());
                            self.restore_history(&task_id)?;
                        }
                    }
                    Err(error) => {
                        self.set_run_state(&task_id, false, Some(error.clone()));
                        self.set_error(&task_id, error.clone());
                        self.finish_management_run(&task_id, false, &error);
                    }
                }
            }
            Command::Prompt {
                task_id,
                message,
                model,
                thinking,
                images,
                max_cost: _,
                steer,
            } => {
                let result: Result<(), String> = (|| {
                    self.cancel_user_task(&task_id);
                    let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接，请先打开会话")?;
                    let thinking = thinking
                        .filter(|value| !value.trim().is_empty())
                        .map(|value| match value.as_str() {
                            "低" => "low".to_string(),
                            "高" => "high".to_string(),
                            _ => "medium".to_string(),
                        });
                    let mut payload = serde_json::json!({
                        "message": message,
                        "streamingBehavior": if steer { "steer" } else { "followUp" }
                    });
                    if !images.is_empty() {
                        payload["images"] = serde_json::to_value(images)
                            .map_err(|error| format!("序列化图片失败：{error}"))?;
                    }
                    let deferred = DeferredPrompt {
                        task_id: task_id.clone(),
                        payload,
                        thinking,
                    };
                    if let Some(model) =
                        model.filter(|value| !value.trim().is_empty() && value != "默认模型")
                    {
                        let options = self.model_options.get(&tab_id).cloned().unwrap_or_default();
                        let selected = model
                            .split_once('/')
                            .map(|(provider, id)| (provider.to_string(), id.to_string()))
                            .or_else(|| options.iter().find(|(_, id)| id == &model).cloned())
                            .ok_or_else(|| format!("模型清单中找不到 {model}，请刷新模型列表"))?;
                        let id = self.send_request(
                            &task_id,
                            "set_model",
                            serde_json::json!({"provider": selected.0, "modelId": selected.1}),
                        )?;
                        self.after_response.insert(id, deferred);
                    } else if let Some(level) = deferred.thinking.clone() {
                        let id = self.send_request(
                            &task_id,
                            "set_thinking_level",
                            serde_json::json!({"level": level}),
                        )?;
                        self.after_response.insert(id, deferred);
                    } else {
                        self.queue_or_send(&task_id, deferred.payload)?;
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    self.active_turns.remove(&task_id);
                    self.set_run_state(&task_id, false, Some(error.clone()));
                    self.set_error(&task_id, error.clone());
                    self.finish_management_run(&task_id, false, &error);
                    return Err(error);
                }
            }
            Command::AbortAndPrompt {
                task_id,
                message,
                images,
            } => {
                let result: Result<(), String> = (|| {
                    self.cancel_user_task(&task_id);
                    let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接，请先打开会话")?;
                    self.active_turns.insert(tab_id);
                    let mut payload = serde_json::json!({"message": message});
                    if !images.is_empty() {
                        payload["images"] = serde_json::to_value(images)
                            .map_err(|error| format!("序列化图片失败：{error}"))?;
                    }
                    self.send(&task_id, "abort_and_prompt", payload)?;
                    Ok(())
                })();
                if let Err(error) = result {
                    if let Some(tab_id) = self.tab_id(&task_id) {
                        self.active_turns.remove(&tab_id);
                    }
                    self.set_run_state(&task_id, false, Some(error.clone()));
                    self.set_error(&task_id, error.clone());
                    self.finish_management_run(&task_id, false, &error);
                    return Err(error);
                }
            }
            Command::Stop { task_id } => {
                let Some(tab_id) = self.tab_id(&task_id) else {
                    return Ok(());
                };
                let busy = self.running.get(&tab_id).copied().unwrap_or(false)
                    || self
                        .transcripts
                        .get(&tab_id)
                        .is_some_and(|transcript| transcript.busy || transcript.awaiting_response);
                if !busy {
                    return Ok(());
                }
                self.cancel_user_task(&task_id);
                self.finish_management_run(&task_id, false, "用户停止了任务");
                let sent =
                    self.send(&tab_id, "abort_and_restore_queue", serde_json::json!({}));
                let _ = self.send(&tab_id, "abort_bash", serde_json::json!({}));
                // 正常路径等 abort_and_restore_queue 应答恢复服务端队列后再转空闲，
                // 否则 Workbench 会在恢复队列到达前抢跑本地队列。
                if sent.is_err() {
                    self.set_run_state(&tab_id, false, None);
                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                        transcript.busy = false;
                        transcript.awaiting_response = false;
                    }
                    self.publish(&tab_id);
                }
            }
            Command::Shutdown { task_id } => {
                self.cancel_user_task(&task_id);
                self.finish_management_run(&task_id, false, "用户停止了任务");
                let _ = self.send(&task_id, "abort", serde_json::json!({}));
                let _ = self.send(&task_id, "abort_bash", serde_json::json!({}));
                self.active_turns.remove(&task_id);
                self.clear_task_state(&task_id);
                self.resume_plan_tabs.remove(&task_id);
                omp_core::agent::stop_agent_process_graceful(
                    omp_core::agent::shared_registry(),
                    &task_id,
                );
                self.set_run_state(&task_id, false, None);
                if let Some(transcript) = self.transcripts.get_mut(&task_id) {
                    transcript.busy = false;
                    transcript.awaiting_response = false;
                }
                self.publish(&task_id);
            }
            Command::Rename { task_id, name } => {
                self.send(
                    &task_id,
                    "set_session_name",
                    serde_json::json!({"name": name}),
                )?;
            }
            Command::Refresh { task_id } => {
                self.restored.insert(task_id.clone());
                self.send(
                    &task_id,
                    "get_messages_page",
                    serde_json::json!({"limit": 100}),
                )?;
            }
            Command::LoadCatalog => self.refresh_catalog(false)?,
            Command::RespondUi {
                task_id,
                request_id,
                fields,
            } => self.respond_ui(&task_id, &request_id, &fields)?,
            Command::CancelUi {
                task_id,
                request_id,
            } => {
                self.respond_ui(
                    &task_id,
                    &request_id,
                    &serde_json::json!({"cancelled": true}),
                )?;
            }
            Command::SetMode { task_id, mode } => {
                let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接")?;
                omp_core::approval_overlay::set_approval_mode(&tab_id, &mode)?;
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                self.session_modes.insert(task_id, mode);
            }
            Command::SyncReliability {
                settings,
                autoswitch,
            } => {
                if self.reliability != settings || self.autoswitch != autoswitch {
                    self.model_choice_stats = settings.model_choice_stats.clone();
                    self.reliability = settings;
                    self.autoswitch = autoswitch;
                    for state in self.retry_states.values_mut() {
                        state.settings_disabled(&self.reliability);
                    }
                }
            }
            Command::RecordModelChoice(selector) => {
                let now = crate::workbench::now_ms();
                let (count, last) = self.model_choice_stats.entry(selector.clone()).or_default();
                *count += 1;
                *last = now;
                self.reliability.model_choice_stats = self.model_choice_stats.clone();
                if let Ok(mut values) = crate::settings::store::load(&self.dirs) {
                    values.reliability.model_choice_stats = self.model_choice_stats.clone();
                    if let Err(error) = crate::settings::store::save(&self.dirs, &values) {
                        log::warn!("保存模型选择统计失败：{error}");
                    }
                }
            }
            Command::RunAutoSwitch(id) => {
                self.run_autoswitch(&id, crate::workbench::now_ms());
            }
            Command::Goal { task_id, op } => {
                if !matches!(op.as_str(), "get" | "pause" | "resume" | "drop") {
                    return Err(format!("不支持的目标操作：{op}"));
                }
                self.send(&task_id, "goal", serde_json::json!({"op": op}))?;
            }
            Command::SetModel {
                task_id,
                selector,
                thinking,
            } => {
                let level = thinking.filter(|value| !value.trim().is_empty());
                self.selected_models
                    .insert(task_id.clone(), selector.clone());
                self.handle(Command::RecordModelChoice(selector.clone()))?;
                let Some(tab_id) = self.tab_id(&task_id) else {
                    return Ok(());
                };
                if let Err(error) = self.switch_model(&tab_id, &selector, None, false) {
                    self.set_error(&tab_id, format!("切换模型失败：{error}"));
                    return Err(format!("切换模型失败：{error}"));
                }
                if let Some(level) = level {
                    let level = match level.as_str() {
                        "关闭" => "off",
                        "低" => "low",
                        "高" => "high",
                        other => other,
                    };
                    if let Err(error) = self.send(
                        &task_id,
                        "set_thinking_level",
                        serde_json::json!({"level": level}),
                    ) {
                        self.set_error(&tab_id, format!("切换思考等级失败：{error}"));
                        return Err(format!("切换思考等级失败：{error}"));
                    }
                }
            }
            Command::SetFastMode { task_id, enabled } => {
                let tab_id = self.tab_id(&task_id).ok_or("会话尚未连接")?;
                let request_id = self.send_request(
                    &tab_id,
                    "set_fast_mode",
                    serde_json::json!({"enabled": enabled}),
                )?;
                self.fast_mode_latest
                    .insert(tab_id.clone(), request_id.clone());
                let task_id = self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                self.pending_fast_mode
                    .insert(request_id, (task_id, enabled));
            }
        }
        Ok(())
    }

    fn publish(&mut self, task_id: &str) {
        let Some((plan, key)) = self.transcripts.get(task_id).map(|transcript| {
            let plan = omp_core::plan_detect::latest_plan_text(&transcript.messages);
            let key = if !transcript.session_id.is_empty() {
                transcript.session_id.clone()
            } else {
                self.identities
                    .get(task_id)
                    .cloned()
                    .unwrap_or_else(|| task_id.to_owned())
            };
            (plan, key)
        }) else {
            return;
        };
        if !plan.trim().is_empty()
            && self
                .saved_plans
                .get(task_id)
                .is_none_or(|(saved_key, saved)| saved_key != &key || saved != &plan)
        {
            match omp_core::session_plan::save_plan(&self.dirs, &key, &plan) {
                Ok(()) => {
                    self.saved_plans.insert(task_id.to_owned(), (key, plan));
                }
                Err(error) => log::warn!("保存会话计划失败：{error}"),
            }
        }
        if let Some(transcript) = self.transcripts.get(task_id) {
            let _ = self.updates.send(Update::Transcript {
                task_id: task_id.into(),
                transcript: transcript.clone(),
            });
            if let Some(real_id) = self.identities.get(task_id) {
                let _ = self.updates.send(Update::Transcript {
                    task_id: real_id.clone(),
                    transcript: transcript.clone(),
                });
            }
        }
    }

    fn register_goal(&mut self, tab_id: &str) {
        let real_id = self.identities.get(tab_id).cloned();
        let Some(real_id) = real_id else {
            return;
        };
        if self.pending_goals.contains_key(tab_id) {
            if self.pending_goals[tab_id].request_id.is_none() {
                self.send_pending_goal(tab_id);
            }
            return;
        }
        let Some((path, goal)) = [tab_id, real_id.as_str()].into_iter().find_map(|session| {
            let path = self
                .dirs
                .data_dir()
                .join("ompdesktop/goals")
                .join(format!("{session}.json"));
            let bytes = std::fs::read(&path).ok()?;
            let goal = serde_json::from_slice::<Value>(&bytes).ok()?;
            Some((path, goal))
        }) else {
            return;
        };
        let Some(mut payload) = goal.as_object().cloned() else {
            return;
        };
        if let Some(budget) = payload.remove("tokenBudget") {
            payload.insert("token_budget".into(), budget);
        }
        payload.insert("op".into(), Value::String("create".into()));
        self.pending_goals.insert(
            tab_id.into(),
            PendingGoal {
                payload: Value::Object(payload),
                path,
                request_id: None,
            },
        );
        self.send_pending_goal(tab_id);
    }

    fn send_pending_goal(&mut self, tab_id: &str) {
        let Some(goal) = self.pending_goals.get(tab_id) else {
            return;
        };
        let payload = goal.payload.clone();
        if !self.ready_tabs.contains(tab_id) {
            return;
        }
        match self.send_request(tab_id, "goal", payload) {
            Ok(request_id) => {
                if let Some(goal) = self.pending_goals.get_mut(tab_id) {
                    goal.request_id = Some(request_id);
                }
            }
            Err(error) => self.set_error(tab_id, format!("登记会话目标失败：{error}")),
        }
    }

    fn retain_goal(&mut self, tab_id: &str) {
        let Some(goal) = self.pending_goals.remove(tab_id) else {
            return;
        };
        let bytes = match serde_json::to_vec(&goal.payload) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::warn!("序列化会话目标失败：{error}");
                return;
            }
        };
        if let Err(error) = omp_core::file_storage::atomic_write(&goal.path, &bytes) {
            log::warn!("保留会话目标失败：{error}");
        }
    }

    fn session_created(&mut self, tab_id: &str, value: &Value) {
        let Some(real_id) = session_id_from_state(value) else {
            return;
        };
        if real_id.is_empty() || real_id == tab_id {
            return;
        }
        self.identities.insert(tab_id.into(), real_id.clone());
        if self.lean_tabs.contains(tab_id) {
            if let Err(error) =
                omp_core::session_lean::set_lean(&self.dirs, &[real_id.clone()], true)
            {
                self.set_error(tab_id, format!("登记简洁模式失败：{error}"));
            }
        }
        if let Err(error) =
            crate::session_prompt::migrate_session_bindings(&self.dirs, tab_id, &real_id)
        {
            self.set_error(tab_id, format!("迁移人格/记忆绑定失败：{error}"));
        }
        let file = session_file_from_state(value).unwrap_or_default();
        if !file.is_empty() {
            if let Err(error) = omp_core::desktop_sessions::mark(&self.dirs, &[file.clone()]) {
                log::warn!("登记桌面会话来源失败：{error}");
            }
        }
        let title = value
            .get("sessionName")
            .or_else(|| value.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("新会话");
        let lean = self.lean_tabs.contains(tab_id);
        let session = SessionMeta {
            id: real_id.into(),
            title: title.into(),
            cwd: self.workspaces.get(tab_id).cloned().unwrap_or_default(),
            file,
            owned: true,
            lean,
            ..Default::default()
        };
        self.register_goal(tab_id);
        let _ = self.updates.send(Update::SessionCreated {
            task_id: tab_id.into(),
            session,
        });
        self.sync_fast_mode_state(tab_id, value);
    }

    fn sync_fast_mode_state(&mut self, tab_id: &str, value: &Value) {
        let state = value.get("state").unwrap_or(value);
        let Some(enabled) = state
            .get("fastModeEnabled")
            .or_else(|| state.get("fastMode"))
            .and_then(Value::as_bool)
        else {
            return;
        };
        let task_id = self
            .identities
            .get(tab_id)
            .cloned()
            .unwrap_or_else(|| tab_id.into());
        let _ = self.updates.send(Update::FastMode {
            task_id,
            enabled,
            supported: state.get("fastModeSupported").and_then(Value::as_bool) == Some(true),
            error: None,
        });
    }

    fn apply_event(&mut self, event: omp_core::host::Event) {
        match event {
            omp_core::host::Event::Frame { tab_id, frame } => {
                let Ok(mut value) = serde_json::from_str::<Value>(&frame) else {
                    return;
                };
                let kind = value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if let Some(id) = value.get("id").and_then(Value::as_str) {
                    if let Some(request) = self.pending.remove(id) {
                        let command = request.command;
                        if let Some((tab_id, rpc_command, tag)) = self.rpc_waiters.remove(id) {
                            let task_id = self.identities.get(&tab_id).cloned().unwrap_or(tab_id);
                            let result = if response_failed(&value) {
                                Err(response_error(&value, "请求失败"))
                            } else {
                                Ok(value
                                    .get("payload")
                                    .or_else(|| value.get("data"))
                                    .cloned()
                                    .unwrap_or_else(|| value.clone()))
                            };
                            let _ = self.updates.send(Update::RpcResult {
                                task_id,
                                command: rpc_command,
                                tag,
                                result,
                            });
                            return;
                        }
                        if kind == "response" {
                            if command == "abort_and_restore_queue" {
                                let task_id = self
                                    .identities
                                    .get(&tab_id)
                                    .cloned()
                                    .unwrap_or_else(|| tab_id.clone());
                                if response_failed(&value) {
                                    let _ = self.send(&tab_id, "abort", serde_json::json!({}));
                                    let _ =
                                        self.send(&tab_id, "abort_bash", serde_json::json!({}));
                                    let _ = self.updates.send(Update::QueueRestored {
                                        task_id: task_id.clone(),
                                        steering: Vec::new(),
                                        follow_up: Vec::new(),
                                    });
                                    self.notice(&tab_id, "恢复队列失败，已改用兼容中止");
                                } else {
                                    let payload = value
                                        .get("payload")
                                        .or_else(|| value.get("data"))
                                        .unwrap_or(&value);
                                    let steering = prompt_texts(payload, &["steering"]);
                                    let follow_up =
                                        prompt_texts(payload, &["followUp", "follow_up"]);
                                    let _ = self.updates.send(Update::QueueRestored {
                                        task_id: task_id.clone(),
                                        steering,
                                        follow_up,
                                    });
                                }
                                self.set_run_state(&tab_id, false, None);
                                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                    transcript.busy = false;
                                    transcript.awaiting_response = false;
                                }
                                self.publish(&tab_id);
                            }
                            if command == "goal" {
                                self.sync_goal_state(
                                    &tab_id,
                                    value
                                        .get("payload")
                                        .or_else(|| value.get("data"))
                                        .unwrap_or(&value),
                                );
                                if let Some((goal_tab, _)) = self
                                    .pending_goals
                                    .iter()
                                    .find(|(_, goal)| goal.request_id.as_deref() == Some(id))
                                {
                                    let goal_tab = goal_tab.clone();
                                    if response_succeeded(&value) {
                                        if let Some(goal) = self.pending_goals.remove(&goal_tab) {
                                            if let Err(error) = std::fs::remove_file(&goal.path) {
                                                log::warn!("清理已登记目标文件失败：{error}");
                                            }
                                        }
                                    } else {
                                        let error = response_error(&value, "创建会话目标失败");
                                        self.retain_goal(&goal_tab);
                                        self.set_error(&goal_tab, error.clone());
                                        self.set_run_state(&goal_tab, false, Some(error));
                                    }
                                }
                            }
                            if command == "get_messages_page" {
                                if let Some(payload) =
                                    value.get("payload").or_else(|| value.get("data"))
                                {
                                    self.restore_response(&tab_id, payload);
                                }
                            }
                            if command == "get_state" {
                                if let Some(payload) =
                                    value.get("payload").or_else(|| value.get("data"))
                                {
                                    self.sync_model_state(&tab_id, payload);
                                    self.session_created(&tab_id, payload);
                                }
                            }
                            if command == "set_model" {
                                if let Some((target_tab, recovery, restoring)) =
                                    self.pending_model_switch.remove(id)
                                {
                                    if response_succeeded(&value) {
                                        let selector = value
                                            .get("model")
                                            .or_else(|| value.get("selector"))
                                            .and_then(Value::as_str)
                                            .map(str::to_owned)
                                            .unwrap_or_default();
                                        if !selector.is_empty() {
                                            self.session_models
                                                .insert(target_tab.clone(), selector.clone());
                                        }
                                        if let Some(state) = self.retry_states.get_mut(&target_tab)
                                        {
                                            state.model_switched();
                                        }
                                        if let Some(original) = recovery {
                                            let state = self
                                                .retry_states
                                                .entry(target_tab.clone())
                                                .or_default();
                                            if restoring {
                                                state.fallback_recovery = None;
                                                let _ = self.send(&target_tab, "prompt", serde_json::json!({"message": "/retry", "streamingBehavior": "followUp"}));
                                                self.notice(
                                                    &target_tab,
                                                    &format!("已切回原模型 {original}"),
                                                );
                                            } else {
                                                state.schedule_recovery(
                                                    &original,
                                                    crate::workbench::now_ms(),
                                                    &self.reliability,
                                                );
                                            }
                                        }
                                    } else {
                                        let error = value
                                            .get("error")
                                            .and_then(Value::as_str)
                                            .unwrap_or("切换模型失败");
                                        self.notice(&target_tab, error);
                                    }
                                }
                            }
                            if command == "set_fast_mode"
                                && self.fast_mode_latest.get(&tab_id).map(String::as_str)
                                    == Some(id)
                            {
                                if let Some((task_id, enabled)) = self.pending_fast_mode.remove(id)
                                {
                                    self.fast_mode_latest.remove(&tab_id);
                                    let task_id =
                                        self.identities.get(&tab_id).cloned().unwrap_or(task_id);
                                    let error = if response_succeeded(&value) {
                                        None
                                    } else {
                                        Some(
                                            value
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("极速模式切换失败")
                                                .to_string(),
                                        )
                                    };
                                    let _ = self.updates.send(Update::FastMode {
                                        task_id,
                                        enabled: error.is_none() && enabled,
                                        supported: true,
                                        error,
                                    });
                                }
                            }
                            if command == "get_available_models" {
                                if let Some(payload) =
                                    value.get("payload").or_else(|| value.get("data"))
                                {
                                    if let Some(models) =
                                        payload.get("models").and_then(Value::as_array)
                                    {
                                        let mut options = Vec::new();
                                        let mut thinking = HashMap::new();
                                        for model in models {
                                            let id = model
                                                .get("id")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default();
                                            let provider = model
                                                .get("provider")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default();
                                            if !id.is_empty() && !provider.is_empty() {
                                                let selector = format!("{provider}/{id}");
                                                let levels = model
                                                    .get("thinking")
                                                    .and_then(Value::as_object)
                                                    .and_then(|spec| spec.get("efforts"))
                                                    .and_then(Value::as_array)
                                                    .into_iter()
                                                    .flatten()
                                                    .filter_map(Value::as_str)
                                                    .map(|level| {
                                                        match level {
                                                            "off" => "关闭",
                                                            "minimal" => "低",
                                                            "low" => "低",
                                                            "medium" => "中",
                                                            "high" => "高",
                                                            "xhigh" => "高",
                                                            "max" => "高",
                                                            other => other,
                                                        }
                                                        .to_owned()
                                                    })
                                                    .collect::<Vec<_>>();
                                                thinking.insert(selector, levels);
                                                options.push((provider.into(), id.into()));
                                            }
                                        }
                                        self.model_options.insert(tab_id.clone(), options.clone());
                                        let _ = self.updates.send(Update::Models {
                                            task_id: tab_id.clone(),
                                            models: options,
                                            thinking: thinking.clone(),
                                        });
                                        if let Some(real_id) = self.identities.get(&tab_id) {
                                            let _ = self.updates.send(Update::Models {
                                                task_id: real_id.clone(),
                                                models: self.model_options[&tab_id].clone(),
                                                thinking: thinking.clone(),
                                            });
                                        }
                                    }
                                }
                            }
                            if let Some(mut deferred) = self.after_response.remove(id) {
                                let failed = response_failed(&value);
                                if failed {
                                    let error = response_error(&value, "切换模型或思考等级失败");
                                    self.set_error(&deferred.task_id, error.clone());
                                    self.set_run_state(&deferred.task_id, false, Some(error));
                                } else if let Some(level) = deferred.thinking.take() {
                                    match self.send_request(
                                        &deferred.task_id,
                                        "set_thinking_level",
                                        serde_json::json!({"level": level}),
                                    ) {
                                        Ok(id) => {
                                            self.after_response.insert(id, deferred);
                                        }
                                        Err(error) => self.set_error(&deferred.task_id, error),
                                    }
                                } else if let Err(error) =
                                    self.queue_or_send(&deferred.task_id, deferred.payload)
                                {
                                    self.set_error(&deferred.task_id, error);
                                }
                            }
                            if response_failed(&value) {
                                let error = response_error(&value, "请求失败");
                                if command == "abort_and_restore_queue" {
                                    // 已在上方按成功/失败分别处理并回传队列。
                                } else if matches!(
                                    command.as_str(),
                                    "set_event_filter"
                                        | "get_available_models"
                                        | "negotiate_protocol"
                                        | "set_ask_dialog"
                                        | "get_state"
                                ) {
                                    self.notice(
                                        &tab_id,
                                        &format!("RPC 初始化 {command} 失败，已降级：{error}"),
                                    );
                                } else {
                                    self.set_error(&tab_id, error.clone());
                                }
                                if command == "get_messages_page" {
                                    self.finish_history(&tab_id);
                                }
                                if command == "prompt" {
                                    if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                                        transcript.busy = false;
                                        transcript.awaiting_response = false;
                                        self.publish(&tab_id);
                                    }
                                    self.active_turns.remove(&tab_id);
                                    self.set_run_state(&tab_id, false, Some(error.clone()));
                                    self.finish_management_run(&tab_id, false, &error);
                                }
                            }
                        }
                    }
                }
                if matches!(
                    kind.as_str(),
                    "btw_delta" | "btw_record" | "subagent_lifecycle" | "subagent_progress"
                ) {
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = self.updates.send(Update::Frame {
                        task_id,
                        frame: value.clone(),
                    });
                }
                if kind == "session_info_update" {
                    self.sync_model_state(&tab_id, &value);
                    self.session_created(&tab_id, &value);
                }
                if kind == "model_changed" {
                    self.sync_model_state(&tab_id, &value);
                }
                if kind == "extension_ui_request" {
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let request_id = value
                        .get("id")
                        .or_else(|| value.get("requestId"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if request_id.is_empty() {
                        return;
                    }
                    let method = value
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let yolo = self.session_modes.get(&tab_id).map(String::as_str) == Some("yolo")
                        || self
                            .identities
                            .get(&tab_id)
                            .and_then(|id| self.session_modes.get(id))
                            .map(String::as_str)
                            == Some("yolo");
                    if yolo {
                        let fields = match method {
                            "ask" => crate::workbench::automatic_ask_fields(&value),
                            "form" => crate::workbench::automatic_form_fields(&value),
                            _ => None,
                        };
                        if let Some(fields) = fields {
                            let _ = self.respond_ui(&tab_id, &request_id, &fields);
                            return;
                        }
                    }
                    if matches!(method, "setStatus" | "setWidget") {
                        let _ = self.respond_ui(&tab_id, &request_id, &serde_json::json!({}));
                        return;
                    }
                    if matches!(method, "notify" | "open_url") {
                        let fields = if method == "notify" {
                            serde_json::json!({"confirmed": true})
                        } else {
                            if let Some(url) = value.get("url").and_then(Value::as_str) {
                                if url.starts_with("https://") || url.starts_with("http://") {
                                    let _ = std::process::Command::new("explorer").arg(url).spawn();
                                }
                            }
                            serde_json::json!({"confirmed": true})
                        };
                        let _ = self.respond_ui(&tab_id, &request_id, &fields);
                        return;
                    }
                    self.approvals.insert(
                        request_id.clone(),
                        PendingApproval {
                            task_id: task_id.clone(),
                            request: value.clone(),
                        },
                    );
                    let _ = self.updates.send(Update::Approval {
                        task_id,
                        request: value,
                    });
                    return;
                }
                if kind == "ready" {
                    self.mark_ready(&tab_id);
                    return;
                }
                if kind == "goal_updated" {
                    self.sync_goal_state(
                        &tab_id,
                        value
                            .get("payload")
                            .or_else(|| value.get("data"))
                            .unwrap_or(&value),
                    );
                }
                if kind == "tool_execution_end" {
                    let session_id = self
                        .transcripts
                        .get(&tab_id)
                        .map(|transcript| transcript.session_id.clone())
                        .filter(|id| !id.is_empty())
                        .or_else(|| self.identities.get(&tab_id).cloned())
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = omp_core::tool_output::spill_frame_tool_output(
                        &self.dirs,
                        &session_id,
                        &mut value,
                    );
                }
                let terminal = kind != "agent_end"
                    || (value.get("awaitingAsyncWork").and_then(Value::as_bool) != Some(true)
                        && value.get("isTerminal").and_then(Value::as_bool) != Some(false));
                let restoring_history =
                    self.restored.contains(&tab_id) || self.expecting_history.contains(&tab_id);
                if kind == "agent_start" && !restoring_history {
                    self.active_turns.insert(tab_id.clone());
                }
                if matches!(kind.as_str(), "agent_start" | "agent_end") {
                    self.set_run_state(&tab_id, kind == "agent_start" || !terminal, None);
                }
                if kind == "agent_end"
                    && terminal
                    && !restoring_history
                    && self.active_turns.remove(&tab_id)
                {
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let _ = self.updates.send(Update::TurnFinished { task_id });
                }
                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                    transcript.apply_frame(&value);
                    self.publish(&tab_id);
                }
                if kind == "agent_end" && terminal && !restoring_history {
                    let task_id = self
                        .identities
                        .get(&tab_id)
                        .cloned()
                        .unwrap_or_else(|| tab_id.clone());
                    let snapshot = self.transcripts.get(&tab_id).cloned().unwrap_or_default();
                    let failed = snapshot.last_error.is_some()
                        || snapshot
                            .last_stop_reason
                            .as_deref()
                            .is_some_and(|reason| matches!(reason, "error" | "aborted" | "failed"));
                    let code = snapshot.last_error_status.unwrap_or(0);
                    let error_text = snapshot.last_error.clone().unwrap_or_default();
                    let failure_at = snapshot
                        .last_failure_at
                        .unwrap_or_else(crate::workbench::now_ms);
                    let settings = self.reliability.clone();
                    let available = self.model_candidates(&tab_id);
                    let current = self.current_model(&tab_id);
                    let state = self.retry_states.entry(tab_id.clone()).or_default();
                    if failed {
                        let actions = state.on_turn_finished(
                            true,
                            true,
                            code,
                            &error_text,
                            failure_at,
                            &current,
                            &available,
                            crate::workbench::now_ms(),
                            &settings,
                        );
                        for action in actions {
                            self.apply_reliability_action(&tab_id, action);
                        }
                    } else {
                        state.on_turn_finished(
                            false,
                            true,
                            0,
                            "",
                            0,
                            &current,
                            &available,
                            crate::workbench::now_ms(),
                            &settings,
                        );
                        if let Some(turn_key) =
                            crate::reliability::detect_empty_turn(&snapshot.messages)
                        {
                            let actions =
                                state.on_empty_turn(&turn_key, settings.empty_turn_resume_enabled);
                            for action in actions {
                                self.apply_reliability_action(&tab_id, action);
                            }
                        }
                    }
                    self.finish_management_run(&tab_id, !failed, &error_text);
                    let _ = task_id;
                }
            }
            omp_core::host::Event::Exit {
                tab_id,
                code,
                detail,
            } => {
                self.tabs.remove(&tab_id);
                self.clear_task_state(&tab_id);
                self.goal_states.remove(&tab_id);
                self.restoring_models.remove(&tab_id);
                self.resume_plan_tabs.remove(&tab_id);
                self.session_modes.remove(&tab_id);
                self.finish_management_run(&tab_id, false, "会话进程提前退出");
                self.running.insert(tab_id.clone(), false);
                self.active_turns.remove(&tab_id);
                self.restored.remove(&tab_id);
                self.expecting_history.remove(&tab_id);
                self.approvals
                    .retain(|_, request| request.task_id != tab_id);
                self.lean_tabs.remove(&tab_id);
                self.pending_goals.remove(&tab_id);
                self.max_costs.remove(&tab_id);
                if let Some(transcript) = self.transcripts.get_mut(&tab_id) {
                    transcript.busy = false;
                    transcript.awaiting_response = false;
                    transcript.last_error =
                        detail.or_else(|| code.map(|code| format!("omp 退出（{code}）")));
                    self.publish(&tab_id);
                }
                let _ = self.updates.send(Update::Closed {
                    task_id: tab_id.clone(),
                });
                if let Some(real_id) = self.identities.get(&tab_id) {
                    let _ = self.updates.send(Update::Closed {
                        task_id: real_id.clone(),
                    });
                }
                if self.refresh_catalog(true).is_err() {
                    let _ = self.refresh_catalog(false);
                }
            }
            _ => {}
        }
    }
}

pub(crate) const LEAN_CLI_FLAGS: &[&str] = &["--no-skills", "--no-extensions", "--no-lsp"];

pub(crate) fn lean_cli_flags() -> Vec<String> {
    LEAN_CLI_FLAGS
        .iter()
        .map(|flag| (*flag).to_owned())
        .collect()
}

pub(crate) fn lean_allowed_tools() -> Vec<String> {
    ["read", "edit", "write", "bash", "grep", "glob"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// The current GPUI injector only adds persona/memory/guardrail text; named desktop segments are omitted.
pub(crate) fn trim_lean_injections(text: &str) -> Option<String> {
    let mut kept = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let desktop_segment = ["[askTool]", "[challengeGate]"]
            .iter()
            .any(|marker| trimmed.starts_with(marker));
        if !desktop_segment {
            kept.push(line);
        }
    }
    let text = kept.join("\n");
    (!text.trim().is_empty()).then_some(text)
}

pub struct SessionActor {
    commands: Option<Sender<Command>>,
    updates: Receiver<Update>,
    worker: Option<thread::JoinHandle<()>>,
}

impl SessionActor {
    pub fn new(dirs: omp_core::host::AppDirs) -> Self {
        events::install();
        let (command_tx, command_rx) = mpsc::channel();
        let (update_tx, update_rx) = mpsc::channel();
        let worker = thread::spawn(move || Actor::new(dirs, command_rx, update_tx).run());
        let actor = Self {
            commands: Some(command_tx),
            updates: update_rx,
            worker: Some(worker),
        };
        if let Some(commands) = &actor.commands {
            let _ = commands.send(Command::LoadCatalog);
        }
        actor
    }

    pub fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    pub fn drain(&self) -> Vec<Update> {
        self.updates.try_iter().collect()
    }
}

impl Drop for SessionActor {
    fn drop(&mut self) {
        drop(self.commands.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn ui_response(request_id: &str, fields: &Value) -> String {
    let mut response = serde_json::json!({"type": "extension_ui_response", "id": request_id});
    if let Some(values) = fields.as_object() {
        for (key, value) in values {
            response[key] = value.clone();
        }
    }
    response.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor_with_updates() -> (
        Actor,
        omp_core::host::AppDirs,
        tempfile::TempDir,
        Receiver<Update>,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let (_commands, commands) = mpsc::channel();
        let (updates, receiver) = mpsc::channel();
        assert!(omp_core::app_state::initialize(&dirs));
        (
            Actor::new(dirs.clone(), commands, updates),
            dirs,
            temp,
            receiver,
        )
    }

    fn actor() -> (Actor, omp_core::host::AppDirs, tempfile::TempDir) {
        let (actor, dirs, temp, _) = actor_with_updates();
        (actor, dirs, temp)
    }

    #[test]
    fn user_stop_cancels_pending_model_recovery() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-recovery";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .retry_states
            .insert(tab_id.into(), crate::reliability::RetryState::default());
        actor.restoring_models.insert(tab_id.into());
        actor.cancel_user_task(tab_id);
        assert!(!actor.restoring_models.contains(tab_id));
        assert!(actor.retry_states[tab_id].fallback_recovery.is_none());
        assert_eq!(actor.retry_states[tab_id].generation, 1);
    }

    #[test]
    fn abort_and_restore_queue_restores_before_going_idle() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-stop";
        let real_id = "real-stop";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.identities.insert(tab_id.into(), real_id.into());
        actor.running.insert(tab_id.into(), true);
        let mut transcript = Transcript::default();
        transcript.busy = true;
        transcript.awaiting_response = true;
        actor.transcripts.insert(tab_id.into(), transcript);
        actor.pending.insert(
            "stop-1".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "abort_and_restore_queue".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id": "stop-1",
                "type": "response",
                "success": true,
                "payload": {"steering": ["插队"], "followUp": ["后续一", "后续二"]}
            }),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(
            matches!(
                updates.first(),
                Some(Update::QueueRestored { task_id, steering, follow_up })
                    if task_id == real_id
                        && steering == &vec!["插队".to_string()]
                        && follow_up == &vec!["后续一".to_string(), "后续二".to_string()]
            ),
            "队列恢复必须先于空闲状态: {updates:?}"
        );
        assert_eq!(actor.running.get(tab_id), Some(&false));
        let transcript = &actor.transcripts[tab_id];
        assert!(!transcript.busy && !transcript.awaiting_response);
        assert!(
            updates.iter().any(|update| matches!(update, Update::RunState { task_id, running: false, .. } if task_id == real_id)),
            "应转空闲: {updates:?}"
        );
    }

    #[test]
    fn fast_mode_ack_only_applies_to_the_latest_request() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-fast";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        for (request, enabled) in [("fast-1", true), ("fast-2", false)] {
            actor.pending.insert(
                request.into(),
                PendingRequest {
                    tab_id: tab_id.to_string(),
                    command: "set_fast_mode".into(),
                    deadline: Instant::now() + Duration::from_secs(180),
                },
            );
            actor
                .pending_fast_mode
                .insert(request.into(), (tab_id.into(), enabled));
            actor.fast_mode_latest.insert(tab_id.into(), request.into());
        }
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-1", "type": "response", "ok": true}),
        );
        assert!(updates.try_iter().next().is_none());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-2", "type": "response", "ok": false, "error": "不支持"}),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert_eq!(updates.len(), 1);
        assert!(
            matches!(&updates[0], Update::FastMode { task_id, enabled: false, supported: true, error: Some(error) }
            if task_id == tab_id && error == "不支持")
        );
    }

    #[test]
    fn fast_mode_ack_follows_the_wire_alias_after_session_id_migration() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-alias";
        let real_id = "real-session";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.identities.insert(tab_id.into(), real_id.into());
        actor.pending.insert(
            "fast-1".into(),
            PendingRequest {
                tab_id: tab_id.to_string(),
                command: "set_fast_mode".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor
            .pending_fast_mode
            .insert("fast-1".into(), (tab_id.into(), true));
        actor
            .fast_mode_latest
            .insert(tab_id.into(), "fast-1".into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id": "fast-1", "type": "response", "ok": true}),
        );
        let updates: Vec<_> = updates.try_iter().collect();
        assert!(
            matches!(&updates[0], Update::FastMode { task_id, enabled: true, supported: true, error: None }
            if task_id == real_id)
        );
    }

    #[test]
    fn request_carries_rpc_id_type_and_payload() {
        let request = serde_json::json!({"id":"ui-1","type":"prompt","message":"你好","streamingBehavior":"followUp"});
        assert_eq!(request["type"], "prompt");
        assert_eq!(request["message"], "你好");
        assert_eq!(request["streamingBehavior"], "followUp");
    }

    #[test]
    fn session_state_accepts_id_file_and_wrapped_payload() {
        assert_eq!(
            session_id_from_state(&serde_json::json!({"sessionId": "real-1"})).as_deref(),
            Some("real-1")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({"state": {"sessionId": "real-2"}}))
                .as_deref(),
            Some("real-2")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({"sessionFile": "/tmp/real-3.jsonl"}))
                .as_deref(),
            Some("real-3")
        );
        assert_eq!(
            session_id_from_state(
                &serde_json::json!({"state": {"sessionFile": "/tmp/real-4.jsonl"}})
            )
            .as_deref(),
            Some("real-4")
        );
        assert_eq!(
            session_id_from_state(&serde_json::json!({
                "sessionFile": "C:/sessions/2026-12-20T02-59-00-000Z_real-5.jsonl"
            }))
            .as_deref(),
            Some("real-5")
        );
        assert_eq!(session_id_from_state(&serde_json::json!({})), None);
    }

    #[test]
    fn rpc_response_accepts_legacy_and_current_success_fields() {
        assert!(response_succeeded(&serde_json::json!({"ok": true})));
        assert!(response_succeeded(&serde_json::json!({"success": true})));
        assert!(!response_succeeded(&serde_json::json!({"ok": false})));
        assert!(!response_succeeded(&serde_json::json!({"success": false})));
        assert!(!response_succeeded(&serde_json::json!({})));

        let (mut actor, _dirs, _temp) = actor();
        actor.pending.insert(
            "filter-1".into(),
            PendingRequest {
                tab_id: "gpui-new-ready".into(),
                command: "set_event_filter".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        actor.apply_event(omp_core::host::Event::Frame {
            tab_id: "gpui-new-ready".into(),
            frame: serde_json::json!({
                "id": "filter-1",
                "type": "response",
                "command": "set_event_filter",
                "success": true
            })
            .to_string(),
        });
        assert!(
            !actor.ready_tabs.contains("gpui-new-ready"),
            "可选能力应答不再代表协议 ready"
        );
        assert!(!actor.pending.contains_key("filter-1"));
    }

    #[test]
    fn ready_marks_protocol_ready_before_optional_capabilities() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-ready-filter";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.ready_started.insert(tab_id.into(), Instant::now());
        actor.pending.insert(
            "filter".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "set_event_filter".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type":"ready"}));
        assert!(actor.ready_tabs.contains(tab_id), "ready 不能等待可选能力");
        assert!(!actor.ready_started.contains_key(tab_id));
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"filter", "type":"response", "ok":false, "error":"不支持事件过滤"
            }),
        );
        assert!(actor.ready_tabs.contains(tab_id));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::ReliabilityNotice { text, .. } if text.contains("不支持事件过滤")
        )));
    }

    #[test]
    fn request_timeout_is_observable_and_prompt_stops_running() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-timeout";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.running.insert(tab_id.into(), true);
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.pending.insert(
            "prompt-timeout".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now() - Duration::from_secs(1),
            },
        );
        actor.expire_requests();
        assert!(!actor.pending.contains_key("prompt-timeout"));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. }
                if error.contains("请求超时") && error.contains("180")
        )));
        assert!(!actor.running[tab_id]);
        assert!(actor.transcripts[tab_id]
            .last_error
            .as_deref()
            .unwrap()
            .contains("180"));
    }

    #[test]
    fn ready_timeout_is_observable_and_closes_the_tab() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-ready-timeout";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .ready_started
            .insert(tab_id.into(), Instant::now() - Duration::from_secs(181));
        actor.expire_ready_tabs();
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. } if error.contains("ready 超时")
        )));
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::Closed { task_id } if task_id == tab_id
        )));
        assert!(!actor.tabs.contains_key(tab_id));
    }

    #[test]
    fn exit_clears_all_deferred_and_history_state() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-exit";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.pending.insert(
            "p".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now(),
            },
        );
        actor.after_response.insert(
            "p".into(),
            DeferredPrompt {
                task_id: tab_id.into(),
                payload: serde_json::json!({}),
                thinking: None,
            },
        );
        actor
            .pending_model_switch
            .insert("m".into(), (tab_id.into(), None, false));
        actor
            .pending_fast_mode
            .insert("f".into(), (tab_id.into(), true));
        actor
            .history_waiters
            .insert(tab_id.into(), vec![(tab_id.into(), serde_json::json!({}))]);
        actor.ready_started.insert(tab_id.into(), Instant::now());
        actor.apply_event(omp_core::host::Event::Exit {
            tab_id: tab_id.into(),
            code: None,
            detail: None,
        });
        assert!(actor.pending.is_empty());
        assert!(actor.after_response.is_empty());
        assert!(actor.pending_model_switch.is_empty());
        assert!(actor.pending_fast_mode.is_empty());
        assert!(actor.history_waiters.is_empty());
        assert!(actor.ready_started.is_empty());
    }

    #[test]
    fn failed_goal_ack_keeps_draft_and_emits_error() {
        let (mut actor, dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-failure";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", Some(100)).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor
            .identities
            .insert(tab_id.into(), "real-goal-failure".into());
        actor.pending_goals.insert(tab_id.into(), PendingGoal {
            payload: serde_json::json!({"op":"create","objective":"完成目标","token_budget":100}),
            path: path.clone(),
            request_id: Some("goal-request".into()),
        });
        actor.pending.insert(
            "goal-request".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "goal".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"goal-request", "type":"response", "ok":false, "error":"目标被拒绝"
            }),
        );
        assert!(path.exists(), "失败目标草稿必须保留");
        assert!(!actor.pending_goals.contains_key(tab_id));
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some("目标被拒绝")
        );
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::RunState { running: false, error: Some(error), .. } if error == "目标被拒绝"
        )));
    }

    #[test]
    fn successful_goal_ack_removes_draft_and_pending_request() {
        let (mut actor, dirs, _temp, _updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-success";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", None).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor
            .identities
            .insert(tab_id.into(), "real-goal-success".into());
        actor.pending_goals.insert(
            tab_id.into(),
            PendingGoal {
                payload: serde_json::json!({"op":"create","objective":"完成目标"}),
                path: path.clone(),
                request_id: Some("goal-request".into()),
            },
        );
        actor.pending.insert(
            "goal-request".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "goal".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"id":"goal-request", "type":"response", "ok":true}),
        );
        assert!(!path.exists());
        assert!(!actor.pending_goals.contains_key(tab_id));
        assert!(!actor.pending.contains_key("goal-request"));
    }

    fn apply_frame(actor: &mut Actor, tab_id: &str, value: Value) {
        actor.apply_event(omp_core::host::Event::Frame {
            tab_id: tab_id.into(),
            frame: value.to_string(),
        });
    }

    fn finished_ids(updates: &mut Receiver<Update>) -> Vec<String> {
        updates
            .try_iter()
            .filter_map(|update| match update {
                Update::TurnFinished { task_id } => Some(task_id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn prompt_response_failure_is_not_a_successful_turn() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-prompt-failed";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.pending.insert(
            "prompt-failed".into(),
            PendingRequest {
                tab_id: tab_id.into(),
                command: "prompt".into(),
                deadline: Instant::now() + Duration::from_secs(180),
            },
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "id":"prompt-failed", "type":"response", "ok":false,
                "payload": {"ok": false, "error": "模型拒绝请求"},
                "error": "模型拒绝请求"
            }),
        );
        let emitted: Vec<_> = updates.try_iter().collect();
        assert!(
            !emitted
                .iter()
                .any(|update| matches!(update, Update::TurnFinished { .. })),
            "{emitted:?}"
        );
        assert!(
            emitted.iter().any(|update| matches!(update,
                Update::RunState { running: false, error: Some(error), .. } if error ==
                "模型拒绝请求"
            )),
            "{emitted:?}"
        );
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some("模型拒绝请求")
        );
    }

    #[test]
    fn real_terminal_turn_finishes_once_and_ignores_non_terminal_frames() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        for frame in [
            serde_json::json!({"type": "agent_end", "isTerminal": false}),
            serde_json::json!({"type": "agent_end", "awaitingAsyncWork": true}),
        ] {
            apply_frame(&mut actor, tab_id, frame);
            assert!(finished_ids(&mut updates).is_empty());
        }
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), [tab_id]);
    }

    #[test]
    fn historical_terminal_frames_do_not_finish_a_live_turn() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-history";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.expecting_history.insert(tab_id.into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert!(finished_ids(&mut updates).is_empty());
        actor.finish_history(tab_id);
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), [tab_id]);
    }

    #[test]
    fn finished_turn_uses_only_the_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-turn";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .identities
            .insert(tab_id.into(), "real-session".into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({"type": "agent_start"}),
        );
        apply_frame(&mut actor, tab_id, serde_json::json!({"type": "agent_end"}));
        assert_eq!(finished_ids(&mut updates), ["real-session"]);
    }

    #[test]
    fn non_terminal_agent_end_keeps_management_run_open() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        let tab_id = "gpui-new-pending";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.running.insert(tab_id.into(), true);
        actor.management_runs.insert(tab_id.into(), run_id.clone());
        for frame in [
            serde_json::json!({"type": "agent_end", "isTerminal": false}),
            serde_json::json!({"type": "agent_end", "awaitingAsyncWork": true}),
        ] {
            actor.apply_event(omp_core::host::Event::Frame {
                tab_id: tab_id.into(),
                frame: frame.to_string(),
            });
            assert!(actor.running[tab_id]);
            assert!(actor.management_runs.contains_key(tab_id));
            let state = crate::management::load_schedules(&dirs).unwrap();
            assert_eq!(
                state
                    .runs
                    .iter()
                    .find(|run| run.id == run_id)
                    .unwrap()
                    .status,
                crate::management::ScheduleRunStatus::Running
            );
        }
    }

    #[test]
    fn ui_response_echoes_request_id_and_typed_answers() {
        let response: Value = serde_json::from_str(&ui_response(
            "ui-7",
            &serde_json::json!({"confirmed": true}),
        ))
        .unwrap();
        assert_eq!(response["type"], "extension_ui_response");
        assert_eq!(response["id"], "ui-7");
        assert_eq!(response["confirmed"], true);
        assert!(response.get("ok").is_none());
    }

    #[test]
    fn approvals_use_the_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor.session_created("gpui-new-1", &serde_json::json!({"sessionId": "real-1"}));
        updates.try_iter().for_each(drop);
        apply_frame(
            &mut actor,
            "gpui-new-1",
            serde_json::json!({
                "type": "extension_ui_request",
                "id": "form-1",
                "method": "form",
                "html": "<form><input name='choice' value='recommended' checked></form>"
            }),
        );
        assert_eq!(actor.approvals["form-1"].task_id, "real-1");
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::Approval { task_id, .. } if task_id == "real-1"
        )));
    }

    #[test]
    fn non_interactive_requests_are_acknowledged_without_approval() {
        let (mut actor, _dirs, _temp) = actor();
        let tab_id = "gpui-new-status";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        for (id, method) in [
            ("status-1", "setStatus"),
            ("widget-1", "setWidget"),
            ("notify-1", "notify"),
        ] {
            actor.apply_event(omp_core::host::Event::Frame {
                tab_id: tab_id.into(),
                frame: serde_json::json!({
                    "type": "extension_ui_request",
                    "id": id,
                    "method": method,
                    "statusKey": "test",
                    "message": "test",
                })
                .to_string(),
            });
            assert!(!actor.approvals.contains_key(id));
            assert!(!actor.transcripts[tab_id].awaiting_response);
        }
    }

    #[test]
    fn open_cost_validation_accepts_only_positive_finite_amounts() {
        let (mut actor, _dirs, _temp) = actor();
        let mut open = |cost| {
            actor.handle(Command::Open {
                task_id: "gpui-new-cost".into(),
                cwd: "Z:/missing".into(),
                resume: String::new(),
                approval_mode: None,
                run_id: None,
                lean: false,
                max_cost: cost,
            })
        };
        assert!(open(Some(f64::NAN)).is_err());
        assert!(open(Some(0.0)).is_err());
    }

    #[test]
    fn lean_start_arguments_match_tauri_contract() {
        assert_eq!(
            lean_cli_flags(),
            vec!["--no-skills", "--no-extensions", "--no-lsp"]
        );
        assert_eq!(
            lean_allowed_tools(),
            vec!["read", "edit", "write", "bash", "grep", "glob"]
        );
        assert_eq!(
            trim_lean_injections("[askTool] use ask\nkeep persona\n[challengeGate] stop"),
            Some("keep persona".into())
        );
        assert_eq!(trim_lean_injections(""), None);
    }

    #[test]
    fn prompt_images_keep_omp_rpc_shape_and_cost_is_start_only() {
        let (mut actor, _dirs, _temp) = actor();
        let tab_id = "gpui-new-images";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        let queued = actor
            .handle(Command::Prompt {
                task_id: tab_id.into(),
                message: "describe".into(),
                model: None,
                thinking: None,
                images: vec![PromptImage {
                    kind: "image",
                    mime_type: "image/png".into(),
                    data: "aGVsbG8=".into(),
                }],
                max_cost: None,
                steer: false,
            })
            .unwrap();
        assert_eq!(queued, ());
        assert!(!actor
            .pending
            .values()
            .any(|request| request.command == "prompt"));
        let queued = actor
            .history_waiters
            .get(tab_id)
            .and_then(|items| items.last())
            .map(|(_, payload)| payload.clone())
            .unwrap();
        assert_eq!(
            queued["images"],
            serde_json::json!([{"type": "image", "mimeType": "image/png", "data": "aGVsbG8="}])
        );
        assert!(queued.get("maxCost").is_none());
    }

    #[test]
    fn set_model_records_choice_before_connection() {
        let (mut actor, _dirs, _temp, _updates) = actor_with_updates();
        actor
            .handle(Command::SetModel {
                task_id: "gpui-new-model-choice".into(),
                selector: "provider/model".into(),
                thinking: Some("高".into()),
            })
            .unwrap();
        assert_eq!(
            actor.selected_models["gpui-new-model-choice"],
            "provider/model"
        );
        assert_eq!(actor.model_choice_stats["provider/model"].0, 1);
    }

    #[test]
    fn goal_state_updates_use_canonical_session_id() {
        let (mut actor, _dirs, _temp, mut updates) = actor_with_updates();
        let tab_id = "gpui-new-goal-state";
        actor
            .identities
            .insert(tab_id.into(), "real-goal-state".into());
        apply_frame(
            &mut actor,
            tab_id,
            serde_json::json!({
                "type":"goal_updated", "state":{"status":"paused"}
            }),
        );
        assert!(updates.try_iter().any(|update| matches!(update,
            Update::Goal { task_id, state } if task_id == "real-goal-state" && state["status"] == "paused"
        )));
    }

    #[test]
    fn session_created_consumes_goal_after_real_id_exists() {
        let (mut actor, dirs, _temp) = actor();
        let tab_id = "gpui-new-goal";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        crate::session_prompt::prepare_goal(&dirs, tab_id, "完成目标", Some(100)).unwrap();
        let path = dirs
            .data_dir()
            .join("ompdesktop/goals")
            .join(format!("{tab_id}.json"));
        actor.session_created(tab_id, &serde_json::json!({"sessionId": "real-goal"}));
        // No live process: register_goal keeps the draft for retry rather than losing it.
        assert!(actor.pending_goals.contains_key(tab_id));
        assert_eq!(actor.identities[tab_id], "real-goal");
        assert!(actor.pending_goals[tab_id].request_id.is_none());
        assert_eq!(actor.identities[tab_id], "real-goal");
        assert!(path.exists());
    }

    #[test]
    fn failed_management_start_finishes_its_run() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        actor
            .handle(Command::Open {
                task_id: "gpui-new-failure".into(),
                cwd: dirs
                    .data_dir()
                    .join("missing-workspace")
                    .to_string_lossy()
                    .into_owned(),
                resume: String::new(),
                approval_mode: Some("yolo".into()),
                run_id: Some(run_id.clone()),
                lean: false,
                max_cost: None,
            })
            .unwrap();
        assert!(!actor.management_runs.contains_key("gpui-new-failure"));
        let state = crate::management::load_schedules(&dirs).unwrap();
        let run = state.runs.iter().find(|run| run.id == run_id).unwrap();
        assert_eq!(run.status, crate::management::ScheduleRunStatus::Failed);
        assert_eq!(run.session_id, "gpui-new-failure");
        assert!(!run.error.is_empty());
    }

    #[test]
    fn missing_model_finishes_management_run_as_failed() {
        let (mut actor, dirs, _temp) = actor();
        let task = crate::management::ScheduleTask {
            id: "s1".into(),
            cwd: dirs.data_dir().to_string_lossy().into_owned(),
            cron: "* * * * *".into(),
            ..Default::default()
        };
        crate::management::upsert_schedule(&dirs, task).unwrap();
        let crate::management::ManagementCommand::StartSession { run_id, .. } =
            crate::management::run_schedule_now(&dirs, "s1").unwrap()
        else {
            unreachable!()
        };
        let tab_id = "gpui-new-missing-model";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor
            .transcripts
            .insert(tab_id.into(), Transcript::default());
        actor.management_runs.insert(tab_id.into(), run_id.clone());
        let error = actor
            .handle(Command::Prompt {
                task_id: tab_id.into(),
                message: "test".into(),
                model: Some("missing-model".into()),
                thinking: None,
                images: vec![],
                max_cost: None,
                steer: false,
            })
            .unwrap_err();
        assert!(error.contains("missing-model"));
        assert!(!actor.management_runs.contains_key(tab_id));
        assert_eq!(
            actor.transcripts[tab_id].last_error.as_deref(),
            Some(error.as_str())
        );
        let state = crate::management::load_schedules(&dirs).unwrap();
        let run = state.runs.iter().find(|run| run.id == run_id).unwrap();
        assert_eq!(run.status, crate::management::ScheduleRunStatus::Failed);
        assert_eq!(run.session_id, tab_id);
        assert_eq!(run.error, error);
    }

    #[test]
    fn session_created_registers_its_real_file_as_desktop_owned() {
        let (mut actor, dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-new-desktop-file";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.workspaces.insert(tab_id.into(), "F:/demo".into());
        let file = dirs
            .omp_dir()
            .unwrap()
            .join("sessions/2026-12-20T03-00-00-000Z_real-desktop.jsonl")
            .to_string_lossy()
            .into_owned();
        let frame = serde_json::json!({
            "state": {
                "sessionId": "real-desktop",
                "sessionName": "桌面会话",
                "sessionFile": file
            }
        });

        actor.session_created(tab_id, &frame);
        let desktop = omp_core::desktop_sessions::load(&dirs).unwrap();
        assert_eq!(
            desktop.files,
            vec![omp_core::desktop_sessions::normalize_path(&file)]
        );
        let created = updates
            .iter()
            .find_map(|update| match update {
                Update::SessionCreated { session, .. } => Some(session),
                _ => None,
            })
            .expect("必须发布 SessionCreated");
        assert_eq!(created.file, file);
        assert!(created.owned, "新会话不能因来源未登记而被过滤");

        actor.session_created(tab_id, &frame);
        assert_eq!(
            omp_core::desktop_sessions::load(&dirs).unwrap().files.len(),
            1,
            "重复状态帧必须幂等"
        );
    }

    #[test]
    fn session_created_without_a_file_still_publishes_the_session() {
        let (mut actor, dirs, _temp, updates) = actor_with_updates();
        let tab_id = "gpui-new-no-file";
        actor.tabs.insert(tab_id.into(), tab_id.into());
        actor.session_created(
            tab_id,
            &serde_json::json!({"sessionId": "real-no-file", "sessionName": "无文件会话"}),
        );

        assert!(omp_core::desktop_sessions::load(&dirs)
            .unwrap()
            .files
            .is_empty());
        assert!(updates.try_iter().any(|update| matches!(
            update,
            Update::SessionCreated { session, .. } if session.id == "real-no-file" && session.file.is_empty()
        )));
    }

    #[test]
    fn session_identity_keeps_workspace_and_alias_maps_back() {
        let (mut actor, _, _temp) = actor();
        actor.tabs.insert("gpui-new-1".into(), "gpui-new-1".into());
        actor
            .workspaces
            .insert("gpui-new-1".into(), "F:/demo".into());
        actor.session_created(
            "gpui-new-1",
            &serde_json::json!({"sessionId": "real-1", "sessionName": "修复会话"}),
        );
        assert_eq!(
            actor.identities.get("gpui-new-1").map(String::as_str),
            Some("real-1")
        );
        assert_eq!(actor.alias_of("real-1").as_deref(), Some("gpui-new-1"));
        assert_eq!(actor.tab_id("real-1").as_deref(), Some("gpui-new-1"));
    }
}
