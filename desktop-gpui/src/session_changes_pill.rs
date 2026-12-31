//! 会话输入卡上方的文件变更胶囊：只累计本会话改过的文件，点击展开最近修改 tips。
//!
//! 对应 Tauri 版 `SessionChangesPill.vue` + `use-session-changes.ts`：
//! 数据来自转录里的文件变更账本（[`omp_core::session_changes`]），Git 行数统计
//! 按当前工作区从 `git status` 异步刷新；与右侧「会话变更」面板共用同一份口径。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, Context, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MyIcon, MyPopover, ParentElement as _,
    PopoverPlacement, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use omp_core::session_changes::{
    collect_subagent_tools, collect_tool_changes, merge_subagent_changes, SessionChanges,
    SessionFileChange,
};
use serde_json::Value;

use crate::agent_panels::{apply_subagent_frame, parse_subagent, SubagentStatus, SubagentView};
use crate::session_actor::Command;
use crate::workbench::{SidePanel, UiEvent, Workbench};

/// Git 工作区状态轮询间隔（对齐 Tauri `use-session-changes.ts` 的 20s）。
const GIT_POLL_INTERVAL: Duration = Duration::from_secs(20);
/// 运行中的子智能体转录轮询间隔（对齐 Tauri `subagentTimer` 的 5s）。
const SUBAGENT_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// 单个子智能体转录最多翻页数（对齐 Tauri `use-session-changes.ts`）。
const SUBAGENT_MAX_PAGES: usize = 64;
/// tips 里最多展示的最近修改文件数。
const RECENT_LIMIT: usize = 7;

