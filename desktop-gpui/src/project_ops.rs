use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt as _;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeMode {
    /// Reuse the main checkout without changing its branch.
    Current,
    /// Check out an existing branch in a new worktree.
    Existing,
    /// Create a branch and check it out in a new worktree.
    New,
    /// Create a default `wt/<timestamp>` branch and check it out in a new worktree.
    NewDefault,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitBranch {
    pub name: String,
    pub current: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GitInspection {
    pub branches: Vec<GitBranch>,
    pub is_repo: bool,
    /// 当前分支名；空仓库尚无 refs 时也能拿到初始分支名。
    pub current_branch: Option<String>,
    /// 已被非主 worktree 检出的分支：不能再被新 worktree 检出。
    pub occupied_branches: Vec<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct WorktreeCreation {
    pub workspace: String,
    pub branch: String,
    pub source_cwd: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: String,
    pub dirty: bool,
    pub is_main: bool,
    pub locked: bool,
    pub prunable: bool,
    /// 路径在 omp 管理的 ~/.omp/wt 下，允许从这里移除。
    pub managed: bool,
    /// Filled by the caller, which owns the session registry.
    pub session_count: Option<i64>,
}

/// Conditions owned by the caller; the Git service must not guess session state.
#[derive(Clone, Copy, Debug, Default)]
pub struct WorktreeRemovalConditions {
    pub dirty: bool,
    pub locked: bool,
    pub has_sessions: bool,
}

fn git(cwd: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    command
        .output()
        .map_err(|error| format!("无法启动 git：{error}"))
}

fn git_at(root: &Path, args: &[String]) -> Result<std::process::Output, String> {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    command
        .output()
        .map_err(|error| format!("无法启动 git：{error}"))
}

fn text(output: &std::process::Output, args: &[&str]) -> Result<String, String> {
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let error = String::from_utf8_lossy(&output.stderr);
    Err(format!("git {} 失败：{}", args.join(" "), error.trim()))
}

fn plain_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text.into_owned()
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left_norm = omp_core::worktree_owners::normalize_owner_path(&left.to_string_lossy());
    let right_norm = omp_core::worktree_owners::normalize_owner_path(&right.to_string_lossy());
    if left_norm == right_norm {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => {
            omp_core::worktree_owners::normalize_owner_path(&plain_path(&left))
                == omp_core::worktree_owners::normalize_owner_path(&plain_path(&right))
        }
        _ => false,
    }
}

fn managed_worktree_root() -> Option<String> {
    dirs_home()
        .ok()
        .map(|home| {
            omp_core::worktree_owners::normalize_owner_path(
                &home.join(".omp").join("wt").to_string_lossy(),
            )
        })
}

fn is_managed_worktree_path(path: &Path) -> bool {
    let Some(root) = managed_worktree_root() else {
        return false;
    };
    let normalized = omp_core::worktree_owners::normalize_owner_path(&path.to_string_lossy());
    normalized == root || normalized.starts_with(&format!("{root}/"))
}

fn occupied_branches(root: &Path) -> Vec<String> {
    let args = ["worktree", "list", "--porcelain"];
    let Ok(output) = git(root, &args) else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let mut occupied = Vec::new();
    for (index, record) in raw.split("\n\n").filter(|record| !record.is_empty()).enumerate() {
        // 第一条记录是主检出：主检出上的当前分支不属于“被其他 worktree 占用”。
        if index == 0 {
            continue;
        }
        for line in record.split('\n') {
            if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                if !branch.is_empty() {
                    occupied.push(branch.to_owned());
                }
            }
        }
    }
    occupied.sort();
    occupied.dedup();
    occupied
}

fn canonical_workspace(workspace: &str) -> Result<PathBuf, String> {
    let path = Path::new(workspace.trim());
    if path.as_os_str().is_empty() {
        return Err("请先选择项目目录".into());
    }
    path.canonicalize()
        .map_err(|error| format!("项目目录不可用（{}）：{error}", path.display()))
}

fn repo_root(workspace: &Path) -> Result<PathBuf, String> {
    let output = git(workspace, &["rev-parse", "--show-toplevel"])?;
    let root = text(&output, &["rev-parse", "--show-toplevel"])?;
    PathBuf::from(root.trim())
        .canonicalize()
        .map_err(|error| format!("无法解析仓库根目录：{error}"))
}

fn current_branch(root: &Path) -> Result<Option<String>, String> {
    let output = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    if output.status.success() {
        return Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ));
    }
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    text(&output, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    unreachable!()
}

fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

fn branch_exists(root: &Path, branch: &str) -> Result<bool, String> {
    let reference = branch_ref(branch);
    let output = git_at(
        root,
        &[
            "show-ref".into(),
            "--verify".into(),
            "--quiet".into(),
            reference,
        ],
    )?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => {
            let error = String::from_utf8_lossy(&output.stderr);
            Err(format!("git show-ref 失败：{}", error.trim()))
        }
    }
}

