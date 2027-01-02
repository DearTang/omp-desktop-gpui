//! 按轮检查点：每轮提示发送前快照工作区里的脏文件，支持回退与差异对比。
//!
//! 语义：快照时用 `git status` 记录已修改/未跟踪文件并保存其内容；未在快照里的文件
//! 视为「与 HEAD 一致」——回退时从 HEAD 取回，HEAD 里也没有的（本轮新建）直接删除。
//! shortcut: 仅支持 Git 工作区；bash 等间接写入不在会话变更账本里时需调用方显式传入文件清单。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::host::AppDirs;

/// 每个工作区保留的检查点数量上限（更早的自动清理，blob 保留复用）。
pub const MAX_CHECKPOINTS_PER_WORKSPACE: usize = 30;
/// 单个脏文件纳入快照的大小上限；超过的记入 skipped，回退时报错而不是静默用错基线。
const MAX_SNAPSHOT_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointEntry {
    /// 相对工作区的路径，统一 `/` 分隔。
    pub path: String,
    /// 快照时文件内容的 SHA-256；None 表示快照时该文件已被删除。
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointMeta {
    pub id: String,
    pub created_at: i64,
    /// 快照时的 HEAD 提交；空仓库为 None。
    pub head: Option<String>,
    /// 快照时已脏（含未跟踪）的文件内容。
    pub dirty: Vec<CheckpointEntry>,
    /// 超过大小上限未纳入快照的文件。
    #[serde(default)]
    pub skipped: Vec<String>,
}

/// 检查点存储：`<data>/checkpoints/<workspace_key>/<id>.json` + `blobs/<sha256>`。
#[derive(Clone, Debug)]
pub struct CheckpointStore {
    root: PathBuf,
}

impl CheckpointStore {
    pub fn new(dirs: &AppDirs) -> Self {
        Self::from_root(dirs.data_dir().join("checkpoints"))
    }

    pub fn from_root(root: PathBuf) -> Self {
        Self { root }
    }

    fn workspace_dir(&self, workspace: &Path) -> PathBuf {
        self.root.join(workspace_key(workspace))
    }

    fn blobs_dir(&self, workspace: &Path) -> PathBuf {
        self.workspace_dir(workspace).join("blobs")
    }

    fn meta_path(&self, workspace: &Path, id: &str) -> PathBuf {
        self.workspace_dir(workspace).join(format!("{id}.json"))
    }

    /// 快照当前工作区脏文件；非 Git 工作区返回错误。
    pub fn snapshot(&self, workspace: &Path, now_ms: i64) -> Result<CheckpointMeta, String> {
        if !is_git_worktree(workspace)? {
            return Err("当前工作区不是 Git 仓库，暂不支持检查点".to_string());
        }
        let head = git_head(workspace);
        let prefix = workspace_git_prefix(workspace);
        let dirty_paths = git_dirty_paths(workspace)?;
        let mut dirty = Vec::new();
        let mut skipped = Vec::new();
        for git_path in dirty_paths {
            // git 输出恒相对仓库根；换回相对工作区的路径（仓库别处的脏文件不属于本工作区）。
            let Some(path) = workspace_relative_path(&git_path, &prefix) else {
                continue;
            };
            let full = workspace.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
            if !full.is_file() {
                // 快照时文件已被删除：记一条 None 作为基线。
                dirty.push(CheckpointEntry {
                    path,
                    sha256: None,
                });
                continue;
            }
            let size = std::fs::metadata(&full).map(|meta| meta.len()).unwrap_or(0);
            if size > MAX_SNAPSHOT_BYTES {
                skipped.push(path);
                continue;
            }
            let bytes = std::fs::read(&full).map_err(|error| format!("读取 {path} 失败：{error}"))?;
            let sha = sha256_hex(&bytes);
            self.write_blob(workspace, &sha, &bytes)?;
            dirty.push(CheckpointEntry {
                path,
                sha256: Some(sha),
            });
        }
        let id = self.next_id(workspace, now_ms);
        let meta = CheckpointMeta {
            id: id.clone(),
            created_at: now_ms,
            head,
            dirty,
            skipped,
        };
        let dir = self.workspace_dir(workspace);
        std::fs::create_dir_all(&dir).map_err(|error| format!("创建检查点目录失败：{error}"))?;
        let json = serde_json::to_string_pretty(&meta)
            .map_err(|error| format!("序列化检查点失败：{error}"))?;
        let tmp = dir.join(format!("{id}.json.tmp"));
        std::fs::write(&tmp, json).map_err(|error| format!("写入检查点失败：{error}"))?;
        std::fs::rename(&tmp, self.meta_path(workspace, &id))
            .map_err(|error| format!("提交检查点失败：{error}"))?;
        self.prune(workspace);
        Ok(meta)
    }

    /// 按创建时间倒序列出检查点。
    pub fn list(&self, workspace: &Path) -> Vec<CheckpointMeta> {
        let dir = self.workspace_dir(workspace);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut list: Vec<CheckpointMeta> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            .filter_map(|text| serde_json::from_str::<CheckpointMeta>(&text).ok())
            .collect();
        list.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        list
    }

    pub fn latest(&self, workspace: &Path) -> Option<CheckpointMeta> {
        self.list(workspace).into_iter().next()
    }

    pub fn load(&self, workspace: &Path, id: &str) -> Result<CheckpointMeta, String> {
        if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err(format!("检查点 id 无效：{id}"));
        }
        let text = std::fs::read_to_string(self.meta_path(workspace, id))
            .map_err(|error| format!("读取检查点 {id} 失败：{error}"))?;
        serde_json::from_str(&text).map_err(|error| format!("解析检查点 {id} 失败：{error}"))
    }

    /// 回退单个文件到检查点状态。
    pub fn restore_file(&self, workspace: &Path, id: &str, rel_path: &str) -> Result<(), String> {
        let rel = normalize_rel_path(rel_path)?;
        let meta = self.load(workspace, id)?;
        let baseline = self.baseline_bytes(workspace, &meta, &rel)?;
        let target = workspace.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        match baseline {
            Some(bytes) => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|error| format!("创建目录失败：{error}"))?;
                }
                std::fs::write(&target, bytes).map_err(|error| format!("写入 {rel} 失败：{error}"))
            }
            None => {
                if target.exists() {
                    std::fs::remove_file(&target).map_err(|error| format!("删除 {rel} 失败：{error}"))?;
                }
                Ok(())
            }
        }
    }

    /// 批量回退；返回每个文件的结果。
    pub fn restore_files(
        &self,
        workspace: &Path,
        id: &str,
        paths: &[String],
    ) -> Vec<(String, Result<(), String>)> {
        paths
            .iter()
            .map(|path| (path.clone(), self.restore_file(workspace, id, path)))
            .collect()
    }

    /// 单个文件相对检查点的统一差异；无差异返回空串。
    pub fn diff_file(&self, workspace: &Path, id: &str, rel_path: &str) -> Result<String, String> {
        let rel = normalize_rel_path(rel_path)?;
        let meta = self.load(workspace, id)?;
        let baseline = self.baseline_bytes(workspace, &meta, &rel)?.unwrap_or_default();
        let target = workspace.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        let current = match std::fs::read(&target) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(format!("读取 {rel} 失败：{error}")),
        };
        if baseline == current {
            return Ok(String::new());
        }
        let old = String::from_utf8_lossy(&baseline);
        let new = String::from_utf8_lossy(&current);
        Ok(unified_diff(&old, &new, &rel))
    }

    /// 多个文件相对检查点的差异拼接，超过 max_chars 截断。
    pub fn diff_files(&self, workspace: &Path, id: &str, paths: &[String], max_chars: usize) -> String {
        let mut out = String::new();
        for path in paths {
            match self.diff_file(workspace, id, path) {
                Ok(diff) if !diff.trim().is_empty() => {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(&diff);
                }
                Ok(_) => {}
                Err(error) => {
                    out.push_str(&format!("# {path}: {error}\n"));
                }
            }
            if out.chars().count() >= max_chars {
                break;
            }
        }
        if out.chars().count() > max_chars {
            let mut cut: String = out.chars().take(max_chars).collect();
            cut.push_str("\n…（差异过长，已截断）\n");
            cut
        } else {
            out
        }
    }

    fn write_blob(&self, workspace: &Path, sha: &str, bytes: &[u8]) -> Result<(), String> {
        let dir = self.blobs_dir(workspace);
        std::fs::create_dir_all(&dir).map_err(|error| format!("创建 blob 目录失败：{error}"))?;
        let path = dir.join(sha);
        if path.exists() {
            return Ok(());
        }
        // 先写临时文件再改名：崩溃留下的截断文件不会被后续快照当成有效 blob 复用。
        let tmp = dir.join(format!("{sha}.tmp"));
        std::fs::write(&tmp, bytes).map_err(|error| format!("写入 blob 失败：{error}"))?;
        std::fs::rename(&tmp, &path).map_err(|error| format!("提交 blob 失败：{error}"))
    }

    fn next_id(&self, workspace: &Path, now_ms: i64) -> String {
        let mut stamp = now_ms.max(1);
        loop {
            let id = format!("cp-{stamp}");
            if !self.meta_path(workspace, &id).exists() {
                return id;
            }
            stamp += 1;
        }
    }

    fn prune(&self, workspace: &Path) {
        let list = self.list(workspace);
        for meta in list.into_iter().skip(MAX_CHECKPOINTS_PER_WORKSPACE) {
            let _ = std::fs::remove_file(self.meta_path(workspace, &meta.id));
        }
    }

    /// 检查点时的文件内容：脏快照 > 跳过大文件报错 > HEAD > 不存在。
    fn baseline_bytes(
        &self,
        workspace: &Path,
        meta: &CheckpointMeta,
        rel: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        if meta.skipped.iter().any(|path| path == rel) {
            return Err(format!("{rel} 超过快照大小上限，未纳入检查点，无法回退"));
        }
        if let Some(entry) = meta.dirty.iter().find(|entry| entry.path == rel) {
            return match &entry.sha256 {
                Some(sha) => {
                    // meta 来自磁盘上的 JSON：只接受 64 位十六进制摘要，避免 join 越界读任意文件。
                    if sha.len() != 64 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        return Err(format!("检查点 {rel} 的内容摘要无效"));
                    }
                    let bytes = std::fs::read(self.blobs_dir(workspace).join(sha))
                        .map_err(|error| format!("读取快照内容失败：{error}"))?;
                    Ok(Some(bytes))
                }
                None => Ok(None),
            };
        }
        let Some(head) = meta.head.as_deref() else {
            return Ok(None);
        };
        let git_path = git_relative_path(&workspace_git_prefix(workspace), rel);
        if !git_head_has_path(workspace, head, &git_path)? {
            return Ok(None);
        }
        git_show(workspace, head, &git_path)
            .map(Some)
            .map_err(|error| format!("读取 HEAD 的 {rel} 失败：{error}"))
    }
}

