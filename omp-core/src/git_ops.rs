//! Git 操作封装：状态、diff、暂存、提交、分支、历史与远程操作，以及远程只读状态。
//!
//! 本地命令直接调用系统 `git`（进程内缓存可执行文件路径）；远程只读查询复用
//! `remote_host` 的 SSH 通道。行为对齐 Tauri 版 `src-tauri/src/git.rs`。

use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::remote_host;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

/// 只读命令（status/log/for-each-ref/rev-parse）：大仓库 status 偏慢，给 15s。
const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// 写命令（add/commit/switch）：会触发 hooks 与 index 锁，给 60s。
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);
/// 拉取：走网络 + 可能触发 pre-merge hook，给 5min。
const NETWORK_TIMEOUT: Duration = Duration::from_secs(300);
/// 推送：pre-push hook 可能跑完整测试流水线，10min 才不算误杀。
const PUSH_TIMEOUT: Duration = Duration::from_secs(600);
/// 合并 / 变基：大仓库重放几十个提交可能超过普通写命令的 60s。
const OPERATION_TIMEOUT: Duration = Duration::from_secs(180);
/// stdout 采集上限。status 在超大仓库可能上百 MB，截断比撑爆内存合理。
const MAX_STDOUT_BYTES: usize = 8 * 1024 * 1024;
/// 单个 diff 正文回给前端的行数上限：超出只给头部并标记 truncated。
const MAX_DIFF_LINES: usize = 2000;
/// 统计未跟踪文件行数的单文件读取上限。
const UNTRACKED_STAT_MAX_BYTES: usize = 1024 * 1024;
/// 统计未跟踪行数的总预算与文件数上限：build 目录动辄上万个未跟踪文件。
const UNTRACKED_STAT_TOTAL_BYTES: usize = 4 * 1024 * 1024;
const UNTRACKED_STAT_MAX_FILES: usize = 300;
/// 错误回显上限：git 的报错可能很长，UI 里只给个可读的摘要。
const MAX_STDERR_CHARS: usize = 4000;
/// 单次历史分页上限。
const MAX_LOG_LIMIT: usize = 200;

/// 会被 git 从父进程环境继承的「当前仓库」变量。
/// 应用自身不带这些，但 omp 会话/pre-push hook 可能经由进程环境把它们注入回来，
/// 一旦残留就会串仓：在 A 仓库面板里执行 git 却落在 B 仓库上。
const GIT_LOCAL_ENV_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_GRAFT_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
    "GIT_IMPLICIT_WORK_TREE",
];

/// merge/rebase/cherry-pick 进行中的标记位。
/// 不靠 `git status` 的文案判断：这些提示语在各 git 版本上措辞并不一致。
const OPERATION_MARKERS: &[(&str, &str)] = &[
    ("MERGE_HEAD", "merge"),
    ("CHERRY_PICK_HEAD", "cherry-pick"),
    ("REVERT_HEAD", "revert"),
    ("REBASE_HEAD", "rebase"),
    ("BISECT_LOG", "bisect"),
    ("rebase-merge", "rebase"),
    ("rebase-apply", "rebase"),
];

/// 空树对象：unborn 仓库（`git init` 后未提交）没有 HEAD，`restore --source=HEAD`
/// 会直接 fatal；空树与「一切都是新增」等价，是丢弃暂存的正确基线。
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

// ---------------------------------------------------------------- 数据结构

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitChange {
    /// 仓库根相对路径（与 `status -z` 输出一致）。
    pub path: String,
    /// 展示用状态文案（未跟踪 / 已暂存 / 未暂存 / 冲突 / 分支对比）。
    pub status: String,
    pub staged: bool,
    pub unstaged: bool,
    /// 变更类型：`modified` / `added` / `deleted` / `renamed`。
    #[serde(default)]
    pub kind: String,
    /// 是否处于冲突（未合并）状态。
    #[serde(default)]
    pub conflicted: bool,
    /// 新增行数（未跟踪文件按实际行数统计）。
    #[serde(default)]
    pub added: u32,
    /// 删除行数。
    #[serde(default)]
    pub removed: u32,
    /// 重命名的原路径。
    #[serde(default)]
    pub original_path: Option<String>,
    /// 所属区段：`staged` / `unstaged` / `untracked` / `conflicted` / `branch`。
    #[serde(default)]
    pub section: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub is_repo: bool,
    /// 本机是否找得到 git 可执行文件。
    #[serde(default)]
    pub git_available: bool,
    /// 当前分支名；detached HEAD 时为空。
    pub branch: String,
    /// 上游跟踪分支（`origin/main`）。
    #[serde(default)]
    pub upstream: Option<String>,
    /// 是否处于游离 HEAD。
    #[serde(default)]
    pub detached: bool,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<GitChange>,
    pub error: Option<String>,
    /// 仓库根目录绝对路径（已统一为 `/`）。
    #[serde(default)]
    pub repo_root: String,
    /// 进行中的操作（合并 / 变基 / 摘取 / 回退 / 二分），无则为 None。
    #[serde(default)]
    pub operation: Option<String>,
    /// 是否已配置 git 提交身份（user.email）。
    #[serde(default)]
    pub identity_configured: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitCommit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub date: String,
    pub subject: String,
    pub parents: Vec<String>,
}

/// 提交历史条目（含提交图所需的父提交、引用与作者/提交人信息）。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitLogEntry {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub author_email: String,
    /// author 时间（epoch 秒）。
    pub timestamp: i64,
    /// 提交人（committer）：与 author 可能不同（rebase / cherry-pick 会改）。
    pub committer: String,
    pub committer_timestamp: i64,
    pub subject: String,
    /// 正文（不含首行）；可能多行。
    pub body: String,
    /// `HEAD -> main` / `tag: v1.0` 里的引用名。
    pub refs: Vec<String>,
    /// 父提交 hash：泳道图靠它判断分叉与合并。
    pub parents: Vec<String>,
}

/// 单个提交改动的文件。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitFile {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

/// 一页提交历史。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitLogPage {
    pub commits: Vec<GitLogEntry>,
    /// 多取一条判出来的「还有更多」。
    pub has_more: bool,
}

/// 写操作的统一结果：命令失败不抛错，交前端展示 git 自己的报错。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitCommandOutput {
    pub ok: bool,
    pub output: String,
    pub exit_code: Option<i32>,
}

/// 单文件 diff。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitDiffResult {
    pub path: String,
    /// patch | empty | binary | truncated | unavailable
    pub availability: String,
    /// unified diff 正文。
    pub patch: String,
    pub added: u32,
    pub removed: u32,
    /// 解析不出原因时给 UI 一句话说明。
    pub summary: String,
}

/// 详细分支信息（本地或包含远程跟踪分支）。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitBranchInfo {
    pub name: String,
    /// `local` 或 `remote`。
    pub kind: String,
    pub is_current: bool,
    pub upstream: Option<String>,
    pub commit: Option<String>,
    pub timestamp: Option<i64>,
    pub ahead: u32,
    pub behind: u32,
}

// ---------------------------------------------------------------- 进程执行

/// git 子进程以 NTSTATUS 异常码退出（系统内存不足 → 0xC0000142/0xC000012D）后的冷却：
/// 冷却期内只读调用不再起新 git 进程，避免轮询反复拉起失败进程与系统弹框。
const GIT_CRASH_COOLDOWN: Duration = Duration::from_secs(30);
static GIT_COOLDOWN: LazyLock<RwLock<Option<(Instant, String)>>> =
    LazyLock::new(|| RwLock::new(None));

/// 退出码是否 Windows NTSTATUS 异常（高位 0xC0000000）。普通 git 业务失败（1/128）不算。
fn is_crash_code(code: Option<i32>) -> bool {
    code.is_some_and(|code| (code as u32) >= 0xC000_0000)
}

fn cooldown_message_at(now: Instant, state: Option<&(Instant, String)>) -> Option<String> {
    state.and_then(|(until, message)| (now < *until).then(|| message.clone()))
}

fn cooldown_active() -> Option<String> {
    let guard = GIT_COOLDOWN.read().ok()?;
    cooldown_message_at(Instant::now(), guard.as_ref())
}

fn enter_cooldown(message: String) -> String {
    if let Ok(mut guard) = GIT_COOLDOWN.write() {
        *guard = Some((Instant::now() + GIT_CRASH_COOLDOWN, message.clone()));
    }
    message
}

fn clear_cooldown() {
    if let Ok(mut guard) = GIT_COOLDOWN.write() {
        *guard = None;
    }
}

struct GitOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    /// 输出超上限被截断：解析结果不可信，调用方必须当失败处理。
    truncated: bool,
}

fn truncate_chars(value: String, cap: usize) -> String {
    if value.chars().count() <= cap {
        return value;
    }
    let mut out: String = value.chars().take(cap).collect();
    out.push('…');
    out
}

/// 在 PATH 与常见安装位置里找 git 可执行文件，进程内缓存一次。
static GIT_BINARY: LazyLock<RwLock<Option<String>>> = LazyLock::new(|| RwLock::new(None));

fn resolve_git_binary() -> Option<String> {
    if let Ok(cached) = GIT_BINARY.read() {
        if let Some(path) = cached.as_ref() {
            return Some(path.clone());
        }
    }
    let discovered = (|| {
        if let Some(configured) = std::env::var_os("OMP_DESKTOP_GIT") {
            let path = PathBuf::from(&configured);
            if path.is_file() {
                return Some(path.to_string_lossy().into_owned());
            }
        }
        if let Some(path_value) = std::env::var_os("PATH") {
            for directory in std::env::split_paths(&path_value) {
                // Windows 上 git 恒为真二进制；POSIX 安装同名无扩展名
                for name in ["git.exe", "git"] {
                    let candidate = directory.join(name);
                    if candidate.is_file() {
                        return Some(candidate.to_string_lossy().into_owned());
                    }
                }
            }
        }
        // PATH 里没有（例如 git 装在自定义目录后 PATH 被会话环境覆盖）
        let mut extras: Vec<PathBuf> = Vec::new();
        for key in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(key) {
                let root = PathBuf::from(base).join("Git");
                extras.push(root.join("cmd").join("git.exe"));
                extras.push(root.join("bin").join("git.exe"));
            }
        }
        // 应用私有运行时只作兜底，不覆盖用户 PATH 或显式配置的 Git。
        if let Ok(config) = std::env::var("APPDATA") {
            let portable = Path::new(&config)
                .join("com.argustang.ompdesktop")
                .join("portable-git")
                .join("2.56.1.2")
                .join("cmd")
                .join("git.exe");
            if portable.is_file() {
                return Some(portable.to_string_lossy().into_owned());
            }
        }
        extras
            .into_iter()
            .find(|candidate| candidate.is_file())
            .map(|found| found.to_string_lossy().into_owned())
    })();
    if discovered.is_some() {
        if let Ok(mut cached) = GIT_BINARY.write() {
            *cached = discovered.clone();
        }
    }
    discovered
}

fn git_command() -> Result<Command, String> {
    let binary = resolve_git_binary()
        .ok_or("未找到 git，请安装 Git 并加入 PATH（或设置 OMP_DESKTOP_GIT）")?;
    let mut command = Command::new(binary);
    // GUI 进程拉起控制台子进程会闪黑窗，与 spawn_omp 同一口径压制
    #[cfg(target_os = "windows")]
    command.creation_flags(0x0800_0000);
    for name in GIT_LOCAL_ENV_VARS {
        command.env_remove(name);
    }
    // 只读命令别去抢 index 锁，否则会和用户终端里的 git 互相等待
    command.env("GIT_OPTIONAL_LOCKS", "0");
    command.env("GIT_PAGER", "cat");
    command.env("GIT_FLUSH", "1");
    command.env("GIT_TERMINAL_PROMPT", "0");
    // GUI 没有可交互的终端：rebase --continue / merge --continue 需要编辑提交信息时，
    // 默认编辑器会挂在无 tty 的子进程里。true 让 git 直接沿用原信息。
    command.env("GIT_EDITOR", "true");
    command.env("GIT_SEQUENCE_EDITOR", "true");
    Ok(command)
}

