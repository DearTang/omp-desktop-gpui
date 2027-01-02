//! 会话内 Git 面板：对齐 Tauri 版的变更 / 分支 / 历史三页与内联 Diff。
//! 所有 Git 进程调用落在后台线程，避免大仓库阻塞 GPUI 帧。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use my_gpui_kit::{InputEvent, InputState, TextareaState};
use my_gpui_kit::ScrollableElement as _;
use my_gpui_kit::{
    div, prelude::FluentBuilder as _, px, App, AppContext as _, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use my_gpui_kit::{MyButton, MyCheckbox, MyDialog, MyInput, MyTextArea};
use omp_core::git_ops::{self, GitBranchInfo, GitChange, GitCommandOutput, GitCommit, GitCommitFile, GitDiffResult, GitLogEntry, GitStatus};
use omp_core::sidebar_state::REMOTE_PROJECT_PREFIX;

use crate::workbench::Workbench;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitTab { Changes, Branches, History }

pub const GIT_SECTIONS: [&str; 4] = ["conflicted", "staged", "unstaged", "untracked"];
pub fn section_title(section: &str) -> &'static str {
    match section { "conflicted" => "冲突", "staged" => "已暂存", "unstaged" => "未暂存", "untracked" => "未跟踪", "branch" => "分支对比", _ => "变更" }
}
pub fn is_untracked(change: &GitChange) -> bool { change.status.starts_with("??") || change.section == "untracked" }
pub fn classify_changes(changes: &[GitChange]) -> Vec<(&'static str, Vec<usize>)> {
    let mut groups = vec![("conflicted", vec![]), ("staged", vec![]), ("unstaged", vec![]), ("untracked", vec![])];
    for (index, change) in changes.iter().enumerate() {
        if change.conflicted {
            groups[0].1.push(index);
        } else if is_untracked(change) {
            groups[3].1.push(index);
        } else if change.staged || change.unstaged {
            if change.staged {
                groups[1].1.push(index);
            }
            if change.unstaged {
                groups[2].1.push(index);
            }
        } else if change.section == "staged" {
            groups[1].1.push(index);
        } else {
            groups[2].1.push(index);
        }
    }
    groups
}
pub fn branch_display_name(branch: &GitBranchInfo) -> String {
    if branch.kind == "remote" { branch.name.split_once('/').map(|(_, name)| name.to_string()).unwrap_or_else(|| branch.name.clone()) } else { branch.name.clone() }
}
pub fn filter_branches<'a>(branches: &'a [GitBranchInfo], query: &str, remote: bool) -> Vec<&'a GitBranchInfo> {
    let query = query.trim().to_lowercase();
    branches.iter().filter(|branch| (branch.kind == "remote") == remote).filter(|branch| query.is_empty() || branch.name.to_lowercase().contains(&query) || branch.upstream.as_deref().unwrap_or("").to_lowercase().contains(&query)).collect()
}
pub fn status_summary(status: &GitStatus) -> String {
    format!("{} · 变更 {} · ↑{} ↓{}", if status.branch.is_empty() { "(detached)" } else { &status.branch }, status.changes.len(), status.ahead, status.behind)
}
pub fn build_commit_prompt(branch: &str, changes: &[GitChange], diff: &str) -> String {
    let mut summary = String::new();
    for change in changes.iter().take(60) { summary.push_str(&format!("- {} ({})\n", change.path, change.kind)); }
    let truncated: String = diff.chars().take(12000).collect();
    format!("请根据下面的 Git 改动生成一条简洁的中文提交说明（不超过 72 个字符，只输出提交说明本身，不要解释、不要代码块）。\n当前分支：{branch}\n变更摘要：\n{summary}\n改动 diff：\n{truncated}\n")
}
pub fn sanitize_commit_message(raw: &str) -> String {
    let mut lines: Vec<String> = raw.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("```")).map(str::to_string).collect();
    if let Some(first) = lines.first_mut() {
        for prefix in ["提交说明：", "提交说明:", "Commit message:", "commit message:"] { if let Some(rest) = first.strip_prefix(prefix) { *first = rest.trim().to_string(); } }
        *first = first.trim_matches(|c| c == '"' || c == '\'' || c == '`').trim().to_string();
    }
    lines.truncate(6); lines.join("\n").trim().to_string()
}
pub fn local_commit_message(changes: &[GitChange]) -> String {
    if changes.is_empty() { return "更新工作区变更".into(); }
    let verb = if changes.iter().all(|c| c.kind == "added") { "新增" } else if changes.iter().all(|c| c.kind == "deleted") { "删除" } else if changes.iter().all(|c| c.kind == "renamed") { "重命名" } else { "修改" };
    let mut paths = Vec::new(); for c in changes { if !paths.contains(&c.path) { paths.push(c.path.clone()); } }
    if paths.len() > 3 { format!("{verb} {} 等 {} 个文件", paths[..3].join("、"), paths.len()) } else { format!("{verb} {}", paths.join("、")) }
}
pub fn resolve_generated_message(result: Result<String, String>, changes: &[GitChange]) -> (String, Option<String>) {
    let fallback = local_commit_message(changes);
    match result { Ok(raw) => { let clean = sanitize_commit_message(&raw); if clean.is_empty() { (fallback, Some("模型返回空内容，已使用基于真实变更的本地提交说明".into())) } else { (clean, None) } }, Err(error) => (fallback, Some(format!("模型调用不可用（{error}），已改用基于真实变更统计的本地提交说明"))) }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine { pub old_line: Option<u32>, pub new_line: Option<u32>, pub kind: char, pub text: String }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffComment { pub path: String, pub start_line: u32, pub end_line: u32, pub body: String }
pub fn parse_diff_lines(diff: &str) -> Vec<DiffLine> {
    let mut lines = Vec::new(); let (mut old_next, mut new_next) = (0u32, 0u32); let mut in_hunk = false;
    for raw in diff.lines() {
        if raw.starts_with("@@") {
            let mut parts = raw.split_whitespace(); let old = parts.nth(1).unwrap_or(""); let new = parts.next().unwrap_or("");
            old_next = old.trim_start_matches('-').split(',').next().and_then(|v| v.parse().ok()).unwrap_or(1);
            new_next = new.trim_start_matches('+').split(',').next().and_then(|v| v.parse().ok()).unwrap_or(1); in_hunk = true; continue;
        }
        if !in_hunk { continue; }
        if let Some(text) = raw.strip_prefix('+') { lines.push(DiffLine { old_line: None, new_line: Some(new_next), kind: '+', text: text.into() }); new_next += 1; }
        else if let Some(text) = raw.strip_prefix('-') { lines.push(DiffLine { old_line: Some(old_next), new_line: None, kind: '-', text: text.into() }); old_next += 1; }
        else if let Some(text) = raw.strip_prefix(' ') { lines.push(DiffLine { old_line: Some(old_next), new_line: Some(new_next), kind: ' ', text: text.into() }); old_next += 1; new_next += 1; }
        else if raw.starts_with("diff ") || raw.starts_with("index ") || raw.starts_with("--- ") || raw.starts_with("+++ ") { in_hunk = false; }
    }
    lines
}
pub fn select_diff_line(current: Option<usize>, clicked: usize, extend: bool) -> (usize, usize) { match (extend, current) { (true, Some(anchor)) => (anchor.min(clicked), anchor.max(clicked)), _ => (clicked, clicked) } }
pub fn validate_diff_comment(body: &str, stale: bool, line: Option<u32>) -> Result<DiffComment, String> {
    if body.trim().is_empty() { return Err("评论内容不能为空".into()); } if stale { return Err("Diff 已变化，请重新选择行后再评论".into()); }
    Ok(DiffComment { path: String::new(), start_line: line.ok_or("请先选择要评论的 Diff 行")?, end_line: line.ok_or("请先选择要评论的 Diff 行")?, body: body.trim().into() })
}
pub fn diff_comment_excerpt(lines: &[DiffLine], start: usize, end: usize) -> (u32, u32, String) {
    if lines.is_empty() { return (1, 1, String::new()); } let last = lines.len() - 1; let (a, b) = (start.min(last), end.min(last)); let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let mut first = None; let mut last_no = None; let mut excerpt = String::new();
    for (i, line) in lines[a..=b].iter().enumerate() { if let Some(n) = line.new_line.or(line.old_line) { first.get_or_insert(n); last_no = Some(n); } if i > 0 { excerpt.push('\n'); } excerpt.push(line.kind); excerpt.push_str(&line.text); }
    (first.unwrap_or(1), last_no.unwrap_or(1), excerpt)
}
pub fn graph_prefix(commit: &GitCommit) -> &'static str { match commit.parents.len() { 0 => "●", 1 => "○", _ => "◆" } }
#[derive(Clone, Debug)]
pub struct GitLaneNode {
    pub commit: GitLogEntry,
    pub lane: usize,
    pub lanes_before: Vec<usize>,
    pub lanes_after: Vec<usize>,
    pub merge_lanes: Vec<usize>,
    pub branch_from: Option<usize>,
}

/// 对齐 Tauri `layoutGitLanes`：按拓扑顺序把提交铺到分支泳道，分页窗口外的父提交不占道。
pub fn layout_git_lanes(commits: &[GitLogEntry]) -> (Vec<GitLaneNode>, usize) {
    let present: HashSet<&str> = commits.iter().map(|c| c.hash.as_str()).collect();
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut nodes: Vec<GitLaneNode> = Vec::new();
    fn claim<'a>(lanes: &mut Vec<Option<&'a str>>, head: Option<&'a str>) -> usize {
        if let Some(free) = lanes.iter().position(|item| item.is_none()) { lanes[free] = head; free }
        else { lanes.push(head); lanes.len() - 1 }
    }
    for (index, commit) in commits.iter().enumerate() {
        let lanes_before = lanes.iter().enumerate().filter_map(|(i, head)| head.map(|_| i)).collect::<Vec<_>>();
        let pointing = lanes.iter().enumerate().filter_map(|(i, head)| if *head == Some(commit.hash.as_str()) { Some(i) } else { None }).collect::<Vec<_>>();
        let mut merge_lanes = Vec::new();
        let lane = if let Some(first) = pointing.first().copied() {
            for other in pointing.iter().skip(1) { lanes[*other] = None; merge_lanes.push(*other); }
            first
        } else {
            claim(&mut lanes, None)
        };
        let branch_from = if pointing.is_empty() && index > 0 { Some(nodes[index - 1].lane) } else { None };
        let first_parent = commit.parents.first().filter(|parent| present.contains(parent.as_str())).map(String::as_str);
        lanes[lane] = first_parent;
        for parent in commit.parents.iter().skip(1) {
            if present.contains(parent.as_str()) { merge_lanes.push(claim(&mut lanes, Some(parent.as_str()))); }
        }
        let lanes_after = lanes.iter().enumerate().filter_map(|(i, head)| head.map(|_| i)).collect();
        nodes.push(GitLaneNode { commit: commit.clone(), lane, lanes_before, lanes_after, merge_lanes, branch_from });
    }
    let lane_count = lanes.len().max(1);
    (nodes, lane_count)
}

