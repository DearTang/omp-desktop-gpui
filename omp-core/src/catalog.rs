//! 会话目录：优先复用桌面端索引，缺失或刷新时仅读取 JSONL 头尾窗口。

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::host::AppDirs;

const HEAD_BYTES: u64 = 64 * 1024;
const TAIL_BYTES: u64 = 64 * 1024;
/// 尾部找不到真实活动事件时（最后一条消息单行超过尾窗口）向前扩读的上限。
const TAIL_SCAN_LIMIT: u64 = 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionMeta {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub modified: f64,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub owned: bool,
    #[serde(default)]
    pub lean: bool,
}

impl crate::sidebar_order::TimedTask for SessionMeta {
    fn modified(&self) -> i64 {
        self.modified.floor() as i64
    }
}

#[derive(Deserialize, Serialize)]
struct SessionIndex {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    updated_at: f64,
    #[serde(default)]
    sessions: Vec<SessionMeta>,
}

/// 会话文件里的一条用户提问（历史问题面板用）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserQuestion {
    pub id: String,
    pub text: String,
    pub created_at: i64,
}

/// 直接从会话 JSONL 逐行扫出用户提问（时间升序）。
///
/// 不走 `get_tree` RPC：会话树是近似线性的深链（长会话嵌套数千层），整帧解析
/// 超过 serde_json 递归上限，25MB 的响应在 debug 构建里会直接爆栈；JSONL 每行
/// 是浅层 JSON，流式读取几十毫秒即可，长会话也不会卡界面。
pub fn user_questions(file: &str, cap: usize) -> Result<Vec<UserQuestion>, String> {
    use std::io::BufRead as _;
    let path = std::path::Path::new(file);
    let handle = File::open(path)
        .map_err(|error| format!("读取会话文件失败 {}：{error}", path.display()))?;
    let mut reader = std::io::BufReader::new(handle);
    let mut line = String::new();
    let mut out = Vec::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|error| format!("读取会话文件失败 {}：{error}", path.display()))?;
        if read == 0 {
            break;
        }
        // 先做便宜的子串过滤，绝大多数行（工具结果、自定义条目）不进入 JSON 解析。
        if !line.contains("\"user\"") || !line.contains("\"message\"") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim_end()) else {
            continue;
        };
        if value.get("type").and_then(|kind| kind.as_str()) != Some("message") {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        if message.get("role").and_then(|role| role.as_str()) != Some("user") {
            continue;
        }
        let text = content_text_flat(message.get("content"));
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let created_at = value
            .get("timestamp")
            .and_then(|value| value.as_str())
            .or_else(|| message.get("timestamp").and_then(|value| value.as_str()))
            .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
            .map(|time| time.timestamp_millis())
            .unwrap_or_default();
        out.push(UserQuestion {
            id: value
                .get("id")
                .and_then(|id| id.as_str())
                .unwrap_or_default()
                .to_owned(),
            text: text.to_owned(),
            created_at,
        });
        if cap > 0 && out.len() >= cap {
            break;
        }
    }
    Ok(out)
}

fn content_text_flat(content: Option<&serde_json::Value>) -> String {
    match content {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(|text| text.as_str())
                    .or_else(|| part.as_str())
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// 与 Tauri 版共用的索引版本号；写回时保持同格式，两边可互读。
/// v8：修复大文件中段 model_change 未被读到时索引缓存了旧模型（v7 索引作废重扫）。
const SESSION_INDEX_VERSION: u32 = 8;

#[derive(Deserialize)]
struct SessionHeader {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    timestamp: String,
    #[serde(default)]
    cwd: String,
}

#[derive(Deserialize)]
struct TitleSlot {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    title: String,
}

#[derive(Deserialize)]
struct ModelChange {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    model: String,
}

/// 打开/关闭历史会话时 omp 会追加这两类生命周期事件并刷新文件 mtime；
/// 它们不是真实会话活动，不能把会话时间顶到最新。
const LIFECYCLE_CUSTOM_TYPES: [&str; 2] = ["session_activation", "session_exit"];

#[derive(Deserialize)]
struct TimestampedEvent {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(rename = "customType", default)]
    custom_type: String,
    #[serde(default)]
    timestamp: String,
}

fn rfc3339_secs(text: &str) -> Option<f64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|time| time.timestamp_millis() as f64 / 1000.0)
}