fn args_of(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

/// 读满上限就置位标记并停止累积：让调用方能立刻杀掉仍在写管道的进程。
fn read_capped<R: Read>(mut pipe: R, cap: usize, capped: Arc<AtomicBool>) -> (Vec<u8>, bool) {
    let mut out: Vec<u8> = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    let mut truncated = false;
    loop {
        match pipe.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out.len() + n > cap {
                    let remain = cap.saturating_sub(out.len());
                    out.extend_from_slice(&buf[..remain]);
                    truncated = true;
                    capped.store(true, Ordering::Relaxed);
                    break;
                }
                out.extend_from_slice(&buf[..n]);
            }
        }
    }
    (out, truncated)
}

fn run_git_output(args: &[String], cwd: &Path, timeout: Duration) -> Result<GitOutput, String> {
    run_git_output_inner(args, cwd, timeout, false)
}

fn run_git_output_inner(
    args: &[String],
    cwd: &Path,
    timeout: Duration,
    bypass_cooldown: bool,
) -> Result<GitOutput, String> {
    if args.is_empty() {
        return Err("git 命令为空".to_string());
    }
    if !bypass_cooldown {
        if let Some(message) = cooldown_active() {
            return Err(message);
        }
    }
    let mut command = git_command()?;
    let mut child = command
        .args(args)
        .current_dir(cwd)
        // stdin 置空：git 弹用户名/密码时立刻 EOF 失败，而不是挂到超时
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| enter_cooldown(format!("启动 git 失败：{err}")))?;

    let capped = Arc::new(AtomicBool::new(false));
    // 必须先起读线程再轮询：管道写满会让子进程阻塞在 write，导致永远等不到退出
    let stdout_handle = child.stdout.take().map(|pipe| {
        let flag = Arc::clone(&capped);
        std::thread::spawn(move || read_capped(pipe, MAX_STDOUT_BYTES, flag))
    });
    let stderr_handle = child.stderr.take().map(|pipe| {
        let flag = Arc::clone(&capped);
        std::thread::spawn(move || read_capped(pipe, MAX_STDOUT_BYTES, flag))
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        if capped.load(Ordering::Relaxed) {
            crate::omp_bin::kill_process_tree(&mut child);
            return Err(format!(
                "git 输出超过 {} MB 上限，已终止",
                MAX_STDOUT_BYTES / 1024 / 1024
            ));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    // 树杀：git 可能已经 fork 出 gpg / ssh / hook 子进程
                    crate::omp_bin::kill_process_tree(&mut child);
                    return Err(format!(
                        "git 命令超时（超过 {} 秒），已终止",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(format!("等待 git 命令失败：{err}")),
        }
    };

    let (stdout, out_truncated) = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_else(|| (Vec::new(), false));
    let (stderr, err_truncated) = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_else(|| (Vec::new(), false));

    let code = status.code();
    if is_crash_code(code) {
        let raw = code.unwrap_or(0) as u32;
        return Err(enter_cooldown(format!(
            "git 进程异常退出（0x{raw:08X}）：系统内存不足或加载失败，{} 秒内暂停 git 操作",
            GIT_CRASH_COOLDOWN.as_secs()
        )));
    }
    clear_cooldown();
    Ok(GitOutput {
        code,
        // git 的路径与提交信息在 Windows 上也走 UTF-8（-z 不做引号转义）
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: truncate_chars(
            String::from_utf8_lossy(&stderr)
                .into_owned()
                .trim()
                .to_string(),
            MAX_STDERR_CHARS,
        ),
        truncated: out_truncated || err_truncated,
    })
}

fn git_failure(args: &[String], output: &GitOutput) -> String {
    let detail = if !output.stderr.is_empty() {
        output.stderr.clone()
    } else {
        match output.code {
            Some(code) => format!("退出码 {code}"),
            None => "被信号中断".to_string(),
        }
    };
    format!("git {} 失败：{detail}", args.join(" "))
}

/// 成功时拿 stdout；失败时把 git 自己的报错带上——它们的信息量远高于自造文案。
fn run_git_text(args: &[String], cwd: &Path, timeout: Duration) -> Result<String, String> {
    let output = run_git_output(args, cwd, timeout)?;
    // 截断的输出不能拿去解析：status 少一半记录 = 面板谎报「工作区干净」
    if output.truncated {
        return Err("git 输出超出上限，结果不完整".to_string());
    }
    if output.code == Some(0) {
        return Ok(output.stdout);
    }
    Err(git_failure(args, &output))
}

/// 写操作结果：失败也返回 Ok，把 git 报错原样交给前端展示。
fn run_git_mutation(
    args: &[String],
    cwd: &Path,
    timeout: Duration,
) -> Result<GitCommandOutput, String> {
    log::info!("git 命令：{}（cwd={}）", args.join(" "), cwd.display());
    // 写操作不受只读冷却限制，执行后立刻失效 status 缓存。
    let outcome = run_git_output_inner(args, cwd, timeout, true);
    invalidate_status_cache();
    match outcome {
        Ok(output) => {
            let mut ok = output.code == Some(0);
            let text = if output.truncated {
                ok = false;
                format!(
                    "git 输出超过 {} MB 上限，结果可能不完整",
                    MAX_STDOUT_BYTES / 1024 / 1024
                )
            } else if output.stdout.trim().is_empty() {
                output.stderr.clone()
            } else {
                let mut text = output.stdout.trim().to_string();
                if !output.stderr.is_empty() {
                    text.push('\n');
                    text.push_str(&output.stderr);
                }
                text
            };
            if !ok {
                log::warn!("git 命令失败：{} exit={:?}", args.join(" "), output.code);
            }
            Ok(GitCommandOutput {
                ok,
                output: truncate_chars(text, MAX_STDERR_CHARS),
                exit_code: output.code,
            })
        }
        Err(err) => Ok(GitCommandOutput {
            ok: false,
            output: err,
            exit_code: None,
        }),
    }
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    run_git_text(&args_of(args), cwd, READ_TIMEOUT)
}

fn try_git(cwd: &Path, args: &[&str]) -> Option<String> {
    run_git(cwd, args).ok()
}

// ---------------------------------------------------------------- 仓库定位与路径

struct RepoLocation {
    root: PathBuf,
    git_dir: PathBuf,
}

fn locate_repo(cwd: &Path) -> Result<RepoLocation, String> {
    let args = args_of(&["rev-parse", "--show-toplevel", "--absolute-git-dir"]);
    let output = run_git_output(&args, cwd, READ_TIMEOUT)?;
    if output.code != Some(0) {
        return Err(git_failure(&args_of(&["rev-parse"]), &output));
    }
    let mut lines = output
        .stdout
        .lines()
        .filter(|line| !line.trim().is_empty());
    let root = lines
        .next()
        .map(|line| PathBuf::from(line.trim()))
        .ok_or("无法定位仓库根目录")?;
    let git_dir = lines
        .next()
        .map(|line| PathBuf::from(line.trim()))
        .ok_or("无法定位 .git 目录")?;
    Ok(RepoLocation { root, git_dir })
}

/// 回传前端的仓库根要与会话目录同一拼写。
///
/// `git rev-parse --show-toplevel` 给的是解析后的真实路径；会话目录经目录联接访问时
/// 两者拼写不同，前端按前缀换算路径会整体落空。两侧都解析后确认会话目录在仓库内，
/// 再按会话目录的拼写把仓库根拼回来。
fn repo_root_in_cwd_spelling(cwd: &Path, root: &Path) -> PathBuf {
    let depth = cwd
        .canonicalize()
        .ok()
        .zip(root.canonicalize().ok())
        .and_then(|(real_cwd, real_root)| {
            real_cwd
                .strip_prefix(real_root)
                .ok()
                .map(|suffix| suffix.components().count())
        });
    depth
        .and_then(|depth| cwd.ancestors().nth(depth))
        .unwrap_or(root)
        .to_path_buf()
}

/// 解析一个仓库内的相对路径，并确认它**没有经符号链接跑出仓库**。
fn resolve_inside_repo(base: &Path, relative: &str) -> Result<PathBuf, String> {
    let base_real =
        std::fs::canonicalize(base).map_err(|err| format!("无法解析仓库根目录：{err}"))?;
    let target_real = std::fs::canonicalize(base_real.join(relative))
        .map_err(|err| format!("无法解析文件（可能已被删除）：{err}"))?;
    if !target_real.starts_with(&base_real) {
        return Err("文件超出仓库范围（可能是指向仓库外的链接）".to_string());
    }
    Ok(target_real)
}

/// 仓库相对路径校验：拒绝绝对路径与 `..` 逃逸。
fn repo_relative_paths(paths: &[String]) -> Result<Vec<String>, String> {
    if paths.is_empty() {
        return Err("未选择任何文件".to_string());
    }
    if paths.len() > 500 {
        return Err("单次最多操作 500 个文件".to_string());
    }
    let mut out: Vec<String> = Vec::with_capacity(paths.len());
    for path in paths {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('-') {
            return Err(format!("文件路径不能以 - 开头：{trimmed}"));
        }
        if Path::new(trimmed)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(format!("文件路径必须是规范化的仓库内相对路径：{trimmed}"));
        }
        let normalized = trimmed.replace('\\', "/");
        if normalized
            .split('/')
            .any(|segment| matches!(segment, "." | ".."))
        {
            return Err(format!("文件路径不能超出仓库范围：{trimmed}"));
        }
        if !out.contains(&normalized) {
            out.push(normalized);
        }
    }
    if out.is_empty() {
        return Err("未选择任何文件".to_string());
    }
    Ok(out)
}

/// 分支名预检：只挡住会让 git 把参数当选项解析的情况。
fn check_ref_name(name: &str, label: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(format!("{label}不能为空"));
    }
    if trimmed.starts_with('-') {
        return Err(format!("{label}不能以 - 开头"));
    }
    if trimmed.contains(['\0', '\r', '\n']) {
        return Err(format!("{label}包含非法控制字符"));
    }
    Ok(trimmed.to_string())
}

fn check_commit_hash(hash: &str) -> Result<String, String> {
    let trimmed = hash.trim();
    if trimmed.len() < 7 || trimmed.len() > 64 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("无效的提交 hash".to_string());
    }
    Ok(trimmed.to_string())
}

// ---------------------------------------------------------------- 解析

fn kind_from_code(code: char) -> &'static str {
    match code {
        'A' => "added",
        'D' => "deleted",
        'R' | 'C' => "renamed",
        _ => "modified",
    }
}

fn is_conflict_pair(x: char, y: char) -> bool {
    x == 'U' || y == 'U' || matches!((x, y), ('A', 'A') | ('D', 'D'))
}

/// 解析 `git status --porcelain=v1` 单行输出（远程只读状态仍用 v1）。
pub fn parse_porcelain_line(line: &str) -> Option<GitChange> {
    let bytes = line.as_bytes();
    if bytes.len() < 4 || bytes[2] != b' ' {
        return None;
    }
    let x = bytes[0] as char;
    let y = bytes[1] as char;
    let path = line[3..].trim().to_string();
    if path.is_empty() {
        return None;
    }
    let status = match (x, y) {
        ('?', '?') => "未跟踪".to_string(),
        ('!', '!') => "已忽略".to_string(),
        _ => {
            let mut label = String::new();
            if x != ' ' {
                label.push_str(match x {
                    'A' => "新增 ",
                    'D' => "删除 ",
                    'R' => "重命名 ",
                    'C' => "复制 ",
                    'M' => "修改 ",
                    _ => "",
                });
            }
            if y != ' ' {
                label.push_str(match y {
                    'D' => "已删 ",
                    'M' => "改动 ",
                    _ => "",
                });
            }
            let trimmed = label.trim().to_string();
            if trimmed.is_empty() {
                format!("{x}{y}")
            } else {
                trimmed
            }
        }
    };
    let conflicted = is_conflict_pair(x, y);
    let kind = if (x, y) == ('?', '?') {
        "added"
    } else if conflicted {
        "modified"
    } else if x != ' ' && x != '?' && x != '!' {
        kind_from_code(x)
    } else {
        kind_from_code(y)
    };
    let staged = x != ' ' && x != '?' && x != '!';
    let unstaged = y != ' ' && y != '?' && y != '!';
    let section = if conflicted {
        "conflicted"
    } else if (x, y) == ('?', '?') {
        "untracked"
    } else if staged {
        "staged"
    } else {
        "unstaged"
    };
    Some(GitChange {
        path,
        status,
        staged,
        unstaged,
        kind: kind.to_string(),
        conflicted,
        added: 0,
        removed: 0,
        original_path: None,
        section: section.to_string(),
    })
}