/// 一次子智能体转录拉取任务（字节游标分页累积原始消息）。
#[derive(Clone)]
struct SubagentJob {
    task_id: String,
    subagent_id: String,
    label: String,
    session_file: Option<String>,
    from_byte: u64,
    page: usize,
    messages: Vec<Value>,
    /// 在快照列表中的顺序，保证多子智能体合并结果稳定。
    order: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PillTotals {
    pub added: u32,
    pub removed: u32,
    pub available: bool,
}

pub struct SessionChangesPill {
    workbench: Entity<Workbench>,
    /// 当前会话 id；切换会话时重置打开态与统计。
    session: String,
    /// 当前活动工作区（远程项目为远端工作区路径）。
    workspace: String,
    /// 会话变更缓存键：(会话 id, 账本修订, 根目录列表, 子智能体版本)。
    cache_key: Option<(String, u64, Vec<String>, u64)>,
    changes: SessionChanges,
    /// 账本根目录缓存（工作区 + 项目附加目录）。
    roots_key: String,
    roots: Vec<String>,
    /// 上次读取项目附加目录的时间；缓存 1s 以便附加目录变更后能及时刷新。
    roots_checked_at: Option<Instant>,
    /// 当前工作区的 Git 变更统计（workspace 相对路径 → ± 行数）。
    git_changes: HashMap<String, (u32, u32)>,
    stats_available: bool,
    git_cwd: String,
    git_loading: bool,
    git_loaded_at: Option<Instant>,
    git_signature: Option<(String, u64)>,
    open: bool,
    /// 当前会话的子智能体视图（快照 + 帧归并）。
    subagents: Vec<SubagentView>,
    /// 子智能体 (id, 标签, 文件变更)，按快照顺序排列。
    subagent_changes: Vec<(String, String, SessionChanges)>,
    /// 正在拉取的子智能体任务：job id → job。
    subagent_jobs: HashMap<u64, SubagentJob>,
    /// 本轮全部子智能体拉取完成后待提交的结果：(顺序, id, 标签, 变更)。
    subagent_pending: Vec<(usize, String, String, SessionChanges)>,
    next_job: u64,
    snapshot_seq: u64,
    snapshot_in_flight: bool,
    subagent_loading: bool,
    subagent_partial: bool,
    subagent_any_failed: bool,
    /// 最近一次触发子智能体刷新的 (会话, 账本修订)。
    subagent_seen_revision: Option<(String, u64)>,
    /// 最近一次请求子智能体快照的时刻（5s 轮询限流）。
    subagent_last_request: Option<Instant>,
    subagent_version: u64,
    /// 待发送的 RPC：在 Workbench 事件回调里只入队，等下一次渲染 / tick 再发，
    /// 避免在 Workbench 更新闭包内回读 Workbench。
    pending_rpcs: Vec<(String, String, Value, String)>,
    _sub: Option<Subscription>,
}

impl SessionChangesPill {
    pub fn new(workbench: Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe(&workbench, |this: &mut Self, _, event: &UiEvent, cx| {
            this.on_event(event, cx);
        });
        // 1s 轮询：驱动 20s Git 刷新与 5s 子智能体转录刷新。
        // 独立于 Workbench::tick，避免在 Workbench 更新闭包内回读 Workbench。
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(1))
                .await;
            if weak.update(cx, |pill, cx| pill.tick(cx)).is_err() {
                break;
            }
        })
        .detach();
        Self {
            workbench,
            session: String::new(),
            workspace: String::new(),
            cache_key: None,
            changes: SessionChanges::default(),
            roots_key: String::new(),
            roots: Vec::new(),
            roots_checked_at: None,
            git_changes: HashMap::new(),
            stats_available: false,
            git_cwd: String::new(),
            git_loading: false,
            git_loaded_at: None,
            git_signature: None,
            open: false,
            subagents: Vec::new(),
            subagent_changes: Vec::new(),
            subagent_jobs: HashMap::new(),
            subagent_pending: Vec::new(),
            next_job: 0,
            snapshot_seq: 0,
            snapshot_in_flight: false,
            subagent_loading: false,
            subagent_partial: false,
            subagent_any_failed: false,
            subagent_seen_revision: None,
            subagent_last_request: None,
            subagent_version: 0,
            pending_rpcs: Vec::new(),
            _sub: Some(sub),
        }
    }

    fn on_event(&mut self, event: &UiEvent, cx: &mut Context<Self>) {
        match event {
            UiEvent::RpcResult {
                task_id,
                tag,
                result,
                ..
            } => {
                if let Some(rest) = tag.strip_prefix("session-changes/subagents/") {
                    let seq: u64 = rest.parse().unwrap_or_default();
                    if seq != self.snapshot_seq || self.session != *task_id {
                        return;
                    }
                    self.snapshot_in_flight = false;
                    match result {
                        Ok(payload) => {
                            let payload = payload.clone();
                            let task_id = task_id.clone();
                            self.apply_subagent_snapshot(&task_id, &payload, cx);
                        }
                        Err(_) => {
                            self.subagent_loading = false;
                            // 会话可能尚未连接：清掉已见修订，下一次 tick 重试（受 1s 限流）。
                            self.subagent_seen_revision = None;
                            cx.notify();
                        }
                    }
                } else if let Some(rest) = tag.strip_prefix("session-changes/messages/") {
                    let mut parts = rest.split('/');
                    let job_id: u64 = parts.next().and_then(|value| value.parse().ok()).unwrap_or(0);
                    let page: usize =
                        parts.next().and_then(|value| value.parse().ok()).unwrap_or(0);
                    let Some(job) = self.subagent_jobs.get(&job_id).cloned() else {
                        return;
                    };
                    if &job.task_id != task_id || job.page != page {
                        return;
                    }
                    let result = result.clone();
                    self.handle_subagent_page(job_id, result, cx);
                }
            }
            UiEvent::Frame { task_id, frame } => {
                if self.session != *task_id {
                    return;
                }
                let before = status_signature(&self.subagents);
                if apply_subagent_frame(&mut self.subagents, frame) {
                    let after = status_signature(&self.subagents);
                    if before != after {
                        // 状态变化（如子智能体完成）：下一次同步重新拉快照与转录。
                        self.subagent_seen_revision = None;
                    }
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// 当前会话的工作区路径：远程项目去掉 `remote:host:` 前缀取远端工作区。
    fn active_workspace(wb: &Workbench) -> Option<String> {
        let cwd = wb.active_cwd.clone()?;
        if let Some((_, workspace)) = crate::git_panel::parse_remote_cwd(&cwd) {
            Some(workspace)
        } else {
            Some(cwd)
        }
    }

    /// 账本根目录：工作区 + 项目附加目录（远程项目只用远端工作区）。
    fn roots_for(&mut self, cx: &App, workspace: &str) -> Vec<String> {
        if self.roots_key == workspace
            && !self.roots.is_empty()
            && self
                .roots_checked_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return self.roots.clone();
        }
        let mut roots = vec![workspace.to_string()];
        if crate::git_panel::parse_remote_cwd(workspace).is_none() {
            let dirs = self.workbench.read(cx).dirs.clone();
            if let Ok(state) = omp_core::sidebar_state::ProjectsState::load(&dirs) {
                let meta = state.projects.get(workspace).or_else(|| {
                    state
                        .projects
                        .iter()
                        .find(|(path, _)| same_workspace(path, workspace))
                        .map(|(_, meta)| meta)
                });
                if let Some(meta) = meta {
                    for dir in meta.normalized_extra_dirs() {
                        if !roots.contains(&dir) {
                            roots.push(dir);
                        }
                    }
                }
            }
        }
        self.roots_key = workspace.to_string();
        self.roots = roots.clone();
        self.roots_checked_at = Some(Instant::now());
        roots
    }

    /// 从活动转录的文件变更账本刷新清单（按会话 + 修订 + 根目录缓存）。
    fn sync_changes(&mut self, cx: &mut Context<Self>) {
        let (active_id, workspace) = {
            let wb = self.workbench.read(cx);
            (wb.active_id.clone(), Self::active_workspace(wb))
        };
        let session = active_id.clone().unwrap_or_default();
        if self.session != session {
            self.session = session.clone();
            self.open = false;
            self.cache_key = None;
            self.changes = SessionChanges::default();
            self.git_changes.clear();
            self.stats_available = false;
            self.git_cwd.clear();
            self.git_loaded_at = None;
            self.git_signature = None;
            self.subagents.clear();
            self.subagent_changes.clear();
            self.subagent_jobs.clear();
            self.subagent_pending.clear();
            self.snapshot_in_flight = false;
            self.subagent_loading = false;
            self.subagent_partial = false;
            self.subagent_any_failed = false;
            self.subagent_seen_revision = None;
            self.subagent_last_request = None;
            self.subagent_version = self.subagent_version.wrapping_add(1);
        }
        let (Some(session_id), Some(workspace)) = (active_id, workspace) else {
            self.workspace.clear();
            if !self.changes.changes.is_empty() {
                self.changes = SessionChanges::default();
                self.cache_key = None;
            }
            return;
        };
        self.workspace = workspace.clone();
        let revision = self
            .workbench
            .read(cx)
            .transcripts
            .get(&session_id)
            .map(|transcript| transcript.file_changes_revision)
            .unwrap_or(0);
        let roots = self.roots_for(cx, &workspace);
        let key = (
            session_id.clone(),
            revision,
            roots.clone(),
            self.subagent_version,
        );
        if self.cache_key.as_ref() != Some(&key) {
            let ledger = self
                .workbench
                .read(cx)
                .transcripts
                .get(&session_id)
                .map(|transcript| transcript.file_changes.clone())
                .unwrap_or_default();
            let mut changes = collect_tool_changes(&ledger, &roots, "main");
            for (id, label, subagent) in &self.subagent_changes {
                changes = merge_subagent_changes(&changes, subagent, &format!("{id}:{label}"));
            }
            self.changes = changes;
            self.cache_key = Some(key);
        }
        let seen = (session_id, revision);
        if self.subagent_seen_revision.as_ref() != Some(&seen) {
            let ready = self
                .subagent_last_request
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(1));
            if ready && !self.subagent_loading && !self.snapshot_in_flight {
                self.subagent_seen_revision = Some(seen);
                self.request_subagents(cx);
            }
        }
    }

    /// 异步刷新当前工作区的 Git 变更统计；工作区 / 账本变化或超过 20s 轮询时触发。
    fn ensure_git(&mut self, cx: &mut Context<Self>) {
        let (session_id, workspace, remote) = {
            let wb = self.workbench.read(cx);
            let Some(session_id) = wb.active_id.clone() else {
                self.clear_git();
                return;
            };
            let Some(workspace) = Self::active_workspace(wb) else {
                self.clear_git();
                return;
            };
            let remote = wb.is_remote_active();
            (session_id, workspace, remote)
        };
        if remote || workspace.is_empty() {
            self.clear_git();
            return;
        }
        let revision = self
            .workbench
            .read(cx)
            .transcripts
            .get(&session_id)
            .map(|transcript| transcript.file_changes_revision)
            .unwrap_or(0);
        if self.git_cwd != workspace {
            self.git_cwd = workspace.clone();
            self.git_changes.clear();
            self.stats_available = false;
            self.git_loaded_at = None;
            self.git_signature = None;
        }
        let signature = (session_id, revision);
        let stale = self
            .git_loaded_at
            .is_none_or(|at| at.elapsed() >= GIT_POLL_INTERVAL);
        if self.git_loading || (self.git_signature.as_ref() == Some(&signature) && !stale) {
            return;
        }
        self.git_loading = true;
        self.git_signature = Some(signature);
        let cwd = workspace;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let cwd_for_task = cwd.clone();
            let result = cx
                .background_executor()
                .spawn(async move { omp_core::git_ops::status(std::path::Path::new(&cwd_for_task)) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.git_loading = false;
                // 迟到的失败或结果同样不能覆盖新工作区。
                if this.git_cwd != cwd {
                    return;
                }
                this.git_loaded_at = Some(Instant::now());
                match result {
                    Ok(status) if status.is_repo => {
                        this.git_changes =
                            omp_core::git_ops::workspace_change_stats(&status, &cwd);
                        this.stats_available = true;
                    }
                    _ => {
                        this.git_changes.clear();
                        this.stats_available = false;
                    }
                }
                cx.notify();
                // 右侧「会话变更」面板与胶囊共用这份 Git 统计，一起刷新。
                let workbench = this.workbench.clone();
                workbench.update(cx, |_, cx| cx.notify());
            });
        })
        .detach();
    }

    fn clear_git(&mut self) {
        self.git_cwd.clear();
        self.git_loaded_at = None;
        self.git_signature = None;
        self.git_loading = false;
        if !self.git_changes.is_empty() {
            self.git_changes.clear();
        }
        if self.stats_available {
            self.stats_available = false;
        }
    }

    /// 供右侧「会话变更」面板复用同一份数据与 Git 统计。
    pub fn sync_for_view(&mut self, cx: &mut Context<Self>) {
        self.sync_changes(cx);
        self.ensure_git(cx);
        self.flush_rpcs(cx);
    }

    /// 当前会话的变更清单（已并入子智能体记录）及每条的 Git ± 行数。
    pub fn panel_rows(&self) -> Vec<(SessionFileChange, Option<(u32, u32)>)> {
        self.changes
            .changes
            .iter()
            .map(|item| {
                let stat = if self.stats_available {
                    git_change_for(&self.git_changes, &self.workspace, &item.root, &item.path)
                        .copied()
                } else {
                    None
                };
                (item.clone(), stat)
            })
            .collect()
    }

    /// 由 Workbench::tick 每秒驱动：同步变更与 20s Git 轮询。
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        let before_key = self.cache_key.clone();
        self.sync_changes(cx);
        self.ensure_git(cx);
        let any_running = self.subagents.iter().any(|view| view.status.is_running());
        if any_running
            && !self.subagent_loading
            && !self.snapshot_in_flight
            && self
                .subagent_last_request
                .is_none_or(|at| at.elapsed() >= SUBAGENT_POLL_INTERVAL)
        {
            self.request_subagents(cx);
        }
        self.flush_rpcs(cx);
        if before_key != self.cache_key {
            cx.notify();
        }
    }

    fn send_rpc(&mut self, task_id: &str, command: &str, params: Value, tag: String) {
        self.pending_rpcs
            .push((task_id.to_string(), command.to_string(), params, tag));
    }

    /// 在 Workbench 更新闭包之外真正发送排队的 RPC。
    fn flush_rpcs(&mut self, cx: &App) {
        if self.pending_rpcs.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_rpcs);
        let wb = self.workbench.read(cx);
        for (task_id, command, params, tag) in pending {
            wb.actor.send(Command::Rpc {
                task_id,
                command,
                params,
                tag,
            });
        }
    }

    /// 请求子智能体快照；结果到达后逐个拉取转录并归并文件变更。
    fn request_subagents(&mut self, cx: &mut Context<Self>) {
        if self.session.is_empty() {
            return;
        }
        // 会话进程已结束（被驱逐/停止）时不再发 RPC：否则每次失败清掉已见修订，变成 1s 死循环。
        let alive = {
            let wb = self.workbench.read(cx);
            let id = wb.resolve_session_id(&self.session);
            wb.alive.contains(&self.session) || wb.alive.contains(id)
        };
        if !alive {
            self.snapshot_in_flight = false;
            return;
        }
        let task_id = self.session.clone();
        self.snapshot_seq += 1;
        self.snapshot_in_flight = true;
        self.subagent_last_request = Some(Instant::now());
        let tag = format!("session-changes/subagents/{}", self.snapshot_seq);
        self.send_rpc(&task_id, "get_subagents", Value::Null, tag);
        let _ = cx;
    }

    fn apply_subagent_snapshot(&mut self, task_id: &str, payload: &Value, cx: &mut Context<Self>) {
        let views = parse_detached_subagents(payload);
        self.subagents = views.clone();
        self.subagent_jobs.clear();
        self.subagent_pending.clear();
        self.subagent_any_failed = false;
        if views.is_empty() {
            self.subagent_loading = false;
            self.subagent_partial = false;
            if !self.subagent_changes.is_empty() {
                self.subagent_changes.clear();
                self.subagent_version = self.subagent_version.wrapping_add(1);
                self.cache_key = None;
            }
            cx.notify();
            return;
        }
        self.subagent_loading = true;
        for (order, view) in views.into_iter().enumerate() {
            self.next_job += 1;
            let job_id = self.next_job;
            let job = SubagentJob {
                task_id: task_id.to_string(),
                subagent_id: view.id.clone(),
                label: subagent_label(&view),
                session_file: view.session_file.clone(),
                from_byte: 0,
                page: 0,
                messages: Vec::new(),
                order,
            };
            self.subagent_jobs.insert(job_id, job.clone());
            self.send_subagent_page(&job, job_id);
        }
        cx.notify();
    }

    fn send_subagent_page(&mut self, job: &SubagentJob, job_id: u64) {
        let mut params = serde_json::json!({
            "subagentId": job.subagent_id,
            "fromByte": job.from_byte,
        });
        if let Some(file) = job.session_file.as_ref().filter(|file| !file.is_empty()) {
            params["sessionFile"] = Value::String(file.clone());
        }
        let tag = format!("session-changes/messages/{job_id}/{}", job.page);
        self.send_rpc(&job.task_id, "get_subagent_messages", params, tag);
    }

    fn handle_subagent_page(
        &mut self,
        job_id: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut job) = self.subagent_jobs.get(&job_id).cloned() else {
            return;
        };
        let payload = match result {
            Ok(payload) => payload,
            Err(_) => {
                self.fail_subagent_job(job_id, cx);
                return;
            }
        };
        let (Some(from_byte), Some(next_byte)) = (
            payload["fromByte"].as_u64(),
            payload["nextByte"].as_u64(),
        ) else {
            self.fail_subagent_job(job_id, cx);
            return;
        };
        if next_byte < from_byte {
            self.fail_subagent_job(job_id, cx);
            return;
        }
        let reset = payload["reset"].as_bool().unwrap_or(false);
        if reset {
            job.messages.clear();
        } else if from_byte != job.from_byte {
            self.fail_subagent_job(job_id, cx);
            return;
        }
        if let Some(items) = payload["messages"].as_array() {
            job.messages.extend(items.iter().cloned());
        }
        if next_byte <= from_byte {
            self.finish_subagent_job(job_id, job, cx);
            return;
        }
        if job.page + 1 >= SUBAGENT_MAX_PAGES {
            self.fail_subagent_job(job_id, cx);
            return;
        }
        job.page += 1;
        job.from_byte = next_byte;
        self.subagent_jobs.insert(job_id, job.clone());
        self.send_subagent_page(&job, job_id);
        cx.notify();
    }

    fn finish_subagent_job(&mut self, job_id: u64, job: SubagentJob, cx: &mut Context<Self>) {
        self.subagent_jobs.remove(&job_id);
        let tools = collect_subagent_tools(&job.messages);
        let changes = collect_tool_changes(&tools, &self.roots, "main");
        self.subagent_pending.push((
            job.order,
            job.subagent_id.clone(),
            job.label.clone(),
            changes,
        ));
        self.finish_subagent_round(cx);
    }

    fn fail_subagent_job(&mut self, job_id: u64, cx: &mut Context<Self>) {
        self.subagent_jobs.remove(&job_id);
        self.subagent_any_failed = true;
        self.finish_subagent_round(cx);
    }

    fn finish_subagent_round(&mut self, cx: &mut Context<Self>) {
        if !self.subagent_jobs.is_empty() {
            return;
        }
        let mut pending = std::mem::take(&mut self.subagent_pending);
        pending.sort_by_key(|(order, ..)| *order);
        self.subagent_changes = pending
            .into_iter()
            .map(|(_, id, label, changes)| (id, label, changes))
            .collect();
        self.subagent_partial = self.subagent_any_failed;
        self.subagent_loading = false;
        self.subagent_version = self.subagent_version.wrapping_add(1);
        self.cache_key = None;
        cx.notify();
    }

    fn open_all_changes(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.workbench.update(cx, |wb, cx| {
            wb.open_side_panel(SidePanel::Changes);
            cx.notify();
        });
        cx.notify();
    }

    fn open_change_file(&mut self, root: &str, path: &str, cx: &mut Context<Self>) {
        self.open = false;
        let full_path = join_root(root, path);
        self.workbench.update(cx, |wb, cx| {
            wb.preview_file = Some((full_path, None));
            wb.open_side_panel(SidePanel::Preview);
            cx.notify();
        });
        cx.notify();
    }
}