/// 工作区键：规范化路径（小写、`/` 分隔）的 SHA-256 前 16 位。
pub fn workspace_key(workspace: &Path) -> String {
    let normalized = workspace
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase();
    sha256_hex(normalized.as_bytes())[..16].to_string()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 规范化相对路径并拒绝越界（绝对路径、`..`、空路径）。
pub fn normalize_rel_path(raw: &str) -> Result<String, String> {
    // 只去尾部空白：文件名可以以空格开头（git 报告的路径是精确值）。
    let text = raw.trim_end().replace('\\', "/");
    if text.is_empty() {
        return Err("文件路径为空".to_string());
    }
    if text.starts_with('/') || text.contains(':') {
        return Err(format!("只支持工作区相对路径：{raw}"));
    }
    let mut parts = Vec::new();
    for part in text.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(format!("路径不允许越出工作区：{raw}")),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err("文件路径为空".to_string());
    }
    Ok(parts.join("/"))
}

/// 工作区相对仓库根的路径前缀（posix，空串表示工作区就是仓库根）。
fn workspace_git_prefix(workspace: &Path) -> String {
    let Ok(output) = run_git(workspace, &["rev-parse", "--show-toplevel"]) else {
        return String::new();
    };
    if !output.status.success() {
        return String::new();
    }
    let top = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    let ws = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let top = std::fs::canonicalize(&top).unwrap_or(top);
    match ws.strip_prefix(&top) {
        Ok(rest) => rest
            .components()
            .filter_map(|part| match part {
                std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => String::new(),
    }
}

/// git 仓库根相对路径 → 工作区相对路径；前缀不符说明文件在工作区之外。
fn workspace_relative_path(git_path: &str, prefix: &str) -> Option<String> {
    if prefix.is_empty() {
        return Some(git_path.to_string());
    }
    git_path
        .strip_prefix(&format!("{prefix}/"))
        .map(str::to_string)
}

/// 工作区相对路径 → git 仓库根相对路径（`git show` / `git ls-tree` 用）。
fn git_relative_path(prefix: &str, rel: &str) -> String {
    if prefix.is_empty() {
        rel.to_string()
    } else {
        format!("{prefix}/{rel}")
    }
}

/// HEAD 里是否存在该路径（区分「本轮新建」与 git 执行失败）。
/// `--full-tree` 加 `:(top)` 让 pathspec 与输出都相对仓库根（工作区可能是子目录）。
fn git_head_has_path(workspace: &Path, head: &str, git_path: &str) -> Result<bool, String> {
    let spec = format!(":(top){git_path}");
    let output = run_git(
        workspace,
        &["ls-tree", "--full-tree", "-z", "--name-only", head, "--", &spec],
    )?;
    if !output.status.success() {
        return Err(format!(
            "git ls-tree 失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .any(|line| line == git_path))
}

fn is_git_worktree(workspace: &Path) -> Result<bool, String> {
    let output = run_git(workspace, &["rev-parse", "--is-inside-work-tree"])?;
    if !output.status.success() {
        return Ok(false);
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim() == "true")
}

fn git_head(workspace: &Path) -> Option<String> {
    let output = run_git(workspace, &["rev-parse", "HEAD"]).ok()?;
    if !output.status.success() {
        return None;
    }
    let head = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!head.is_empty()).then_some(head)
}

/// `git status --porcelain -z` 解析出相对路径（重命名取新路径，跳过原始路径）。
fn git_dirty_paths(workspace: &Path) -> Result<Vec<String>, String> {
    // `-- .` 把 status 限制在工作区子树：git 输出恒相对仓库根，
    // 不限制会把仓库别处的脏文件算进来（在子目录工作区还会写错路径）。
    let output = run_git(
        workspace,
        &["status", "--porcelain", "-z", "--untracked-files=all", "--", "."],
    )?;
    if !output.status.success() {
        return Err(format!(
            "git status 失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(parse_porcelain_z(&String::from_utf8_lossy(&output.stdout)))
}

fn parse_porcelain_z(raw: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut tokens = raw.split('\0');
    while let Some(token) = tokens.next() {
        if token.is_empty() {
            continue;
        }
        // 形如 " M path" / "?? path" / "R  new"；重命名/复制的下一条是原路径。
        let mut chars = token.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        // 只吃掉状态码后的一个分隔空格：文件名本身可以以空格开头。
        let rest = chars.as_str();
        let path = rest.strip_prefix(' ').unwrap_or(rest);
        if x == 'R' || x == 'C' || y == 'R' || y == 'C' {
            let _original = tokens.next();
        }
        if path.is_empty() {
            continue;
        }
        if let Ok(rel) = normalize_rel_path(path) {
            paths.push(rel);
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

fn git_show(workspace: &Path, head: &str, rel: &str) -> Result<Vec<u8>, String> {
    let spec = format!("{head}:{rel}");
    let output = run_git(workspace, &["show", &spec])?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(output.stdout)
}

fn run_git(workspace: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut command = std::process::Command::new("git");
    command.current_dir(workspace).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .output()
        .map_err(|error| format!("调用 git 失败：{error}"))
}

/// 行级统一差异（LCS，上下文 3 行）；超大文件退化为全删全增。
pub fn unified_diff(old: &str, new: &str, path: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut out = format!("--- a/{path} (检查点)\n+++ b/{path} (当前)\n");
    if old_lines == new_lines {
        return String::new();
    }
    let mut ops: Vec<(char, &str)> = Vec::with_capacity(old_lines.len() + new_lines.len());
    if old_lines.len().saturating_mul(new_lines.len()) > 1_000_000 {
        ops.extend(old_lines.iter().map(|line| ('-', *line)));
        ops.extend(new_lines.iter().map(|line| ('+', *line)));
    } else {
        let n = old_lines.len();
        let m = new_lines.len();
        let mut dp = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i][j] = if old_lines[i] == new_lines[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if old_lines[i] == new_lines[j] {
                ops.push((' ', old_lines[i]));
                i += 1;
                j += 1;
            } else if dp[i + 1][j] >= dp[i][j + 1] {
                ops.push(('-', old_lines[i]));
                i += 1;
            } else {
                ops.push(('+', new_lines[j]));
                j += 1;
            }
        }
        while i < n {
            ops.push(('-', old_lines[i]));
            i += 1;
        }
        while j < m {
            ops.push(('+', new_lines[j]));
            j += 1;
        }
    }
    // 按变更索引切分 hunk（前后各带 3 行上下文，相邻 hunk 合并）。
    let change_indices: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, (tag, _))| *tag != ' ')
        .map(|(index, _)| index)
        .collect();
    if change_indices.is_empty() {
        return String::new();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for index in change_indices {
        let start = index.saturating_sub(3);
        let end = (index + 4).min(ops.len());
        match ranges.last_mut() {
            Some((_, last_end)) if start <= *last_end => *last_end = (*last_end).max(end),
            _ => ranges.push((start, end)),
        }
    }
    // 计算每行在旧/新文件里的行号。
    let mut old_line_at = vec![0usize; ops.len() + 1];
    let mut new_line_at = vec![0usize; ops.len() + 1];
    let (mut old_no, mut new_no) = (0usize, 0usize);
    for (index, (tag, _)) in ops.iter().enumerate() {
        old_line_at[index] = old_no;
        new_line_at[index] = new_no;
        match tag {
            ' ' => {
                old_no += 1;
                new_no += 1;
            }
            '-' => old_no += 1,
            '+' => new_no += 1,
            _ => {}
        }
    }
    old_line_at[ops.len()] = old_no;
    new_line_at[ops.len()] = new_no;
    for (start, end) in ranges {
        let old_count = ops[start..end].iter().filter(|(tag, _)| *tag != '+').count();
        let new_count = ops[start..end].iter().filter(|(tag, _)| *tag != '-').count();
        let old_start = if old_count == 0 { old_line_at[start] } else { old_line_at[start] + 1 };
        let new_start = if new_count == 0 { new_line_at[start] } else { new_line_at[start] + 1 };
        out.push_str(&format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
        ));
        for (tag, line) in &ops[start..end] {
            out.push(*tag);
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// 行级变更块：`(old_start, old_len, new_lines)`，按 `unified_diff` 的上下文 3 行合并规则分组，
/// 保证 hunk 索引与 Diff 视图的 hunk 一一对应。
fn line_change_blocks(
    old_lines: &[&str],
    new_lines: &[&str],
) -> Vec<(usize, usize, Vec<String>)> {
    let n = old_lines.len();
    let m = new_lines.len();
    let mut ops: Vec<(char, &str)> = Vec::with_capacity(n + m);
    if n.saturating_mul(m) > 1_000_000 {
        ops.extend(old_lines.iter().map(|line| ('-', *line)));
        ops.extend(new_lines.iter().map(|line| ('+', *line)));
    } else {
        let mut dp = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i][j] = if old_lines[i] == new_lines[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if old_lines[i] == new_lines[j] {
                ops.push((' ', old_lines[i]));
                i += 1;
                j += 1;
            } else if dp[i + 1][j] >= dp[i][j + 1] {
                ops.push(('-', old_lines[i]));
                i += 1;
            } else {
                ops.push(('+', new_lines[j]));
                j += 1;
            }
        }
        while i < n {
            ops.push(('-', old_lines[i]));
            i += 1;
        }
        while j < m {
            ops.push(('+', new_lines[j]));
            j += 1;
        }
    }
    let change_indices: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, (tag, _))| *tag != ' ')
        .map(|(index, _)| index)
        .collect();
    if change_indices.is_empty() {
        return Vec::new();
    }
    // 与 unified_diff 相同：前后各带 3 行上下文，相邻 hunk 合并。
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for index in change_indices {
        let start = index.saturating_sub(3);
        let end = (index + 4).min(ops.len());
        match ranges.last_mut() {
            Some((_, last_end)) if start <= *last_end => *last_end = (*last_end).max(end),
            _ => ranges.push((start, end)),
        }
    }
    let mut blocks = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        let old_start = ops[..start].iter().filter(|(tag, _)| *tag != '+').count();
        let old_len = ops[start..end]
            .iter()
            .filter(|(tag, _)| *tag != '+')
            .count();
        let new_lines: Vec<String> = ops[start..end]
            .iter()
            .filter(|(tag, _)| *tag != '-')
            .map(|(_, line)| line.to_string())
            .collect();
        blocks.push((old_start, old_len, new_lines));
    }
    blocks
}

/// 变更块（hunk）数量；无差异为 0。
pub fn hunk_count(old: &str, new: &str) -> usize {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    line_change_blocks(&old_lines, &new_lines).len()
}

/// 按 hunk 选择重建文件：`accepted` 中的块取新侧，其余保留旧侧；不触碰磁盘。
pub fn apply_selected_hunks(old: &str, new: &str, accepted: &[usize]) -> Result<String, String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let blocks = line_change_blocks(&old_lines, &new_lines);
    let mut chosen = vec![false; blocks.len()];
    for &index in accepted {
        let Some(flag) = chosen.get_mut(index) else {
            return Err(format!("hunk 索引越界：{index}（共 {} 个）", blocks.len()));
        };
        *flag = true;
    }
    let mut out: Vec<&str> = Vec::new();
    let mut cursor = 0usize;
    for (index, (old_start, old_len, new_block)) in blocks.iter().enumerate() {
        out.extend(&old_lines[cursor..*old_start]);
        if chosen[index] {
            out.extend(new_block.iter().map(String::as_str));
        } else {
            out.extend(&old_lines[*old_start..*old_start + *old_len]);
        }
        cursor = old_start + *old_len;
    }
    out.extend(&old_lines[cursor..]);
    let mut text = out.join("\n");
    if old.ends_with('\n') && !text.is_empty() {
        text.push('\n');
    }
    Ok(text)
}

impl CheckpointStore {
    /// 按 hunk 把检查点快照（旧）与当前文件（新）合并后写回工作区：`accepted` 中的块取当前内容，
    /// 其余恢复为快照内容。文件不是 UTF-8 或当前与快照无差异时直接返回。
    pub fn apply_hunks_to_file(
        &self,
        workspace: &Path,
        id: &str,
        rel_path: &str,
        accepted: &[usize],
    ) -> Result<(), String> {
        let rel = normalize_rel_path(rel_path)?;
        let meta = self.load(workspace, id)?;
        let baseline = self.baseline_bytes(workspace, &meta, &rel)?.unwrap_or_default();
        let target = workspace.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        let current =
            std::fs::read(&target).map_err(|error| format!("读取 {rel} 失败：{error}"))?;
        let old = String::from_utf8(baseline)
            .map_err(|_| format!("检查点里的 {rel} 不是 UTF-8，无法按 hunk 合并"))?;
        let new = String::from_utf8(current)
            .map_err(|_| format!("{rel} 不是 UTF-8，无法按 hunk 合并"))?;
        if old == new {
            return Ok(());
        }
        let merged = apply_selected_hunks(&old, &new, accepted)?;
        crate::file_storage::atomic_write(&target, merged.as_bytes())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> bool {
        let mut command = std::process::Command::new("git");
        command.current_dir(dir).args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command.output().is_ok_and(|output| output.status.success())
    }

    fn init_repo(dir: &Path) {
        assert!(git(dir, &["init", "-q"]));
        assert!(git(dir, &["config", "user.email", "test@example.com"]));
        assert!(git(dir, &["config", "user.name", "Test"]));
        assert!(git(dir, &["config", "core.autocrlf", "false"]));
    }

    #[test]
    fn normalize_rel_path_rejects_escape_and_absolute() {
        assert_eq!(normalize_rel_path("src/a.rs").unwrap(), "src/a.rs");
        assert_eq!(normalize_rel_path("./src\\a.rs").unwrap(), "src/a.rs");
        assert!(normalize_rel_path("../a.rs").is_err());
        assert!(normalize_rel_path("C:/a.rs").is_err());
        assert!(normalize_rel_path("/a.rs").is_err());
        assert!(normalize_rel_path("").is_err());
    }

    #[test]
    fn porcelain_z_parses_statuses_renames_and_untracked() {
        let raw = " M src/a.rs\0?? new.txt\0R  dst.rs\0src.rs\0A  added.rs\0";
        assert_eq!(
            parse_porcelain_z(raw),
            vec!["added.rs", "dst.rs", "new.txt", "src/a.rs"]
        );
    }

    #[test]
    fn porcelain_z_keeps_leading_space_in_file_names() {
        // 状态码后只有一个分隔空格，文件名本身可以以空格开头。
        let raw = "??  lead.txt\0 M  spaced.txt\0";
        assert_eq!(parse_porcelain_z(raw), vec![" lead.txt", " spaced.txt"]);
        assert_eq!(normalize_rel_path(" lead.txt").unwrap(), " lead.txt");
    }

    #[test]
    fn corrupted_blob_sha_is_rejected_instead_of_reading_outside() {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("repo");
        std::fs::create_dir_all(&ws).unwrap();
        init_repo(&ws);
        std::fs::write(ws.join("dirty.txt"), "before\n").unwrap();
        let store = CheckpointStore::from_root(temp.path().join("cp"));
        let meta = store.snapshot(&ws, 1).unwrap();
        let mut broken = meta.clone();
        broken.dirty = vec![CheckpointEntry {
            path: "dirty.txt".into(),
            sha256: Some("../../evil".into()),
        }];
        std::fs::write(
            store.meta_path(&ws, &meta.id),
            serde_json::to_string_pretty(&broken).unwrap(),
        )
        .unwrap();

        let error = store.restore_file(&ws, &meta.id, "dirty.txt").unwrap_err();
        assert!(error.contains("摘要无效"), "{error}");
        assert_eq!(std::fs::read_to_string(ws.join("dirty.txt")).unwrap(), "before\n");
    }

    #[test]
    fn unified_diff_shows_changed_lines_with_hunk_header() {
        let diff = unified_diff("a\nb\nc\n", "a\nB\nc\n", "src/x.rs");
        assert!(diff.contains("--- a/src/x.rs (检查点)"), "{diff}");
        assert!(diff.contains("+++ b/src/x.rs (当前)"), "{diff}");
        assert!(diff.contains("-b\n"), "{diff}");
        assert!(diff.contains("+B\n"), "{diff}");
        assert!(diff.contains("@@ -"), "{diff}");
        assert_eq!(unified_diff("same\n", "same\n", "x"), "");
    }

    #[test]
    fn snapshot_and_restore_cover_dirty_untracked_clean_and_new_files() {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("repo");
        std::fs::create_dir_all(&ws).unwrap();
        init_repo(&ws);
        std::fs::write(ws.join("clean.txt"), "v1\n").unwrap();
        std::fs::write(ws.join("dirty.txt"), "before\n").unwrap();
        assert!(git(&ws, &["add", "."]));
        assert!(git(&ws, &["commit", "-q", "-m", "init"]));
        // 快照前：dirty.txt 已修改，untracked.txt 未跟踪，clean.txt 干净。
        std::fs::write(ws.join("dirty.txt"), "dirty-before-turn\n").unwrap();
        std::fs::write(ws.join("untracked.txt"), "untracked-before-turn\n").unwrap();

        let store = CheckpointStore::from_root(temp.path().join("cp"));
        let meta = store.snapshot(&ws, 1000).expect("快照成功");
        assert!(meta.head.is_some());
        let dirty_paths: Vec<&str> = meta.dirty.iter().map(|entry| entry.path.as_str()).collect();
        assert!(dirty_paths.contains(&"dirty.txt"), "{dirty_paths:?}");
        assert!(dirty_paths.contains(&"untracked.txt"), "{dirty_paths:?}");
        assert!(!dirty_paths.contains(&"clean.txt"), "干净文件不应进快照");

        // 本轮改动：修改 dirty/clean/untracked，新建 new.txt。
        std::fs::write(ws.join("dirty.txt"), "dirty-after\n").unwrap();
        std::fs::write(ws.join("clean.txt"), "v2\n").unwrap();
        std::fs::write(ws.join("untracked.txt"), "untracked-after\n").unwrap();
        std::fs::write(ws.join("new.txt"), "brand new\n").unwrap();

        let diff = store.diff_file(&ws, &meta.id, "clean.txt").unwrap();
        assert!(diff.contains("-v1") && diff.contains("+v2"), "{diff}");

        for path in ["dirty.txt", "clean.txt", "untracked.txt", "new.txt"] {
            store.restore_file(&ws, &meta.id, path).unwrap();
        }
        assert_eq!(std::fs::read_to_string(ws.join("dirty.txt")).unwrap(), "dirty-before-turn\n");
        assert_eq!(std::fs::read_to_string(ws.join("clean.txt")).unwrap(), "v1\n");
        assert_eq!(
            std::fs::read_to_string(ws.join("untracked.txt")).unwrap(),
            "untracked-before-turn\n"
        );
        assert!(!ws.join("new.txt").exists(), "本轮新建文件回退后应删除");
    }

    #[test]
    fn snapshot_rejects_non_git_workspace_and_lists_newest_first() {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("plain");
        std::fs::create_dir_all(&ws).unwrap();
        let store = CheckpointStore::from_root(temp.path().join("cp"));
        let error = store.snapshot(&ws, 1).unwrap_err();
        assert!(error.contains("Git"), "{error}");

        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        let first = store.snapshot(&repo, 10).unwrap();
        let second = store.snapshot(&repo, 20).unwrap();
        let list = store.list(&repo);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, second.id);
        assert_eq!(list[1].id, first.id);
        assert_eq!(store.latest(&repo).unwrap().id, second.id);
        // 同一毫秒内连续快照 id 递增，不覆盖。
        let third = store.snapshot(&repo, 20).unwrap();
        assert_ne!(third.id, second.id);
    }

    #[test]
    fn snapshot_from_subdirectory_uses_workspace_relative_paths() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let sub = repo.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        init_repo(&repo);
        std::fs::write(sub.join("a.txt"), "v1\n").unwrap();
        assert!(git(&repo, &["add", "."]));
        assert!(git(&repo, &["commit", "-q", "-m", "init"]));
        std::fs::write(sub.join("a.txt"), "v2\n").unwrap();
        std::fs::write(repo.join("root.txt"), "root\n").unwrap();

        let store = CheckpointStore::from_root(temp.path().join("cp"));
        // 会话工作区是仓库子目录：git 输出 "sub/a.txt"，快照路径必须是相对工作区的 "a.txt"。
        let meta = store.snapshot(&sub, 1000).expect("子目录快照成功");
        let blob = std::fs::read(
            store.blobs_dir(&sub).join(meta.dirty[0].sha256.as_deref().unwrap()),
        )
        .unwrap();
        assert_eq!(String::from_utf8_lossy(&blob), "v2\n", "快照 blob 应是修改前内容");
        let dirty: Vec<&str> = meta.dirty.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(dirty, ["a.txt"], "{dirty:?}");
        assert!(meta.dirty.iter().all(|entry| entry.sha256.is_some()), "{:?}", meta.dirty);

        // 检查点已包含修改前内容 v2：再改一次文件，diff 应显示 v2 → v3。
        std::fs::write(sub.join("a.txt"), "v3\n").unwrap();
        let diff = store.diff_file(&sub, &meta.id, "a.txt").unwrap();
        assert!(diff.contains("-v2") && diff.contains("+v3"), "{diff}");
        store.restore_file(&sub, &meta.id, "a.txt").unwrap();
        assert_eq!(std::fs::read_to_string(sub.join("a.txt")).unwrap(), "v2\n");
    }

    #[test]
    fn head_lookup_failure_reports_error_instead_of_deleting_file() {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("repo");
        std::fs::create_dir_all(&ws).unwrap();
        init_repo(&ws);
        std::fs::write(ws.join("clean.txt"), "v1\n").unwrap();
        assert!(git(&ws, &["add", "."]));
        assert!(git(&ws, &["commit", "-q", "-m", "init"]));
        let store = CheckpointStore::from_root(temp.path().join("cp"));
        let meta = store.snapshot(&ws, 1).unwrap();
        let mut broken = meta.clone();
        broken.head = Some("0000000000000000000000000000000000000000".into());
        std::fs::write(
            store.meta_path(&ws, &meta.id),
            serde_json::to_string_pretty(&broken).unwrap(),
        )
        .unwrap();

        let error = store.restore_file(&ws, &meta.id, "clean.txt").unwrap_err();
        assert!(error.contains("git ls-tree") || error.contains("clean.txt"), "{error}");
        assert!(ws.join("clean.txt").exists(), "HEAD 查询失败时不得删除文件");
    }

    #[test]
    fn diff_file_reports_current_read_errors() {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("repo");
        std::fs::create_dir_all(&ws).unwrap();
        init_repo(&ws);
        std::fs::write(ws.join("clean.txt"), "v1\n").unwrap();
        assert!(git(&ws, &["add", "."]));
        assert!(git(&ws, &["commit", "-q", "-m", "init"]));
        let store = CheckpointStore::from_root(temp.path().join("cp"));
        let meta = store.snapshot(&ws, 1).unwrap();
        std::fs::create_dir_all(ws.join("adir")).unwrap();

        let error = store.diff_file(&ws, &meta.id, "adir").unwrap_err();
        assert!(error.contains("读取 adir 失败"), "{error}");
    }

    #[test]
    fn restore_rejects_path_escape_and_invalid_id() {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("repo");
        std::fs::create_dir_all(&ws).unwrap();
        init_repo(&ws);
        let store = CheckpointStore::from_root(temp.path().join("cp"));
        let meta = store.snapshot(&ws, 1).unwrap();
        assert!(store.restore_file(&ws, &meta.id, "../evil.txt").is_err());
        assert!(store.restore_file(&ws, "../bad", "a.txt").is_err());
    }

    #[test]
    fn apply_selected_hunks_accepts_and_rejects_blocks() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n";
        let new = "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\n";
        assert_eq!(hunk_count(old, new), 2);
        assert_eq!(hunk_count(old, old), 0);
        assert_eq!(
            apply_selected_hunks(old, new, &[0]).unwrap(),
            "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n"
        );
        assert_eq!(
            apply_selected_hunks(old, new, &[1]).unwrap(),
            "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\n"
        );
        assert_eq!(apply_selected_hunks(old, new, &[0, 1]).unwrap(), new);
        assert_eq!(apply_selected_hunks(old, new, &[]).unwrap(), old);
        assert!(apply_selected_hunks(old, new, &[2]).is_err());
    }

    #[test]
    fn hunks_merge_with_context_like_unified_diff() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nc\nd\nE\n";
        assert_eq!(hunk_count(old, new), 1);
        assert_eq!(apply_selected_hunks(old, new, &[0]).unwrap(), new);
        assert_eq!(apply_selected_hunks(old, new, &[]).unwrap(), old);
    }

    #[test]
    fn apply_hunks_to_file_writes_selected_blocks() {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("repo");
        std::fs::create_dir_all(&ws).unwrap();
        init_repo(&ws);
        // 12 行、两处改动相隔超过 3 行上下文，才拆成 2 个 hunk（与 unified_diff 一致）。
        std::fs::write(
            ws.join("a.txt"),
            "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\n",
        )
        .unwrap();
        let store = CheckpointStore::from_root(temp.path().join("cp"));
        let meta = store.snapshot(&ws, 1).unwrap();
        std::fs::write(
            ws.join("a.txt"),
            "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n",
        )
        .unwrap();
        store
            .apply_hunks_to_file(&ws, &meta.id, "a.txt", &[1])
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(ws.join("a.txt")).unwrap(),
            "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n"
        );
        assert!(store.apply_hunks_to_file(&ws, &meta.id, "../evil", &[]).is_err());
    }
}