/// 取第 n 个空格之后的内容（路径本身可能含空格，不能按空白切）。
fn tail_after_spaces(value: &str, spaces: usize) -> Option<&str> {
    let mut seen = 0usize;
    for (index, byte) in value.bytes().enumerate() {
        if byte == b' ' {
            seen += 1;
            if seen == spaces {
                return Some(&value[index + 1..]);
            }
        }
    }
    None
}

struct RawEntry {
    /// porcelain v2 的记录类型：'1' | '2' | 'u' | '?'
    tag: char,
    /// 两列状态码，如 "MM" / "R."
    xy: String,
    path: String,
    original_path: Option<String>,
}

struct RawStatus {
    branch: Option<String>,
    detached: bool,
    upstream: Option<String>,
    ahead: u32,
    behind: u32,
    entries: Vec<RawEntry>,
}

/// 解析 `git status --porcelain=v2 --branch -z`。
///
/// 字段数按记录类型各不相同，写死每种类型「路径之前有几个字段」：
/// - `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>` → 7
/// - `2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>` → 8，且**下一个字段是原路径**
/// - `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>` → 9
/// - `? <path>` → 1
fn parse_status_v2(raw: &str) -> RawStatus {
    let mut parsed = RawStatus {
        branch: None,
        detached: false,
        upstream: None,
        ahead: 0,
        behind: 0,
        entries: Vec::new(),
    };
    let fields: Vec<&str> = raw.split('\0').collect();
    let mut index = 0usize;
    while index < fields.len() {
        let field = fields[index];
        index += 1;
        if field.is_empty() {
            continue;
        }
        if let Some(rest) = field.strip_prefix("# branch.head ") {
            let name = rest.trim();
            if name == "(detached)" {
                parsed.detached = true;
            } else {
                parsed.branch = Some(name.to_string());
            }
            continue;
        }
        if let Some(rest) = field.strip_prefix("# branch.upstream ") {
            let name = rest.trim();
            if !name.is_empty() {
                parsed.upstream = Some(name.to_string());
            }
            continue;
        }
        if let Some(rest) = field.strip_prefix("# branch.ab ") {
            let mut parts = rest.split_whitespace();
            let parse = |value: &str| -> u32 {
                value
                    .trim_start_matches(['+', '-'])
                    .parse()
                    .unwrap_or(0)
            };
            parsed.ahead = parts.next().map(parse).unwrap_or(0);
            parsed.behind = parts.next().map(parse).unwrap_or(0);
            continue;
        }
        if field.starts_with('#') {
            continue;
        }

        let Some((tag, rest)) = field.split_once(' ') else {
            continue;
        };
        let Some(tag) = tag.chars().next() else {
            continue;
        };
        let xy: String = rest.chars().take(2).collect();
        let spaces = match tag {
            '1' => 7,
            '2' => 8,
            'u' => 9,
            '?' => 1,
            _ => continue,
        };
        if tag == '?' {
            parsed.entries.push(RawEntry {
                tag,
                xy,
                path: rest.to_string(),
                original_path: None,
            });
            continue;
        }
        let Some(path) = tail_after_spaces(rest, spaces) else {
            continue;
        };
        // status 的 2 记录里「新路径在表头、原路径是下一个 NUL 字段」，
        // 与 numstat 的顺序正好相反（那里是原路径在前）
        let original_path = if tag == '2' {
            let next = fields.get(index).copied().unwrap_or("").to_string();
            index += 1;
            if next.is_empty() {
                None
            } else {
                Some(next)
            }
        } else {
            None
        };
        parsed.entries.push(RawEntry {
            tag,
            xy,
            path: path.to_string(),
            original_path,
        });
    }
    parsed
}

/// 同一文件可能同时有已暂存与未暂存改动（`MM`），拆成两条分属两个 section。
fn section_kind(entry: &RawEntry) -> Vec<(&'static str, &'static str)> {
    if entry.tag == '?' {
        return vec![("untracked", "added")];
    }
    if entry.tag == 'u' {
        return vec![("conflicted", "modified")];
    }
    let mut chars = entry.xy.chars();
    let x = chars.next().unwrap_or('.');
    let y = chars.next().unwrap_or('.');
    let mut out = Vec::new();
    if x != '.' && x != ' ' {
        out.push(("staged", kind_from_code(x)));
    }
    if y != '.' && y != ' ' {
        out.push(("unstaged", kind_from_code(y)));
    }
    out
}

fn section_status_label(section: &str) -> &'static str {
    match section {
        "staged" => "已暂存",
        "unstaged" => "未暂存",
        "untracked" => "未跟踪",
        "conflicted" => "冲突",
        "branch" => "分支对比",
        _ => "变更",
    }
}

fn build_changes(
    raw: &RawStatus,
    staged_stats: &HashMap<String, (u32, u32)>,
    unstaged_stats: &HashMap<String, (u32, u32)>,
) -> Vec<GitChange> {
    let mut changes = Vec::new();
    for entry in &raw.entries {
        for (section, kind) in section_kind(entry) {
            let stats = if section == "staged" {
                staged_stats.get(&entry.path)
            } else {
                unstaged_stats.get(&entry.path)
            };
            // 未跟踪文件不进 numstat（没被 Git 比较过），由调用方另算行数
            let (added, removed) = stats.copied().unwrap_or((0, 0));
            changes.push(GitChange {
                path: entry.path.clone(),
                status: section_status_label(section).to_string(),
                staged: section == "staged",
                unstaged: section == "unstaged",
                kind: kind.to_string(),
                conflicted: section == "conflicted",
                added,
                removed,
                original_path: entry.original_path.clone(),
                section: section.to_string(),
            });
        }
    }
    changes
}

fn parse_ahead_behind(text: &str) -> (u32, u32) {
    let mut parts = text.split_whitespace();
    let behind = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let ahead = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    (ahead, behind)
}

/// 解析 `git diff --numstat -z` 输出为 路径 → (新增行数, 删除行数)。
/// 二进制文件 `-` 记为 0；重命名条目保留新路径。
pub fn parse_numstat(raw: &str) -> HashMap<String, (u32, u32)> {
    let mut out = HashMap::new();
    let mut fields = raw.split('\0').filter(|item| !item.is_empty());
    while let Some(entry) = fields.next() {
        let mut parts = entry.splitn(3, '\t');
        let Some(added) = parts.next() else { continue };
        let Some(removed) = parts.next() else { continue };
        let Some(path) = parts.next() else { continue };
        let added = added.parse::<u32>().unwrap_or(0);
        let removed = removed.parse::<u32>().unwrap_or(0);
        let path = if path.is_empty() {
            // 重命名：旧路径与新路径各占一个 NUL 字段（原路径在前）。
            let _old = fields.next();
            match fields.next() {
                Some(new_path) => new_path.to_string(),
                None => continue,
            }
        } else {
            path.to_string()
        };
        if !path.is_empty() {
            out.insert(path, (added, removed));
        }
    }
    out
}

/// 解析上游跟踪状态文本（`ahead N, behind M` / `gone` 等）。
pub fn parse_track_status(text: &str) -> (u32, u32) {
    let mut ahead = 0;
    let mut behind = 0;
    let mut parts = text.split(',');
    while let Some(part) = parts.next() {
        let part = part.trim();
        let mut words = part.split_whitespace();
        match (words.next(), words.next()) {
            (Some("ahead"), Some(value)) => {
                ahead = value.parse().unwrap_or(0);
            }
            (Some("behind"), Some(value)) => {
                behind = value.parse().unwrap_or(0);
            }
            _ => {}
        }
    }
    (ahead, behind)
}

/// 解析 `for-each-ref` 输出（字段以 NUL 分隔，行尾换行）。
pub fn parse_branch_refs(raw: &str) -> Vec<GitBranchInfo> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\0').collect();
        let name = fields.first().copied().unwrap_or("").trim();
        if name.is_empty() || fields.get(6).copied().unwrap_or("").trim() != "" {
            continue;
        }
        let refname = fields.get(5).copied().unwrap_or("").trim();
        let kind = if refname.starts_with("refs/remotes/") {
            "remote"
        } else {
            "local"
        };
        let upstream = fields
            .get(1)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let commit = fields
            .get(2)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let timestamp = fields
            .get(3)
            .and_then(|value| value.trim().parse::<i64>().ok());
        let (ahead, behind) = if kind == "local" {
            fields
                .get(4)
                .map(|value| parse_track_status(value))
                .unwrap_or((0, 0))
        } else {
            (0, 0)
        };
        out.push(GitBranchInfo {
            name: name.to_string(),
            kind: kind.to_string(),
            is_current: fields.get(7).copied().unwrap_or("").trim() == "*",
            upstream,
            commit,
            timestamp,
            ahead,
            behind,
        });
    }
    out.sort_by(|a, b| {
        b.is_current
            .cmp(&a.is_current)
            .then_with(|| b.timestamp.unwrap_or(0).cmp(&a.timestamp.unwrap_or(0)))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// 解析 `git log --format=%H%x00%h%x00%an%x00%ae%x00%at%x00%cn%x00%ct%x00%s%x00%b%x00%D%x00%P%x1e`。
fn parse_log(raw: &str) -> Vec<GitLogEntry> {
    raw.split('\u{1e}')
        .map(|record| record.trim())
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let mut fields = record.split('\0');
            let mut next = || fields.next().unwrap_or("");
            let hash = next().trim().to_string();
            if hash.is_empty() {
                return None;
            }
            let short = next().trim().to_string();
            let author = next().trim().to_string();
            let author_email = next().trim().to_string();
            let timestamp = next().trim().parse::<i64>().unwrap_or(0);
            let committer = next().trim().to_string();
            let committer_timestamp = next().trim().parse::<i64>().unwrap_or(0);
            let subject = next().to_string();
            let body = next().trim().to_string();
            let refs = parse_decorations(next());
            let parents = next()
                .split_whitespace()
                .map(|value| value.to_string())
                .collect();
            Some(GitLogEntry {
                hash,
                short,
                author,
                author_email,
                timestamp,
                committer,
                committer_timestamp,
                subject,
                body,
                refs,
                parents,
            })
        })
        .collect()
}

/// `--decorate` 的输出形如 `HEAD -> main, tag: v1.0, origin/main, main`。
fn parse_decorations(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| match item.strip_prefix("HEAD -> ") {
            Some(target) => target.trim().to_string(),
            None => match item.strip_prefix("tag: ") {
                Some(tag) => tag.trim().to_string(),
                None => item.trim_end_matches(" (HEAD)").trim().to_string(),
            },
        })
        .filter(|item| !item.is_empty())
        .collect()
}

fn parse_commit_line(line: &str) -> Option<GitCommit> {
    let mut parts = line.split('\u{1f}');
    let hash = parts.next()?.trim().to_string();
    if hash.is_empty() {
        return None;
    }
    Some(GitCommit {
        hash,
        short: parts.next().unwrap_or_default().trim().to_string(),
        author: parts.next().unwrap_or_default().trim().to_string(),
        date: parts.next().unwrap_or_default().trim().to_string(),
        subject: parts.next().unwrap_or_default().trim().to_string(),
        parents: parts
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect(),
    })
}

// ---------------------------------------------------------------- 操作标记

fn operation_kind(git_dir: &Path) -> Option<&'static str> {
    OPERATION_MARKERS
        .iter()
        .find(|(marker, _)| git_dir.join(marker).exists())
        .map(|(_, label)| *label)
}

fn operation_display(kind: &str) -> &'static str {
    match kind {
        "merge" => "合并",
        "rebase" => "变基",
        "cherry-pick" => "摘取",
        "revert" => "回退",
        "bisect" => "二分",
        _ => "操作",
    }
}

/// 查询进行中的 Git 操作（合并 / 变基 / 摘取 / 回退 / 二分）。
pub fn operation_in_progress(cwd: &Path) -> Option<String> {
    let git_dir = try_git(cwd, &["rev-parse", "--git-dir"])?;
    let git_dir = PathBuf::from(git_dir.trim());
    let git_dir = if git_dir.is_absolute() {
        git_dir
    } else {
        cwd.join(git_dir)
    };
    operation_kind(&git_dir).map(|kind| operation_display(kind).to_string())
}

// ---------------------------------------------------------------- 未跟踪统计