impl Render for SessionChangesPill {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_changes(cx);
        self.ensure_git(cx);
        self.flush_rpcs(cx);
        let p = my_gpui_kit::palette(cx);
        let active = self.workbench.read(cx).active_id.is_some();
        if !active || self.changes.changes.is_empty() {
            if self.open {
                self.open = false;
            }
            return div().into_any_element();
        }
        let workspace = Self::active_workspace(self.workbench.read(cx)).unwrap_or_default();
        let count = self.changes.changes.len();
        let totals = total_stats(
            &self.changes,
            &self.git_changes,
            self.stats_available,
            &workspace,
        );
        let label = pill_label(count, &totals);
        let open = self.open;
        let trigger = div()
            .id("session-changes-pill")
            .test_support()
            .role(Role::Button)
            .aria_label(format!("查看本会话文件变更：{label}"))
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap_2()
            .min_h(px(30.0))
            .px_3()
            .py_1()
            .rounded(px(999.0))
            .border_1()
            .border_color(if open {
                p.glass_border_strong
            } else {
                p.glass_border
            })
            .bg(p.glass_bg_strong)
            .text_xs()
            .text_color(p.text_primary)
            .cursor_pointer()
            .hover(|style| style.border_color(p.glass_border_strong))
            .child(
                MyIcon::new("Document")
                    .size(px(crate::ui_metrics::icon::INLINE))
                    .color(p.accent),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{count} 个文件变更")),
            )
            .when(totals.available, |this| {
                this.child(stat_text(p.success_text, format!("+{}", totals.added)))
                    .child(stat_text(p.danger_text, format!("-{}", totals.removed)))
            });

