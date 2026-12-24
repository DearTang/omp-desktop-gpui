//! 会话目录：优先复用桌面端索引，缺失或刷新时仅读取 JSONL 头尾窗口。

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

#[derive(Deserialize)]
struct SessionIndex {
    #[serde(default)]
    sessions: Vec<SessionMeta>,
}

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

pub fn sessions_index_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/sessions-index.json"))
}

pub fn has_sessions_index(dirs: &AppDirs) -> bool {
    sessions_index_path(dirs).is_ok_and(|path| path.is_file())
}

pub fn reload(dirs: &AppDirs, cap: usize) -> Result<Vec<SessionMeta>, String> {
    list_sessions(dirs, cap, true)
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
        // 索引只是缓存，损坏时退回真实目录扫描，不让缓存阻断启动。
        if let Ok(index) = serde_json::from_str::<SessionIndex>(&text) {
            let mut sessions = index.sessions;
            sort_sessions(&mut sessions);
            sessions.truncate(cap);
            crate::desktop_sessions::annotate(dirs, &mut sessions);
            return Ok(sessions);
        }
    }
    scan_sessions(dirs, cap)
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
    let mut sessions = Vec::with_capacity(files.len().min(cap));
    for file in files.into_iter().take(cap) {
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

fn collect_model(line: &str, model: &mut String) {
    if !line.contains("model_change") {
        return;
    }
    if let Ok(event) = serde_json::from_str::<ModelChange>(line) {
        if event.kind == "model_change" && !event.model.is_empty() {
            *model = event.model;
        }
    }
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
    let mut model = String::new();
    // 先看头部，再用较靠后的尾部事件覆盖，确保返回最近一次模型切换。
    for line in head.lines() {
        collect_model(line, &mut model);
    }
    let tail_len = TAIL_BYTES.min(file.size);
    let tail = read_window(&mut handle, file.size - tail_len, tail_len)?;
    for line in tail.lines() {
        collect_model(line, &mut model);
    }
    Some(SessionMeta {
        id: header.id,
        title,
        cwd: header.cwd,
        file: file.path.to_string_lossy().into_owned(),
        timestamp,
        modified: file.modified,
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
        let head = format!(
            "{{\"type\":\"title\",\"title\":{title:?}}}\n{{\"type\":\"session\",\"id\":{id:?},\"timestamp\":\"2026-12-19T00:00:00Z\",\"cwd\":\"F:/demo\"}}\n{{\"type\":\"model_change\",\"model\":\"first/model\"}}\n"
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
            r#"{"version":7,"sessions":[{"id":"s","title":"","cwd":"F:/demo","file":"s.jsonl","timestamp":"t","modified":2,"size":10},{"id":"old","file":"old.jsonl","modified":1,"size":1}]}"#,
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
}