/// 统计未跟踪文件的行数。
///
/// 未跟踪文件不进 `diff --numstat`，不给行数的话变更列表里一整片都是 +0/-0。
/// 逐文件封顶 + 总预算封顶：直接读全部未跟踪文件会让进程吃下数 GiB。
/// 撞到 NUL 判为二进制直接放弃；指向仓库外的链接直接跳过。
fn count_untracked_lines(root: &Path, paths: &[String]) -> HashMap<String, u32> {
    let mut counts = HashMap::new();
    let mut budget = UNTRACKED_STAT_TOTAL_BYTES;
    for path in paths.iter().take(UNTRACKED_STAT_MAX_FILES) {
        // 目录折叠记录（path 以 / 结尾）没有可读内容
        if path.ends_with('/') {
            continue;
        }
        if budget == 0 {
            break;
        }
        let Ok(target) = resolve_inside_repo(root, path) else {
            continue;
        };
        let Ok(meta) = std::fs::metadata(&target) else {
            continue;
        };
        if meta.len() > UNTRACKED_STAT_MAX_BYTES as u64 {
            continue;
        }
        let Ok(bytes) = std::fs::read(&target) else {
            continue;
        };
        if bytes.len() > UNTRACKED_STAT_MAX_BYTES || bytes.contains(&0) {
            continue;
        }
        budget = budget.saturating_sub(bytes.len());
        let text = String::from_utf8_lossy(&bytes);
        // 文件末尾无换行时 git 的行数语义是「换行符数 + 1」
        let added = text.matches('\n').count() as u32
            + u32::from(!text.is_empty() && !text.ends_with('\n'));
        counts.insert(path.clone(), added);
    }
    counts
}

// ---------------------------------------------------------------- 状态

/// status 短 TTL 缓存：文件树与变更胶囊各自 20s 轮询同一 cwd，命中时复用结果，
/// 避免两处各起一遍 5 个 git 进程。写操作后必须失效缓存。
const STATUS_CACHE_MAX: usize = 8;
#[cfg(not(test))]
const STATUS_CACHE_TTL: Duration = Duration::from_secs(2);
#[cfg(test)]
const STATUS_CACHE_TTL: Duration = Duration::ZERO;
static STATUS_CACHE: LazyLock<RwLock<HashMap<PathBuf, (Instant, Result<GitStatus, String>)>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn invalidate_status_cache() {
    if let Ok(mut cache) = STATUS_CACHE.write() {
        cache.clear();
    }
}

/// 查询工作区状态；不是仓库时返回 `is_repo = false` 与中文说明。
pub fn status(cwd: &Path) -> Result<GitStatus, String> {
    let now = Instant::now();
    if let Ok(cache) = STATUS_CACHE.read() {
        if let Some((at, result)) = cache.get(cwd) {
            if now.duration_since(*at) < STATUS_CACHE_TTL {
                return result.clone();
            }
        }
    }
    let result = status_uncached(cwd);
    if let Ok(mut cache) = STATUS_CACHE.write() {
        if cache.len() >= STATUS_CACHE_MAX && !cache.contains_key(cwd) {
            cache.clear();
        }
        cache.insert(cwd.to_path_buf(), (Instant::now(), result.clone()));
    }
    result
}

fn status_uncached(cwd: &Path) -> Result<GitStatus, String> {
    if cwd.as_os_str().is_empty() {
        return Ok(GitStatus {
            error: Some("请先选择工作区".into()),
            ..Default::default()
        });
    }
    if resolve_git_binary().is_none() {
        return Ok(GitStatus {
            git_available: false,
            error: Some("未找到 git，请安装 Git 并加入 PATH".into()),
            repo_root: cwd.to_string_lossy().replace('\\', "/"),
            ..Default::default()
        });
    }
    let repo = match locate_repo(cwd) {
        Ok(repo) => repo,
        Err(_) => {
            return Ok(GitStatus {
                git_available: true,
                error: Some("当前目录不是 Git 仓库".into()),
                repo_root: cwd.to_string_lossy().replace('\\', "/"),
                ..Default::default()
            })
        }
    };

    // 四个 git 进程彼此独立，并行跑把耗时从「四次之和」压到「最慢一次」。
    let (raw_status, staged_raw, unstaged_raw, identity_raw) = std::thread::scope(|scope| {
        let status = scope.spawn(|| {
            run_git_text(
                &args_of(&["status", "--porcelain=v2", "--branch", "-z"]),
                &repo.root,
                READ_TIMEOUT,
            )
        });
        let staged = scope.spawn(|| {
            run_git_text(
                &args_of(&[
                    "diff",
                    "--cached",
                    "--numstat",
                    "-z",
                    "--find-renames",
                    "--",
                ]),
                &repo.root,
                READ_TIMEOUT,
            )
        });
        let unstaged = scope.spawn(|| {
            run_git_text(
                &args_of(&["diff", "--numstat", "-z", "--find-renames", "--"]),
                &repo.root,
                READ_TIMEOUT,
            )
        });
        let identity = scope.spawn(|| {
            run_git_text(
                &args_of(&["config", "--get", "user.email"]),
                &repo.root,
                READ_TIMEOUT,
            )
        });
        (
            status
                .join()
                .unwrap_or_else(|_| Err("读取 git 状态线程异常".to_string())),
            staged.join().unwrap_or_else(|_| Err(String::new())),
            unstaged.join().unwrap_or_else(|_| Err(String::new())),
            identity.join().unwrap_or_else(|_| Err(String::new())),
        )
    });

    let raw_status = raw_status?;
    let parsed = parse_status_v2(&raw_status);
    let staged_stats = staged_raw
        .map(|raw| parse_numstat(&raw))
        .unwrap_or_default();
    let unstaged_stats = unstaged_raw
        .map(|raw| parse_numstat(&raw))
        .unwrap_or_default();
    let identity_configured = identity_raw
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false);

    let mut changes = build_changes(&parsed, &staged_stats, &unstaged_stats);
    // 未跟踪文件没有 numstat 行数，单独读一遍补上，否则整片都是 +0
    let untracked: Vec<String> = changes
        .iter()
        .filter(|change| change.section == "untracked")
        .map(|change| change.path.clone())
        .collect();
    let untracked_lines = count_untracked_lines(&repo.root, &untracked);
    if !untracked_lines.is_empty() {
        for change in changes.iter_mut() {
            if change.section == "untracked" {
                if let Some(added) = untracked_lines.get(&change.path) {
                    change.added = *added;
                }
            }
        }
    }

    let operation = operation_kind(&repo.git_dir).map(|kind| operation_display(kind).to_string());
    let repo_root = repo_root_in_cwd_spelling(cwd, &repo.root)
        .to_string_lossy()
        .replace('\\', "/");

    Ok(GitStatus {
        is_repo: true,
        git_available: true,
        branch: parsed.branch.clone().unwrap_or_default(),
        upstream: parsed.upstream.clone(),
        detached: parsed.detached,
        ahead: parsed.ahead,
        behind: parsed.behind,
        changes,
        error: None,
        repo_root,
        operation,
        identity_configured,
    })
}

// ---------------------------------------------------------------- 工作区路径换算

/// 归一成 `/` 分隔、去尾斜杠；Windows 分隔符与尾斜杠差异都靠它吸收。
fn normalize_git_path(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_string()
}

/// workspace 相对仓库根的路径段；workspace 即仓库根（或 worktree 根）时为空串，
/// workspace 不在仓库内返回 `None`。
fn workspace_prefix_of(repo_root: &str, workspace: &str) -> Option<String> {
    let root = normalize_git_path(repo_root);
    let ws = normalize_git_path(workspace);
    if root.is_empty() || ws.is_empty() {
        return None;
    }
    let ws_lower = ws.to_lowercase();
    let root_lower = root.to_lowercase();
    if ws_lower == root_lower {
        return Some(String::new());
    }
    if !ws_lower.starts_with(&format!("{root_lower}/")) {
        return None;
    }
    if !ws.is_char_boundary(root.len() + 1) {
        return None;
    }
    ws.get(root.len() + 1..).map(str::to_string)
}

/// 仓库相对 → workspace 相对；不在 workspace 内（兄弟目录等）返回 `None`。
pub fn to_workspace_relative(
    repo_root: &str,
    workspace: &str,
    repo_relative: &str,
) -> Option<String> {
    let prefix = workspace_prefix_of(repo_root, workspace)?;
    let rel = normalize_git_path(repo_relative);
    if rel.is_empty() {
        return None;
    }
    if prefix.is_empty() {
        return Some(rel);
    }
    let rel_lower = rel.to_lowercase();
    let prefix_lower = prefix.to_lowercase();
    if !rel_lower.starts_with(&format!("{prefix_lower}/")) {
        return None;
    }
    if !rel.is_char_boundary(prefix.len() + 1) {
        return None;
    }
    rel.get(prefix.len() + 1..).map(str::to_string)
}

/// 将仓库相对路径换算为工作区相对路径；不在工作区内返回 None。
pub fn workspace_relative(repo_root: &str, workspace: &str, repo_relative: &str) -> Option<String> {
    let norm = |value: &str| -> String {
        let mut value = value.replace('\\', "/");
        while value.len() > 1 && value.ends_with('/') {
            value.pop();
        }
        value
    };
    let strip_prefix_ci = |value: &str, prefix: &str| -> Option<String> {
        let head = value.get(..prefix.len())?;
        if head.eq_ignore_ascii_case(prefix) {
            Some(value[prefix.len()..].to_string())
        } else {
            None
        }
    };
    let root = norm(repo_root);
    let workspace = norm(workspace);
    let repo_relative = norm(repo_relative).trim_matches('/').to_string();
    let workspace = if workspace.is_empty() { &root } else { &workspace };
    if workspace.eq_ignore_ascii_case(&root) {
        return Some(repo_relative);
    }
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let rel_workspace = strip_prefix_ci(workspace, &prefix)?;
    let rel_workspace = rel_workspace.trim_matches('/');
    if rel_workspace.is_empty() {
        return Some(repo_relative);
    }
    let relative_prefix = format!("{rel_workspace}/");
    if repo_relative.eq_ignore_ascii_case(rel_workspace) {
        return Some(String::new());
    }
    let stripped = strip_prefix_ci(&repo_relative, &relative_prefix)?;
    if stripped.is_empty() {
        None
    } else {
        Some(stripped)
    }
}

/// 同文件多段改动的展示优先级：冲突最要紧，其次工作区态，已暂存垫底。
fn change_section_priority(change: &GitChange) -> u8 {
    if change.conflicted || change.section == "conflicted" {
        0
    } else if change.unstaged || change.section == "unstaged" {
        1
    } else if change.status == "未跟踪" || change.section == "untracked" {
        2
    } else if change.staged || change.section == "staged" {
        3
    } else {
        4
    }
}

/// 把 `git status` 的仓库相对路径换算成 workspace 相对路径并保留 ± 行数；
/// 同一文件多段改动按优先级合并成一条（对应 Tauri `workspaceStatusOf`）。
pub fn workspace_change_stats(status: &GitStatus, workspace: &str) -> HashMap<String, (u32, u32)> {
    let mut merged: HashMap<String, (u32, u32, u8)> = HashMap::new();
    for change in &status.changes {
        let Some(path) = to_workspace_relative(&status.repo_root, workspace, &change.path) else {
            continue;
        };
        let priority = change_section_priority(change);
        match merged.get(&path) {
            Some((_, _, known)) if *known <= priority => {}
            _ => {
                merged.insert(path, (change.added, change.removed, priority));
            }
        }
    }
    merged
        .into_iter()
        .map(|(path, (added, removed, _))| (path, (added, removed)))
        .collect()
}

// ---------------------------------------------------------------- 历史与提交详情

/// 读取最近 `limit` 条提交，返回时按时间倒序。
pub fn history(cwd: &Path, limit: usize) -> Result<Vec<GitCommit>, String> {
    if try_git(cwd, &["rev-parse", "--verify", "HEAD"]).is_none() {
        return Ok(Vec::new());
    }
    let limit = limit.clamp(1, 200);
    let format = "%H%x1f%h%x1f%an%x1f%ar%x1f%s%x1f%P";
    let output = run_git(
        cwd,
        &["log", &format!("-n{}", limit), &format!("--format={format}")],
    )?;
    Ok(output.lines().filter_map(parse_commit_line).collect())
}