        let entity = cx.entity();
        let mut tips = div()
            .id("session-changes-tips")
            .test_support()
            .flex()
            .flex_col()
            .p_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_2()
                    .pt_1()
                    .pb_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("最近一次文件修改"),
                    )
                    .child(
                        div()
                            .id("session-changes-pill-all")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap_1()
                            .h(px(28.0))
                            .text_xs()
                            .text_color(p.accent)
                            .cursor_pointer()
                            .child("查看全部变更")
                            .child(
                                MyIcon::new("ArrowRight")
                                    .size(px(crate::ui_metrics::icon::INLINE)),
                            )
                            .on_click({
                                let entity = entity.clone();
                                move |_, _, cx| {
                                    entity.update(cx, |this, cx| this.open_all_changes(cx));
                                }
                            }),
                    ),
            );

        for item in self.changes.changes.iter().take(RECENT_LIMIT) {
            let git_stat = git_change_for(
                &self.git_changes,
                &workspace,
                &item.root,
                &item.path,
            )
            .copied()
            .filter(|_| self.stats_available);
            let status_color = if item.status == "success" {
                p.success
            } else if item.status == "error" {
                p.danger
            } else {
                p.text_tertiary
            };
            let row_id = SharedString::from(format!(
                "session-changes-pill-file-{}-{}",
                item.root, item.path
            ));
            let root = item.root.clone();
            let path = item.path.clone();
            tips = tips.child(
                div()
                    .id(row_id)
                    .test_support()
                    .w_full()
                    .min_h(px(34.0))
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(p.accent_subtle))
                    .child(
                        MyIcon::new("Document")
                            .size(px(crate::ui_metrics::icon::INLINE))
                            .color(status_color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(crate::MONO_FONT_FAMILY)
                            .text_xs()
                            .text_color(p.text_primary)
                            .child(path.clone()),
                    )
                    .when_some(git_stat, |this, (added, removed)| {
                        this.child(stat_text(p.success_text, format!("+{added}")))
                            .child(stat_text(p.danger_text, format!("-{removed}")))
                    })
                    .on_click({
                        let entity = entity.clone();
                        move |_, _, cx| {
                            let root = root.clone();
                            let path = path.clone();
                            entity.update(cx, |this, cx| {
                                this.open_change_file(&root, &path, cx);
                            });
                        }
                    }),
            );
        }
        if self.subagent_loading {
            tips = tips.child(tip_note("正在加载变更…", p.text_tertiary));
        } else if self.subagent_partial {
            tips = tips.child(tip_note(
                "部分子智能体记录暂时无法读取，已显示可恢复的内容。",
                p.text_tertiary,
            ));
        }
        if !self.stats_available {
            tips = tips.child(tip_note("Git 不可用，仅显示会话修改文件。", p.text_tertiary));
        }
        let content_scroll: my_gpui_kit::ScrollHandle = window
            .use_keyed_state("session-changes-pill-scroll", cx, |_, _| {
                my_gpui_kit::ScrollHandle::new()
            })
            .read(cx)
            .clone();
        let tips = crate::overlay::scroll_area(
            "session-changes-pill-content",
            crate::overlay::overlay_content_height(window, 420.0),
            &content_scroll,
            tips,
            cx,
        );
        let popover = MyPopover::new("session-changes-pill-popover")
            .placement(PopoverPlacement::Top)
            .controlled()
            .width(px(380.0))
            .open(open)
            .on_open_change({
                let entity = cx.entity();
                move |next, _, cx| {
                    entity.update(cx, |this, cx| {
                        if this.open != next {
                            this.open = next;
                            cx.notify();
                        }
                    });
                }
            })
            .trigger(trigger)
            .content(tips);
        div()
            .id("session-changes-pill-anchor")
            .test_support()
            .w_full()
            .flex()
            .justify_center()
            .pb_2()
            .child(popover)
            .into_any_element()
    }
}

