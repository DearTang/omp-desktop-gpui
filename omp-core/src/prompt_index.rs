//! 历史问题索引：扫描 omp 会话文件，抽出「用户提问」条目并按会话缓存。
//!
//! 缓存落在 `<omp 目录>/.ompdesktop/prompts-index.json`，按会话文件的大小与修改时间增量更新。

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::host::AppDirs;

/// 单条历史问题。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptEntry {
    pub session_id: String,
    /// 毫秒时间戳；取不到为 0。
    pub timestamp: i64,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Cache {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, CachedSession>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct CachedSession {
    #[serde(default)]
    size: u64,
    #[serde(default)]
    modified: i64,
    #[serde(default)]
    prompts: Vec<PromptEntry>,
}

const VERSION: u32 = 1;
/// 单条提问保留上限；超长的整段输入不塞进索引。
const PROMPT_LIMIT: usize = 2000;

fn cache_path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/prompts-index.json"))
}

/// 重建（增量）索引并返回全部条目，按时间新到旧。
pub fn list_prompts(dirs: &AppDirs) -> Result<Vec<PromptEntry>, String> {
    let path = cache_path(dirs)?;
    let mut cache: Cache = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(|cache: &Cache| cache.version == VERSION)
        .unwrap_or_default();
    cache.version = VERSION;
    let root = dirs.omp_dir()?.join("sessions");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut seen = Vec::new();
    for bucket in fs::read_dir(&root)
        .map_err(|error| format!("读取会话目录失败：{}：{error}", root.display()))?
        .flatten()
    {
        if !bucket.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(bucket.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let size = metadata.len();
            let modified = modified_ms(&metadata);
            let key = path.to_string_lossy().into_owned();
            seen.push(key.clone());
            if cache
                .entries
                .get(&key)
                .is_some_and(|cached| cached.size == size && cached.modified == modified)
            {
                continue;
            }
            let prompts = read_prompts(&path);
            cache.entries.insert(
                key,
                CachedSession {
                    size,
                    modified,
                    prompts,
                },
            );
        }
    }
    cache.entries.retain(|key, _| seen.contains(key));
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string(&cache) {
        let _ = fs::write(&path, text);
    }
    let mut entries: Vec<PromptEntry> = cache
        .entries
        .into_values()
        .flat_map(|session| session.prompts)
        .collect();
    entries.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    Ok(entries)
}

fn modified_ms(metadata: &fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

/// 从一个会话文件里抽出用户提问；只读需要的行，长文件按行流式读。
fn read_prompts(path: &Path) -> Vec<PromptEntry> {
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file);
    let mut session_id = String::new();
    let mut prompts = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        if session_id.is_empty() && value.get("type").and_then(|v| v.as_str()) == Some("session") {
            session_id = value
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            continue;
        }
        let kind = value
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let message = value.get("message").unwrap_or(&value);
        if !matches!(kind, "message" | "message_start" | "message_end" | "prompt") {
            if message.get("role").and_then(|v| v.as_str()) != Some("user") {
                continue;
            }
        }
        if message.get("role").and_then(|v| v.as_str()) != Some("user") {
            continue;
        }
        let text = content_text(message.get("content"));
        if text.trim().is_empty() {
            continue;
        }
        let timestamp = value
            .get("timestamp")
            .or_else(|| message.get("timestamp"))
            .and_then(|v| v.as_i64())
            .unwrap_or_default();
        prompts.push(PromptEntry {
            session_id: session_id.clone(),
            timestamp,
            text: text.chars().take(PROMPT_LIMIT).collect(),
        });
    }
    // 老文件里没有 session 头时退回文件名里的 id。
    if session_id.is_empty() {
        let name = path
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        for prompt in &mut prompts {
            prompt.session_id = name.clone();
        }
    }
    prompts
}

fn content_text(content: Option<&serde_json::Value>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    let Some(parts) = content.as_array() else {
        return String::new();
    };
    let mut out = String::new();
    for part in parts {
        if part.get("type").and_then(|v| v.as_str()) == Some("text") {
            if let Some(text) = part.get("text").and_then(|v| v.as_str()) {
                out.push_str(text);
            }
        }
    }
    out
}

/// 供会话恢复定位用：把 `SeekFrom` 版本暴露给需要按偏移读取的调用方。
pub fn read_window(file: &mut fs::File, start: u64, len: u64) -> Option<String> {
    if len == 0 {
        return None;
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(len).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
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

    fn write_session(root: &Path, name: &str, body: &str) -> PathBuf {
        let dir = root.join("bucket");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn extracts_user_prompts_with_session_id() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let sessions = dirs.omp_dir().unwrap().join("sessions");
        write_session(
            &sessions,
            "a.jsonl",
            concat!(
                "{\"type\":\"session\",\"id\":\"s1\"}\n",
                "{\"type\":\"message\",\"timestamp\":100,\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"第一个问题\"}]}}\n",
                "{\"type\":\"message\",\"timestamp\":200,\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"回答\"}]}}\n",
                "{\"type\":\"message\",\"timestamp\":300,\"message\":{\"role\":\"user\",\"content\":\"第二个问题\"}}\n"
            ),
        );
        let prompts = list_prompts(&dirs).unwrap();
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[0].text, "第二个问题");
        assert_eq!(prompts[0].timestamp, 300);
        assert_eq!(prompts[1].session_id, "s1");
    }

    #[test]
    fn cache_is_reused_and_updated_on_change() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        let sessions = dirs.omp_dir().unwrap().join("sessions");
        let path = write_session(
            &sessions,
            "b.jsonl",
            "{\"type\":\"session\",\"id\":\"s2\"}\n{\"type\":\"message\",\"timestamp\":1,\"message\":{\"role\":\"user\",\"content\":\"旧\"}}\n",
        );
        assert_eq!(list_prompts(&dirs).unwrap().len(), 1);
        assert!(cache_path(&dirs).unwrap().is_file());
        fs::write(
            &path,
            "{\"type\":\"session\",\"id\":\"s2\"}\n{\"type\":\"message\",\"timestamp\":2,\"message\":{\"role\":\"user\",\"content\":\"新\"}}\n{\"type\":\"message\",\"timestamp\":3,\"message\":{\"role\":\"user\",\"content\":\"再来一个\"}}\n",
        )
        .unwrap();
        let prompts = list_prompts(&dirs).unwrap();
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[0].text, "再来一个");
    }

    #[test]
    fn missing_sessions_dir_is_empty() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(list_prompts(&dirs).unwrap().is_empty());
    }
}