fn list_branches(root: &Path) -> Result<Vec<GitBranch>, String> {
    let args = [
        "for-each-ref",
        "--format=%(refname:short)%00%(HEAD)",
        "refs/heads",
    ];
    let output = git(root, &args)?;
    let raw = text(&output, &args)?;
    let mut branches = raw
        .lines()
        .filter_map(|line| {
            let (name, head) = line.split_once('\0')?;
            (!name.is_empty()).then(|| GitBranch {
                name: name.to_owned(),
                current: head == "*",
            })
        })
        .collect::<Vec<_>>();
    branches.sort_by(|a, b| b.current.cmp(&a.current).then(a.name.cmp(&b.name)));
    Ok(branches)
}

pub fn inspect_git(workspace: &str) -> GitInspection {
    let root = match canonical_workspace(workspace).and_then(|path| repo_root(&path)) {
        Ok(root) => root,
        Err(error) => {
            return GitInspection {
                error: Some(format!("{error}；请选择本机 Git 仓库目录")),
                ..Default::default()
            }
        }
    };
    match list_branches(&root) {
        Ok(branches) => GitInspection {
            branches,
            is_repo: true,
            current_branch: current_branch(&root).ok().flatten(),
            occupied_branches: occupied_branches(&root),
            error: None,
        },
        Err(error) => GitInspection {
            error: Some(error),
            ..Default::default()
        },
    }
}

/// 新会话默认分支选择（对齐 Tauri `resolveNewSessionBranch`）：
/// 1. 上次显式选择（仍存在且未被其他 worktree 占用）；
/// 2. 本地 master；3. 本地 main；4. 当前分支；5. 第一个可用本地分支。
pub fn resolve_new_session_branch(
    branches: &[GitBranch],
    current_branch: Option<&str>,
    stored: &str,
    occupied: &[String],
) -> Option<String> {
    let occupied: std::collections::HashSet<&str> =
        occupied.iter().map(|name| name.trim()).filter(|name| !name.is_empty()).collect();
    let available: Vec<&GitBranch> = branches
        .iter()
        .filter(|branch| !occupied.contains(branch.name.as_str()) || branch.current)
        .collect();
    let stored = stored.trim();
    if !stored.is_empty() && available.iter().any(|branch| branch.name == stored) {
        return Some(stored.to_owned());
    }
    for preferred in ["master", "main"] {
        if available.iter().any(|branch| branch.name == preferred) {
            return Some(preferred.to_owned());
        }
    }
    if let Some(current) = current_branch {
        if let Some(branch) = available.iter().find(|branch| branch.current) {
            return Some(branch.name.clone());
        }
        if branches.is_empty() {
            return Some(current.to_owned());
        }
    }
    available.first().map(|branch| branch.name.clone())
}

pub fn valid_branch(branch: &str) -> Result<(), String> {
    let invalid_message = "分支名不合法；请使用 Git 分支名，不要包含空格、..、@ 或反斜线";
    if branch.is_empty()
        || branch.starts_with('-')
        || branch.chars().any(char::is_control)
        || branch.contains("..")
        || branch.contains('@')
        || branch.contains('\\')
        || branch.contains(' ')
    {
        return Err(invalid_message.into());
    }
    // Git knows every reserved ref rule (HEAD, trailing slash, *.lock, etc.).
    let root = std::env::temp_dir();
    let output = git(&root, &["check-ref-format", "--branch", branch])?;
    if !output.status.success() {
        return Err(format!(
            "{invalid_message}：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    // Reject components that cannot safely become directories on this host.
    if branch.split('/').any(|part| {
        part.contains([':', '*', '?', '"', '<', '>', '|'])
            || part.ends_with('.')
            || part.ends_with(' ')
    }) {
        return Err(invalid_message.into());
    }
    Ok(())
}

pub fn sanitize_branch_name(raw: &str) -> String {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("```"))
        .unwrap_or_default();
    let mut name = first_line
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim()
        .to_string();
    // 与 Tauri 一致：先剥掉「分支名：/ branch name:」前缀，再取第一个空白 token，
    // 避免模型输出的解释句（`feat/x — 修复侧栏`）混进分支名。
    let trimmed = name.trim_start();
    let lowercase = trimmed.to_lowercase();
    for prefix in ["分支名", "branch name", "branchname", "name"] {
        if !lowercase.starts_with(prefix) {
            continue;
        }
        let after = trimmed[prefix.len()..].trim_start();
        if let Some(rest) = after.strip_prefix([':', '：']) {
            name = rest.trim_start().to_string();
            break;
        }
    }
    name = name.replace(
        ['"', '\'', '`', '“', '”', '‘', '’', '「', '」', '『', '』'],
        "",
    );
    let first_token = name.split_whitespace().next().unwrap_or_default();
    name = first_token
        .to_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '/' | '.' | '_' | '-') {
                character
            } else {
                '-'
            }
        })
        .collect();
    let mut cleaned = String::new();
    let mut previous_dash = false;
    let mut previous_slash = false;
    for character in name.chars() {
        if character == '-' {
            if !previous_dash {
                cleaned.push(character);
            }
            previous_dash = true;
            previous_slash = false;
        } else if character == '/' {
            if !previous_slash {
                cleaned.push(character);
            }
            previous_slash = true;
            previous_dash = false;
        } else {
            cleaned.push(character);
            previous_dash = false;
            previous_slash = false;
        }
    }
    let mut cleaned = cleaned.trim_matches(['-', '/', '.']).to_owned();
    if cleaned.len() > 48 {
        cleaned.truncate(48);
        cleaned = cleaned.trim_end_matches(['-', '/', '.']).to_owned();
    }
    if cleaned.eq_ignore_ascii_case("head") {
        String::new()
    } else {
        cleaned
    }
}