pub fn parse_remote_cwd(cwd: &str) -> Option<(String, String)> {
    let rest = cwd.strip_prefix(REMOTE_PROJECT_PREFIX)?; let (host, workspace) = rest.split_once(':')?;
    if host.trim().is_empty() || workspace.trim().is_empty() { None } else { Some((host.into(), workspace.into())) }
}

#[derive(Clone, Debug)]
enum GitAction {
    Stage(Vec<String>, bool), Discard(Vec<String>, bool, bool, Vec<String>), Commit(String), CreateBranch(String), Switch(String), CheckoutRemote(String), Delete(String, bool), Fetch, Pull, Push(bool), Operation(&'static str, String), Continue, Abort, Init,
}

pub struct GitPanel {
    workbench: Entity<Workbench>, status: GitStatus, remote: Option<(String, String, GitStatus)>, tab: GitTab,
    message: Entity<TextareaState>, branch_filter: Entity<InputState>, new_branch_input: Entity<InputState>, comment_input: Entity<TextareaState>,
    branches: Vec<GitBranchInfo>, commits: Vec<GitLogEntry>, history_has_more: bool, history_loading: bool,
    branch_changes: Vec<GitChange>, branch_changes_loaded: bool, branch_changes_error: String,
    expanded: HashSet<String>, diffs: HashMap<String, GitDiffResult>, diff_errors: HashMap<String, String>, diff_loading: Option<String>,
    commit_files: HashMap<String, Vec<GitCommitFile>>, commit_file_errors: HashMap<String, String>, commit_files_loading: Option<String>,
    include_unstaged: bool, push_after_commit: bool, busy: bool, loading: bool, ai_loading: bool, error: Option<String>,
    new_branch_open: bool, new_branch_error: Option<String>, pending_force_delete: Option<String>,
    confirmation: Option<(String, String, GitAction)>, operation_loading: bool,
    comment_open: bool, comment_line: Option<u32>, comment_key: Option<String>, comments: Vec<DiffComment>, focus: FocusHandle,
    selected_range: Option<(usize, usize)>, selected_anchor: Option<usize>, pending_ai_message: Option<String>, pending_ai_confirm: Option<String>,
    loaded_cwd: Option<String>, loaded_remote: bool, generation: u64, pending_clear_message: bool, _subscriptions: Vec<Subscription>,
}

fn diff_key(section: &str, path: &str) -> String { format!("{section}:{path}") }
fn short_path(path: &str) -> String { let parts: Vec<&str> = path.split('/').collect(); if parts.len() > 2 { format!("…/{}", parts[parts.len()-2..].join("/")) } else { path.into() } }
fn is_diverged(output: &str) -> bool { let s = output.to_lowercase(); ["not possible to fast-forward", "diverging", "cannot fast-forward", "无法快进"].iter().any(|x| s.contains(x)) }
fn is_rejected(output: &str) -> bool { let s = output.to_lowercase(); ["non-fast-forward", "fetch first", "[rejected]", "failed to push some refs"].iter().any(|x| s.contains(x)) }
fn is_not_fully_merged(output: &str) -> bool { let s = output.to_lowercase(); ["not fully merged", "未完全合并", "尚未合并"].iter().any(|x| s.contains(x)) }
fn diff_path_from_key(key: &str) -> String {
    if let Some(rest) = key.strip_prefix("commitfile:") {
        rest.split_once(':').map(|(_, path)| path).unwrap_or(rest).to_string()
    } else {
        key.split_once(':').map(|(_, path)| path).unwrap_or("").to_string()
    }
}
fn report<T: 'static>(cx: &mut Context<T>, result: &git_ops::GitCommandOutput) -> bool { if result.ok { true } else { let text = if result.output.trim().is_empty() { format!("Git 退出码 {:?}", result.exit_code) } else { result.output.trim().into() }; my_gpui_kit::services::toast_error(cx, text); false } }

impl GitPanel {
    pub fn new(workbench: Entity<Workbench>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let branch_filter = window.use_keyed_state("git-panel-branch-filter", cx, |window, cx| InputState::new(window, cx));
        let new_branch_input = window.use_keyed_state("git-panel-new-branch", cx, |window, cx| InputState::new(window, cx));
        let subscriptions = vec![cx.subscribe(&branch_filter, |_, _, _: &InputEvent, cx| cx.notify()), cx.subscribe(&new_branch_input, |_, _, _: &InputEvent, cx| cx.notify())];
        let (loaded_dirs, loaded_session) = { let wb = workbench.read(cx); (wb.dirs.clone(), wb.active_id.clone().unwrap_or_default()) };
        let comments: Vec<DiffComment> = omp_core::diff_comment::load_comments(&loaded_dirs, &loaded_session).into_iter().map(|item| DiffComment { path: item.path, start_line: item.start_line, end_line: item.end_line, body: item.comment }).collect();
        Self { workbench, status: GitStatus::default(), remote: None, tab: GitTab::Changes,
            message: window.use_keyed_state("git-panel-message", cx, |window, cx| TextareaState::new(window, cx)), branch_filter, new_branch_input,
            comment_input: window.use_keyed_state("git-panel-comment", cx, |window, cx| TextareaState::new(window, cx)),
            branches: vec![], commits: vec![], history_has_more: false, history_loading: false, branch_changes: vec![], branch_changes_loaded: false, branch_changes_error: String::new(),
            expanded: HashSet::new(), diffs: HashMap::new(), diff_errors: HashMap::new(), diff_loading: None, commit_files: HashMap::new(), commit_file_errors: HashMap::new(), commit_files_loading: None,
            include_unstaged: false, push_after_commit: false, busy: false, loading: false, ai_loading: false, error: None, new_branch_open: false, new_branch_error: None, pending_force_delete: None,
            confirmation: None, operation_loading: false, comment_open: false, comment_line: None, comment_key: None, comments, focus: cx.focus_handle(), selected_range: None, selected_anchor: None,
            pending_ai_message: None, pending_ai_confirm: None, loaded_cwd: None, loaded_remote: false, generation: 0, pending_clear_message: false, _subscriptions: subscriptions }
    }
    fn cwd(&self, cx: &App) -> String { self.workbench.read(cx).active_cwd.clone().unwrap_or_default() }
    fn fail(&mut self, error: String, cx: &mut Context<Self>) { self.error = Some(error.clone()); my_gpui_kit::services::toast_error(cx, error); }
    pub fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd(cx); let remote = parse_remote_cwd(&cwd).is_some();
        if self.loaded_cwd.as_deref() != Some(cwd.as_str()) || self.loaded_remote != remote {
            self.loaded_cwd = Some(cwd); self.loaded_remote = remote; self.generation += 1; self.busy = false; self.ai_loading = false; self.history_loading = false; self.commit_files_loading = None; self.diff_loading = None; self.branch_changes_error.clear();
            self.expanded.clear(); self.diffs.clear(); self.diff_errors.clear(); self.commit_files.clear(); self.commits.clear(); self.branches.clear(); self.branch_changes.clear(); self.branch_changes_loaded = false;
            self.refresh(cx);
        }
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd(cx); self.error = None;
        if cwd.is_empty() { self.status = GitStatus::default(); self.error = Some("请先选择项目工作区".into()); cx.notify(); return; }
        if let Some((host, workspace)) = parse_remote_cwd(&cwd) {
            self.loading = true; cx.notify(); let generation = self.generation;
            cx.spawn(async move |weak, cx| {
                let result = cx.background_executor().spawn({ let host = host.clone(); let workspace = workspace.clone(); async move { git_ops::remote_status(&host, &workspace) } }).await;
                let _ = weak.update(cx, |this, cx| { if generation != this.generation { return; } this.loading = false; match result { Ok(status) => { this.remote = Some((host, workspace, status)); this.status = GitStatus::default(); }, Err(error) => { this.remote = Some((host, workspace, GitStatus::default())); this.error = Some(error); } } cx.notify(); });
            }).detach(); return;
        }
        self.remote = None; self.loading = true; cx.notify(); let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move { git_ops::status(PathBuf::from(cwd).as_path()) }).await;
            let _ = weak.update(cx, |this, cx| {
                if generation != this.generation { return; } this.loading = false;
                match result { Ok(status) => { this.status = status; if this.tab == GitTab::Changes { this.load_branch_changes(cx); } }, Err(error) => this.error = Some(error) } cx.notify();
            });
        }).detach();
    }
    fn load_branches(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd(cx); if cwd.is_empty() || parse_remote_cwd(&cwd).is_some() { return; } let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move { git_ops::branches_detailed(PathBuf::from(cwd).as_path(), true) }).await;
            let _ = weak.update(cx, |this, cx| { if generation == this.generation { if let Ok(branches) = result { this.branches = branches; } cx.notify(); } });
        }).detach();
    }
    fn load_history(&mut self, reset: bool, cx: &mut Context<Self>) {
        if self.history_loading { return; } let cwd = self.cwd(cx); if cwd.is_empty() || parse_remote_cwd(&cwd).is_some() { return; }
        let skip = if reset { 0 } else { self.commits.len() }; self.history_loading = true; cx.notify(); let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move { git_ops::log_page(PathBuf::from(cwd).as_path(), skip, 50) }).await;
            let _ = weak.update(cx, |this, cx| { if generation != this.generation { return; } this.history_loading = false; match result { Ok(page) => { if reset { this.commits = page.commits; } else { this.commits.extend(page.commits); } this.history_has_more = page.has_more; }, Err(error) => this.fail(error, cx) } cx.notify(); });
        }).detach();
    }
    fn load_branch_changes(&mut self, cx: &mut Context<Self>) {
        if self.branch_changes_loaded { return; } let cwd = self.cwd(cx); if cwd.is_empty() || parse_remote_cwd(&cwd).is_some() { return; }
        let generation = self.generation; cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move { git_ops::branch_changes(PathBuf::from(cwd).as_path()) }).await;
            let _ = weak.update(cx, |this, cx| { if generation != this.generation { return; } this.branch_changes_loaded = true; match result { Ok(changes) => this.branch_changes = changes, Err(error) => { this.branch_changes.clear(); if !error.contains("没有上游") { this.branch_changes_error = error; } } } cx.notify(); });
        }).detach();
    }
    fn after_mutation(&mut self, cx: &mut Context<Self>) {
        self.generation += 1; self.expanded.clear(); self.diffs.clear(); self.diff_errors.clear(); self.commit_files.clear(); self.commit_file_errors.clear(); self.branch_changes_loaded = false; self.branch_changes_error.clear(); self.selected_range = None; self.selected_anchor = None; self.comment_key = None;
        self.refresh(cx); match self.tab { GitTab::Branches => self.load_branches(cx), GitTab::History => self.load_history(true, cx), GitTab::Changes => self.load_branch_changes(cx) }
    }
    fn start_action(&mut self, action: GitAction, cx: &mut Context<Self>) {
        if self.busy { return; } let cwd = self.cwd(cx); if cwd.is_empty() || parse_remote_cwd(&cwd).is_some() { self.fail("当前工作区不支持此 Git 操作".into(), cx); return; }
        let pull = matches!(&action, GitAction::Pull); let push = matches!(&action, GitAction::Push(false)); let delete = match &action { GitAction::Delete(name, false) => Some(name.clone()), _ => None };
        self.busy = true; self.error = None; cx.notify(); let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move {
                let path = PathBuf::from(cwd);
                match action {
                    GitAction::Stage(paths, staged) => git_ops::stage_changes(&path, &paths, staged),
                    GitAction::Discard(paths, untracked, staged, originals) => git_ops::discard_changes(&path, &paths, untracked, staged, &originals),
                    GitAction::Commit(message) => git_ops::commit_changes(&path, &message),
                    GitAction::CreateBranch(name) => git_ops::create_branch(&path, &name, None),
                    GitAction::Switch(name) => git_ops::switch_branch(&path, &name),
                    GitAction::CheckoutRemote(name) => git_ops::checkout_remote_branch(&path, &name).map(|_| GitCommandOutput { ok: true, ..Default::default() }),
                    GitAction::Delete(name, force) => git_ops::delete_branch(&path, &name, force),
                    GitAction::Fetch => git_ops::fetch_remote(&path), GitAction::Pull => git_ops::pull_branch(&path, "ff-only"), GitAction::Push(force) => git_ops::push_branch(&path, force),
                    GitAction::Operation(kind, name) => git_ops::run_operation(&path, kind, Some(&name)),
                    GitAction::Continue => git_ops::run_operation(&path, "continue", None), GitAction::Abort => git_ops::run_operation(&path, "abort", None), GitAction::Init => git_ops::init_repo(&path),
                }
            }).await;
            let _ = weak.update(cx, |this, cx| {
                this.busy = false; if generation != this.generation { cx.notify(); return; }
                match result { Ok(output) => {
                    if !output.ok {
                        if pull && is_diverged(&output.output) { this.confirmation = Some(("分支已分叉".into(), "无法快进拉取。请先抓取并合并远程改动，或中止后手动变基。".into(), GitAction::Fetch)); }
                        else if push && is_rejected(&output.output) { this.confirmation = Some(("推送被拒绝".into(), "远程存在本地没有的提交，强制推送会覆盖远程历史。建议先抓取并合并。".into(), GitAction::Push(true))); }
                        else if let Some(name) = delete { if is_not_fully_merged(&output.output) { this.pending_force_delete = Some(name); } else { let _ = report(cx, &output); } }
                        else { let _ = report(cx, &output); }
                    } else { this.after_mutation(cx); return; }
                }, Err(error) => this.fail(error, cx) } cx.notify();
            });
        }).detach();
    }
    fn toggle_diff(&mut self, section: &str, path: &str, cx: &mut Context<Self>) {
        let key = diff_key(section, path); if !self.expanded.insert(key.clone()) { self.expanded.remove(&key); self.selected_range = None; self.selected_anchor = None; cx.notify(); return; } self.selected_range = None; self.selected_anchor = None;
        cx.notify(); if self.diffs.contains_key(&key) { return; } self.diff_loading = Some(key.clone());
        let cwd = self.cwd(cx); let owned_path = path.to_string(); let owned_section = section.to_string(); let owned_key = key.clone(); let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move { git_ops::diff_section(PathBuf::from(cwd).as_path(), &owned_path, &owned_section) }).await;
            let _ = weak.update(cx, |this, cx| { if generation != this.generation { return; } if this.diff_loading.as_ref() == Some(&owned_key) { this.diff_loading = None; } match result { Ok(diff) => { this.diffs.insert(owned_key.clone(), diff); this.diff_errors.remove(&owned_key); }, Err(error) => { this.diff_errors.insert(owned_key.clone(), error); } } cx.notify(); });
        }).detach();
    }
    fn toggle_commit_file(&mut self, hash: &str, path: &str, cx: &mut Context<Self>) {
        let key = format!("commitfile:{hash}:{path}");
        if !self.expanded.insert(key.clone()) { self.expanded.remove(&key); self.selected_range = None; self.selected_anchor = None; cx.notify(); return; }
        self.selected_range = None; self.selected_anchor = None; cx.notify(); if self.diffs.contains_key(&key) { return; }
        self.diff_loading = Some(key.clone());
        let cwd = self.cwd(cx); let owned_hash = hash.to_string(); let owned_path = path.to_string(); let owned_key = key.clone(); let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move { git_ops::commit_file_diff(PathBuf::from(cwd).as_path(), &owned_hash, &owned_path) }).await;
            let _ = weak.update(cx, |this, cx| {
                if generation != this.generation { return; }
                if this.diff_loading.as_ref() == Some(&owned_key) { this.diff_loading = None; }
                match result { Ok(diff) => { this.diffs.insert(owned_key.clone(), diff); this.diff_errors.remove(&owned_key); }, Err(error) => { this.diff_errors.insert(owned_key.clone(), error); } }
                cx.notify();
            });
        }).detach();
    }
    fn toggle_commit(&mut self, hash: &str, cx: &mut Context<Self>) {
        if !self.expanded.insert(format!("commit:{hash}")) { self.expanded.remove(&format!("commit:{hash}")); cx.notify(); return; }
        cx.notify(); if self.commit_files.contains_key(hash) { return; } self.commit_files_loading = Some(hash.into());
        let cwd = self.cwd(cx); let owned_hash = hash.to_string(); let spawn_hash = owned_hash.clone(); let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move { git_ops::commit_files(PathBuf::from(cwd).as_path(), &spawn_hash) }).await;
            let _ = weak.update(cx, |this, cx| { if generation != this.generation { return; } this.commit_files_loading = None; match result { Ok(files) => { this.commit_files.insert(owned_hash.clone(), files); this.commit_file_errors.remove(&owned_hash); }, Err(error) => { this.commit_file_errors.insert(owned_hash.clone(), error); } } cx.notify(); });
        }).detach();
    }
    fn set_tab(&mut self, tab: GitTab, cx: &mut Context<Self>) { self.tab = tab; match tab { GitTab::Branches => { if self.branches.is_empty() { self.load_branches(cx); } }, GitTab::History => { if self.commits.is_empty() { self.load_history(true, cx); } }, GitTab::Changes => self.load_branch_changes(cx) } cx.notify(); }
    fn stage_group(&mut self, section: &str, paths: Vec<String>, staged: bool, cx: &mut Context<Self>) { self.start_action(GitAction::Stage(paths, staged), cx); let _ = section; }
    fn request_discard(&mut self, section: &str, changes: Vec<GitChange>, cx: &mut Context<Self>) {
        let untracked = section == "untracked"; let files: Vec<String> = changes.iter().take(3).map(|c| c.path.clone()).collect();
        self.confirmation = Some((if untracked { "删除未跟踪文件" } else { "丢弃改动" }.into(), format!("将丢弃 {} 个文件（{}）。此操作不可撤销。", changes.len(), files.join("、")), GitAction::Discard(changes.iter().map(|c| c.path.clone()).collect(), untracked, section == "staged", changes.iter().filter_map(|c| c.original_path.clone()).collect()))); cx.notify();
    }
    fn commit(&mut self, cx: &mut Context<Self>) {
        if self.busy { return; }
        if !self.status.identity_configured { self.fail("尚未配置 Git 提交身份（user.name / user.email）".into(), cx); return; }
        if self.status.changes.iter().any(|c| c.conflicted) { self.fail("存在未解决的冲突，请先解决后再提交".into(), cx); return; }
        let message = self.message.read(cx).value().trim().to_string();
        if message.is_empty() { self.fail("请填写提交说明".into(), cx); return; }
        let staged = self.status.changes.iter().any(|c| c.section == "staged");
        let unstaged: Vec<String> = self.status.changes.iter().filter(|c| c.section == "unstaged" || c.section == "untracked").map(|c| c.path.clone()).collect();
        if !staged && unstaged.is_empty() { self.fail("没有可提交的改动".into(), cx); return; }
        if !staged && !self.include_unstaged { self.fail("没有已暂存的改动".into(), cx); return; }
        let cwd = self.cwd(cx); if cwd.is_empty() { return; }
        let include_unstaged = self.include_unstaged; let push = self.push_after_commit;
        self.busy = true; self.error = None; cx.notify(); let generation = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(async move {
                let path = PathBuf::from(cwd);
                if include_unstaged && !unstaged.is_empty() {
                    let staged_result = git_ops::stage_changes(&path, &unstaged, true)?;
                    if !staged_result.ok { return Ok((staged_result, None)); }
                }
                let committed = git_ops::commit_changes(&path, &message)?;
                if !committed.ok { return Ok((committed, None)); }
                let push_failed = if push {
                    let pushed = git_ops::push_branch(&path, false)?;
                    if !pushed.ok { Some(pushed) } else { None }
                } else { None };
                Ok((committed, push_failed))
            }).await;
            let _ = weak.update(cx, |this, cx| {
                this.busy = false; if generation != this.generation { cx.notify(); return; }
                match result { Ok((output, push_failed)) => {
                    if report(cx, &output) { this.pending_clear_message = true; this.after_mutation(cx); }
                    if let Some(pushed) = push_failed { let _ = report(cx, &pushed); }
                }, Err(error) => this.fail(error, cx) }
            });
        }).detach();
    }
    fn generate_commit_message(&mut self, cx: &mut Context<Self>) {
        if self.ai_loading { return; } let cwd = self.cwd(cx); if cwd.is_empty() || parse_remote_cwd(&cwd).is_some() { self.fail("当前工作区不支持生成提交说明".into(), cx); return; }
        let include_unstaged = self.include_unstaged; let branch = self.status.branch.clone(); let changes = self.status.changes.clone(); let diff_cwd = cwd.clone();
        let (dirs, model) = { let wb = self.workbench.read(cx); (wb.dirs.clone(), wb.selected_model.clone()) }; self.ai_loading = true; cx.notify();
        cx.spawn(async move |weak, cx| {
            let prompt_changes = changes.clone();
            let prepared = cx.background_executor().spawn(async move {
                let path = PathBuf::from(diff_cwd);
                let staged = git_ops::diff(&path, None, true).unwrap_or_default();
                let unstaged = if include_unstaged || staged.trim().is_empty() { git_ops::diff(&path, None, false).unwrap_or_default() } else { String::new() };
                if staged.trim().is_empty() && unstaged.trim().is_empty() { return Err("没有可供生成提交说明的改动".to_string()); }
                Ok(build_commit_prompt(&branch, &prompt_changes, &format!("{staged}\n{unstaged}")))
            }).await;
            let instruction = match prepared { Ok(instruction) => instruction, Err(error) => { let _ = weak.update(cx, |this, cx| { this.ai_loading = false; this.error = Some(error); cx.notify(); }); return; } };
            let result = if model.trim().is_empty() { Err("未选择模型".into()) } else { cx.background_executor().spawn(async move { crate::oneshot::ask_cancellable(&dirs, &cwd, &model, &instruction, Arc::new(AtomicBool::new(false))) }).await };
            let (generated, note) = resolve_generated_message(result, &changes);
            let _ = weak.update(cx, |this, cx| { this.ai_loading = false; this.error = note; if this.message.read(cx).value().trim().is_empty() { this.pending_ai_message = Some(generated); } else { this.pending_ai_confirm = Some(generated); } cx.notify(); });
        }).detach();
    }
    fn render_diff(&self, key: &str, weak: my_gpui_kit::WeakEntity<Self>, cx: &App) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx);
        if self.diff_loading.as_ref() == Some(&key.to_string()) { return div().p_2().text_xs().text_color(p.text_tertiary).child("正在加载 Diff…").into_any_element(); }
        if let Some(error) = self.diff_errors.get(key) { return div().p_2().text_xs().text_color(p.danger_text).child(error.clone()).into_any_element(); }
        let Some(diff) = self.diffs.get(key) else { return div().into_any_element(); };
        if diff.availability == "empty" { return div().p_2().text_xs().text_color(p.text_tertiary).child("没有可显示的文本差异").into_any_element(); }
        if diff.availability == "binary" || diff.availability == "truncated" { return div().p_2().text_xs().text_color(p.text_tertiary).child(if diff.summary.is_empty() { "二进制文件没有可预览的文本差异".into() } else { diff.summary.clone() }).into_any_element(); }
        let lines = parse_diff_lines(&diff.patch); let mut body = div().flex().flex_col().gap_1().p_2();
        if !diff.summary.is_empty() { body = body.child(div().text_xs().text_color(p.text_tertiary).child(diff.summary.clone())); }
        let range = self.selected_range; let anchor = self.selected_anchor;
        body = body.child(div().id(format!("git-diff-{key}")).flex().flex_col().border_1().border_color(p.border_subtle).rounded(px(4.0)).overflow_hidden().track_focus(&self.focus).children(lines.iter().enumerate().map(|(index, line)| {
            let selected = range.map(|(a, b)| index >= a.min(b) && index <= a.max(b)).unwrap_or(false);
            let color = match line.kind { '+' => p.success_text, '-' => p.danger_text, _ => p.text_secondary };
            let bg = if selected { p.accent_subtle } else { match line.kind { '+' => p.success_subtle, '-' => p.danger_subtle, _ => p.bg_elevated } };
            let click_weak = weak.clone(); let key_owned = key.to_string();
            div().id(format!("diff-{key}-{index}")).flex().w_full().min_w_0().bg(bg).text_color(color).cursor_pointer().on_click(move |event, window, cx| {
                if let Some(entity) = click_weak.upgrade() { entity.update(cx, |this, cx| { let extend = event.modifiers().shift || event.modifiers().control; let (a, b) = select_diff_line(anchor, index, extend); this.selected_range = Some((a, b)); this.selected_anchor = Some(a); this.comment_key = Some(key_owned.clone()); this.focus.focus(window, cx); cx.notify(); }); }
            }).child(div().w(px(34.0)).flex_none().text_right().pr_1().text_xs().text_color(p.text_tertiary).child(line.old_line.map(|n| n.to_string()).unwrap_or_default())).child(div().w(px(34.0)).flex_none().text_right().pr_1().text_xs().text_color(p.text_tertiary).child(line.new_line.map(|n| n.to_string()).unwrap_or_default())).child(div().flex_1().min_w_0().px_1().font_family("Consolas").text_xs().whitespace_normal().child(line.text.clone()))
        })));
        if let Some((a, b)) = range { let (start, end, _) = diff_comment_excerpt(&lines, a, b); let comment_weak = weak.clone(); body = body.child(MyButton::new(format!("diff-comment-{key}")).label("添加评论").on_click(move |window, cx| { if let Some(entity) = comment_weak.upgrade() { entity.update(cx, |this, cx| { this.comment_open = true; this.comment_line = Some(start); this.selected_range = Some((a, b)); this.comment_input.update(cx, |input, cx| input.set_value("", window, cx)); cx.notify(); }); } })).child(div().text_xs().text_color(p.text_tertiary).child(format!("已选 L{start}–L{end}"))); }
        body.into_any_element()
    }
    fn render_changes(&self, weak: my_gpui_kit::WeakEntity<Self>, cx: &App) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx); let mut column = div().id("git-panel-changes").flex().flex_col().gap_1().p_2();
        column = column.child(div().text_xs().text_color(p.text_tertiary).child(status_summary(&self.status)));
        if !self.branch_changes_error.is_empty() { column = column.child(div().text_xs().text_color(p.text_tertiary).child(self.branch_changes_error.clone())); }
        for (section, indices) in classify_changes(&self.status.changes).into_iter().chain(std::iter::once(("branch", (0..self.branch_changes.len()).collect::<Vec<_>>()))) {
            let changes: Vec<GitChange> = if section == "branch" { self.branch_changes.clone() } else { indices.iter().map(|i| self.status.changes[*i].clone()).collect() };
            if changes.is_empty() { continue; }
            let paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
            column = column.child(div().mt_1().flex().items_center().gap_1().text_xs().text_color(p.text_secondary).child(format!("{} ({})", section_title(section), changes.len())).child(div().flex_1()));
            if section == "staged" || section == "unstaged" || section == "untracked" {
                let weak_stage = weak.clone(); let stage_paths = paths.clone(); let staged = section == "staged"; let weak_discard = weak.clone(); let discard_changes = changes.clone();
                column = column.child(div().flex().gap_1().child(MyButton::new(format!("git-stage-group-{section}")).label(if staged { "全部取消暂存" } else { "全部暂存" }).on_click(move |_, cx| { if let Some(e) = weak_stage.upgrade() { e.update(cx, |this, cx| this.stage_group(section, stage_paths.clone(), staged, cx)); } })).when(section != "staged", |this| this.child(MyButton::new(format!("git-discard-group-{section}")).label("丢弃").on_click(move |_, cx| { if let Some(e) = weak_discard.upgrade() { e.update(cx, |this, cx| this.request_discard(section, discard_changes.clone(), cx)); } }))));
            }
            for change in changes {
                let key = diff_key(section, &change.path); let expanded = self.expanded.contains(&key);
                let color = match change.kind.as_str() { "added" => p.success_text, "deleted" => p.danger_text, "renamed" => p.accent, _ => p.warning };
                let weak_open = weak.clone(); let open_key = key.clone(); let open_path = change.path.clone(); let weak_stage = weak.clone(); let stage_path = change.path.clone(); let stage_section = section.to_string(); let stage_staged = section == "staged";
                let mut row = div().flex().items_center().gap_1().text_xs().child(div().id(format!("git-change-{key}")).flex_1().min_w_0().flex().items_center().gap_1().cursor_pointer().on_click(move |_, _, cx| { if let Some(e) = weak_open.upgrade() { e.update(cx, |this, cx| this.toggle_diff(&open_key.split_once(':').map(|x| x.0).unwrap_or("unstaged"), &open_path, cx)); } }).child(div().text_color(p.text_tertiary).child(if expanded { "▾" } else { "▸" })).child(div().w(px(16.0)).text_color(color).child(match change.kind.as_str() { "added" => "A", "deleted" => "D", "renamed" => "R", _ => "M" })).child(div().flex_1().min_w_0().truncate().font_family("Consolas").child(change.path.clone())));
                if change.added > 0 { row = row.child(div().text_color(p.success_text).child(format!("+{}", change.added))); } if change.removed > 0 { row = row.child(div().text_color(p.danger_text).child(format!("-{}", change.removed))); }
                if section == "staged" || section == "unstaged" || section == "untracked" { row = row.child(MyButton::new(format!("git-stage-{key}")).label(if stage_staged { "取消暂存" } else { "暂存" }).on_click(move |_, cx| { if let Some(e) = weak_stage.upgrade() { e.update(cx, |this, cx| this.stage_group(&stage_section, vec![stage_path.clone()], stage_staged, cx)); } })); }
                column = column.child(row); if expanded { column = column.child(self.render_diff(&key, weak.clone(), cx)); }
            }
        }
        if self.status.changes.is_empty() && self.branch_changes.is_empty() { column = column.child(div().py_3().text_xs().text_color(p.text_tertiary).child("工作区干净，没有待处理变更")); }
        column.into_any_element()
    }
    fn render_branches(&self, weak: my_gpui_kit::WeakEntity<Self>, cx: &App) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx); let query = self.branch_filter.read(cx).value().to_string(); let filter = self.branch_filter.clone();
        let mut column = div().id("git-panel-branches").flex().flex_col().gap_1().p_2().text_xs();
        let weak_new = weak.clone(); column = column.child(div().flex().gap_1().child(div().flex_1().min_w_0().child(MyInput::new(&filter).placeholder("搜索分支"))).child(MyButton::new("git-branch-new").label("新建分支").on_click(move |window, cx| { if let Some(e) = weak_new.upgrade() { e.update(cx, |this, cx| { this.new_branch_open = true; this.new_branch_error = None; this.new_branch_input.update(cx, |input, cx| input.set_value("", window, cx)); cx.notify(); }); } })));
        for remote in [false, true] {
            let items = filter_branches(&self.branches, &query, remote); if items.is_empty() { continue; }
            column = column.child(div().mt_1().text_color(p.text_tertiary).child(if remote { "远程分支" } else { "本地分支" }));
            for branch in items {
                let name = branch.name.clone(); let mut row = div().flex().items_center().gap_1().py_1().when(branch.is_current, |this| this.bg(p.accent_subtle)).child(div().text_color(if branch.is_current { p.accent } else { p.text_tertiary }).child(if branch.is_current { "●" } else { "○" })).child(div().flex_1().min_w_0().truncate().child(branch_display_name(branch)));
                if branch.ahead > 0 { row = row.child(div().text_color(p.accent).child(format!("↑{}", branch.ahead))); } if branch.behind > 0 { row = row.child(div().text_color(p.danger_text).child(format!("↓{}", branch.behind))); }
                if let Some(upstream) = &branch.upstream { row = row.child(div().max_w(px(100.0)).truncate().text_color(p.text_tertiary).child(upstream.clone())); }
                if remote { let w = weak.clone(); let n = name.clone(); row = row.child(MyButton::new(format!("git-checkout-{name}")).label("检出").on_click(move |_, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| this.start_action(GitAction::CheckoutRemote(n.clone()), cx)); } })); }
                else if !branch.is_current {
                    let w = weak.clone(); let n = name.clone(); let wd = weak.clone(); let nd = name.clone(); let wo = weak.clone(); let no = name.clone(); let wr = weak.clone(); let nr = name.clone();
                    row = row.child(MyButton::new(format!("git-switch-{name}")).label("切换").on_click(move |_, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| { if this.status.operation.is_some() { this.fail("请先完成或中止当前 Git 操作".into(), cx); } else { this.start_action(GitAction::Switch(n.clone()), cx); } }); } })).child(MyButton::new(format!("git-merge-{name}")).label("合并").on_click(move |_, cx| { if let Some(e) = wo.upgrade() { e.update(cx, |this, cx| this.start_action(GitAction::Operation("merge", no.clone()), cx)); } })).child(MyButton::new(format!("git-rebase-{name}")).label("变基").on_click(move |_, cx| { if let Some(e) = wr.upgrade() { e.update(cx, |this, cx| this.start_action(GitAction::Operation("rebase", nr.clone()), cx)); } })).child(MyButton::new(format!("git-delete-{name}")).label("删除").on_click(move |_, cx| { if let Some(e) = wd.upgrade() { e.update(cx, |this, cx| { this.confirmation = Some(("删除分支".into(), format!("确定删除分支 {nd}？"), GitAction::Delete(nd.clone(), false))); cx.notify(); }); } }));
                }
                column = column.child(row);
            }
        }
        if self.branches.is_empty() { column = column.child(div().py_3().text_color(p.text_tertiary).child(if self.loading { "正在加载分支…" } else { "暂无分支" })); }
        column.into_any_element()
    }
    fn render_graph_node(node: &GitLaneNode, lane_count: usize, p: &my_gpui_kit::theme::Palette) -> my_gpui_kit::AnyElement {
        let lane_x = |lane: usize| px((lane * 14 + 4) as f32);
        let graph = div().relative().flex_none().w(px((lane_count * 14) as f32)).h(px(22.0)).children(node.lanes_before.iter().map(|lane| div().absolute().top_0().bottom_0().left(lane_x(*lane)).w(px(1.0)).bg(p.border_subtle))).children(node.lanes_after.iter().map(|lane| div().absolute().top_0().bottom_0().left(lane_x(*lane)).w(px(1.0)).bg(p.border_subtle)));
        let mut graph = graph.children(node.merge_lanes.iter().map(|lane| div().absolute().top(px(10.0)).left(lane_x(*lane.min(&node.lane))).w(px(((*lane as isize - node.lane as isize).abs() * 14) as f32)).h(px(1.0)).bg(p.border_subtle)));
        if let Some(from) = node.branch_from {
            let left = lane_x(from.min(node.lane));
            graph = graph.child(div().absolute().top(px(10.0)).left(left).w(px(((from as isize - node.lane as isize).abs() * 14) as f32)).h(px(1.0)).bg(p.border_subtle));
        }
        graph.child(div().absolute().top(px(6.0)).left(lane_x(node.lane)).w(px(9.0)).h(px(9.0)).rounded(px(5.0)).bg(if !node.commit.refs.is_empty() { p.accent } else if node.commit.parents.len() > 1 { p.warning } else { p.text_secondary }).border_2().border_color(p.bg_base)).into_any_element()
    }
    fn render_history(&self, weak: my_gpui_kit::WeakEntity<Self>, cx: &App) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx); let mut column = div().id("git-commit-graph").flex().flex_col().gap_1().p_2().text_xs();
        if self.commits.is_empty() { return column.child(div().py_3().text_color(p.text_tertiary).child(if self.history_loading { "正在加载历史…" } else { "暂无提交历史" })).into_any_element(); }
        let (nodes, lane_count) = layout_git_lanes(&self.commits);
        for node in &nodes {
            let commit = &node.commit;
            let hash = commit.hash.clone(); let expanded = self.expanded.contains(&format!("commit:{hash}"));
            let w = weak.clone(); let h = hash.clone(); let mut row = div().id(format!("git-commit-row-{hash}")).flex().items_center().gap_1().py_1().cursor_pointer().on_click(move |_, _, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| this.toggle_commit(&h, cx)); } }).child(Self::render_graph_node(node, lane_count, &p)).child(div().text_color(p.text_tertiary).font_family("Consolas").child(commit.short.clone())).child(div().flex_1().min_w_0().truncate().child(commit.subject.clone())).children(commit.refs.iter().map(|r| div().px_1().rounded(px(3.0)).bg(p.accent_subtle).text_color(p.accent).child(r.clone()))).child(div().text_color(p.text_tertiary).child(commit.author.clone())).child(div().text_color(p.text_tertiary).child(if expanded { "▾" } else { "▸" }));
            if commit.author != commit.committer && !commit.committer.is_empty() { row = row.child(div().text_color(p.text_tertiary).child(format!("→ {}", commit.committer))); }
            column = column.child(row);
            if expanded {
                column = column.child(div().pl_6().pr_1().pb_2().flex().flex_col().gap_1().child(div().text_color(p.text_tertiary).child(format!("提交者 {} · {}", commit.committer, commit.committer_timestamp))));
                if !commit.body.is_empty() { column = column.child(div().p_1().rounded(px(4.0)).bg(p.bg_elevated).whitespace_normal().child(commit.body.clone())); }
                if self.commit_files_loading.as_deref() == Some(hash.as_str()) { column = column.child(div().text_color(p.text_tertiary).child("正在加载提交文件…")); }
                if let Some(error) = self.commit_file_errors.get(&hash) { column = column.child(div().text_color(p.danger_text).child(error.clone())); }
                if let Some(files) = self.commit_files.get(&hash) {
                    if files.is_empty() { column = column.child(div().text_color(p.text_tertiary).child(if commit.parents.len() > 1 { "合并提交没有文件差异" } else { "该提交没有文件变更" })); }
                    for file in files {
                        let key = format!("commitfile:{hash}:{}", file.path); let expanded = self.expanded.contains(&key);
                        let w_file = weak.clone(); let h = hash.clone(); let file_path = file.path.clone();
                        column = column.child(div().id(format!("git-commit-file-{key}")).flex().gap_1().cursor_pointer().on_click(move |_, _, cx| {
                            if let Some(e) = w_file.upgrade() { e.update(cx, |this, cx| this.toggle_commit_file(&h, &file_path, cx)); }
                        }).child(div().text_color(p.text_tertiary).child(if expanded { "▾" } else { "▸" })).child(div().flex_1().min_w_0().truncate().font_family("Consolas").child(short_path(&file.path))).child(div().text_color(p.success_text).child(format!("+{}", file.added))).child(div().text_color(p.danger_text).child(format!("-{}", file.removed))));
                        if expanded { column = column.child(self.render_diff(&key, weak.clone(), cx)); }
                    }
                }
            }
        }
        if self.history_has_more && !self.history_loading { let w = weak.clone(); column = column.child(MyButton::new("git-history-more").label("加载更多").on_click(move |_, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| this.load_history(false, cx)); } })); }
        column.into_any_element()
    }
    fn render_remote(&self, cx: &App) -> my_gpui_kit::AnyElement {
        let p = my_gpui_kit::palette(cx); let Some((host, workspace, status)) = &self.remote else { return div().into_any_element(); };
        let mut body = div().p_2().flex().flex_col().gap_1().text_xs().child(div().text_color(p.text_tertiary).child(format!("远程 · {host} · {workspace}（只读）")));
        if let Some(error) = &self.error { body = body.child(div().text_color(p.danger_text).child(error.clone())); } else { body = body.child(div().child(status_summary(status))).child(div().text_color(p.text_tertiary).child(status.repo_root.clone())); }
        body = body.children(status.changes.iter().map(|c| div().flex().gap_1().child(div().flex_1().min_w_0().truncate().child(c.path.clone())).child(div().text_color(p.text_tertiary).child(c.status.clone())).child(div().text_color(p.success_text).child(format!("+{}", c.added))).child(div().text_color(p.danger_text).child(format!("-{}", c.removed)))));
        body.into_any_element()
    }
}

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_loaded(cx);
        if self.pending_clear_message { self.pending_clear_message = false; self.message.update(cx, |input, cx| input.set_value("", window, cx)); }
        if let Some(message) = self.pending_ai_message.take() { self.message.update(cx, |input, cx| input.set_value(message, window, cx)); }
        let p = my_gpui_kit::palette(cx); let weak = cx.weak_entity();
        let preselect = if self.loading { None } else { self.workbench.update(cx, |wb, _| wb.git_preselect_path.take()) };
        if let Some(path) = preselect { let cwd = self.cwd(cx); if let Some(relative) = git_ops::to_workspace_relative(&cwd, &cwd, &path) { if let Some((section, path)) = self.status.changes.iter().find(|c| c.path == relative).map(|c| (c.section.clone(), c.path.clone())) { self.tab = GitTab::Changes; self.toggle_diff(&section, &path, cx); } else { self.error = Some(format!("当前没有未提交的改动：{relative}")); } } }
        let usable = self.remote.is_none() && self.status.is_repo && self.status.git_available;
        let mut root = div().id("side-panel-git-body").flex().flex_col().w_full().min_h_0().flex_1();
        // 卡片式标签页：选中标签与内容区同色并盖住底线，未选中标签淡色底
        let mut toolbar = div()
            .relative()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .flex_wrap()
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.0)).bg(p.border_subtle));
        let w = weak.clone();
        let tabs = my_gpui_kit::MyTabs::new("git-tabs", ["变更", "分支", "历史"])
            .variant(my_gpui_kit::TabsVariant::Card)
            .selected(match self.tab { GitTab::Changes => 0, GitTab::Branches => 1, GitTab::History => 2 })
            .overflow_menu(false)
            .on_change(move |index, _, cx| {
                if let Some(e) = w.upgrade() {
                    e.update(cx, |this, cx| {
                        let tab = match index { 1 => GitTab::Branches, 2 => GitTab::History, _ => GitTab::Changes };
                        this.set_tab(tab, cx);
                    });
                }
            });
        toolbar = toolbar.child(div().flex_shrink_0().child(tabs)).child(div().flex_1()).child(div().max_w(px(150.0)).truncate().text_xs().text_color(p.text_secondary).child(if self.status.branch.is_empty() { " detached ".into() } else { format!(" {}", self.status.branch) }));
        if self.status.ahead > 0 { toolbar = toolbar.child(div().text_xs().text_color(p.accent).child(format!("↑{}", self.status.ahead))); } if self.status.behind > 0 { toolbar = toolbar.child(div().text_xs().text_color(p.danger_text).child(format!("↓{}", self.status.behind))); }
        for (label, action, enabled) in [("抓取", GitAction::Fetch, usable), ("拉取", GitAction::Pull, usable), ("推送", GitAction::Push(false), usable && !self.status.detached)] { let w = weak.clone(); let disabled = !enabled || self.busy; toolbar = toolbar.child(MyButton::new(format!("git-remote-{label}")).label(label).disabled(disabled).on_click(move |_, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| this.start_action(action.clone(), cx)); } })); }
        let w = weak.clone(); toolbar = toolbar.child(MyButton::new("git-refresh").label("刷新").on_click(move |_, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| { this.generation += 1; this.refresh(cx); }); } }));
        root = root.child(toolbar);
        if let Some(error) = &self.error { root = root.child(div().px_2().py_1().text_xs().text_color(p.danger_text).child(error.clone())); }
        if let Some(operation) = self.status.operation.clone() {
            let wc = weak.clone(); let wa = weak.clone(); root = root.child(div().px_2().py_1().flex().items_center().gap_1().bg(p.warning_subtle).text_xs().child(div().flex_1().child(format!("进行中的操作：{operation}"))).child(MyButton::new("git-op-continue").label("继续").on_click(move |_, cx| { if let Some(e) = wc.upgrade() { e.update(cx, |this, cx| this.start_action(GitAction::Continue, cx)); } })).child(MyButton::new("git-op-abort").label("中止").on_click(move |_, cx| { if let Some(e) = wa.upgrade() { e.update(cx, |this, cx| { this.confirmation = Some(("中止操作".into(), format!("确定中止 {operation}？"), GitAction::Abort)); cx.notify(); }); } })));
        }
        if self.remote.is_some() { root = root.child(div().flex_1().min_h_0().overflow_y_scrollbar().child(self.render_remote(cx))); }
        else {
            if !self.status.is_repo && self.status.git_available && !self.cwd(cx).is_empty() { let w = weak.clone(); root = root.child(div().p_2().flex().gap_1().child(div().flex_1().text_xs().text_color(p.text_tertiary).child("当前目录不是 Git 仓库")).child(MyButton::new("git-init").label("初始化仓库").on_click(move |_, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| this.start_action(GitAction::Init, cx)); } }))); }
            let message = self.message.clone();
            if self.tab == GitTab::Changes {
                let wc = weak.clone(); let wa = weak.clone(); let wt = weak.clone(); let wp = weak.clone();
                root = root.child(div().px_2().py_1().flex_shrink_0().flex().flex_col().gap_1().border_b_1().border_color(p.border_subtle).child(MyTextArea::new(&message).placeholder("简述这次改了什么…").rows(2)).child(div().flex().items_center().gap_2().flex_wrap().child(MyCheckbox::new("git-include-unstaged").checked(self.include_unstaged).label("一并提交未暂存的改动").on_change({ let w = wt.clone(); move |checked, _, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| { this.include_unstaged = checked; cx.notify(); }); } } })).child(MyCheckbox::new("git-push-after").checked(self.push_after_commit).label("提交后推送").on_change({ let w = wp.clone(); move |checked, _, cx| { if let Some(e) = w.upgrade() { e.update(cx, |this, cx| { this.push_after_commit = checked; cx.notify(); }); } } })).child(div().flex_1())).child(div().flex().items_center().gap_1().child(div().flex_1()).child(MyButton::new("git-ai-commit").label(if self.ai_loading { "生成中…" } else { "AI 生成" }).on_click(move |_, cx| { if let Some(e) = wa.upgrade() { e.update(cx, |this, cx| this.generate_commit_message(cx)); } })).child(MyButton::new("git-commit").label("提交").on_click(move |_, cx| { if let Some(e) = wc.upgrade() { e.update(cx, |this, cx| this.commit(cx)); } }))));
            }
            root = root.child(div().flex_1().min_h_0().overflow_y_scrollbar().child(match self.tab { GitTab::Changes => self.render_changes(weak.clone(), cx), GitTab::Branches => self.render_branches(weak.clone(), cx), GitTab::History => self.render_history(weak.clone(), cx) }));
        }
        if self.new_branch_open {
            let input = self.new_branch_input.clone();
            let w_cancel = weak.clone();
            let w_create = weak.clone();
            let error = self.new_branch_error.clone();
            root = root.child(
                MyDialog::new("git-new-branch-dialog", "新建分支").open(true).child(
                    div().p_3().flex().flex_col().gap_2()
                        .child(MyInput::new(&input).placeholder("分支名"))
                        .children(error.map(|error| div().text_xs().text_color(p.danger_text).child(error)))
                        .child(div().flex().justify_end().gap_2()
                            .child(MyButton::new("git-new-branch-cancel").label("取消").on_click(move |_, cx| {
                                if let Some(e) = w_cancel.upgrade() { e.update(cx, |this, cx| { this.new_branch_open = false; cx.notify(); }); }
                            }))
                            .child(MyButton::new("git-new-branch-confirm").label("新建并切换").on_click(move |_, cx| {
                                if let Some(e) = w_create.upgrade() {
                                    e.update(cx, |this, cx| {
                                        let name = this.new_branch_input.read(cx).value().trim().to_string();
                                        if name.is_empty() { this.new_branch_error = Some("请输入分支名".into()); cx.notify(); }
                                        else { this.new_branch_open = false; this.start_action(GitAction::CreateBranch(name), cx); }
                                    });
                                }
                            }))
                        )
                )
            );
        }
        if let Some(name) = self.pending_force_delete.clone() {
            let w_cancel = weak.clone();
            let w_force = weak.clone();
            root = root.child(
                MyDialog::new("git-force-delete-dialog", format!("强制删除分支 {name}")).open(true).child(
                    div().p_3().flex().flex_col().gap_2()
                        .child("该分支尚未合并，强制删除可能丢失提交。")
                        .child(div().flex().justify_end().gap_2()
                            .child(MyButton::new("git-force-cancel").label("取消").on_click(move |_, cx| {
                                if let Some(e) = w_cancel.upgrade() { e.update(cx, |this, cx| { this.pending_force_delete = None; cx.notify(); }); }
                            }))
                            .child(MyButton::new("git-force-confirm").label("强制删除").on_click(move |_, cx| {
                                if let Some(e) = w_force.upgrade() { e.update(cx, |this, cx| { this.pending_force_delete = None; this.start_action(GitAction::Delete(name.clone(), true), cx); }); }
                            }))
                        )
                )
            );
        }
        if self.comment_open {
            let input = self.comment_input.clone();
            let w_cancel = weak.clone();
            let w_save = weak.clone();
            root = root.child(
                MyDialog::new("diff-comment-dialog", "Diff 评论").open(true).child(
                    div().p_3().flex().flex_col().gap_2()
                        .child(MyTextArea::new(&input).placeholder("评论内容").rows(4))
                        .child(div().flex().justify_end().gap_2()
                            .child(MyButton::new("diff-comment-cancel").label("取消").on_click(move |_, cx| {
                                if let Some(e) = w_cancel.upgrade() { e.update(cx, |this, cx| { this.comment_open = false; cx.notify(); }); }
                            }))
                            .child(MyButton::new("diff-comment-save").label("添加到会话").on_click(move |window, cx| {
                                if let Some(e) = w_save.upgrade() {
                                    e.update(cx, |this, cx| {
                                        let body = this.comment_input.read(cx).value();
                                        let line = this.comment_line;
                                        match validate_diff_comment(&body, false, line) {
                                            Ok(mut comment) => {
                                                let key = this.comment_key.clone().unwrap_or_default();
                                                let lines = parse_diff_lines(this.diffs.get(&key).map(|d| d.patch.as_str()).unwrap_or(""));
                                                let (a, b) = this.selected_range.unwrap_or((0, 0));
                                                let (start, end, excerpt) = diff_comment_excerpt(&lines, a, b);
                                                let (start, end) = omp_core::diff_comment::normalize_diff_line_range(start as f64, end as f64);
                                                comment.path = diff_path_from_key(&key).into();
                                                comment.start_line = start as u32; comment.end_line = end as u32;
                                                let prompt = omp_core::diff_comment::build_diff_comment_prompt(&omp_core::diff_comment::DiffCommentInput {
                                                    path: &comment.path, start_line: start as f64, end_line: end as f64, text: &excerpt, comment: &comment.body,
                                                });
                                                this.comments.push(comment); this.comment_open = false;
                                                let dirs = this.workbench.read(cx).dirs.clone();
                                                let session = this.workbench.read(cx).active_id.clone().unwrap_or_default();
                                                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
                                                let stored: Vec<omp_core::diff_comment::StoredDiffComment> = this.comments.iter().map(|item| omp_core::diff_comment::StoredDiffComment { path: item.path.clone(), start_line: item.start_line, end_line: item.end_line, text: String::new(), comment: item.body.clone(), created_at: now }).collect();
                                                if let Err(error) = omp_core::diff_comment::save_comments(&dirs, &session, &stored) { this.fail(error, cx); }
                                                this.workbench.update(cx, |wb, cx| wb.focus_draft(&prompt, window, cx));
                                                cx.notify();
                                            }
                                            Err(error) => this.fail(error, cx),
                                        }
                                    });
                                }
                            }))
                        )
                )
            );
        }
        if let Some((title, message, action)) = self.confirmation.clone() {
            let w_cancel = weak.clone();
            let w_ok = weak.clone();
            root = root.child(
                MyDialog::new("git-confirm-dialog", title).open(true).child(
                    div().p_3().flex().flex_col().gap_2()
                        .child(message)
                        .child(div().flex().justify_end().gap_2()
                            .child(MyButton::new("git-confirm-cancel").label("取消").on_click(move |_, cx| {
                                if let Some(e) = w_cancel.upgrade() { e.update(cx, |this, cx| { this.confirmation = None; cx.notify(); }); }
                            }))
                            .child(MyButton::new("git-confirm-ok").label("确认").on_click(move |_, cx| {
                                if let Some(e) = w_ok.upgrade() { e.update(cx, |this, cx| { this.confirmation = None; this.start_action(action.clone(), cx); }); }
                            }))
                        )
                )
            );
        }
        if let Some(message) = self.pending_ai_confirm.clone() {
            let w = weak.clone();
            let w_cancel = weak.clone();
            root = root.child(
                MyDialog::new("git-ai-overwrite", "替换提交说明").open(true).child(
                    div().p_3().flex().flex_col().gap_2()
                        .child("生成结果将覆盖当前填写的内容。")
                        .child(div().flex().justify_end().gap_2()
                            .child(MyButton::new("git-ai-overwrite-cancel").label("取消").on_click(move |_, cx| {
                                if let Some(e) = w_cancel.upgrade() { e.update(cx, |this, cx| { this.pending_ai_confirm = None; cx.notify(); }); }
                            }))
                            .child(MyButton::new("git-ai-overwrite-ok").label("替换").on_click(move |window, cx| {
                                if let Some(e) = w.upgrade() { e.update(cx, |this, cx| { this.pending_ai_confirm = None; this.message.update(cx, |input, cx| input.set_value(message.clone(), window, cx)); cx.notify(); }); }
                            }))
                        )
                )
            );
        }
        root
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use my_gpui_kit::test::TestWindowExt as _;

    fn test_status() -> crate::StatusSnapshot {
        crate::StatusSnapshot {
            app_version: "test",
            omp_version: "test".into(),
            omp_executable: None,
            install_state: crate::InstallState::Missing,
            omp_support: omp_core::omp_env::OmpVersionSupport::Unknown,
            omp_recommended_version: None,
            omp_minimum_version: None,
            data_dir: std::path::PathBuf::from("data"),
            log_dir: std::path::PathBuf::from("logs"),
            architecture: "x86_64",
            runtime_arch: "x86_64",
            runtime_error: None,
        }
    }

    struct GitPanelHost {
        workbench: Entity<Workbench>,
        panel: Option<Entity<GitPanel>>,
    }

    impl Render for GitPanelHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let panel = window.use_keyed_state("git-panel-host", cx, |window, cx| {
                GitPanel::new(self.workbench.clone(), window, cx)
            });
            self.panel = Some(panel.clone());
            div().w_full().h_full().child(panel)
        }
    }

    #[my_gpui_kit::test]
    fn tab_bar_switches_and_marks_selected(cx: &mut my_gpui_kit::TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let dirs = omp_core::host::AppDirs::new(
            "git-panel-tabs",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        crate::install_runtime(dirs.clone());
        cx.update(|app| my_gpui_kit::init(app));
        let slot: std::rc::Rc<std::cell::RefCell<Option<Entity<GitPanelHost>>>> =
            std::rc::Rc::new(std::cell::RefCell::new(None));
        let build = slot.clone();
        let window: my_gpui_kit::AnyWindowHandle = cx
            .open_window(
                my_gpui_kit::size(my_gpui_kit::px(900.0), my_gpui_kit::px(600.0)),
                move |window, cx| {
                    let workbench = cx.new(|_| Workbench::new(dirs, test_status()));
                    let host = cx.new(|_| GitPanelHost { workbench, panel: None });
                    *build.borrow_mut() = Some(host.clone());
                    my_gpui_kit::component::Root::new(host, window, cx)
                },
            )
            .into();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        let host = slot.borrow().clone().unwrap();
        let panel = cx.read(|app| host.read(app).panel.clone()).unwrap();
        cx.update_window(window, |_, window, cx| {
            window.click("git-tabs-tab-1", cx);
        })
        .unwrap();
        assert_eq!(cx.read(|app| panel.read(app).tab), GitTab::Branches);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("git-tabs-tab-2", cx);
        })
        .unwrap();
        assert_eq!(cx.read(|app| panel.read(app).tab), GitTab::History);
    }

    #[test]
    fn lane_layout_merges_and_keeps_paged_out_parents_out() {
        let commit = |hash: &str, parents: &[&str]| GitLogEntry {
            hash: hash.into(), short: hash.into(), subject: hash.into(),
            parents: parents.iter().map(|p| (*p).into()).collect(), ..Default::default()
        };
        let commits = vec![commit("c", &["p"]), commit("b", &["p"]), commit("a", &[]), commit("p", &["outside"]), commit("b", &["p"])];
        let (nodes, lane_count) = layout_git_lanes(&commits);
        assert!(lane_count >= 2);
        assert!(nodes.iter().flat_map(|n| n.lanes_after.iter().copied()).all(|lane| lane < lane_count));
    }

    #[test]
    fn diff_lines_track_hunk_line_numbers_and_kinds() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,3 @@\n one\n-two\n+three\n+four\n";
        let lines = parse_diff_lines(diff);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].kind, ' ');
        assert_eq!(lines[0].old_line, Some(1));
        assert_eq!(lines[0].new_line, Some(1));
        assert_eq!(lines[1].kind, '-');
        assert_eq!(lines[1].old_line, Some(2));
        assert_eq!(lines[2].new_line, Some(2));
        assert_eq!(lines[3].new_line, Some(3));
    }

    #[test]
    fn selection_extends_only_with_range_anchor() {
        assert_eq!(select_diff_line(None, 3, false), (3, 3));
        assert_eq!(select_diff_line(None, 3, true), (3, 3));
        assert_eq!(select_diff_line(Some(2), 5, true), (2, 5));
        assert_eq!(select_diff_line(Some(2), 5, false), (5, 5));
    }

    #[test]
    fn diff_comment_excerpt_builds_range_and_prompt() {
        let lines = parse_diff_lines(
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-old\n+new\n keep\n",
        );
        let (start, end, excerpt) = diff_comment_excerpt(&lines, 0, 2);
        assert_eq!(start, 1);
        assert_eq!(end, 2);
        assert!(excerpt.contains("-old"));
        assert!(excerpt.contains("+new"));
        let prompt = omp_core::diff_comment::build_diff_comment_prompt(
            &omp_core::diff_comment::DiffCommentInput {
                path: "src/x.rs",
                start_line: start as f64,
                end_line: end as f64,
                text: &excerpt,
                comment: "请改名",
            },
        );
        assert!(prompt.starts_with("请评审 src/x.rs 的第 1-2 行改动："));
        assert!(prompt.ends_with("修改意见：请改名\n"));
    }

    #[test]
    fn comment_validation_rejects_empty_and_stale() {
        assert!(validate_diff_comment("  ", false, Some(1)).is_err());
        assert!(validate_diff_comment("x", true, Some(1))
            .unwrap_err()
            .contains("过期") || validate_diff_comment("x", true, Some(1))
            .unwrap_err()
            .contains("已变化"));
        assert!(validate_diff_comment("x", false, None).is_err());
        let comment = validate_diff_comment(" 好 ", false, Some(2)).unwrap();
        assert_eq!(comment.body, "好");
        assert_eq!(comment.start_line, 2);
    }

    #[test]
    fn graph_prefix_distinguishes_root_linear_merge() {
        let mut commit = GitCommit::default();
        assert_eq!(graph_prefix(&commit), "●");
        commit.parents = vec!["p1".into()];
        assert_eq!(graph_prefix(&commit), "○");
        commit.parents.push("p2".into());
        assert_eq!(graph_prefix(&commit), "◆");
    }

    #[test]
    fn remote_cwd_parses_host_and_workspace() {
        let cwd = format!("{REMOTE_PROJECT_PREFIX}h1:/srv/app");
        assert_eq!(
            parse_remote_cwd(&cwd),
            Some(("h1".to_string(), "/srv/app".to_string()))
        );
        assert_eq!(parse_remote_cwd("C:/work/app"), None);
        assert_eq!(parse_remote_cwd("remote:h1"), None);
    }

    fn change(path: &str, status: &str, staged: bool, unstaged: bool) -> GitChange {
        GitChange {
            path: path.into(),
            status: status.into(),
            staged,
            unstaged,
            ..Default::default()
        }
    }

    #[test]
    fn classify_changes_groups_conflicted_staged_unstaged_untracked() {
        let changes = vec![
            GitChange {
                conflicted: true,
                ..change("conflict.rs", "UU", false, true)
            },
            change("both.rs", "MM", true, true),
            change("staged.rs", "M ", true, false),
            change("unstaged.rs", " M", false, true),
            change("new.rs", "??", false, false),
        ];
        let grouped = classify_changes(&changes);
        assert_eq!(
            grouped.iter().map(|(section, _)| *section).collect::<Vec<_>>(),
            GIT_SECTIONS.to_vec()
        );
        let by_section = |name: &str| {
            grouped
                .iter()
                .find(|(section, _)| *section == name)
                .map(|(_, indices)| indices.clone())
                .unwrap()
        };
        assert_eq!(by_section("conflicted"), vec![0]);
        assert_eq!(by_section("staged"), vec![1, 2]);
        assert_eq!(by_section("unstaged"), vec![1, 3]);
        assert_eq!(by_section("untracked"), vec![4]);
        assert_eq!(section_title("conflicted"), "冲突");
        assert_eq!(section_title("untracked"), "未跟踪");
    }

    #[test]
    fn branch_helpers_display_filter_and_summary() {
        let local = GitBranchInfo {
            name: "main".into(),
            kind: "local".into(),
            is_current: true,
            upstream: Some("origin/main".into()),
            ahead: 2,
            behind: 1,
            ..Default::default()
        };
        let feature = GitBranchInfo {
            name: "feat/git-panel".into(),
            kind: "local".into(),
            upstream: None,
            ..Default::default()
        };
        let remote = GitBranchInfo {
            name: "origin/release".into(),
            kind: "remote".into(),
            ..Default::default()
        };
        let branches = vec![local.clone(), feature.clone(), remote.clone()];
        assert_eq!(branch_display_name(&remote), "release");
        assert_eq!(branch_display_name(&local), "main");
        assert_eq!(filter_branches(&branches, "", false).len(), 2);
        assert_eq!(filter_branches(&branches, "", true).len(), 1);
        assert_eq!(filter_branches(&branches, "GIT", false)[0].name, "feat/git-panel");
        assert_eq!(filter_branches(&branches, "origin", false)[0].name, "main");
        assert!(filter_branches(&branches, "missing", false).is_empty());

        let status = GitStatus {
            branch: "main".into(),
            ahead: 2,
            behind: 1,
            changes: vec![change("a.rs", "M ", true, false)],
            ..Default::default()
        };
        assert_eq!(status_summary(&status), "main · 变更 1 · ↑2 ↓1");
        let detached = GitStatus { branch: String::new(), ..Default::default() };
        assert!(status_summary(&detached).starts_with("(detached)"));
    }

    #[test]
    fn commit_prompt_and_message_fallbacks_use_real_changes() {
        let changes = vec![
            change("src/a.rs", " M", false, true),
            change("src/b.rs", " M", false, true),
            change("src/c.rs", " M", false, true),
            change("src/d.rs", " M", false, true),
        ];
        let prompt = build_commit_prompt("main", &changes, &"x".repeat(20000));
        assert!(prompt.contains("src/a.rs"));
        assert!(prompt.contains(&"x".repeat(12000)));
        assert!(!prompt.contains(&"x".repeat(12001)));

        assert_eq!(local_commit_message(&changes), "修改 src/a.rs、src/b.rs、src/c.rs 等 4 个文件");
        let added = vec![GitChange {
            kind: "added".into(),
            ..change("a.rs", "A ", true, false)
        }];
        assert_eq!(local_commit_message(&added), "新增 a.rs");
        assert_eq!(local_commit_message(&[]), "更新工作区变更");
        assert_eq!(
            sanitize_commit_message("提交说明： ```\nfix: 修复登录\n```\n"),
            "fix: 修复登录"
        );

        let (clean, note) = resolve_generated_message(Ok("`feat: 新面板`".into()), &changes);
        assert_eq!(clean, "feat: 新面板");
        assert!(note.is_none());

        let (clean, note) = resolve_generated_message(Ok("```\n```".into()), &changes);
        assert_eq!(clean, local_commit_message(&changes));
        assert!(note.unwrap().contains("模型返回空内容"));

        let (clean, note) = resolve_generated_message(Err("未选择模型".into()), &changes);
        assert_eq!(clean, local_commit_message(&changes));
        assert!(note.unwrap().contains("未选择模型"));
    }
}
