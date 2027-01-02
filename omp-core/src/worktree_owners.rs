//! 会话级 worktree 归属账本：worktree 路径 → 源仓库根。
//!
//! 映射只用于侧栏归并；会话仍以真实 cwd 工作，不改会话文件或项目配置。
//!
//! shortcut: 现有 Tauri/Web 账本保存在 WebView localStorage，GPUI 暂无法直接读取；
//! 这里只写同一个 omp 原生目录，后续需由 Tauri 迁移旧账本，避免升级后归属丢失。
use indexmap::IndexMap;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex};

use serde::{Deserialize, Serialize};

use crate::app_state;
use crate::file_storage::atomic_write;
use crate::host::AppDirs;

static FILE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
    LazyLock::new(Default::default);

fn lock_owners(path: &std::path::Path) -> Arc<Mutex<()>> {
    let mut locks = FILE_LOCKS.lock().unwrap_or_else(|error| error.into_inner());
    locks
        .entry(path.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// 条目上限：长期使用会累积；超限按插入序淘汰最旧的。
const MAX_ENTRIES: usize = 200;

/// 与 Web 侧 `normalizeOwnerPath` 一致：去掉 Windows verbatim 前缀、分隔符、尾斜杠、大小写。
/// Windows 上先把 8.3 短路径展开为长路径，避免 `runner~1` 与 `runneradmin` 比较失配。
pub fn normalize_owner_path(path: &str) -> String {
    let trimmed = path.trim();
    let stripped = trimmed
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!("//{rest}"))
        .unwrap_or_else(|| {
            trimmed
                .strip_prefix(r"\\?\")
                .unwrap_or(trimmed)
                .to_string()
        });
    let expanded = expand_short_path(&stripped);
    let mut out = expanded.replace('\\', "/");
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out = out.to_lowercase();
    out
}

/// 8.3 短名一定含 `~`；不含则跳过 Win32 查询，避免热路径上的额外系统调用。
#[cfg(windows)]
fn expand_short_path(path: &str) -> String {
    if !path.contains('~') {
        return path.to_string();
    }
    use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
    let input: Vec<u16> = path
        .replace('/', "\\")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut buffer = vec![0u16; 512];
    let mut length = unsafe {
        GetLongPathNameW(input.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
    } as usize;
    if length == 0 {
        return path.to_string();
    }
    if length >= buffer.len() {
        buffer.resize(length, 0);
        length = unsafe {
            GetLongPathNameW(input.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
        } as usize;
        if length == 0 {
            return path.to_string();
        }
    }
    String::from_utf16_lossy(&buffer[..length])
}

#[cfg(not(windows))]
fn expand_short_path(path: &str) -> String {
    path.to_string()
}

/// omp 管理的 worktree 目录形态（桌面端与 omp CLI 都落在 ~/.omp/wt 下）。
pub fn looks_like_worktree(path: &str) -> bool {
    let normalized = normalize_owner_path(path);
    normalized
        .match_indices(".omp/wt/")
        .any(|(index, _)| index == 0 || normalized.as_bytes()[index - 1] == b'/')
}

/// 保留原始 worktree 路径（git 输出原样），按归一化路径查找。
/// 落盘 RMW 由模块内按路径串行化；独立内存实例仍由调用方负责串行修改。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct WorktreeOwners {
    entries: IndexMap<String, String>,
}

impl WorktreeOwners {
    pub fn load(dirs: &AppDirs) -> Result<Self, String> {
        let path = owners_path(dirs)?;
        match fs::read_to_string(&path) {
            Ok(text) => {
                let entries = serde_json::from_str(&text).map_err(|error| {
                    format!("解析 worktree 归属账本失败：{}：{error}", path.display())
                })?;
                let mut owners = Self::default();
                owners.hydrate(&entries);
                Ok(owners)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!(
                "读取 worktree 归属账本失败：{}：{error}",
                path.display()
            )),
        }
    }

    pub fn save(&self, dirs: &AppDirs) -> Result<(), String> {
        let path = owners_path(dirs)?;
        let lock = lock_owners(&path);
        let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
        app_state::ensure_writable(dirs)?;
        self.save_unlocked(&path)
    }

    fn save_unlocked(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建 worktree 账本目录失败：{error}"))?;
        }
        let text = serde_json::to_string(&self.entries)
            .map_err(|error| format!("序列化 worktree 归属账本失败：{error}"))?;
        atomic_write(&path, text.as_bytes())
            .map_err(|error| format!("写入 worktree 归属账本失败：{error}"))
    }

    pub fn lookup(&self, path: &str) -> Option<String> {
        if path.trim().is_empty() {
            return None;
        }
        let normalized = normalize_owner_path(path);
        self.entries
            .iter()
            .find(|(key, _)| normalize_owner_path(key) == normalized)
            .map(|(_, source)| source.clone())
    }

    /// 该路径是否属于某个工作树（已知归属，或形态上就是 omp 的 worktree 目录）。
    pub fn is_worktree_workspace(&self, path: &str) -> bool {
        looks_like_worktree(path) || self.lookup(path).is_some()
    }

    pub fn entries(&self) -> &IndexMap<String, String> {
        &self.entries
    }

    /// 整体替换账本；无效条目和源仓库自身跳过，缺失项同步删除。
    pub fn hydrate(&mut self, entries: &IndexMap<String, String>) {
        let mut next = IndexMap::new();
        for (worktree, source) in entries {
            insert_limited(&mut next, worktree, source);
        }
        self.entries = next;
    }

    /// 只对 omp worktree 形态且尚未登记的路径运行一次 git；失败或已删除跳过并记日志。
    /// 新增/更新后原子落盘；纯查询和非 worktree 不写盘。
    pub fn resolve(&mut self, dirs: &AppDirs, paths: &[String]) -> Result<(), String> {
        let mut seen = self
            .entries
            .keys()
            .map(|key| normalize_owner_path(key))
            .collect::<Vec<_>>();
        let mut pending: Vec<String> = Vec::new();
        for path in paths {
            let normalized = normalize_owner_path(path);
            if !looks_like_worktree(&normalized)
                || seen.iter().any(|known| known == &normalized)
                || pending
                    .iter()
                    .any(|item| normalize_owner_path(item) == normalized)
            {
                continue;
            }
            // 已删除或没有 `.git` 的旧 worktree 直接跳过：不为它白起一次 git 子进程
            // （启动路径上每个会话 cwd 都会走到这里）。
            if !has_git_entry(path.trim()) {
                continue;
            }
            pending.push(path.trim().to_string());
            seen.push(normalized);
        }
        let mut changed = false;
        for path in pending {
            match main_worktree(&path) {
                Ok(Some(source)) => {
                    changed |= self.remember(&path, &source);
                }
                Ok(None) => log::warn!("worktree 已删除或不是仓库，跳过归属反查：{path}"),
                Err(error) => log::warn!("worktree 归属反查失败，跳过：{path}：{error}"),
            }
        }
        if changed {
            let path = owners_path(dirs)?;
            let lock = lock_owners(&path);
            let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
            app_state::ensure_writable(dirs)?;
            // Re-read under the lock and replay pending paths so a concurrent writer is not lost.
            let mut latest = Self::load(dirs)?;
            for (worktree, source) in &self.entries {
                latest.remember(worktree, source);
            }
            *self = latest;
            self.save_unlocked(&path)?;
        }
        Ok(())
    }

    /// GUI 建完 worktree 后立即登记，仍受 200 条上限约束。
    pub fn remember(&mut self, worktree_path: &str, source_cwd: &str) -> bool {
        let mut entries = self.entries.clone();
        if !insert_limited(&mut entries, worktree_path, source_cwd) {
            return false;
        }
        self.entries = entries;
        true
    }

    pub fn rekey(&mut self, old_path: &str, new_path: &str) -> bool {
        let from = normalize_owner_path(old_path);
        let to = new_path.trim();
        if from.is_empty() || to.is_empty() || from == normalize_owner_path(to) {
            return false;
        }
        let mut entries = self.entries.clone();
        let mut changed = false;
        for source in entries.values_mut() {
            if normalize_owner_path(source) == from {
                *source = to.to_string();
                changed = true;
            }
        }
        if changed {
            self.entries = entries;
        }
        changed
    }

    pub fn worktree_paths_owned_by(&self, project_path: &str) -> Vec<String> {
        let target = normalize_owner_path(project_path);
        if target.is_empty() {
            return Vec::new();
        }
        self.entries
            .iter()
            .filter(|(_, source)| normalize_owner_path(source) == target)
            .map(|(worktree, _)| worktree.clone())
            .collect()
    }
}

fn owners_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/worktree-owners.json"))
}

/// 返回 false 表示无效/相同/未变化；更新已有键时移到末尾，避免误淘汰新条目。
fn insert_limited(
    entries: &mut IndexMap<String, String>,
    worktree_path: &str,
    source_cwd: &str,
) -> bool {
    let worktree = worktree_path.trim();
    let source = source_cwd.trim();
    let normalized = normalize_owner_path(worktree);
    if normalized.is_empty() || source.is_empty() || normalized == normalize_owner_path(source) {
        return false;
    }
    if let Some(existing) = entries
        .keys()
        .find(|key| normalize_owner_path(key) == normalized)
        .cloned()
    {
        if entries.get(&existing).map(String::as_str) == Some(source) {
            return false;
        }
        entries.shift_remove(&existing);
    }
    entries.insert(worktree.to_string(), source.to_string());
    while entries.len() > MAX_ENTRIES {
        if entries.shift_remove_index(0).is_none() {
            break;
        }
    }
    true
}

/// 仓库定位必须忽略宿主提交过程注入的 Git 环境，否则会解析到调用方仓库。
fn isolate_git_environment(command: &mut Command) {
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG_PARAMETERS",
    ] {
        command.env_remove(key);
    }
}