pub fn unique_branch_name(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|item| item == name) {
        return name.to_owned();
    }
    for suffix in 2..100 {
        let candidate = format!("{name}-{suffix}");
        if !taken.iter().any(|item| item == &candidate) {
            return candidate;
        }
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    format!("{name}-{millis}")
}

fn ensure_committed(root: &Path) -> Result<(), String> {
    let verify = ["rev-parse", "--verify", "HEAD"];
    let output = git(root, &verify)
        .map_err(|error| format!("无法读取仓库 HEAD；仓库需要至少一次提交：{error}"))?;
    text(&output, &verify)?;
    Ok(())
}

/// Creates a worktree, or reuses the main checkout for `WorktreeMode::Current`.
pub fn create_worktree(
    workspace: &str,
    branch: &str,
    mode: WorktreeMode,
) -> Result<WorktreeCreation, String> {
    if mode != WorktreeMode::NewDefault {
        valid_branch(branch)?;
    }
    let source = canonical_workspace(workspace)?;
    let root = repo_root(&source)?;
    let source_cwd = plain_path(&root);
    let current = current_branch(&root)?;
    if mode == WorktreeMode::Current {
        if current.as_deref() != Some(branch) {
            return Err(format!(
                "不隔离时必须使用当前分支 {current:?}；所选分支为 {branch}"
            ));
        }
        return Ok(WorktreeCreation {
            workspace: source_cwd.clone(),
            branch: branch.to_owned(),
            source_cwd,
        });
    }
    ensure_committed(&root)?;
    let branch = if mode == WorktreeMode::NewDefault {
        let mut candidate = format!("wt/{}", chrono::Local::now().format("%Y%m%d-%H%M%S"));
        if branch_exists(&root, &candidate)? {
            let taken: Vec<String> = list_branches(&root)?
                .into_iter()
                .map(|item| item.name)
                .collect();
            candidate = unique_branch_name(&candidate, &taken);
        }
        candidate
    } else {
        branch.to_owned()
    };
    let exists = branch_exists(&root, &branch)?;
    match mode {
        WorktreeMode::New | WorktreeMode::NewDefault if exists => {
            return Err(format!("分支已存在，不能新建：{branch}"));
        }
        WorktreeMode::Existing if !exists => {
            return Err(format!("分支不存在：{branch}"));
        }
        _ => {}
    }
    // Existing 分支若已被某个 worktree 检出，直接复用那个工作树目录（Tauri 行为）：
    // 既避免 `git worktree add` 因分支已检出而失败，也不在主检出上切分支。
    if mode == WorktreeMode::Existing {
        if let Ok(worktrees) = list_worktrees(&source_cwd) {
            if let Some(existing) = worktrees
                .into_iter()
                .find(|worktree| worktree.branch.as_deref() == Some(branch.as_str()))
            {
                return Ok(WorktreeCreation {
                    workspace: plain_path(&existing.path),
                    branch,
                    source_cwd,
                });
            }
        }
    }

    // Keep the source checkout untouched and never overwrite any existing path.
    let base = dirs_home()?.join(".omp").join("wt");
    let target = base.join(&branch);
    for attempt in 0..2 {
        match std::fs::symlink_metadata(&target) {
            Ok(_) => {
                return Err(format!(
                    "worktree 路径已存在，拒绝覆盖：{}",
                    target.display()
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "无法检查 worktree 路径（{}）：{error}",
                    target.display()
                ))
            }
        }
        if attempt == 0 {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("创建 worktree 父目录失败：{error}"))?;
            }
        }
    }
    let target_arg = plain_path(&target);
    let args = match mode {
        WorktreeMode::New | WorktreeMode::NewDefault => vec![
            "worktree".into(),
            "add".into(),
            "-b".into(),
            branch.clone(),
            target_arg,
        ],
        _ => vec!["worktree".into(), "add".into(), target_arg, branch.clone()],
    };
    let output = git_at(&root, &args).map_err(|error| {
        format!("创建 worktree 失败（分支可能已存在或被其他工作树检出）：{error}")
    })?;
    if !output.status.success() {
        return Err(format!(
            "git {} 失败：{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(WorktreeCreation {
        workspace: target
            .canonicalize()
            .map(|path| plain_path(&path))
            .map_err(|error| format!("worktree 已创建但路径不可用：{error}"))?,
        branch,
        source_cwd,
    })
}

