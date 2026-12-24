use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeMode {
    /// Reuse the main checkout without changing its branch.
    Current,
    /// Check out an existing branch in a new worktree.
    Existing,
    /// Create a branch and check it out in a new worktree.
    New,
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
    Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| format!("无法启动 git：{error}"))
}

fn git_at(root: &Path, args: &[String]) -> Result<std::process::Output, String> {
    Command::new("git")
        .current_dir(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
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
            error: None,
        },
        Err(error) => GitInspection {
            error: Some(error),
            ..Default::default()
        },
    }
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
    let mut name = first_line.replace(
        ['"', '\'', '`', '“', '”', '‘', '’', '「', '」', '『', '』'],
        "",
    );
    let lowercase = name.to_lowercase();
    for prefix in ["分支名", "branch name", "branchname", "name"] {
        if let Some(rest) = lowercase.trim_start().strip_prefix(prefix) {
            if let Some(rest) = rest.trim_start().strip_prefix([':', '：']) {
                name = rest.to_owned();
                break;
            }
        }
    }
    name = name
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '/' | '.' | '_' | '-') {
                character.to_ascii_lowercase()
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
    valid_branch(branch)?;
    let source = canonical_workspace(workspace)?;
    let root = repo_root(&source)?;
    let source_cwd = root.to_string_lossy().into_owned();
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
    let exists = branch_exists(&root, branch)?;
    match mode {
        WorktreeMode::New if exists => {
            return Err(format!("分支已存在，不能新建：{branch}"));
        }
        WorktreeMode::Existing if !exists => {
            return Err(format!("分支不存在：{branch}"));
        }
        _ => {}
    }

    // Keep the source checkout untouched and never overwrite any existing path.
    let base = dirs_home()?.join(".omp").join("wt");
    let target = base.join(branch);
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
    let target_arg = target.to_string_lossy().into_owned();
    let args = match mode {
        WorktreeMode::New => vec![
            "worktree".into(),
            "add".into(),
            "-b".into(),
            branch.into(),
            target_arg,
        ],
        _ => vec!["worktree".into(), "add".into(), target_arg, branch.into()],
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
            .map_err(|error| format!("worktree 已创建但路径不可用：{error}"))?
            .to_string_lossy()
            .into_owned(),
        branch: branch.into(),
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
                path = Some(PathBuf::from(value));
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
        let status_args = ["status", "--porcelain"];
        let status = git(&worktree_path, &status_args)?;
        if !status.status.success() {
            return Err(format!(
                "git status 失败：{}",
                String::from_utf8_lossy(&status.stderr).trim()
            ));
        }
        worktrees.push(WorktreeInfo {
            path: worktree_path,
            head: head.unwrap_or_default(),
            dirty: !status.stdout.is_empty(),
            is_main: false,
            branch,
            locked,
            prunable,
            session_count: None,
        });
    }
    if let Some(main) = worktrees.first_mut() {
        main.is_main = true;
    }
    Ok(worktrees)
}