/// worktree 目录的 `.git` 可能是文件（gitdir 指针）也可能是目录；两者都算存在。
fn has_git_entry(path: &str) -> bool {
    std::path::Path::new(path).join(".git").exists()
}

/// 第一条 worktree 即主检出；git 的 porcelain 路径若含特殊字符会加引号。
fn main_worktree(worktree: &str) -> Result<Option<String>, String> {
    let mut command = Command::new("git");
    command.args(["-C", worktree, "worktree", "list", "--porcelain"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    isolate_git_environment(&mut command);
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let path = stdout
        .lines()
        .find_map(|line| line.strip_prefix("worktree "));
    Ok(path
        .and_then(unquote_git_path)
        .filter(|main| normalize_owner_path(main) != normalize_owner_path(worktree)))
}

pub fn unquote_git_path(path: &str) -> Option<String> {
    let path = path.trim();
    if !path.starts_with('"') || !path.ends_with('"') {
        return Some(path.to_string());
    }
    let inner = &path[1..path.len().checked_sub(1)?];
    let mut bytes = Vec::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            bytes.extend(ch.encode_utf8(&mut [0; 4]).bytes());
            continue;
        }
        match chars.next()? {
            escaped @ ('\\' | '"') => bytes.extend(escaped.encode_utf8(&mut [0; 4]).bytes()),
            escaped @ ('t' | 'n' | 'r') => bytes.push(match escaped {
                't' => b'\t',
                'n' => b'\n',
                _ => b'\r',
            }),
            first @ ('0'..='7') => {
                let mut value = first.to_digit(8)?;
                for _ in 0..2 {
                    let Some(next) = chars.next() else { break };
                    let Some(digit) = next.to_digit(8) else {
                        bytes.push(char::from(value as u8) as u8);
                        bytes.extend(next.encode_utf8(&mut [0; 4]).bytes());
                        bytes.extend(chars.as_str().bytes());
                        return String::from_utf8(bytes).ok();
                    };
                    value = value * 8 + digit;
                }
                bytes.push(char::from(value as u8) as u8);
            }
            _ => return None,
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn dirs(home: &Path) -> AppDirs {
        AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    fn paths(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[cfg(windows)]
    #[test]
    fn normalize_owner_path_expands_8_3_short_names() {
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
        let temp = tempfile::tempdir().unwrap();
        let long = temp.path().join("long-directory-name");
        fs::create_dir(&long).unwrap();
        let wide: Vec<u16> = long
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut buffer = vec![0u16; 1024];
        let length = unsafe {
            GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
        } as usize;
        assert!(length > 0 && length < buffer.len());
        let short = String::from_utf16_lossy(&buffer[..length]);
        assert_eq!(
            normalize_owner_path(&short),
            normalize_owner_path(&long.to_string_lossy())
        );
    }

    #[test]
    fn normalize_owner_path_matches_web() {
        assert_eq!(
            normalize_owner_path(r" C:\Users\x\.omp\wt\main-abc\ "),
            "c:/users/x/.omp/wt/main-abc"
        );
        assert_eq!(
            normalize_owner_path(r" C:\Users\x\.omp\wt\main-abc\ "),
            "c:/users/x/.omp/wt/main-abc"
        );
        assert_eq!(
            normalize_owner_path("C:/Users/X/.omp/wt/main-abc///"),
            "c:/users/x/.omp/wt/main-abc"
        );
        assert_eq!(normalize_owner_path("/"), "/");
        assert_eq!(
            normalize_owner_path(r"\\?\C:\Users\x\.omp\wt\main-abc"),
            "c:/users/x/.omp/wt/main-abc"
        );
        assert_eq!(
            normalize_owner_path(r"\\?\UNC\Server\Share\.omp\wt\main-abc"),
            "//server/share/.omp/wt/main-abc"
        );
        assert!(looks_like_worktree(r"F:\repo\.omp\wt\main-abc"));
        assert!(!looks_like_worktree("F:/repo/.omp/wt"));
    }

    #[test]
    fn lookup_and_hydrate_normalize_paths() {
        let mut owners = WorktreeOwners::default();
        owners.hydrate(&IndexMap::from([
            (r"C:\Users\x\.omp\wt\main-abc".into(), r"F:\proj".into()),
            ("".into(), "F:/empty".into()),
            ("F:/same".into(), "f:/SAME/".into()),
        ]));
        assert_eq!(
            owners.lookup("c:/users/x/.omp/wt/MAIN-ABC/"),
            Some(r"F:\proj".into())
        );
        assert_eq!(owners.lookup("F:/unknown"), None);
        assert_eq!(owners.lookup(""), None);
        assert!(owners.is_worktree_workspace(r"C:\Users\x\.omp\wt\MAIN-ABC"));
        assert!(owners.is_worktree_workspace(r"F:\repo\.omp\wt\unknown"));
        assert!(!owners.is_worktree_workspace("F:/unknown"));
        owners.hydrate(&IndexMap::new());
        assert!(owners.entries().is_empty());
    }

    #[test]
    fn cache_round_trip_stays_in_omp_native_dir() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let mut owners = WorktreeOwners::default();
        owners.hydrate(&IndexMap::from([(
            r"C:\Users\x\.omp\wt\main-abc".into(),
            r"F:\proj".into(),
        )]));
        owners.save(&dirs).unwrap();
        assert!(owners_path(&dirs).unwrap().starts_with(temp.path()));
        let loaded = WorktreeOwners::load(&dirs).unwrap();
        assert_eq!(loaded.entries(), owners.entries());
        assert_eq!(
            loaded.lookup("c:/users/x/.omp/wt/main-abc"),
            Some(r"F:\proj".into())
        );
    }

    #[test]
    fn cache_is_capped_at_200_entries_in_insertion_order() {
        let mut owners = WorktreeOwners::default();
        for index in 0..(MAX_ENTRIES + 5) {
            owners.remember(
                &format!("C:/.omp/wt/wt-{index}"),
                &format!("F:/repo-{index}"),
            );
        }
        assert_eq!(owners.entries().len(), MAX_ENTRIES);
        assert_eq!(owners.lookup("C:/.omp/wt/wt-0"), None);
        assert_eq!(owners.lookup("C:/.omp/wt/wt-5"), Some("F:/repo-5".into()));
        assert_eq!(
            owners.lookup(&format!("C:/.omp/wt/wt-{}", MAX_ENTRIES + 4)),
            Some(format!("F:/repo-{}", MAX_ENTRIES + 4))
        );
        assert_eq!(owners.entries().len(), MAX_ENTRIES);

        owners.remember("c:/.omp/wt/WT-204", "F:/new-repo");
        assert_eq!(owners.lookup("C:/.omp/wt/wt-0"), None);
        assert_eq!(owners.lookup("C:/.omp/wt/wt-5"), Some("F:/repo-5".into()));
        assert_eq!(
            owners.lookup("C:/.omp/wt/wt-204"),
            Some("F:/new-repo".into())
        );
        assert_eq!(owners.entries().len(), MAX_ENTRIES);
        let mut over_limit = WorktreeOwners::default();
        for index in 0..(MAX_ENTRIES + 1) {
            over_limit.remember(
                &format!("C:/.omp/wt/wt-{index}"),
                &format!("F:/repo-{index}"),
            );
        }
        assert_eq!(over_limit.entries().len(), MAX_ENTRIES);
        assert_eq!(over_limit.lookup("C:/.omp/wt/wt-0"), None);
        assert_eq!(
            over_limit.lookup("C:/.omp/wt/wt-1"),
            Some("F:/repo-1".into())
        );
    }

    #[test]
    fn ordinary_paths_and_duplicates_do_not_run_git_or_write_cache() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let mut owners = WorktreeOwners::default();
        owners
            .resolve(&dirs, &paths(&["F:/repo", "F:/repo"]))
            .unwrap();
        owners
            .resolve(&dirs, &paths(&[r"C:\.omp\wt\gone", r"c:/.omp/wt/gone"]))
            .unwrap();
        assert!(owners.entries().is_empty());
        assert!(!owners_path(&dirs).unwrap().exists());
        owners
            .resolve(&dirs, &paths(&["F:/repo", "F:/repo"]))
            .unwrap();
        assert!(owners.entries().is_empty());
        assert!(!owners_path(&dirs).unwrap().exists());
    }

    #[test]
    fn rekey_and_owned_paths_follow_source_changes() {
        let mut owners = WorktreeOwners::default();
        assert!(owners.remember(r"C:\Users\x\.omp\wt\main-abc", r"F:\old"));
        assert!(owners.rekey("f:/OLD/", "F:/new"));
        assert_eq!(
            owners.lookup("c:/users/x/.omp/wt/main-abc"),
            Some("F:/new".into())
        );
        assert_eq!(
            owners.worktree_paths_owned_by("f:/NEW/"),
            paths(&[r"C:\Users\x\.omp\wt\main-abc"])
        );
    }

    #[test]
    fn git_porcelain_quoted_path_is_decoded() {
        assert_eq!(unquote_git_path(r#""F:/proj""#), Some("F:/proj".into()));
        assert_eq!(
            unquote_git_path(r#""F:/proj\040space""#),
            Some("F:/proj space".into())
        );
        assert_eq!(
            unquote_git_path(r#""F:/proj\\share""#),
            Some(r"F:/proj\share".into())
        );
        assert_eq!(unquote_git_path(r#""F:/中文""#), Some("F:/中文".into()));
        assert_eq!(unquote_git_path(r#""F:/bad\q""#), None);
        assert_eq!(unquote_git_path(r#""F:/a\040x""#), Some("F:/a x".into()));
    }

    #[test]
    fn hydrate_trims_invalid_entries_and_applies_limit() {
        let mut owners = WorktreeOwners::default();
        let mut entries = IndexMap::new();
        for index in 0..(MAX_ENTRIES + 5) {
            entries.insert(format!("C:/.omp/wt/wt-{index}"), format!("F:/repo-{index}"));
        }
        entries.insert(" C:/.omp/wt/duplicate ".into(), "F:/duplicate".into());
        entries.insert("C:/.omp/wt/invalid".into(), " ".into());
        entries.insert("F:/self".into(), "f:/SELF/".into());
        owners.hydrate(&entries);
        assert_eq!(owners.entries().len(), MAX_ENTRIES);
        assert!(owners.lookup("C:/.omp/wt/duplicate").is_some());
        assert!(!owners.lookup("C:/.omp/wt/invalid").is_some());
        assert!(!owners.lookup("F:/self").is_some());
    }

    #[test]
    fn save_checks_shared_writer_and_rekey_updates_are_serialized() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let mut owners = WorktreeOwners::default();
        assert!(owners.remember("C:/.omp/wt/a", "F:/repo"));
        assert!(app_state::initialize(&dirs));
        app_state::release_writer(&dirs);
        let lock_path = app_state::state_dir(&dirs).unwrap().join("writer.lock");
        fs::write(
            &lock_path,
            json!({"pid": std::process::id(), "startedAt": 1}).to_string(),
        )
        .unwrap();
        assert!(!app_state::initialize(&dirs));
        assert!(owners.save(&dirs).is_err());
        assert!(!owners_path(&dirs).unwrap().exists());
        let path = owners_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"C:/.omp/wt/a":"F:/repo","future":7}"#).unwrap();
        assert!(
            WorktreeOwners::load(&dirs).is_err(),
            "map shape must stay strict"
        );
    }

    #[test]
    fn resolve_reads_git_once_for_duplicate_worktree() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let hooks = temp.path().join("hooks");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&hooks).unwrap();
        // Simulate a pre-commit caller; fixture commands must ignore its repository state.
        let git = |args: &[&str]| {
            let mut command = Command::new("git");
            command
                .arg("-C")
                .arg(&repo)
                .args(args)
                .env("GIT_DIR", temp.path().join("host.git"))
                .env("GIT_INDEX_FILE", temp.path().join("host.index"));
            isolate_git_environment(&mut command);
            command.status().unwrap()
        };
        assert!(git(&["init"]).success());
        assert!(git(&[
            "-c",
            &format!("core.hooksPath={}", hooks.display()),
            "-c",
            "user.name=omp-test",
            "-c",
            "user.email=omp-test@example.com",
            "commit",
            "--allow-empty",
            "-m",
            "init"
        ])
        .success());
        let home = temp.path().join("home");
        let worktree = home.join(".omp/wt/main-abc");
        fs::create_dir_all(&worktree).unwrap();
        let status = git(&[
            "-c",
            &format!("core.hooksPath={}", hooks.display()),
            "worktree",
            "add",
            "--detach",
            worktree.to_str().unwrap(),
        ]);
        assert!(status.success());
        let path = worktree.to_string_lossy().into_owned();
        let dirs = dirs(&home);
        assert!(app_state::initialize(&dirs));
        let mut owners = WorktreeOwners::default();
        owners.resolve(&dirs, &paths(&[&path, &path])).unwrap();
        let expected = normalize_owner_path(&repo.to_string_lossy());
        assert_eq!(
            owners
                .lookup(&path)
                .map(|value| normalize_owner_path(&value)),
            Some(expected)
        );
        assert_eq!(
            WorktreeOwners::load(&dirs).unwrap().lookup(&path),
            owners.lookup(&path)
        );
        let before = fs::read(owners_path(&dirs).unwrap()).unwrap();
        owners.resolve(&dirs, &paths(&[&path, &path])).unwrap();
        assert_eq!(
            fs::read(owners_path(&dirs).unwrap()).unwrap(),
            before,
            "已有条目不重复跑 git 或写盘"
        );
        owners.resolve(&dirs, &paths(&["F:/ordinary"])).unwrap();
        assert_eq!(
            fs::read(owners_path(&dirs).unwrap()).unwrap(),
            before,
            "普通路径不写缓存"
        );
    }
}