/// 分页读取提交历史（含提交图字段）。`skip` 为已加载条数，`limit` 为本页条数。
pub fn log_page(cwd: &Path, skip: usize, limit: usize) -> Result<GitLogPage, String> {
    let repo = locate_repo(cwd)?;
    if try_git(&repo.root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_none() {
        return Ok(GitLogPage::default());
    }
    let limit = limit.clamp(1, MAX_LOG_LIMIT);
    let skip_arg = format!("--skip={skip}");
    let max_arg = format!("--max-count={}", limit + 1);
    let args = args_of(&[
        "log",
        // 不用 --all：会把 refs/ 下的内部引用也拉进来
        "HEAD",
        "--branches",
        "--date-order",
        "--topo-order",
        &skip_arg,
        // 多取一条判 has_more，省掉一次 count 往返
        &max_arg,
        // %b 是正文（可多行）；%P 是父提交列表，泳道图靠它算分叉/合并
        "--format=%H%x00%h%x00%an%x00%ae%x00%at%x00%cn%x00%ct%x00%s%x00%b%x00%D%x00%P%x1e",
    ]);
    let raw = run_git_text(&args, &repo.root, READ_TIMEOUT)?;
    let mut commits = parse_log(&raw);
    let has_more = commits.len() > limit;
    commits.truncate(limit);
    Ok(GitLogPage { commits, has_more })
}

/// 单个提交改动的文件列表（合并提交默认没有单边差异，返回空列表）。
pub fn commit_files(cwd: &Path, hash: &str) -> Result<Vec<GitCommitFile>, String> {
    let repo = locate_repo(cwd)?;
    let hash = check_commit_hash(hash)?;
    let raw = run_git_text(
        &args_of(&[
            "diff-tree",
            "-r",
            "-z",
            "--numstat",
            "--no-commit-id",
            // 根提交没有父提交，不加 --root 时 diff-tree 不输出任何文件
            "--root",
            &hash,
        ]),
        &repo.root,
        READ_TIMEOUT,
    )?;
    let stats = parse_numstat(&raw);
    let mut files: Vec<GitCommitFile> = stats
        .into_iter()
        .map(|(path, (added, removed))| GitCommitFile {
            path,
            added,
            removed,
        })
        .collect();
    files.sort_by(|left, right| {
        (right.added + right.removed)
            .cmp(&(left.added + left.removed))
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(files)
}

// ---------------------------------------------------------------- 分支

/// 列出分支短名。
pub fn branches(cwd: &Path) -> Result<Vec<String>, String> {
    let output = run_git(cwd, &["branch", "--format=%(refname:short)"])?;
    Ok(output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

/// 列出分支及 upstream / 时间 / ahead-behind 信息；`include_remote` 时含远程分组。
pub fn branches_detailed(cwd: &Path, include_remote: bool) -> Result<Vec<GitBranchInfo>, String> {
    let format = "%(refname:short)%00%(upstream:short)%00%(objectname)%00%(committerdate:unix)%00%(upstream:track,nobracket)%00%(refname)%00%(symref)%00%(HEAD)";
    let mut refs = vec!["for-each-ref", "refs/heads"];
    if include_remote {
        refs.push("refs/remotes");
    }
    let pattern = format!("--format={format}");
    refs.push(&pattern);
    let output = run_git(cwd, &refs)?;
    Ok(parse_branch_refs(&output))
}

fn validate_ref_name(value: &str, label: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{label}不能为空"));
    }
    if value.starts_with('-') || value.contains("..") || value.contains(char::is_whitespace) {
        return Err(format!("{label}不合法：{value}"));
    }
    Ok(())
}

/// 切换到远程分支并建立本地跟踪分支，例如 `origin/feature` → `feature`。
pub fn checkout_remote_branch(cwd: &Path, remote_name: &str) -> Result<(), String> {
    validate_ref_name(remote_name, "远程分支名")?;
    let Some((remote, branch)) = remote_name.split_once('/') else {
        return Err("远程分支名应形如 origin/main".into());
    };
    validate_ref_name(remote, "远端名")?;
    validate_ref_name(branch, "本地分支名")?;
    let local_ref = format!("refs/heads/{branch}");
    if try_git(cwd, &["rev-parse", "--verify", "--quiet", &local_ref]).is_some() {
        return Err(format!("本地已存在分支 {branch}，请直接从本地分支切换"));
    }
    let track = format!("{remote}/{branch}");
    let result = run_git_mutation(
        &args_of(&["switch", "-c", branch, "--track", &track]),
        cwd,
        WRITE_TIMEOUT,
    )?;
    if result.ok {
        Ok(())
    } else {
        Err(format!("git switch 失败：{}", result.output))
    }
}

// ---------------------------------------------------------------- diff

/// 获取工作区 diff 文本；`path` 为空时取全部。
pub fn diff(cwd: &Path, path: Option<&str>, staged: bool) -> Result<String, String> {
    let mut args = vec!["diff", "--no-color"];
    if staged {
        args.push("--cached");
    }
    if let Some(path) = path.filter(|value| !value.is_empty()) {
        args.push("--");
        args.push(path);
    }
    run_git(cwd, &args)
}

/// 未跟踪文件没有 base 版本，`git diff` 给不出 patch，只能手工合成。
fn synthesize_untracked_patch(path: &str, bytes: &[u8]) -> Result<(String, u32, u32), String> {
    if bytes.contains(&0) {
        return Err("二进制文件没有可预览的文本差异".to_string());
    }
    if bytes.len() > UNTRACKED_STAT_MAX_BYTES {
        return Err(format!(
            "文件超过 {} KB，差异过大已省略",
            UNTRACKED_STAT_MAX_BYTES / 1024
        ));
    }
    let text = String::from_utf8_lossy(bytes);
    let ends_with_newline = text.is_empty() || text.ends_with('\n');
    let body: Vec<String> = if text.is_empty() {
        Vec::new()
    } else {
        text.strip_suffix('\n')
            .unwrap_or(&text)
            .split('\n')
            .map(|line| format!("+{line}"))
            .collect()
    };
    let line_count = body.len() as u32;
    let mut patch = vec![
        "--- /dev/null".to_string(),
        format!("+++ b/{path}"),
        format!("@@ -0,0 +1,{line_count} @@"),
    ];
    patch.extend(body);
    if !ends_with_newline {
        patch.push("\\ No newline at end of file".to_string());
    }
    Ok((patch.join("\n"), line_count, 0))
}

/// 按 hunk 头与 +/- 前缀数行，与 `diff --numstat` 的口径保持一致。
fn count_patch_lines(patch: &str) -> (u32, u32) {
    let mut added = 0u32;
    let mut removed = 0u32;
    let mut in_hunk = false;
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            in_hunk = false;
            continue;
        }
        if line.starts_with("@@") {
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue;
        }
        if line.starts_with('+') {
            added += 1;
        } else if line.starts_with('-') {
            removed += 1;
        }
    }
    (added, removed)
}

fn diff_result(path: &str, patch: String) -> GitDiffResult {
    let mut lines: Vec<&str> = patch.lines().collect();
    let truncated = lines.len() > MAX_DIFF_LINES;
    if truncated {
        lines.truncate(MAX_DIFF_LINES);
    }
    let text = lines.join("\n");
    let (added, removed) = count_patch_lines(&text);
    let availability = if text.trim().is_empty() {
        "empty"
    } else if truncated {
        "truncated"
    } else {
        "patch"
    };
    GitDiffResult {
        path: path.to_string(),
        availability: availability.to_string(),
        summary: if truncated {
            format!("差异超过 {MAX_DIFF_LINES} 行，仅显示前 {MAX_DIFF_LINES} 行")
        } else {
            String::new()
        },
        patch: text,
        added,
        removed,
    }
}

/// 读取单个文件的 diff（`section`: staged / unstaged / untracked / branch）。
pub fn diff_section(cwd: &Path, path: &str, section: &str) -> Result<GitDiffResult, String> {
    let repo = locate_repo(cwd)?;
    let rel = repo_relative_paths(std::slice::from_ref(&path.to_string()))?
        .into_iter()
        .next()
        .unwrap_or_else(|| path.to_string());

    if section == "untracked" {
        let target = resolve_inside_repo(&repo.root, &rel)?;
        let size = std::fs::metadata(&target)
            .map(|meta| meta.len())
            .unwrap_or(0);
        if size > UNTRACKED_STAT_MAX_BYTES as u64 {
            return Ok(GitDiffResult {
                path: rel,
                availability: "truncated".to_string(),
                summary: format!(
                    "文件超过 {} KB，差异过大已省略",
                    UNTRACKED_STAT_MAX_BYTES / 1024
                ),
                patch: String::new(),
                added: 0,
                removed: 0,
            });
        }
        let bytes = std::fs::read(&target).map_err(|err| format!("读取未跟踪文件失败：{err}"))?;
        if bytes.contains(&0) {
            return Ok(GitDiffResult {
                path: rel,
                availability: "binary".to_string(),
                summary: "二进制文件没有可预览的文本差异".to_string(),
                patch: String::new(),
                added: 0,
                removed: 0,
            });
        }
        let (patch, _, _) = synthesize_untracked_patch(&rel, &bytes)?;
        return Ok(diff_result(&rel, patch));
    }

    let mut args = args_of(&[
        "diff",
        "--no-ext-diff",
        "--no-color",
        "--binary",
        "--find-renames",
    ]);
    if section == "staged" {
        args.push("--cached".to_string());
    } else if section == "branch" {
        // 分支对比必须三点：只看「自打共同祖先以来」的差异
        let upstream = status(cwd)?
            .upstream
            .ok_or("当前分支没有上游分支")?;
        let upstream = check_ref_name(&upstream, "上游分支")?;
        args.push(format!("{upstream}...HEAD"));
    } else if section != "unstaged" {
        return Err(format!("未知的变更区段：{section}"));
    }
    args.push("--".to_string());
    args.push(format!(":(literal){rel}"));

    let output = run_git_output(&args, &repo.root, READ_TIMEOUT)?;
    if output.truncated {
        return Ok(GitDiffResult {
            path: rel,
            availability: "truncated".to_string(),
            summary: "差异输出过大，已省略".to_string(),
            patch: String::new(),
            added: 0,
            removed: 0,
        });
    }
    if output.code != Some(0) {
        return Err(git_failure(&args, &output));
    }
    if output.stdout.contains("GIT binary patch") || output.stdout.contains("Binary files ") {
        return Ok(GitDiffResult {
            path: rel,
            availability: "binary".to_string(),
            summary: "二进制文件没有可预览的文本差异".to_string(),
            patch: String::new(),
            added: 0,
            removed: 0,
        });
    }
    Ok(diff_result(&rel, output.stdout))
}

/// 查看某次提交中单个文件的差异（合并提交按第一父提交比较）。
pub fn commit_file_diff(cwd: &Path, hash: &str, path: &str) -> Result<GitDiffResult, String> {
    let repo = locate_repo(cwd)?;
    let hash = check_commit_hash(hash)?;
    let rel = repo_relative_paths(std::slice::from_ref(&path.to_string()))?
        .into_iter().next().unwrap_or_else(|| path.to_string());
    let literal = format!(":(literal){rel}");
    let output = run_git_output(&args_of(&[
        "show", "-m", "--first-parent", "--no-ext-diff", "--no-color", "--format=", "--unified=3",
        &hash, "--", &literal,
    ]), &repo.root, READ_TIMEOUT)?;
    if output.truncated {
        return Ok(GitDiffResult { path: rel, availability: "truncated".into(), summary: "差异输出过大，已省略".into(), patch: String::new(), added: 0, removed: 0 });
    }
    if output.code != Some(0) { return Err(git_failure(&args_of(&["show", &hash, "--", &literal]), &output)); }
    if output.stdout.contains("GIT binary patch") || output.stdout.contains("Binary files ") {
        return Ok(GitDiffResult { path: rel, availability: "binary".into(), summary: "二进制文件没有可预览的文本差异".into(), patch: String::new(), added: 0, removed: 0 });
    }
    Ok(diff_result(&rel, output.stdout))
}

/// 当前分支相对上游的差异文件列表（三点比较）。
pub fn branch_changes(cwd: &Path) -> Result<Vec<GitChange>, String> {
    let repo = locate_repo(cwd)?;
    let upstream = status(cwd)?.upstream.ok_or("当前分支没有上游分支")?;
    let upstream = check_ref_name(&upstream, "上游分支")?;
    let range = format!("{upstream}...HEAD");
    let raw = run_git_text(
        &args_of(&[
            "diff",
            "--numstat",
            "-z",
            "--find-renames",
            &range,
            "--",
        ]),
        &repo.root,
        READ_TIMEOUT,
    )
    .map(|raw| parse_numstat(&raw))?;
    let mut changes: Vec<GitChange> = raw
        .into_iter()
        .map(|(path, (added, removed))| GitChange {
            path,
            status: "分支对比".to_string(),
            staged: false,
            unstaged: false,
            kind: "modified".to_string(),
            conflicted: false,
            added,
            removed,
            original_path: None,
            section: "branch".to_string(),
        })
        .collect();
    changes.sort_by(|left, right| {
        (right.added + right.removed)
            .cmp(&(left.added + left.removed))
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(changes)
}

// ---------------------------------------------------------------- 暂存 / 丢弃 / 提交

fn ensure_paths(paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("未选择文件".into());
    }
    Ok(())
}

/// 暂存（`staged=true`）或取消暂存（`staged=false`）指定路径。
pub fn stage_changes(cwd: &Path, paths: &[String], staged: bool) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    let paths: Vec<String> = repo_relative_paths(paths)?
        .into_iter()
        .map(|path| format!(":(literal){path}"))
        .collect();
    // `--` 之后才是位置参数：路径以 - 开头时不会被 git 当成选项
    // 取消暂存用 `restore --staged`：只把 index 退回 HEAD，不动工作区内容；
    // 尚无 HEAD 的仓库没有 HEAD 可回退，改用空树作为源。
    let mut args = if staged {
        args_of(&["add", "--"])
    } else if repo_has_head(&repo.root)? {
        args_of(&["restore", "--staged", "--"])
    } else {
        args_of(&["restore", &format!("--source={EMPTY_TREE}"), "--staged", "--"])
    };
    args.extend(paths);
    run_git_mutation(&args, &repo.root, WRITE_TIMEOUT)
}

/// 丢弃改动要传给 `git restore` 的 pathspec。
fn restore_targets(paths: &[String], originals: &[String]) -> Result<Vec<String>, String> {
    let mut targets = repo_relative_paths(paths)?;
    for original in originals {
        let original = original.trim();
        if original.is_empty() {
            continue;
        }
        for normalized in repo_relative_paths(&[original.to_string()])? {
            if !targets.contains(&normalized) {
                targets.push(normalized);
            }
        }
    }
    Ok(targets
        .into_iter()
        .map(|target| format!(":(literal){target}"))
        .collect())
}

/// HEAD 是否存在。`Err` 必须向上传播：git 起不来 / 超时 / 输出超限时当作
/// 「没有 HEAD」会切到空树源，把已暂存的修改从 index 抹掉。
fn repo_has_head(root: &Path) -> Result<bool, String> {
    let output = run_git_output(&args_of(&["rev-parse", "--verify", "HEAD"]), root, READ_TIMEOUT)?;
    Ok(output.code == Some(0))
}

fn restore_args(
    paths: &[String],
    originals: &[String],
    staged: bool,
    has_head: bool,
) -> Result<Vec<String>, String> {
    let targets = if staged {
        restore_targets(paths, originals)?
    } else {
        restore_targets(paths, &[])?
    };
    let mut args = if staged {
        let source = if has_head { "HEAD" } else { EMPTY_TREE };
        args_of(&[
            "restore",
            &format!("--source={source}"),
            "--staged",
            "--worktree",
            "--",
        ])
    } else {
        args_of(&["restore", "--worktree", "--"])
    };
    args.extend(targets);
    Ok(args)
}

/// 丢弃指定路径的改动（`untracked=true` 时删除未跟踪文件）。
pub fn discard_changes(
    cwd: &Path,
    paths: &[String],
    untracked: bool,
    staged: bool,
    originals: &[String],
) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    let paths = repo_relative_paths(paths)?;
    if !untracked {
        let has_head = staged && repo_has_head(&repo.root)?;
        let args = restore_args(&paths, originals, staged, has_head)?;
        return run_git_mutation(&args, &repo.root, WRITE_TIMEOUT);
    }
    // 丢弃未跟踪改动 = 删文件，Rust 侧逐个删：git 没有「丢弃未跟踪」的子命令
    let mut failed: Vec<String> = Vec::new();
    for path in &paths {
        // 目录折叠记录无法直接删，交给 git clean
        if path.ends_with('/') {
            let args = args_of(&["clean", "-fd", "--", path]);
            let result = run_git_mutation(&args, &repo.root, WRITE_TIMEOUT)?;
            if !result.ok {
                failed.push(format!("{path}：{}", result.output));
            }
            continue;
        }
        let target = repo.root.join(path);
        // 只删文件本身：目标是符号链接时删的是链接，不会穿透到仓库外
        if target.is_file() || target.is_symlink() {
            if let Err(err) = std::fs::remove_file(&target) {
                failed.push(format!("{path}：{err}"));
            }
        } else if target.exists() {
            failed.push(format!("{path}：目标不是文件"));
        }
    }
    invalidate_status_cache();
    if failed.is_empty() {
        log::info!("git 丢弃未跟踪文件 {} 个", paths.len());
        Ok(GitCommandOutput {
            ok: true,
            output: String::new(),
            exit_code: Some(0),
        })
    } else {
        Ok(GitCommandOutput {
            ok: false,
            output: failed.join("\n"),
            exit_code: Some(1),
        })
    }
}

/// 提交已暂存的改动（`GitCommandOutput` 形态，失败返回 git 报错）。
pub fn commit_changes(cwd: &Path, message: &str) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    let message = message.trim();
    if message.is_empty() {
        return Err("提交信息不能为空".to_string());
    }
    if message.contains('\0') {
        return Err("提交信息包含非法字符".to_string());
    }
    run_git_mutation(
        &args_of(&["commit", "-m", message]),
        &repo.root,
        WRITE_TIMEOUT,
    )
}