fn stat_text(color: Hsla, text: String) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .font_family(crate::MONO_FONT_FAMILY)
        .text_xs()
        .text_color(color)
        .child(text)
}

fn tip_note(text: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(color)
        .child(text)
}

fn join_root(root: &str, path: &str) -> String {
    if root.is_empty() {
        path.to_string()
    } else {
        format!("{}/{}", root.trim_end_matches(['/', '\\']), path)
    }
}

fn parse_detached_subagents(payload: &Value) -> Vec<SubagentView> {
    payload
        .get("subagents")
        .or_else(|| payload.get("agents"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| parse_subagent(item, None))
        .filter(|view| view.detached != Some(false))
        .collect()
}

fn subagent_label(view: &SubagentView) -> String {
    view.description
        .clone()
        .filter(|label| !label.is_empty())
        .or_else(|| view.task.clone().filter(|label| !label.is_empty()))
        .unwrap_or_else(|| view.agent.clone())
}

fn status_signature(list: &[SubagentView]) -> Vec<(String, SubagentStatus)> {
    list.iter()
        .map(|view| (view.id.clone(), view.status))
        .collect()
}

/// 归一工作区路径：`/` 分隔、去尾斜杠；盘符 / UNC 路径大小写不敏感。
pub fn normalize_workspace_path(path: &str) -> String {
    let cleaned = path.replace('\\', "/").trim_end_matches('/').to_string();
    if cleaned.as_bytes().get(1) == Some(&b':') || cleaned.starts_with("//") {
        cleaned.to_lowercase()
    } else {
        cleaned
    }
}

fn same_workspace(left: &str, right: &str) -> bool {
    normalize_workspace_path(left) == normalize_workspace_path(right)
}

/// 取某个变更文件在当前工作区里的 Git 行数统计；附加目录或不同工作区返回 `None`。
pub fn git_change_for<'a>(
    git_changes: &'a HashMap<String, (u32, u32)>,
    workspace: &str,
    root: &str,
    path: &str,
) -> Option<&'a (u32, u32)> {
    if same_workspace(root, workspace) {
        git_changes.get(path)
    } else {
        None
    }
}