/// 尾部最后一条真实活动事件的时间；跳过打开/退出产生的生命周期事件。
/// `truncated_head` 表示窗口不从文件头开始：窗口首行可能被截断，不能采信。
fn event_activity_secs(tail: &str, truncated_head: bool) -> Option<f64> {
    let lines: Vec<&str> = tail.lines().collect();
    for index in (0..lines.len()).rev() {
        let line = lines[index];
        if !line.contains("\"timestamp\"") {
            continue;
        }
        let Ok(event) = serde_json::from_str::<TimestampedEvent>(line) else {
            continue;
        };
        if event.kind == "custom"
            && LIFECYCLE_CUSTOM_TYPES.contains(&event.custom_type.as_str())
        {
            continue;
        }
        if let Some(secs) = rfc3339_secs(&event.timestamp) {
            if index == 0 && truncated_head {
                return None;
            }
            return Some(secs);
        }
    }
    None
}

pub fn sessions_index_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/sessions-index.json"))
}

pub fn has_sessions_index(dirs: &AppDirs) -> bool {
    sessions_index_path(dirs).is_ok_and(|path| path.is_file())
}

pub fn reload(dirs: &AppDirs, cap: usize) -> Result<Vec<SessionMeta>, String> {
    list_sessions(dirs, cap, true)
}

/// 只读会话索引缓存，不校验文件新鲜度（冷启动首屏用，随后由后台 `LoadCatalog` 刷新）。
/// 索引缺失、损坏或版本不符返回 None，调用方退回 `list_sessions`。
pub fn cached_sessions(dirs: &AppDirs, cap: usize) -> Option<Vec<SessionMeta>> {
    if cap == 0 {
        return Some(Vec::new());
    }
    let path = sessions_index_path(dirs).ok()?;
    let text = fs::read_to_string(&path).ok()?;
    let index = serde_json::from_str::<SessionIndex>(&text).ok()?;
    if index.version != SESSION_INDEX_VERSION {
        return None;
    }
    let mut sessions = index.sessions;
    sort_sessions(&mut sessions);
    sessions.truncate(cap);
    crate::desktop_sessions::annotate(dirs, &mut sessions);
    resolve_workspace_aliases(dirs, &mut sessions);
    Some(sessions)
}

pub fn list_sessions(
    dirs: &AppDirs,
    cap: usize,
    refresh: bool,
) -> Result<Vec<SessionMeta>, String> {
    if cap == 0 {
        return Ok(Vec::new());
    }
    if !refresh && has_sessions_index(dirs) {
        let path = sessions_index_path(dirs)?;
        let text = fs::read_to_string(&path)
            .map_err(|error| format!("读取会话索引失败：{}：{error}", path.display()))?;
        // 索引只是缓存，损坏或过期时退回真实目录扫描，不让缓存阻断启动。
        if let Ok(index) = serde_json::from_str::<SessionIndex>(&text) {
            if index.version == SESSION_INDEX_VERSION {
                // 直接做一次增量校验：文件集合/size 未变（changed=false）即视为新鲜，
                // 免去先 index_is_fresh 再 refresh 的两轮全量 stat。
                if let Some((mut sessions, changed)) = refresh_sessions_index(dirs, index) {
                    if changed && sessions.len() < cap {
                        write_sessions_index(dirs, &sessions);
                    }
                    sort_sessions(&mut sessions);
                    sessions.truncate(cap);
                    crate::desktop_sessions::annotate(dirs, &mut sessions);
                    resolve_workspace_aliases(dirs, &mut sessions);
                    return Ok(sessions);
                }
            }
        }
    }
    let mut sessions = scan_sessions(dirs, cap)?;
    // 只在未触及 cap 时写回索引，避免把截断结果固化成完整缓存。
    if sessions.len() < cap {
        write_sessions_index(dirs, &sessions);
    }
    resolve_workspace_aliases(dirs, &mut sessions);
    Ok(sessions)
}