/// 旧接口：暂存路径。
pub fn stage(cwd: &Path, paths: &[String]) -> Result<(), String> {
    ensure_paths(paths)?;
    let mut args = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(cwd, &args).map(|_| invalidate_status_cache())
}

/// 旧接口：取消暂存路径。
pub fn unstage(cwd: &Path, paths: &[String]) -> Result<(), String> {
    ensure_paths(paths)?;
    let mut args = vec!["reset", "-q", "HEAD", "--"];
    args.extend(paths.iter().map(String::as_str));
    if run_git(cwd, &args).is_ok() {
        invalidate_status_cache();
        return Ok(());
    }
    let mut args = vec!["rm", "--cached", "-r", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(cwd, &args).map(|_| invalidate_status_cache())
}

/// 旧接口：丢弃工作区改动。
pub fn discard(cwd: &Path, paths: &[String]) -> Result<(), String> {
    ensure_paths(paths)?;
    let mut args = vec!["checkout", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(cwd, &args).map(|_| invalidate_status_cache())
}

/// 旧接口：提交并返回 stdout。
pub fn commit(cwd: &Path, message: &str) -> Result<String, String> {
    if message.trim().is_empty() {
        return Err("提交说明不能为空".into());
    }
    let output = run_git(cwd, &["commit", "-m", message.trim()])?;
    invalidate_status_cache();
    Ok(output.trim().to_string())
}

// ---------------------------------------------------------------- 分支 / 远程操作

/// 新建并切换到新分支（可指定起点）。
pub fn create_branch(
    cwd: &Path,
    name: &str,
    start_point: Option<&str>,
) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    let name = check_ref_name(name, "分支名")?;
    let mut args = vec!["switch".to_string(), "-c".to_string(), name];
    if let Some(start) = start_point {
        // 以 - 开头会被 git 当成选项；`--` 之后才是位置参数
        args.push("--".to_string());
        args.push(check_ref_name(start, "起点")?);
    }
    run_git_mutation(&args, &repo.root, WRITE_TIMEOUT)
}

/// 切换到本地分支。
pub fn switch_branch(cwd: &Path, name: &str) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    let name = check_ref_name(name, "分支名")?;
    run_git_mutation(&args_of(&["switch", &name]), &repo.root, WRITE_TIMEOUT)
}

/// 删除本地分支：`force=false` 走 `-d`（未合并会被拒绝），`true` 走 `-D`。
pub fn delete_branch(cwd: &Path, name: &str, force: bool) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    let name = check_ref_name(name, "分支名")?;
    let current = run_git_text(
        &args_of(&["rev-parse", "--abbrev-ref", "HEAD"]),
        &repo.root,
        READ_TIMEOUT,
    )
    .unwrap_or_default()
    .trim()
    .to_string();
    if current == name {
        return Err("不能删除当前分支，请先切换到其他分支".to_string());
    }
    let flag = if force { "-D" } else { "-d" };
    run_git_mutation(
        &args_of(&["branch", flag, &name]),
        &repo.root,
        WRITE_TIMEOUT,
    )
}

/// 初始化 Git 仓库（已是仓库时直接返回成功）。
pub fn init_repo(cwd: &Path) -> Result<GitCommandOutput, String> {
    if locate_repo(cwd).is_ok() {
        return Ok(GitCommandOutput {
            ok: true,
            output: "当前目录已经是 Git 仓库".to_string(),
            exit_code: Some(0),
        });
    }
    // 分支名交给 git 自己的 init.defaultBranch 决定，避免与用户全局配置打架
    run_git_mutation(&args_of(&["init"]), cwd, WRITE_TIMEOUT)
}

/// 抓取远端引用并清理已删除的远端分支，不动工作区。
pub fn fetch_remote(cwd: &Path) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    run_git_mutation(
        &args_of(&["fetch", "--all", "--prune"]),
        &repo.root,
        NETWORK_TIMEOUT,
    )
}

/// 拉取：`ff-only`（默认，分叉时失败）| `rebase`（`--autostash`，工作区脏也能拉）。
pub fn pull_branch(cwd: &Path, mode: &str) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    let args = match mode {
        "ff-only" => args_of(&["pull", "--ff-only", "--no-rebase"]),
        "rebase" => args_of(&["pull", "--rebase", "--autostash"]),
        other => return Err(format!("未知的拉取模式：{other}")),
    };
    run_git_mutation(&args, &repo.root, NETWORK_TIMEOUT)
}

fn resolve_push_remote(root: &Path, branch: &str) -> Option<String> {
    let config = |key: &str| -> Option<String> {
        let value =
            run_git_text(&args_of(&["config", "--get", key]), root, READ_TIMEOUT).ok()?;
        let trimmed = value.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    };
    if let Some(remote) = config(&format!("branch.{branch}.remote")) {
        return Some(remote);
    }
    if let Some(remote) = config("remote.pushDefault") {
        return Some(remote);
    }
    let listed = run_git_text(&args_of(&["remote"]), root, READ_TIMEOUT).unwrap_or_default();
    let remotes: Vec<&str> = listed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if remotes.iter().any(|remote| *remote == "origin") {
        return Some("origin".to_string());
    }
    match remotes.as_slice() {
        [only] => Some((*only).to_string()),
        _ => None,
    }
}

/// 推送当前分支；`force=true` 走 `--force-with-lease`。
pub fn push_branch(cwd: &Path, force: bool) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    let current = status(cwd)?;
    let branch = match (current.detached, current.branch.as_str()) {
        (false, name) if !name.is_empty() => name.to_string(),
        // detached HEAD 没有可推的 ref
        _ => return Err("当前处于游离 HEAD，没有可推送的分支".to_string()),
    };
    let mut args = args_of(&["push"]);
    if force {
        args.push("--force-with-lease".to_string());
    }
    if current.upstream.is_none() {
        let remote = resolve_push_remote(&repo.root, &branch)
            .ok_or("没有上游分支，也找不到可用的远端；请先为该分支设置上游")?;
        args.push("--set-upstream".to_string());
        args.push(remote);
        args.push(branch);
    }
    run_git_mutation(&args, &repo.root, PUSH_TIMEOUT)
}