pub fn list_worktrees(workspace: &str) -> Result<Vec<WorktreeInfo>, String> {
    let root = repo_root(&canonical_workspace(workspace)?)?;
    let args = ["worktree", "list", "--porcelain"];
    let output = git(&root, &args)?;
    let raw = text(&output, &args)?;
    let mut worktrees = Vec::new();
    for record in raw.split("\n\n").filter(|record| !record.is_empty()) {
        let mut path = None;
        let mut head = None;
        let mut branch = None;
        let mut locked = false;
        let mut prunable = false;
        for line in record.split('\n') {
            if let Some(value) = line.strip_prefix("worktree ") {
                path = omp_core::worktree_owners::unquote_git_path(value).map(PathBuf::from);
            } else if let Some(value) = line.strip_prefix("HEAD ") {
                head = Some(value.to_owned());
            } else if let Some(value) = line.strip_prefix("branch refs/heads/") {
                branch = Some(value.to_owned());
            } else if line == "detached" {
                branch = None;
            } else if line.starts_with("locked") {
                locked = true;
            } else if line.starts_with("prunable") {
                prunable = true;
            }
        }
        let worktree_path =
            path.ok_or_else(|| format!("git worktree list 返回缺少路径：{record:?}"))?;
        // 目录已删除的 prunable 工作树没有可查的 status，不能因此让整张列表失败。
        let dirty = if worktree_path.exists() {
            let status_args = ["status", "--porcelain"];
            let status = git(&worktree_path, &status_args)?;
            if !status.status.success() {
                if prunable {
                    false
                } else {
                    return Err(format!(
                        "git status 失败：{}",
                        String::from_utf8_lossy(&status.stderr).trim()
                    ));
                }
            } else {
                !status.stdout.is_empty()
            }
        } else {
            false
        };
        let managed = is_managed_worktree_path(&worktree_path);
        worktrees.push(WorktreeInfo {
            path: worktree_path,
            head: head.unwrap_or_default(),
            dirty,
            is_main: false,
            branch,
            locked,
            prunable,
            managed,
            session_count: None,
        });
    }
    if let Some(main) = worktrees.first_mut() {
        main.is_main = true;
        main.managed = false;
    }
    Ok(worktrees)
}

pub fn remove_worktree(
    workspace: &str,
    path: &Path,
    conditions: WorktreeRemovalConditions,
) -> Result<(), String> {
    if conditions.locked {
        return Err("工作树已锁定，拒绝删除".into());
    }
    if !is_managed_worktree_path(path) {
        return Err(format!(
            "只能移除 ~/.omp/wt 下的工作树，拒绝删除：{}",
            path.display()
        ));
    }
    let root = repo_root(&canonical_workspace(workspace)?)?;
    let worktrees = list_worktrees(&plain_path(&root))?;
    let selected = worktrees
        .iter()
        .find(|worktree| same_path(&worktree.path, path))
        .ok_or_else(|| "路径不是该仓库的工作树，拒绝删除".to_owned())?
        .clone();
    if selected.is_main {
        return Err("不能删除主检出工作树".into());
    }
    if selected.locked {
        return Err("工作树已锁定，拒绝删除".into());
    }
    if !selected.managed {
        return Err(format!(
            "只能移除 ~/.omp/wt 下的工作树，拒绝删除：{}",
            selected.path.display()
        ));
    }
    // Tauri 侧确认框明确提示「未提交改动会丢失」：脏工作树走 --force 移除，分支保留。
    let force = selected.dirty || conditions.dirty;
    let target_arg = plain_path(&selected.path);
    let args: Vec<&str> = if force {
        vec!["worktree", "remove", "--force", &target_arg]
    } else {
        vec!["worktree", "remove", &target_arg]
    };
    let output = git(&root, &args)?;
    text(&output, &args)?;
    Ok(())
}