pub fn remove_worktree(
    workspace: &str,
    path: &Path,
    conditions: WorktreeRemovalConditions,
) -> Result<(), String> {
    if conditions.dirty {
        return Err("工作树有未提交修改，拒绝删除".into());
    }
    if conditions.locked {
        return Err("工作树已锁定，拒绝删除".into());
    }
    if conditions.has_sessions {
        return Err("工作树仍有会话，请先关闭或移除会话".into());
    }
    let root = repo_root(&canonical_workspace(workspace)?)?;
    let target = path
        .canonicalize()
        .map_err(|error| format!("工作树目录不可用（{}）：{error}", path.display()))?;
    let worktrees = list_worktrees(&root.to_string_lossy())?;
    let selected = worktrees
        .iter()
        .find(|worktree| worktree.path.canonicalize().ok().as_ref() == Some(&target))
        .ok_or_else(|| "路径不是该仓库的工作树，拒绝删除".to_owned())?;
    if selected.is_main {
        return Err("不能删除主检出工作树".into());
    }
    if selected.locked {
        return Err("工作树已锁定，拒绝删除".into());
    }
    // `git worktree remove` protects dirty worktrees; check explicitly so the
    // caller gets a stable safety error rather than Git's force-only advice.
    let status_args = ["status", "--porcelain"];
    let status = git(&target, &status_args)?;
    if !status.status.success() {
        return Err(format!(
            "git status 失败：{}",
            String::from_utf8_lossy(&status.stderr).trim()
        ));
    }
    if !status.stdout.is_empty() {
        return Err("工作树有未提交修改，拒绝删除".into());
    }
    let target_arg = target.to_string_lossy().into_owned();
    let args = ["worktree", "remove", &target_arg];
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

    #[test]
    fn current_reuses_checkout_without_switching_branch() {
        let temp = tempfile::tempdir().unwrap();
        let _env = isolated_env(temp.path());
        let (_repo_temp, repo) = repo();
        let reused =
            create_worktree(repo.to_str().unwrap(), "main", WorktreeMode::Current).unwrap();
        assert_eq!(Path::new(&reused.workspace), repo.canonicalize().unwrap());
        assert_eq!(reused.branch, "main");
        assert_eq!(reused.source_cwd, reused.workspace);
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
        assert_eq!(Path::new(&created.source_cwd), repo.canonicalize().unwrap());
        assert_eq!(
            Path::new(&existing.workspace),
            temp.path()
                .join("home/.omp/wt/feature/existing")
                .canonicalize()
                .unwrap()
        );
        assert_eq!(
            Path::new(&created.workspace),
            temp.path()
                .join("home/.omp/wt/feature/one")
                .canonicalize()
                .unwrap()
        );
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
        let path = Path::new(&created.workspace).canonicalize().unwrap();
        let worktrees = list_worktrees(repo.to_str().unwrap()).unwrap();
        assert_eq!(worktrees.len(), 2);
        assert!(worktrees[0].is_main);
        assert_eq!(worktrees[0].branch.as_deref(), Some("main"));
        assert_eq!(worktrees[1].path.canonicalize().unwrap(), path);
        assert_eq!(worktrees[1].branch.as_deref(), Some("feature/remove"));
        assert!(!worktrees[0].dirty);
        assert!(!worktrees[1].dirty);
        assert!(!worktrees[0].locked);
        assert!(!worktrees[1].locked);
        assert!(!worktrees[0].prunable);
        assert!(!worktrees[1].prunable);
        assert_eq!(worktrees[0].session_count, None);
        assert_eq!(worktrees[1].session_count, None);
        for conditions in [
            WorktreeRemovalConditions {
                dirty: true,
                ..Default::default()
            },
            WorktreeRemovalConditions {
                locked: true,
                ..Default::default()
            },
            WorktreeRemovalConditions {
                has_sessions: true,
                ..Default::default()
            },
        ] {
            assert!(remove_worktree(repo.to_str().unwrap(), &path, conditions).is_err());
            assert!(path.exists());
        }
        assert!(
            remove_worktree(repo.to_str().unwrap(), &repo, Default::default())
                .unwrap_err()
                .contains("不能删除主检出")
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
        std::fs::write(path.join("README"), "dirty").unwrap();
        assert!(list_worktrees(repo.to_str().unwrap()).unwrap()[1].dirty);
        assert!(
            remove_worktree(repo.to_str().unwrap(), &path, Default::default())
                .unwrap_err()
                .contains("未提交修改")
        );
        git(&path, &["checkout", "--", "README"]).unwrap();
        remove_worktree(repo.to_str().unwrap(), &path, Default::default()).unwrap();
        assert!(!path.exists());
        assert_eq!(list_worktrees(repo.to_str().unwrap()).unwrap().len(), 1);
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
        assert_eq!(sanitize_branch_name("中文描述"), "");
        assert_eq!(sanitize_branch_name("HEAD"), "");
        let taken = vec!["fix/ui".into(), "fix/ui-2".into()];
        assert_eq!(unique_branch_name("fix/ui", &taken), "fix/ui-3");
        assert_eq!(unique_branch_name("fix/other", &taken), "fix/other");
    }
}