/// 项目改地址后，会话文件里的 cwd 仍是旧路径；在读取出口统一换算成新路径，
/// 侧栏分组、归档过滤与 resume 的 `--cwd` 才能跟随新地址。
fn resolve_workspace_aliases(dirs: &AppDirs, sessions: &mut [SessionMeta]) {
    let Ok(state) = crate::sidebar_state::ProjectsState::load(dirs) else {
        return;
    };
    if state.workspace_aliases.is_empty() {
        return;
    }
    for session in sessions.iter_mut() {
        session.cwd = state.resolve_workspace_path(&session.cwd);
    }
}

/// 增量刷新索引：未变化的条目直接复用，只重读大小变化的会话文件，并扫描会话桶目录
/// 补齐新增/移除的文件。返回 `None` 表示会话目录不可读，需退回全量扫描。
fn refresh_sessions_index(
    dirs: &AppDirs,
    index: SessionIndex,
) -> Option<(Vec<SessionMeta>, bool)> {
    let root = dirs.omp_dir().ok()?.join("sessions");
    let buckets = match fs::read_dir(&root) {
        Ok(buckets) => buckets,
        // 没有会话目录时没有文件可扫，现有索引视为权威。
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Some((index.sessions, false));
        }
        Err(_) => return None,
    };
    let mut files: HashMap<String, SessionFile> = HashMap::new();
    for bucket in buckets.flatten() {
        if !bucket.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let entries = match fs::read_dir(bucket.path()) {
            Ok(entries) => entries,
            Err(error) => {
                log::warn!("读取会话桶失败：{}：{error}", bucket.path().display());
                continue;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            files.insert(
                path.to_string_lossy().into_owned(),
                SessionFile {
                    path,
                    modified: modified_of(&metadata),
                    size: metadata.len(),
                },
            );
        }
    }
    let mut changed = false;
    let mut sessions = Vec::with_capacity(files.len());
    let mut used: HashSet<String> = HashSet::new();
    for existing in index.sessions {
        // 文件已删除、或索引里重复登记的条目丢弃（与全量扫描结果一致）。
        let Some(file) = files.get(&existing.file) else {
            changed = true;
            continue;
        };
        if !used.insert(existing.file.clone()) {
            changed = true;
            continue;
        }
        if existing.size == file.size {
            sessions.push(existing);
        } else {
            changed = true;
            if let Some(meta) = read_session_meta(file) {
                sessions.push(meta);
            }
        }
    }
    // 目录里新增（索引未收录）的文件：只对这些文件读 meta。
    for (key, file) in &files {
        if used.contains(key) {
            continue;
        }
        changed = true;
        if let Some(meta) = read_session_meta(file) {
            sessions.push(meta);
        }
    }
    Some((sessions, changed))
}

/// 写回 `sessions-index.json`；失败不影响本次结果，下次冷启动退化为全量扫描。
fn write_sessions_index(dirs: &AppDirs, sessions: &[SessionMeta]) {
    let Ok(path) = sessions_index_path(dirs) else {
        return;
    };
    let sanitized: Vec<SessionMeta> = sessions
        .iter()
        .cloned()
        .map(|mut session| {
            // owned / lean 是运行期标记，落盘清零，读回后由 annotate 重算。
            session.owned = false;
            session.lean = false;
            session
        })
        .collect();
    let index = SessionIndex {
        version: SESSION_INDEX_VERSION,
        updated_at: std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs_f64())
            .unwrap_or(0.0),
        sessions: sanitized,
    };
    let Ok(text) = serde_json::to_string(&index) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&path, text);
}

fn sort_sessions(sessions: &mut [SessionMeta]) {
    sessions.sort_by(|a, b| {
        b.modified
            .total_cmp(&a.modified)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.id.cmp(&b.id))
    });
}

struct SessionFile {
    path: PathBuf,
    modified: f64,
    size: u64,
}

fn modified_of(metadata: &fs::Metadata) -> f64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