pub fn search_branches(workspace: &str, query: &str) -> Result<Vec<GitBranch>, String> {
    let root = repo_root(&canonical_workspace(workspace)?)?;
    let query = query.trim().to_lowercase();
    let mut branches = list_branches(&root)?
        .into_iter()
        .filter(|branch| query.is_empty() || branch.name.to_lowercase().contains(&query))
        .collect::<Vec<_>>();
    branches.sort_by(|a, b| b.current.cmp(&a.current).then(a.name.cmp(&b.name)));
    Ok(branches)
}

pub fn create_branch(
    workspace: &str,
    branch: &str,
    start_point: Option<&str>,
) -> Result<(), String> {
    valid_branch(branch)?;
    let root = repo_root(&canonical_workspace(workspace)?)?;
    if branch_exists(&root, branch)? {
        return Err(format!("分支已存在：{branch}"));
    }
    let mut args = vec!["switch".to_owned(), "-c".to_owned(), branch.to_owned()];
    if let Some(start) = start_point {
        args.push("--".into());
        args.push(start.to_owned());
    }
    let output = git_at(&root, &args)?;
    if !output.status.success() {
        return Err(format!(
            "git {} 失败：{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

pub fn delete_branch(workspace: &str, branch: &str, force: bool) -> Result<(), String> {
    valid_branch(branch)?;
    let root = repo_root(&canonical_workspace(workspace)?)?;
    let args = vec![
        "branch".into(),
        if force { "-D".into() } else { "-d".into() },
        "--".into(),
        branch.into(),
    ];
    let output = git_at(&root, &args)?;
    if !output.status.success() {
        return Err(format!(
            "git {} 失败：{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

pub fn switch_branch(workspace: &str, branch: &str) -> Result<(), String> {
    valid_branch(branch)?;
    let root = repo_root(&canonical_workspace(workspace)?)?;
    if !branch_exists(&root, branch)? {
        return Err(format!("分支不存在：{branch}"));
    }
    let args = vec!["switch".into(), "--".into(), branch.into()];
    let output = git_at(&root, &args)?;
    if !output.status.success() {
        return Err(format!(
            "git {} 失败：{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn dirs_home() -> Result<PathBuf, String> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "无法确定用户目录，无法创建 worktree".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::{LazyLock, Mutex, MutexGuard};

    static ENV_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    struct EnvGuard {
        _lock: MutexGuard<'static, ()>,
        previous: Vec<(&'static str, Option<OsString>)>,
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (key, value) in self.previous.drain(..) {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }

    fn repo() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("repo");
        std::fs::create_dir(&path).unwrap();
        git(&path, &["init", "-b", "main"]).unwrap();
        git(&path, &["config", "user.email", "test@example.com"]).unwrap();
        git(&path, &["config", "user.name", "Test"]).unwrap();
        std::fs::write(path.join("README"), "hello").unwrap();
        git(&path, &["add", "README"]).unwrap();
        git(&path, &["commit", "-m", "initial"]).unwrap();
        (temp, path)
    }

    fn isolated_env(home: &Path) -> EnvGuard {
        let lock = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let keys = [
            "GIT_CONFIG_NOSYSTEM",
            "GIT_CONFIG_GLOBAL",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "USERPROFILE",
            "HOME",
        ];
        let previous = keys
            .iter()
            .map(|key| (*key, std::env::var_os(key)))
            .collect::<Vec<_>>();
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        std::env::set_var("GIT_CONFIG_GLOBAL", "");
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        ] {
            std::env::remove_var(key);
        }
        std::env::set_var("USERPROFILE", home);
        std::env::set_var("HOME", home);
        EnvGuard {
            _lock: lock,
            previous,
        }
    }

    fn norm(path: &Path) -> String {
        omp_core::worktree_owners::normalize_owner_path(&path.to_string_lossy())
    }

    #[test]
    fn current_reuses_checkout_without_switching_branch() {
        let temp = tempfile::tempdir().unwrap();
        let _env = isolated_env(temp.path());
        let (_repo_temp, repo) = repo();
        let reused =
            create_worktree(repo.to_str().unwrap(), "main", WorktreeMode::Current).unwrap();
        assert_eq!(norm(Path::new(&reused.workspace)), norm(&repo));
        assert_eq!(reused.branch, "main");
        assert_eq!(reused.source_cwd, reused.workspace);
        assert!(!reused.workspace.starts_with(r"\\?\"));
        assert!(create_worktree(repo.to_str().unwrap(), "other", WorktreeMode::Current).is_err());
        assert_eq!(current_branch(&repo).unwrap().as_deref(), Some("main"));
    }

    #[test]
    fn existing_and_new_worktrees_preserve_source_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _env = isolated_env(&home);
        let (_repo_temp, repo) = repo();
        git(&repo, &["branch", "feature/existing"]).unwrap();
        let existing = create_worktree(
            repo.to_str().unwrap(),
            "feature/existing",
            WorktreeMode::Existing,
        )
        .unwrap();
        let created =
            create_worktree(repo.to_str().unwrap(), "feature/one", WorktreeMode::New).unwrap();
        assert_eq!(created.branch, "feature/one");
        assert_eq!(norm(Path::new(&created.source_cwd)), norm(&repo));
        assert_eq!(
            norm(Path::new(&existing.workspace)),
            norm(&temp.path().join("home/.omp/wt/feature/existing"))
        );
        assert_eq!(
            norm(Path::new(&created.workspace)),
            norm(&temp.path().join("home/.omp/wt/feature/one"))
        );
        assert!(!created.workspace.starts_with(r"\\?\"));
        assert!(!created.source_cwd.starts_with(r"\\?\"));
        for creation in [&existing, &created] {
            assert_eq!(
                std::fs::read_to_string(Path::new(&creation.workspace).join("README")).unwrap(),
                "hello"
            );
            assert_eq!(
                current_branch(Path::new(&creation.workspace))
                    .unwrap()
                    .as_deref(),
                Some(creation.branch.as_str())
            );
        }
        assert_eq!(current_branch(&repo).unwrap().as_deref(), Some("main"));
        assert!(
            create_worktree(repo.to_str().unwrap(), "missing", WorktreeMode::Existing).is_err()
        );
        assert!(create_worktree(
            repo.to_str().unwrap(),
            "feature/existing",
            WorktreeMode::New
        )
        .unwrap_err()
        .contains("分支已存在"));
    }

    #[test]
    fn isolated_default_creates_wt_timestamp_branch_worktree() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _env = isolated_env(&home);
        let (_repo_temp, repo) = repo();
        let created = create_worktree(repo.to_str().unwrap(), "", WorktreeMode::NewDefault).unwrap();
        assert!(created.branch.starts_with("wt/"), "{}", created.branch);
        assert_ne!(norm(Path::new(&created.workspace)), norm(&repo));
        assert!(norm(Path::new(&created.workspace))
            .starts_with(&norm(&home.join(".omp/wt"))));
        assert_eq!(current_branch(&repo).unwrap().as_deref(), Some("main"));
        assert_eq!(
            current_branch(Path::new(&created.workspace))
                .unwrap()
                .as_deref(),
            Some(created.branch.as_str())
        );
        let worktrees = list_worktrees(repo.to_str().unwrap()).unwrap();
        assert_eq!(worktrees.len(), 2);
        assert!(worktrees[1].managed);
    }

    #[test]
    fn existing_mode_reuses_worktree_that_already_checks_out_branch() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _env = isolated_env(&home);
        let (_repo_temp, repo) = repo();
        let created =
            create_worktree(repo.to_str().unwrap(), "feature/reuse", WorktreeMode::New).unwrap();
        let created_path = PathBuf::from(&created.workspace);
        for _ in 0..2 {
            let reused = create_worktree(
                repo.to_str().unwrap(),
                "feature/reuse",
                WorktreeMode::Existing,
            )
            .unwrap();
            assert_eq!(reused.branch, "feature/reuse");
            assert_eq!(norm(Path::new(&reused.workspace)), norm(&created_path));
            assert_eq!(norm(Path::new(&reused.source_cwd)), norm(&repo));
        }
        assert_eq!(list_worktrees(repo.to_str().unwrap()).unwrap().len(), 2);
        assert_eq!(current_branch(&repo).unwrap().as_deref(), Some("main"));
        assert_eq!(
            current_branch(&created_path).unwrap().as_deref(),
            Some("feature/reuse")
        );
        assert_eq!(
            std::fs::read_to_string(created_path.join("README")).unwrap(),
            "hello"
        );
    }

    #[test]
    fn invalid_names_and_target_conflicts_never_modify_the_repository() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _env = isolated_env(&home);
        let (_repo_temp, repo) = repo();
        for name in [
            "",
            "-option",
            "main; echo injected",
            "two words",
            "a..b",
            "a\\b",
            "a//b",
            "a/",
            "a.lock",
            "HEAD",
            "a:b",
            "a?",
            "a*",
        ] {
            assert!(
                create_worktree(repo.to_str().unwrap(), name, WorktreeMode::New).is_err(),
                "{name}"
            );
        }
        let conflict = home.join(".omp/wt/feature/conflict");
        std::fs::create_dir_all(&conflict).unwrap();
        std::fs::write(conflict.join("keep"), "untouched").unwrap();
        let error = create_worktree(
            repo.to_str().unwrap(),
            "feature/conflict",
            WorktreeMode::New,
        )
        .unwrap_err();
        assert!(error.contains("拒绝覆盖"));
        assert_eq!(
            std::fs::read_to_string(conflict.join("keep")).unwrap(),
            "untouched"
        );
        assert!(!branch_exists(&repo, "feature/conflict").unwrap());
        assert_eq!(current_branch(&repo).unwrap().as_deref(), Some("main"));
    }

    #[test]
    fn non_repository_and_missing_directory_return_actionable_errors() {
        let temp = tempfile::tempdir().unwrap();
        let _env = isolated_env(temp.path());
        let inspection = inspect_git(temp.path().to_str().unwrap());
        assert!(!inspection.is_repo);
        assert!(inspection.error.unwrap().contains("选择本机 Git 仓库"));
        let missing = temp.path().join("missing-project");
        assert!(inspect_git(missing.to_str().unwrap())
            .error
            .unwrap()
            .contains("项目目录不可用"));
        assert!(!missing.exists());
        assert!(list_worktrees(temp.path().to_str().unwrap()).is_err());
    }

    #[test]
    fn worktree_listing_and_removal_respect_caller_conditions() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _env = isolated_env(&home);
        let (_repo_temp, repo) = repo();
        let created =
            create_worktree(repo.to_str().unwrap(), "feature/remove", WorktreeMode::New).unwrap();
        let path = PathBuf::from(&created.workspace);
        let worktrees = list_worktrees(repo.to_str().unwrap()).unwrap();
        assert_eq!(worktrees.len(), 2);
        assert!(worktrees[0].is_main);
        assert!(!worktrees[0].managed);
        assert_eq!(worktrees[0].branch.as_deref(), Some("main"));
        assert_eq!(norm(&worktrees[1].path), norm(&path));
        assert_eq!(worktrees[1].branch.as_deref(), Some("feature/remove"));
        assert!(worktrees[1].managed);
        assert!(!worktrees[0].dirty);
        assert!(!worktrees[1].dirty);
        assert!(!worktrees[0].locked);
        assert!(!worktrees[1].locked);
        assert!(!worktrees[0].prunable);
        assert!(!worktrees[1].prunable);
        assert_eq!(worktrees[0].session_count, None);
        assert_eq!(worktrees[1].session_count, None);
        assert!(remove_worktree(
            repo.to_str().unwrap(),
            &path,
            WorktreeRemovalConditions {
                locked: true,
                ..Default::default()
            }
        )
        .unwrap_err()
        .contains("已锁定"));
        assert!(path.exists());
        assert!(
            remove_worktree(repo.to_str().unwrap(), &repo, Default::default())
                .unwrap_err()
                .contains("~/.omp/wt")
        );
        git(
            &repo,
            &["worktree", "lock", "--reason", "busy", &created.workspace],
        )
        .unwrap();
        let locked = list_worktrees(repo.to_str().unwrap()).unwrap();
        assert!(locked[1].locked);
        assert!(
            remove_worktree(repo.to_str().unwrap(), &path, Default::default())
                .unwrap_err()
                .contains("已锁定")
        );
        git(&repo, &["worktree", "unlock", &created.workspace]).unwrap();
        // 脏工作树按 Tauri 确认框语义强制移除（未提交改动丢失，分支保留）。
        std::fs::write(path.join("README"), "dirty").unwrap();
        assert!(list_worktrees(repo.to_str().unwrap()).unwrap()[1].dirty);
        remove_worktree(
            repo.to_str().unwrap(),
            &path,
            WorktreeRemovalConditions {
                dirty: true,
                has_sessions: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!path.exists());
        assert_eq!(list_worktrees(repo.to_str().unwrap()).unwrap().len(), 1);
    }

    #[test]
    fn remove_worktree_rejects_unmanaged_checkouts() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _env = isolated_env(&home);
        let (_repo_temp, repo) = repo();
        let external = temp.path().join("external-wt");
        let output = git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "feature/external",
                external.to_str().unwrap(),
            ],
        )
        .unwrap();
        assert!(output.status.success());
        let worktrees = list_worktrees(repo.to_str().unwrap()).unwrap();
        assert_eq!(worktrees.len(), 2);
        assert!(!worktrees[1].managed);
        let error = remove_worktree(repo.to_str().unwrap(), &external, Default::default())
            .unwrap_err();
        assert!(error.contains("~/.omp/wt"), "{error}");
        assert!(external.exists());
        assert_eq!(list_worktrees(repo.to_str().unwrap()).unwrap().len(), 2);
    }

    #[test]
    fn inspect_git_reports_occupied_branches_and_default_choice() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _env = isolated_env(&home);
        let (_repo_temp, repo) = repo();
        git(&repo, &["branch", "feature/taken"]).unwrap();
        create_worktree(
            repo.to_str().unwrap(),
            "feature/taken",
            WorktreeMode::Existing,
        )
        .unwrap();
        let inspection = inspect_git(repo.to_str().unwrap());
        assert!(inspection.is_repo);
        assert_eq!(inspection.occupied_branches, vec!["feature/taken"]);
        let branches = inspection.branches;
        let current = branches
            .iter()
            .find(|branch| branch.current)
            .map(|branch| branch.name.clone());
        assert_eq!(
            resolve_new_session_branch(
                &branches,
                current.as_deref(),
                "feature/taken",
                &inspection.occupied_branches
            )
            .as_deref(),
            Some("main")
        );
        assert_eq!(
            resolve_new_session_branch(&branches, current.as_deref(), "", &[])
                .as_deref(),
            Some("main")
        );
        let stored = resolve_new_session_branch(&branches, current.as_deref(), "feature/taken", &[]);
        assert_eq!(stored.as_deref(), Some("feature/taken"));
    }

    #[test]
    fn resolve_new_session_branch_priority_matches_tauri() {
        let branches = vec![
            GitBranch {
                name: "feature/x".into(),
                current: true,
            },
            GitBranch {
                name: "main".into(),
                current: false,
            },
            GitBranch {
                name: "master".into(),
                current: false,
            },
        ];
        assert_eq!(
            resolve_new_session_branch(&branches, Some("feature/x"), "main", &[]).as_deref(),
            Some("main")
        );
        assert_eq!(
            resolve_new_session_branch(&branches, Some("feature/x"), "", &[]).as_deref(),
            Some("master")
        );
        let no_master = vec![
            GitBranch {
                name: "feature/x".into(),
                current: true,
            },
            GitBranch {
                name: "main".into(),
                current: false,
            },
        ];
        assert_eq!(
            resolve_new_session_branch(&no_master, Some("feature/x"), "", &[]).as_deref(),
            Some("main")
        );
        assert_eq!(
            resolve_new_session_branch(&no_master, Some("feature/x"), "gone", &[]).as_deref(),
            Some("main")
        );
        let only_current = vec![GitBranch {
            name: "dev".into(),
            current: true,
        }];
        assert_eq!(
            resolve_new_session_branch(&only_current, Some("dev"), "", &[]).as_deref(),
            Some("dev")
        );
        assert_eq!(
            resolve_new_session_branch(&[], Some("dev"), "", &[]).as_deref(),
            Some("dev")
        );
        assert_eq!(resolve_new_session_branch(&[], None, "", &[]), None);
        let occupied = vec!["main".to_string(), "master".to_string()];
        assert_eq!(
            resolve_new_session_branch(&branches, Some("feature/x"), "", &occupied).as_deref(),
            Some("feature/x")
        );
    }

    #[test]
    fn branch_services_search_create_delete_and_switch_preserve_stderr() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _env = isolated_env(&home);
        let (_repo_temp, repo) = repo();
        let workspace = repo.to_str().unwrap();
        assert_eq!(
            search_branches(workspace, "no-such-branch").unwrap().len(),
            0
        );
        assert_eq!(search_branches(workspace, "MAIN").unwrap()[0].name, "main");
        create_branch(workspace, "topic/test", None).unwrap();
        assert_eq!(
            current_branch(&repo).unwrap().as_deref(),
            Some("topic/test")
        );
        assert!(create_branch(workspace, "topic/test", None)
            .unwrap_err()
            .contains("分支已存在"));
        switch_branch(workspace, "main").unwrap();
        assert_eq!(current_branch(&repo).unwrap().as_deref(), Some("main"));
        delete_branch(workspace, "topic/test", false).unwrap();
        let error = delete_branch(workspace, "topic/test", false).unwrap_err();
        assert!(error.contains("git branch"));
        assert!(error.contains("not found"), "{error}");
        let error = switch_branch(workspace, "topic/test").unwrap_err();
        assert!(error.contains("分支不存在"));
        assert_eq!(current_branch(&repo).unwrap().as_deref(), Some("main"));
    }

    #[test]
    fn ai_branch_names_are_sanitized_and_disambiguated() {
        assert_eq!(
            sanitize_branch_name("```text\nFeat/Add 侧栏 — 修复\n```"),
            "feat/add"
        );
        assert_eq!(
            sanitize_branch_name("分支名：\"Fix/Sidebar\""),
            "fix/sidebar"
        );
        assert_eq!(sanitize_branch_name("fix ui polish"), "fix");
        assert_eq!(sanitize_branch_name("中文描述"), "");
        assert_eq!(sanitize_branch_name("HEAD"), "");
        let taken = vec!["fix/ui".into(), "fix/ui-2".into()];
        assert_eq!(unique_branch_name("fix/ui", &taken), "fix/ui-3");
        assert_eq!(unique_branch_name("fix/other", &taken), "fix/other");
    }
}