/// 合并 / 变基 / 续作 / 中止。
///
/// `merge` 把目标分支并入当前分支（允许快进），`rebase` 把当前分支重放到目标分支上。
/// `continue` / `abort` 依据仓库里进行中的标记文件决定走 merge 还是 rebase。
pub fn run_operation(
    cwd: &Path,
    action: &str,
    branch: Option<&str>,
) -> Result<GitCommandOutput, String> {
    let repo = locate_repo(cwd)?;
    match action {
        "merge" | "rebase" => {
            let name = check_ref_name(branch.ok_or("缺少目标分支")?, "分支名")?;
            // 只接受本地分支：让它以 refs/heads 全名验证，同名文件/标签不会混淆
            let ref_name = format!("refs/heads/{name}");
            let exists = try_git(
                &repo.root,
                &["rev-parse", "--verify", "--quiet", &ref_name],
            )
            .is_some();
            if !exists {
                return Err(format!("本地分支不存在：{name}"));
            }
            let args = if action == "merge" {
                args_of(&["merge", "--no-edit", &name])
            } else {
                args_of(&["rebase", &name])
            };
            run_git_mutation(&args, &repo.root, OPERATION_TIMEOUT)
        }
        "continue" | "abort" => {
            let operation =
                operation_kind(&repo.git_dir).ok_or("当前没有进行中的合并或变基")?;
            let args = match (operation, action) {
                ("merge", "continue") => args_of(&["merge", "--continue"]),
                ("merge", "abort") => args_of(&["merge", "--abort"]),
                ("rebase", "continue") => args_of(&["rebase", "--continue"]),
                ("rebase", "abort") => args_of(&["rebase", "--abort"]),
                (other, _) => {
                    return Err(format!(
                        "{} 进行中，面板只支持继续或中止合并与变基",
                        operation_display(other)
                    ))
                }
            };
            run_git_mutation(&args, &repo.root, OPERATION_TIMEOUT)
        }
        other => Err(format!("未知的 git 操作：{other}")),
    }
}

// ---------------------------------------------------------------- 远程只读状态

/// 远程工作区只读状态，经由 `remote_host` 的 SSH 通道执行。
pub fn remote_status(host_id: &str, workspace: &str) -> Result<GitStatus, String> {
    let host = remote_host::host_by_id(host_id)?;
    let workspace = remote_host::canonical_workspace(&host, workspace)?;
    let script = format!(
        "cd {} && if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then printf '__OMP_REPO__\\n'; git rev-parse --abbrev-ref HEAD; printf '__OMP_STATUS__\\n'; git status --porcelain=v1; else printf '__OMP_NOREPO__\\n'; fi",
        remote_host::shell_quote(&workspace)
    );
    let args = remote_host::remote_shell_script(&script);
    let output = remote_host::run_output(remote_host::ssh_command(&host, &args))?;
    if !output.status.success() {
        return Err(format!(
            "远程 git 状态查询失败：{}",
            remote_host::output_error(&output).trim()
        ));
    }
    let text = remote_host::output_text(&output);
    Ok(parse_remote_status(&text))
}