fn scan_sessions(dirs: &AppDirs, cap: usize) -> Result<Vec<SessionMeta>, String> {
    let root = dirs.omp_dir()?.join("sessions");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let buckets = fs::read_dir(&root)
        .map_err(|error| format!("读取会话目录失败：{}：{error}", root.display()))?;
    let mut files = Vec::new();
    for bucket in buckets {
        let Ok(bucket) = bucket else { continue };
        if !bucket.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let entries = match fs::read_dir(bucket.path()) {
            Ok(entries) => entries,
            Err(error) => {
                log::warn!("读取会话桶失败：{}：{error}", bucket.path().display());
                continue;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            files.push(SessionFile {
                path,
                modified: modified_of(&metadata),
                size: metadata.len(),
            });
        }
    }
    files.sort_by(|a, b| {
        b.modified
            .total_cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    // 按 mtime 预截断会漏掉真正最近的会话：打开旧会话只刷新 mtime，活动时间可能很早。
    // 先读全部 meta 再按活动时间排序截断，候选规模受目录内会话文件数量约束。
    let mut sessions = Vec::with_capacity(files.len().min(cap));
    for file in files {
        if let Some(session) = read_session_meta(&file) {
            sessions.push(session);
        }
    }
    crate::desktop_sessions::annotate(dirs, &mut sessions);
    sort_sessions(&mut sessions);
    sessions.truncate(cap);
    Ok(sessions)
}

fn read_window(file: &mut File, start: u64, len: u64) -> Option<String> {
    if len == 0 {
        return None;
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(len).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// 窗口里最后一条 `model_change`；窗口可能从行中间开始，截断行解析失败自动跳过。
fn last_model_change(window: &str) -> Option<String> {
    let mut model = None;
    for line in window.lines() {
        if !line.contains("model_change") {
            continue;
        }
        if let Ok(event) = serde_json::from_str::<ModelChange>(line) {
            if event.kind == "model_change" && !event.model.is_empty() {
                model = Some(event.model);
            }
        }
    }
    model
}

fn read_session_meta(file: &SessionFile) -> Option<SessionMeta> {
    let mut handle = File::open(&file.path).ok()?;
    let head = read_window(&mut handle, 0, HEAD_BYTES.min(file.size))?;
    let mut title = String::new();
    let mut header = None;
    for line in head.lines() {
        if let Ok(slot) = serde_json::from_str::<TitleSlot>(line) {
            if slot.kind == "title" {
                title = slot.title;
            }
        }
        if let Ok(parsed) = serde_json::from_str::<SessionHeader>(line) {
            if parsed.kind == "session" {
                header = Some(parsed);
                break;
            }
        }
    }
    let header = header?;
    let file_name = file.path.file_name()?.to_string_lossy().to_string();
    let timestamp = if header.timestamp.is_empty() {
        file_name.split('_').next().unwrap_or_default().to_string()
    } else {
        header.timestamp
    };
    let mut model = last_model_change(&head).unwrap_or_default();
    // 先看头部，再用较靠后的尾部事件覆盖，确保返回最近一次模型切换。
    let mut tail_len = TAIL_BYTES.min(file.size);
    let (tail, activity) = loop {
        let tail = read_window(&mut handle, file.size - tail_len, tail_len)?;
        let activity = event_activity_secs(&tail, tail_len < file.size);
        if activity.is_some() || tail_len >= file.size || tail_len >= TAIL_SCAN_LIMIT {
            break (tail, activity);
        }
        tail_len = (tail_len * 2).min(file.size).min(TAIL_SCAN_LIMIT);
    };
    if let Some(recent) = last_model_change(&tail) {
        model = recent;
    } else if file.size > tail_len {
        // 大文件末尾只有消息时，最后一条 model_change 可能落在头尾窗口之间：向前扩窗找回最近的模型切换，
        // 否则会沿用头部最早的那条（新会话初始模型），导致会话列表与重启参数都用错模型。
        let mut scan = tail_len;
        loop {
            scan = (scan * 2).min(file.size);
            let Some(window) = read_window(&mut handle, file.size - scan, scan) else {
                break;
            };
            if let Some(recent) = last_model_change(&window) {
                model = recent;
                break;
            }
            if scan >= file.size {
                break;
            }
        }
    }
    let modified = activity.unwrap_or(file.modified);
    Some(SessionMeta {
        id: header.id,
        title,
        cwd: header.cwd,
        file: file.path.to_string_lossy().into_owned(),
        timestamp,
        modified,
        size: file.size,
        model,
        owned: false,
        lean: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: &Path) -> AppDirs {
        AppDirs::new(
            "test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    fn write_session(
        root: &Path,
        bucket: &str,
        name: &str,
        id: &str,
        title: &str,
        modified: u64,
        tail: &str,
    ) -> PathBuf {
        let bucket = root.join(bucket);
        fs::create_dir_all(&bucket).unwrap();
        let path = bucket.join(name);
        let stamp = chrono::DateTime::from_timestamp(modified as i64, 0)
            .map(|time| time.to_rfc3339())
            .unwrap_or_default();
        let head = format!(
            "{{\"type\":\"title\",\"title\":{title:?}}}\n{{\"type\":\"session\",\"id\":{id:?},\"timestamp\":{stamp:?},\"cwd\":\"F:/demo\"}}\n{{\"type\":\"model_change\",\"model\":\"first/model\"}}\n"
        );
        fs::write(&path, format!("{head}{tail}")).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(modified)),
            )
            .unwrap();
        path
    }

    #[test]
    fn reads_index_and_defaults_missing_fields() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(!has_sessions_index(&dirs));
        assert!(list_sessions(&dirs, 300, false).unwrap().is_empty());
        let path = sessions_index_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"version":8,"sessions":[{"id":"s","title":"","cwd":"F:/demo","file":"s.jsonl","timestamp":"t","modified":2,"size":10},{"id":"old","file":"old.jsonl","modified":1,"size":1}]}"#,
        )
        .unwrap();
        assert!(has_sessions_index(&dirs));
        let sessions = list_sessions(&dirs, 1, false).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "s");
        assert_eq!(sessions[0].title, "");
        assert!(!sessions[0].owned);
        assert_eq!(sessions[0].model, "");
    }

    #[test]
    fn missing_or_corrupt_index_scans_only_bucket_root_and_keeps_empty_titles() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        let older = write_session(&root, "bucket", "a.jsonl", "older", "", 10, "");
        let newer = write_session(
            &root,
            "bucket",
            "b.jsonl",
            "newer",
            "新标题",
            20,
            &format!(
                "{}\n{{\"type\":\"model_change\",\"model\":\"last/model\"}}\n",
                "x".repeat(256 * 1024)
            ),
        );
        fs::write(root.join("bucket/ignore.txt"), "not jsonl").unwrap();
        fs::create_dir_all(root.join("bucket/nested")).unwrap();
        fs::write(root.join("bucket/nested/child.jsonl"), "{}").unwrap();

        let sessions = list_sessions(&dirs, 10, true).unwrap();
        assert_eq!(
            sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["newer", "older"]
        );
        assert_eq!(sessions[0].model, "last/model");
        assert_eq!(sessions[0].title, "新标题");
        assert_eq!(sessions[1].title, "");
        assert_eq!(sessions[1].file, older.to_string_lossy());
        assert_eq!(sessions[0].file, newer.to_string_lossy());
        assert_eq!(list_sessions(&dirs, 0, true).unwrap().len(), 0);
        assert_eq!(reload(&dirs, 1).unwrap()[0].id, "newer");

        let index = sessions_index_path(&dirs).unwrap();
        fs::create_dir_all(index.parent().unwrap()).unwrap();
        fs::write(&index, "broken").unwrap();
        assert_eq!(list_sessions(&dirs, 10, false).unwrap().len(), 2);
    }

    #[test]
    fn reads_latest_model_change_between_head_and_tail_windows() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        // 头尾两个 64KB 窗口都看不到最后一条 model_change（中段一次切换，末尾只有消息）。
        let filler = "x".repeat(200 * 1024);
        let tail = format!(
            "{filler}\n{{\"type\":\"model_change\",\"model\":\"newest/model\"}}\n{}\n",
            "y".repeat(200 * 1024)
        );
        write_session(&root, "bucket", "a.jsonl", "big", "大文件", 10, &tail);
        let sessions = list_sessions(&dirs, 10, true).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].model, "newest/model");
    }

    #[test]
    fn stale_index_version_is_rescanned() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let path = sessions_index_path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // 旧版本索引里的模型可能是错的：必须作废并重新扫描真实会话目录。
        fs::write(
            &path,
            r#"{"version":7,"sessions":[{"id":"stale","title":"","cwd":"F:/demo","file":"s.jsonl","timestamp":"t","modified":2,"size":10}]}"#,
        )
        .unwrap();
        assert!(list_sessions(&dirs, 10, false).unwrap().is_empty());
    }

    #[test]
    fn partially_stale_index_refreshes_only_changed_files() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        let first = write_session(&root, "bucket", "a.jsonl", "a", "会话甲", 100, "");
        write_session(&root, "bucket", "b.jsonl", "b", "会话乙", 200, "");
        let sessions = list_sessions(&dirs, 10, true).unwrap();
        assert_eq!(sessions.len(), 2);
        let index_path = sessions_index_path(&dirs).unwrap();
        let before = fs::read_to_string(&index_path).unwrap();
        // 无变化：走索引快速路径，不改写索引文件。
        assert_eq!(list_sessions(&dirs, 10, false).unwrap().len(), 2);
        assert_eq!(fs::read_to_string(&index_path).unwrap(), before);

        // a 追加内容（size 变化 + 新模型），b 不动：索引部分过期 → 增量刷新只重读 a。
        let mut text = fs::read_to_string(&first).unwrap();
        text.push_str("{\"type\":\"model_change\",\"model\":\"next/model\"}\n");
        fs::write(&first, text).unwrap();
        let sessions = list_sessions(&dirs, 10, false).unwrap();
        assert_eq!(sessions.len(), 2);
        let a = sessions.iter().find(|s| s.id == "a").unwrap();
        assert_eq!(a.model, "next/model");
        let b = sessions.iter().find(|s| s.id == "b").unwrap();
        assert_eq!(b.title, "会话乙");
        let refreshed = fs::read_to_string(&index_path).unwrap();
        assert!(refreshed.contains("next/model"));

        // 删除 b、新增 c：增量补齐增删。
        fs::remove_file(root.join("bucket/b.jsonl")).unwrap();
        write_session(&root, "bucket", "c.jsonl", "c", "会话丙", 300, "");
        let sessions = list_sessions(&dirs, 10, false).unwrap();
        let ids: Vec<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"a"));
        assert!(ids.contains(&"c"));
    }

    #[test]
    fn resume_lifecycle_events_keep_last_activity_time() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        write_session(
            &root,
            "bucket",
            "a.jsonl",
            "a",
            "历史会话",
            1_800_000_000,
            concat!(
                "{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2026-12-21T03:12:00.000Z\",\"message\":{\"role\":\"user\",\"content\":\"早先的问题\"}}\n",
                "{\"type\":\"custom\",\"customType\":\"session_activation\",\"timestamp\":\"2027-01-15T08:00:00.000Z\"}\n",
                "{\"type\":\"custom\",\"customType\":\"session_exit\",\"timestamp\":\"2027-01-15T08:01:00.000Z\"}\n",
            ),
        );
        let sessions = list_sessions(&dirs, 10, true).unwrap();
        let expected = chrono::DateTime::parse_from_rfc3339("2026-12-21T03:12:00.000Z")
            .unwrap()
            .timestamp_millis() as f64
            / 1000.0;
        assert_eq!(sessions[0].modified, expected);
    }

    #[test]
    fn recent_activity_wins_over_newer_file_mtime_when_truncating() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        // a：刚被打开过（mtime 最新）但最后一条消息很旧；b/c：mtime 较旧但活动时间更新。
        write_session(
            &root,
            "bucket",
            "a.jsonl",
            "a",
            "旧会话",
            1_800_000_000,
            "{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2020-01-01T00:00:00.000Z\",\"message\":{\"role\":\"user\",\"content\":\"旧\"}}\n",
        );
        write_session(
            &root,
            "bucket",
            "b.jsonl",
            "b",
            "最新会话",
            1_700_000_000,
            "{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2028-01-01T00:00:00.000Z\",\"message\":{\"role\":\"user\",\"content\":\"新\"}}\n",
        );
        write_session(
            &root,
            "bucket",
            "c.jsonl",
            "c",
            "次新会话",
            1_600_000_000,
            "{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2027-06-01T00:00:00.000Z\",\"message\":{\"role\":\"user\",\"content\":\"中\"}}\n",
        );
        let sessions = list_sessions(&dirs, 2, true).unwrap();
        assert_eq!(
            sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["b", "c"],
            "应保留活动时间最新的两条，而不是被刚打开过的旧会话挤掉一条"
        );
    }

    #[test]
    fn large_last_activity_line_survives_tail_window() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        let big = format!(
            "{{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2026-12-21T03:12:00.000Z\",\"message\":{{\"role\":\"assistant\",\"content\":\"{}\"}}}}\n",
            "x".repeat(100 * 1024)
        );
        let tail = format!(
            "{big}{{\"type\":\"custom\",\"customType\":\"session_activation\",\"timestamp\":\"2027-01-15T08:00:00.000Z\"}}\n{{\"type\":\"custom\",\"customType\":\"session_exit\",\"timestamp\":\"2027-01-15T08:01:00.000Z\"}}\n"
        );
        write_session(&root, "bucket", "big.jsonl", "big", "大消息会话", 1_800_000_000, &tail);
        let sessions = list_sessions(&dirs, 10, true).unwrap();
        let expected = chrono::DateTime::parse_from_rfc3339("2026-12-21T03:12:00.000Z")
            .unwrap()
            .timestamp_millis() as f64
            / 1000.0;
        assert_eq!(sessions[0].modified, expected);
    }

    #[test]
    fn empty_session_with_only_lifecycle_keeps_header_time() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        let path = write_session(&root, "bucket", "empty.jsonl", "empty", "空会话", 1_700_000_000, "");
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        use std::io::Write as _;
        writeln!(
            file,
            "{{\"type\":\"custom\",\"customType\":\"session_activation\",\"timestamp\":\"2026-12-30T15:00:00.000Z\"}}"
        )
        .unwrap();
        writeln!(
            file,
            "{{\"type\":\"custom\",\"customType\":\"session_exit\",\"timestamp\":\"2026-12-30T15:01:00.000Z\"}}"
        )
        .unwrap();
        // 打开/退出把 mtime 刷新到现在，但 modified 仍应取 header 创建时间。
        file.set_times(
            fs::FileTimes::new().set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000)),
        )
        .unwrap();
        drop(file);
        let sessions = list_sessions(&dirs, 10, true).unwrap();
        assert_eq!(sessions[0].modified, 1_700_000_000.0);
    }

    #[test]
    fn equal_modified_times_have_stable_path_order() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        write_session(&root, "bucket", "b.jsonl", "b", "B", 10, "");
        write_session(&root, "bucket", "a.jsonl", "a", "A", 10, "");
        let sessions = list_sessions(&dirs, 10, true).unwrap();
        assert_eq!(
            sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn scan_writes_index_for_next_fast_load() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        write_session(&root, "bucket", "a.jsonl", "a", "标题A", 10, "");
        assert!(!has_sessions_index(&dirs));
        let scanned = list_sessions(&dirs, 10, true).unwrap();
        assert_eq!(scanned.len(), 1);
        assert!(has_sessions_index(&dirs), "扫描后必须写回索引供下次快启动");
        // 索引快路径读回同样内容，且运行期标记不落盘。
        let fast = list_sessions(&dirs, 10, false).unwrap();
        assert_eq!(
            fast.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["a"]
        );
        assert_eq!(fast[0].title, "标题A");
        assert!(!fast[0].owned);
        assert!(!fast[0].lean);
    }

    #[test]
    fn cached_sessions_returns_index_without_freshness_check() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        write_session(&root, "bucket", "a.jsonl", "a", "标题A", 10, "");
        assert!(
            cached_sessions(&dirs, 10).is_none(),
            "无索引时返回 None 以退回扫描"
        );
        assert_eq!(list_sessions(&dirs, 10, true).unwrap().len(), 1);
        // 索引变旧（新增文件）也不校验：首屏先用缓存，后台 LoadCatalog 再刷新。
        write_session(&root, "bucket", "b.jsonl", "b", "B", 20, "");
        let cached = cached_sessions(&dirs, 10).unwrap();
        assert_eq!(
            cached.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["a"]
        );
        assert_eq!(cached[0].title, "标题A");
        let fresh = list_sessions(&dirs, 10, false).unwrap();
        assert_eq!(
            fresh.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        // 版本不符时同样退回 None。
        let path = sessions_index_path(&dirs).unwrap();
        fs::write(&path, r#"{"version":1,"sessions":[]}"#).unwrap();
        assert!(cached_sessions(&dirs, 10).is_none());
    }

    #[test]
    fn stale_index_is_rescanned_when_a_bucket_changes() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        write_session(&root, "bucket", "a.jsonl", "a", "A", 10, "");
        assert_eq!(list_sessions(&dirs, 10, false).unwrap().len(), 1);
        // 同一桶里新增会话文件会刷新桶目录 mtime，索引应判定过期并重扫。
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_session(&root, "bucket", "b.jsonl", "b", "B", 20, "");
        let sessions = list_sessions(&dirs, 10, false).unwrap();
        assert_eq!(
            sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        // 新建桶目录同样触发重扫。
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_session(&root, "bucket2", "c.jsonl", "c", "C", 30, "");
        let sessions = list_sessions(&dirs, 10, false).unwrap();
        assert_eq!(
            sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["c", "b", "a"]
        );
    }

    #[test]
    fn stale_index_is_rescanned_when_existing_session_appends() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let root = dirs.omp_dir().unwrap().join("sessions");
        let path = write_session(
            &root,
            "bucket",
            "a.jsonl",
            "a",
            "A",
            1_800_000_000,
            "{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2026-12-21T03:12:00.000Z\",\"message\":{\"role\":\"user\",\"content\":\"旧\"}}\n",
        );
        let expected_old = chrono::DateTime::parse_from_rfc3339("2026-12-21T03:12:00.000Z")
            .unwrap()
            .timestamp_millis() as f64
            / 1000.0;
        assert_eq!(list_sessions(&dirs, 10, false).unwrap()[0].modified, expected_old);
        // 向已存在的会话文件追加内容：桶目录 mtime 不变，但活动时间必须刷新。
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        use std::io::Write as _;
        writeln!(
            file,
            "{{\"type\":\"message\",\"id\":\"m2\",\"timestamp\":\"2026-12-22T03:12:00.000Z\",\"message\":{{\"role\":\"assistant\",\"content\":\"新\"}}}}"
        )
        .unwrap();
        drop(file);
        let expected_new = chrono::DateTime::parse_from_rfc3339("2026-12-22T03:12:00.000Z")
            .unwrap()
            .timestamp_millis() as f64
            / 1000.0;
        let sessions = list_sessions(&dirs, 10, false).unwrap();
        assert_eq!(sessions[0].modified, expected_new);
    }

    #[test]
    fn user_questions_streams_jsonl_lines() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("session.jsonl");
        fs::write(
            &path,
            concat!(
                "{\"type\":\"session\",\"id\":\"s\",\"timestamp\":\"2026-12-21T03:11:15.000Z\",\"cwd\":\"F:/demo\"}\n",
                "{\"type\":\"message\",\"id\":\"u1\",\"timestamp\":\"2026-12-21T03:11:24.392Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"第一个问题\"}]}}\n",
                "{\"type\":\"message\",\"id\":\"a1\",\"timestamp\":\"2026-12-21T03:11:25.000Z\",\"message\":{\"role\":\"assistant\",\"content\":\"回答\"}}\n",
                "{\"type\":\"message\",\"id\":\"u2\",\"timestamp\":\"2026-12-21T03:12:00.000Z\",\"message\":{\"role\":\"user\",\"content\":\"第二个问题\"}}\n",
                "{\"type\":\"custom_message\",\"customType\":\"mem0-recall\",\"content\":\"user 记忆注入\"}\n"
            ),
        )
        .unwrap();
        let questions = user_questions(path.to_str().unwrap(), 10).unwrap();
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[0].id, "u1");
        assert_eq!(questions[0].text, "第一个问题");
        assert!(questions[0].created_at > 0);
        assert_eq!(questions[1].text, "第二个问题");
        assert_eq!(user_questions(path.to_str().unwrap(), 1).unwrap().len(), 1);
    }
}