/// 胶囊总数只累计本会话变更过的文件；Git 行数只汇总当前工作区内命中的文件。
pub fn total_stats(
    changes: &SessionChanges,
    git_changes: &HashMap<String, (u32, u32)>,
    stats_available: bool,
    workspace: &str,
) -> PillTotals {
    let mut totals = PillTotals::default();
    if !stats_available {
        return totals;
    }
    let mut matched = 0usize;
    for item in &changes.changes {
        if let Some((added, removed)) =
            git_change_for(git_changes, workspace, &item.root, &item.path)
        {
            totals.added += added;
            totals.removed += removed;
            matched += 1;
        }
    }
    totals.available = matched > 0;
    totals
}

pub fn pill_label(count: usize, totals: &PillTotals) -> String {
    let base = format!("{count} 个文件变更");
    if totals.available {
        format!("{base} +{} -{}", totals.added, totals.removed)
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omp_core::session_changes::SessionFileChange;

    fn change(root: &str, path: &str) -> SessionFileChange {
        SessionFileChange {
            root: root.into(),
            path: path.into(),
            status: "success".into(),
            ..Default::default()
        }
    }

    #[test]
    fn normalizes_windows_paths_case_insensitively_and_posix_case_sensitively() {
        assert_eq!(normalize_workspace_path("G:\\Work\\App\\"), "g:/work/app");
        assert_eq!(normalize_workspace_path("g:/work/app"), "g:/work/app");
        assert_eq!(normalize_workspace_path("/srv/App"), "/srv/App");
        assert_ne!(
            normalize_workspace_path("/srv/App"),
            normalize_workspace_path("/srv/app")
        );
    }

    #[test]
    fn totals_only_sum_changes_inside_the_active_workspace() {
        let changes = SessionChanges {
            changes: vec![
                change("G:/work/app", "src/a.rs"),
                change("G:/shared", "lib/b.rs"),
                change("G:/work/app", "src/missing.rs"),
            ],
            unmatched: 0,
        };
        let mut git = HashMap::new();
        git.insert("src/a.rs".to_string(), (3, 1));
        git.insert("src/missing.rs".to_string(), (0, 0));
        git.insert("lib/b.rs".to_string(), (10, 10));
        let totals = total_stats(&changes, &git, true, "g:\\work\\app");
        assert_eq!(
            totals,
            PillTotals {
                added: 3,
                removed: 1,
                available: true
            }
        );
        assert_eq!(
            pill_label(3, &totals),
            "3 个文件变更 +3 -1".to_string()
        );
    }

    #[test]
    fn unavailable_stats_leave_label_without_counts() {
        let changes = SessionChanges {
            changes: vec![change("G:/work/app", "src/a.rs")],
            unmatched: 0,
        };
        let mut git = HashMap::new();
        git.insert("src/a.rs".to_string(), (1, 1));
        let totals = total_stats(&changes, &git, false, "G:/work/app");
        assert!(!totals.available);
        assert_eq!(pill_label(1, &totals), "1 个文件变更");
    }

    #[test]
    fn parses_detached_subagents_and_picks_labels() {
        let payload = serde_json::json!({"subagents": [
            {"id": "a", "agent": "explore", "description": "查代码", "detached": true, "status": "running"},
            {"id": "b", "agent": "task", "task": "前台任务", "detached": false},
            {"id": "c", "agent": "worker", "status": "completed"}
        ]});
        let views = parse_detached_subagents(&payload);
        let ids: Vec<&str> = views.iter().map(|view| view.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c"]);
        assert_eq!(subagent_label(&views[0]), "查代码");
        assert_eq!(subagent_label(&views[1]), "worker");
    }
}