fn parse_remote_status(text: &str) -> GitStatus {
    let lines: Vec<&str> = text.lines().map(|line| line.trim_end_matches('\r')).collect();
    if lines.iter().any(|line| *line == "__OMP_NOREPO__") {
        return GitStatus {
            git_available: true,
            error: Some("远程目录不是 Git 仓库".into()),
            ..Default::default()
        };
    }
    if !lines.iter().any(|line| *line == "__OMP_REPO__") {
        return GitStatus {
            git_available: true,
            error: Some("远程 git 状态输出无法识别".into()),
            ..Default::default()
        };
    }
    let mut branch = String::new();
    let mut changes = Vec::new();
    let mut in_status = false;
    for line in lines {
        if line == "__OMP_REPO__" {
            continue;
        }
        if line == "__OMP_STATUS__" {
            in_status = true;
            continue;
        }
        if in_status {
            if let Some(change) = parse_porcelain_line(line) {
                changes.push(change);
            }
        } else if branch.is_empty() {
            branch = line.to_string();
        }
    }
    GitStatus {
        is_repo: true,
        git_available: true,
        branch,
        changes,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_code_and_cooldown_detection() {
        // 0xC0000142 (STATUS_DLL_INIT_FAILED) / 0xC000012D (STATUS_COMMITMENT_LIMIT) 都是 NTSTATUS 异常
        assert!(is_crash_code(Some(0xC000_0142u32 as i32)));
        assert!(is_crash_code(Some(0xC000_012Du32 as i32)));
        assert!(!is_crash_code(Some(1)));
        assert!(!is_crash_code(Some(128)));
        assert!(!is_crash_code(None));
        let now = Instant::now();
        let state = (now + Duration::from_secs(30), "git 进程异常退出".to_string());
        assert!(cooldown_message_at(now, Some(&state)).is_some());
        assert!(cooldown_message_at(now + Duration::from_secs(31), Some(&state)).is_none());
        assert!(cooldown_message_at(now, None).is_none());
    }

    #[test]
    fn porcelain_kind_and_conflict_are_derived() {
        assert_eq!(parse_porcelain_line("A  new.rs").unwrap().kind, "added");
        assert_eq!(parse_porcelain_line(" D gone.rs").unwrap().kind, "deleted");
        assert_eq!(parse_porcelain_line("R  old.rs -> new.rs").unwrap().kind, "renamed");
        assert_eq!(parse_porcelain_line("?? fresh.rs").unwrap().kind, "added");
        let conflicted = parse_porcelain_line("UU both.rs").unwrap();
        assert!(conflicted.conflicted);
        assert_eq!(conflicted.kind, "modified");
        assert!(parse_porcelain_line("AA both.rs").unwrap().conflicted);
        assert!(!parse_porcelain_line("M  ok.rs").unwrap().conflicted);
    }

    #[test]
    fn numstat_parser_handles_binary_and_rename() {
        let raw = "3\t1\tsrc/a.rs\0-\t-\timg.png\00\t0\t\0old name.rs\0new name.rs\0";
        let map = parse_numstat(raw);
        assert_eq!(map.get("src/a.rs"), Some(&(3, 1)));
        assert_eq!(map.get("img.png"), Some(&(0, 0)));
        assert_eq!(map.get("new name.rs"), Some(&(0, 0)));
    }

    #[test]
    fn track_status_parses_ahead_and_behind() {
        assert_eq!(parse_track_status("ahead 2"), (2, 0));
        assert_eq!(parse_track_status("behind 5"), (0, 5));
        assert_eq!(parse_track_status("ahead 3, behind 1"), (3, 1));
        assert_eq!(parse_track_status("gone"), (0, 0));
        assert_eq!(parse_track_status(""), (0, 0));
    }

    #[test]
    fn branch_refs_parser_groups_local_and_remote() {
        let raw = "main\0origin/main\0aaa\010\0\0refs/heads/main\0\0*\n\
                   feat\0origin/feat\0bbb\020\0ahead 1, behind 2\0refs/heads/feat\0\0 \n\
                   origin/feat\0\0bbb\020\0\0refs/remotes/origin/feat\0\0 \n\
                   origin/HEAD\0\0ccc\030\0\0refs/remotes/origin/HEAD\0refs/remotes/origin/main\0 \n";
        let branches = parse_branch_refs(raw);
        assert_eq!(branches.len(), 3, "symref 条目应被过滤");
        assert_eq!(branches[0].name, "main");
        assert!(branches[0].is_current);
        let feat = branches.iter().find(|b| b.name == "feat").unwrap();
        assert_eq!(feat.kind, "local");
        assert_eq!((feat.ahead, feat.behind), (1, 2));
        assert_eq!(feat.upstream.as_deref(), Some("origin/feat"));
        let remote = branches.iter().find(|b| b.name == "origin/feat").unwrap();
        assert_eq!(remote.kind, "remote");
        assert_eq!((remote.ahead, remote.behind), (0, 0));
    }

    #[test]
    fn workspace_relative_maps_repo_subdir() {
        assert_eq!(
            workspace_relative("C:/repo", "C:/repo", "src/a.rs").as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(
            workspace_relative(
                "C:/repo",
                "C:/repo/packages/app/",
                "packages/app/src/a.rs"
            )
            .as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(
            workspace_relative(
                "c:/repo",
                "C:\\Repo\\packages\\app",
                "Packages\\App\\src\\a.rs"
            )
            .as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(
            workspace_relative("C:/repo", "C:/repo/packages/app", "src/a.rs"),
            None
        );
        assert_eq!(
            workspace_relative("C:/repo", "C:/repo/packages/app", "packages/app-extra/a.rs"),
            None
        );
        assert_eq!(workspace_relative("C:/repo", "D:/other", "a.rs"), None);
        assert_eq!(workspace_relative("C:/repo", "C:/repo2", "a.rs"), None);
    }

    #[test]
    fn porcelain_marks_staged_and_unstaged_flags() {
        let staged = parse_porcelain_line("M  src/a.rs").unwrap();
        assert_eq!(staged.path, "src/a.rs");
        assert!(staged.staged);
        assert!(!staged.unstaged);
        assert_eq!(staged.section, "staged");
        let unstaged = parse_porcelain_line(" M src/b.rs").unwrap();
        assert!(unstaged.unstaged);
        assert!(!unstaged.staged);
        assert_eq!(unstaged.section, "unstaged");
        let untracked = parse_porcelain_line("?? note.txt").unwrap();
        assert_eq!(untracked.status, "未跟踪");
        assert!(!untracked.staged && !untracked.unstaged);
        assert_eq!(untracked.section, "untracked");
        let both = parse_porcelain_line("MM both.rs").unwrap();
        assert!(both.staged && both.unstaged);
        assert!(parse_porcelain_line("garbage").is_none());
    }

    #[test]
    fn status_v2_splits_staged_and_unstaged_and_reads_branch_headers() {
        let raw = "# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
                   1 MM N... 100644 100644 100644 aaa bbb src/a.rs\0\
                   2 R. N... 100644 100644 100644 aaa bbb R100 new name.rs\0old name.rs\0\
                   ? fresh.rs\0\
                   u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict.rs\0";
        let parsed = parse_status_v2(raw);
        assert_eq!(parsed.branch.as_deref(), Some("main"));
        assert_eq!(parsed.upstream.as_deref(), Some("origin/main"));
        assert!(!parsed.detached);
        assert_eq!((parsed.ahead, parsed.behind), (2, 1));
        assert_eq!(parsed.entries.len(), 4);
        let mut staged_stats = HashMap::new();
        staged_stats.insert("src/a.rs".to_string(), (3, 1));
        let mut unstaged_stats = HashMap::new();
        unstaged_stats.insert("src/a.rs".to_string(), (5, 2));
        let changes = build_changes(&parsed, &staged_stats, &unstaged_stats);
        let a_staged = changes
            .iter()
            .find(|c| c.path == "src/a.rs" && c.section == "staged")
            .unwrap();
        assert_eq!(a_staged.kind, "modified");
        assert_eq!((a_staged.added, a_staged.removed), (3, 1));
        assert!(a_staged.staged && !a_staged.unstaged);
        let a_unstaged = changes
            .iter()
            .find(|c| c.path == "src/a.rs" && c.section == "unstaged")
            .unwrap();
        assert_eq!((a_unstaged.added, a_unstaged.removed), (5, 2));
        assert!(a_unstaged.unstaged && !a_unstaged.staged);
        let renamed = changes.iter().find(|c| c.path == "new name.rs").unwrap();
        assert_eq!(renamed.kind, "renamed");
        assert_eq!(renamed.section, "staged");
        assert_eq!(renamed.original_path.as_deref(), Some("old name.rs"));
        let untracked = changes.iter().find(|c| c.path == "fresh.rs").unwrap();
        assert_eq!(untracked.section, "untracked");
        assert_eq!(untracked.kind, "added");
        let conflict = changes.iter().find(|c| c.path == "conflict.rs").unwrap();
        assert_eq!(conflict.section, "conflicted");
        assert!(conflict.conflicted);

        let detached = parse_status_v2("# branch.head (detached)\0");
        assert!(detached.detached);
        assert!(detached.branch.is_none());
    }

    #[test]
    fn log_parser_reads_fields_refs_and_parents() {
        let raw = "aaa\0aaa\0Alice\0alice@example.invalid\0100\0Bob\0101\0feat: x\0body line\0HEAD -> main, tag: v1.0, origin/main\0p1 p2\u{1e}\
                   bbb\0bbb\0Carol\0carol@example.invalid\0200\0Carol\0200\0init\0\0\0";
        let entries = parse_log(raw);
        assert_eq!(entries.len(), 2);
        let first = &entries[0];
        assert_eq!(first.hash, "aaa");
        assert_eq!(first.author, "Alice");
        assert_eq!(first.author_email, "alice@example.invalid");
        assert_eq!(first.timestamp, 100);
        assert_eq!(first.committer, "Bob");
        assert_eq!(first.committer_timestamp, 101);
        assert_eq!(first.subject, "feat: x");
        assert_eq!(first.body, "body line");
        assert_eq!(first.refs, vec!["main", "v1.0", "origin/main"]);
        assert_eq!(first.parents, vec!["p1", "p2"]);
        let second = &entries[1];
        assert!(second.refs.is_empty());
        assert!(second.parents.is_empty());
    }

    #[test]
    fn path_and_ref_guards_reject_escapes() {
        assert!(repo_relative_paths(&[]).is_err());
        assert!(repo_relative_paths(&["../escape".into()]).is_err());
        assert!(repo_relative_paths(&["/abs/path".into()]).is_err());
        assert!(repo_relative_paths(&["-flag".into()]).is_err());
        assert_eq!(
            repo_relative_paths(&["src\\a.rs".into(), "src/a.rs".into()]).unwrap(),
            vec!["src/a.rs".to_string()]
        );
        assert!(check_ref_name("", "分支名").is_err());
        assert!(check_ref_name("-x", "分支名").is_err());
        assert_eq!(check_ref_name(" feature/x ", "分支名").unwrap(), "feature/x");
        assert!(check_commit_hash("abc").is_err());
        assert!(check_commit_hash("zzzzzzz").is_err());
        assert_eq!(check_commit_hash(" abc1234 ").unwrap(), "abc1234");
    }

    #[test]
    fn diff_result_truncates_and_counts_lines() {
        let patch = "--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-old\n+new\n ctx";
        let result = diff_result("x", patch.to_string());
        assert_eq!(result.availability, "patch");
        assert_eq!((result.added, result.removed), (1, 1));
        assert!(result.summary.is_empty());

        let empty = diff_result("x", String::new());
        assert_eq!(empty.availability, "empty");

        let big = (0..MAX_DIFF_LINES + 5)
            .map(|index| format!("+line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let truncated = diff_result("x", big);
        assert_eq!(truncated.availability, "truncated");
        assert!(truncated.summary.contains("2000"));
        assert_eq!(truncated.patch.lines().count(), MAX_DIFF_LINES);
    }

    #[test]
    fn untracked_patch_synthesis_matches_unified_shape() {
        let (patch, added, removed) = synthesize_untracked_patch("note.txt", b"one\ntwo").unwrap();
        assert_eq!(added, 2);
        assert_eq!(removed, 0);
        assert!(patch.contains("--- /dev/null"));
        assert!(patch.contains("+++ b/note.txt"));
        assert!(patch.contains("@@ -0,0 +1,2 @@"));
        assert!(patch.contains("+one"));
        assert!(patch.contains("+two"));
        assert!(patch.contains("\\ No newline at end of file"));
        assert!(synthesize_untracked_patch("bin", b"a\0b").is_err());
    }

    #[test]
    fn remote_status_parser_handles_repo_and_non_repo() {
        let status = parse_remote_status("__OMP_REPO__\nmain\n__OMP_STATUS__\n?? a.txt\n M b.txt\n");
        assert!(status.is_repo);
        assert_eq!(status.branch, "main");
        assert_eq!(status.changes.len(), 2);
        assert_eq!(status.changes[0].section, "untracked");
        assert_eq!(status.changes[1].section, "unstaged");
        let missing = parse_remote_status("__OMP_NOREPO__\n");
        assert!(!missing.is_repo);
        assert!(missing.error.unwrap().contains("不是 Git 仓库"));
    }

    #[test]
    fn commit_line_parses_parents_and_subject() {
        let line = "abc123\u{1f}abc\u{1f}Alice\u{1f}2 hours ago\u{1f}fix: bug\u{1f}p1 p2";
        let commit = parse_commit_line(line).unwrap();
        assert_eq!(commit.short, "abc");
        assert_eq!(commit.author, "Alice");
        assert_eq!(commit.subject, "fix: bug");
        assert_eq!(commit.parents, vec!["p1", "p2"]);
    }

    #[test]
    fn missing_directory_is_not_a_repo() {
        let status = status(Path::new("")).unwrap();
        assert!(!status.is_repo);
        assert!(status.error.is_some());
    }

    #[test]
    fn local_repo_round_trip_when_git_available() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        run_git(cwd, &["init", "-q"]).unwrap();
        run_git(cwd, &["config", "user.email", "omp@example.invalid"]).unwrap();
        run_git(cwd, &["config", "user.name", "OMP Test"]).unwrap();
        std::fs::write(cwd.join("a.txt"), "one\n").unwrap();
        let before = status(cwd).unwrap();
        assert!(before.is_repo);
        assert!(before.git_available);
        assert!(before.identity_configured);
        assert_eq!(before.changes.len(), 1);
        assert_eq!(before.changes[0].path, "a.txt");
        assert_eq!(before.changes[0].section, "untracked");
        assert_eq!(before.changes[0].added, 1);
        stage(cwd, &["a.txt".into()]).unwrap();
        let staged = status(cwd).unwrap();
        assert_eq!(staged.changes.len(), 1);
        assert_eq!(staged.changes[0].section, "staged");
        commit(cwd, "init").unwrap();
        let after = status(cwd).unwrap();
        assert!(after.changes.is_empty());
        let log = history(cwd, 5).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].subject, "init");
        let historical_diff = commit_file_diff(cwd, &log[0].hash, "a.txt").unwrap();
        assert_eq!(historical_diff.availability, "patch");
        assert!(historical_diff.patch.contains("+one"));
        assert!(commit_file_diff(cwd, &log[0].hash, "../outside").is_err());
        std::fs::write(cwd.join("a.txt"), "two\n").unwrap();
        let text = diff(cwd, Some("a.txt"), false).unwrap();
        assert!(text.contains("-one") && text.contains("+two"));
        assert!(commit(cwd, "   ").is_err());
        // 行数统计与分支信息
        let dirty = status(cwd).unwrap();
        assert_eq!(dirty.changes[0].added, 1);
        assert_eq!(dirty.changes[0].removed, 1);
        assert_eq!(dirty.changes[0].section, "unstaged");
        assert!(!dirty.repo_root.is_empty());
        let section_diff = diff_section(cwd, "a.txt", "unstaged").unwrap();
        assert_eq!(section_diff.availability, "patch");
        assert_eq!((section_diff.added, section_diff.removed), (1, 1));
        assert!(section_diff.patch.contains("+two"));
        stage(cwd, &["a.txt".into()]).unwrap();
        commit(cwd, "second").unwrap();
        run_git(cwd, &["branch", "feat"]).unwrap();
        run_git(cwd, &["remote", "add", "origin", "https://example.invalid/repo.git"]).unwrap();
        run_git(cwd, &["update-ref", "refs/remotes/origin/feat", "HEAD"]).unwrap();
        let branches = branches_detailed(cwd, true).unwrap();
        assert!(branches.iter().any(|b| b.name == "feat" && b.kind == "local"));
        assert!(branches
            .iter()
            .any(|b| b.name == "origin/feat" && b.kind == "remote"));
        checkout_remote_branch(cwd, "origin/feat").unwrap_err();
        assert!(checkout_remote_branch(cwd, "feat").is_err());
        run_git(cwd, &["branch", "-D", "feat"]).unwrap();
        checkout_remote_branch(cwd, "origin/feat").unwrap();
        // 操作标记
        std::fs::write(cwd.join(".git/MERGE_HEAD"), "deadbeef\n").unwrap();
        assert_eq!(operation_in_progress(cwd).as_deref(), Some("合并"));
    }

    #[test]
    fn log_page_commit_files_and_branch_changes_work_when_git_available() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        run_git(cwd, &["init", "-q"]).unwrap();
        run_git(cwd, &["config", "user.email", "omp@example.invalid"]).unwrap();
        run_git(cwd, &["config", "user.name", "OMP Test"]).unwrap();
        // 空仓：没有历史也不报错
        let empty = log_page(cwd, 0, 50).unwrap();
        assert!(empty.commits.is_empty());
        assert!(!empty.has_more);
        std::fs::write(cwd.join("a.txt"), "one\ntwo\n").unwrap();
        let add = stage_changes(cwd, &["a.txt".into()], true).unwrap();
        assert!(add.ok, "{}", add.output);
        let commit_out = commit_changes(cwd, "init").unwrap();
        assert!(commit_out.ok, "{}", commit_out.output);
        let page = log_page(cwd, 0, 50).unwrap();
        assert_eq!(page.commits.len(), 1);
        assert!(!page.has_more);
        let entry = &page.commits[0];
        assert_eq!(entry.subject, "init");
        assert_eq!(entry.author, "OMP Test");
        assert_eq!(entry.author_email, "omp@example.invalid");
        assert!(entry.timestamp > 0);
        let files = commit_files(cwd, &entry.hash).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "a.txt");
        assert_eq!(files[0].added, 2);

        // 未跟踪文件的 diff 合成与丢弃
        std::fs::write(cwd.join("note.txt"), "hello\nworld\n").unwrap();
        let untracked = diff_section(cwd, "note.txt", "untracked").unwrap();
        assert_eq!(untracked.availability, "patch");
        assert_eq!(untracked.added, 2);
        assert!(untracked.patch.contains("+hello"));
        let discard_out = discard_changes(cwd, &["note.txt".into()], true, false, &[]).unwrap();
        assert!(discard_out.ok, "{}", discard_out.output);
        assert!(!cwd.join("note.txt").exists());

        // 分支操作与操作中止
        let created = create_branch(cwd, "feature", None).unwrap();
        assert!(created.ok, "{}", created.output);
        let switched = switch_branch(cwd, "master").or_else(|_| switch_branch(cwd, "main"));
        // 默认分支名由 init.defaultBranch 决定，两种都试一下；若都失败说明分支不叫这名
        if let Ok(out) = switched {
            assert!(out.ok, "{}", out.output);
            let deleted = delete_branch(cwd, "feature", false).unwrap();
            assert!(deleted.ok, "{}", deleted.output);
        }
        // 合并不存在的分支报错
        assert!(run_operation(cwd, "merge", Some("no-such-branch")).is_err());
        // 未暂存改动丢弃
        std::fs::write(cwd.join("a.txt"), "changed\n").unwrap();
        let discarded = discard_changes(cwd, &["a.txt".into()], false, false, &[]).unwrap();
        assert!(discarded.ok, "{}", discarded.output);
        let restored = std::fs::read_to_string(cwd.join("a.txt")).unwrap();
        assert_eq!(restored.replace("\r\n", "\n"), "one\ntwo\n");
    }

    #[test]
    fn workspace_relative_paths_handle_subdirs_and_separators() {
        assert_eq!(
            to_workspace_relative("G:/repo", "g:\\repo\\packages\\app", "packages\\app\\src\\a.rs"),
            Some("src/a.rs".to_string())
        );
        assert_eq!(
            to_workspace_relative("G:/repo", "G:/repo", "src/a.rs"),
            Some("src/a.rs".to_string())
        );
        assert_eq!(
            to_workspace_relative("G:/repo", "G:/other", "src/a.rs"),
            None
        );
        assert_eq!(
            to_workspace_relative("G:/repo", "G:/repo", "other/a.rs"),
            Some("other/a.rs".to_string())
        );
    }

    #[test]
    fn workspace_change_stats_maps_paths_and_merges_by_priority() {
        let status = GitStatus {
            is_repo: true,
            repo_root: "G:/repo".into(),
            changes: vec![
                GitChange {
                    path: "packages/app/src/a.rs".into(),
                    staged: true,
                    kind: "modified".into(),
                    added: 1,
                    removed: 2,
                    ..Default::default()
                },
                GitChange {
                    path: "packages/app/src/a.rs".into(),
                    unstaged: true,
                    kind: "modified".into(),
                    added: 3,
                    removed: 4,
                    ..Default::default()
                },
                GitChange {
                    path: "other/b.rs".into(),
                    staged: true,
                    kind: "added".into(),
                    added: 9,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let stats = workspace_change_stats(&status, "G:/repo/packages/app");
        assert_eq!(stats.len(), 1);
        assert_eq!(stats.get("src/a.rs"), Some(&(3, 4)));
    }
}
