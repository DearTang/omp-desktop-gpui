//! 会话运行结果持久化：发送、接收、运行、完成、失败、停止与异常退出分开记录。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::file_storage::atomic_write;
use crate::host::AppDirs;
use crate::lock_util::lock;

const VERSION: u32 = 1;
static STORE_LOCK: LazyLock<std::sync::Mutex<()>> = LazyLock::new(|| std::sync::Mutex::new(()));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunPhase {
    Sent,
    Accepted,
    Running,
    Done,
    Failed,
    Stopped,
    Crashed,
}

impl RunPhase {
    fn terminal(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Failed | Self::Stopped | Self::Crashed
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub phase: RunPhase,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub code: u32,
    pub updated_at: i64,
    #[serde(default)]
    pub seen_at: Option<i64>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunStateStore {
    #[serde(default)]
    pub records: BTreeMap<String, RunRecord>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/session-run-state.json"))
}

impl RunStateStore {
    pub fn load(dirs: &AppDirs) -> Result<Self, String> {
        let text = match fs::read_to_string(path(dirs)?) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => return Err(format!("读取会话运行状态失败：{error}")),
        };
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| format!("解析会话运行状态失败：{error}"))?;
        let root = value
            .as_object()
            .ok_or("会话运行状态顶层必须是 JSON 对象")?;
        if root.get("version").and_then(Value::as_u64) != Some(VERSION as u64) {
            return Err("会话运行状态版本缺失或不受支持".into());
        }
        if !root.get("records").is_some_and(Value::is_object) {
            return Err("会话运行状态 records 必须是 JSON 对象".into());
        }
        serde_json::from_value(value).map_err(|error| format!("解析会话运行状态失败：{error}"))
    }

    pub fn save(&self, dirs: &AppDirs) -> Result<(), String> {
        crate::app_state::ensure_writable(dirs)?;
        let _guard = lock(&STORE_LOCK);
        let path = path(dirs)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建运行状态目录失败：{error}"))?;
        }
        let mut root =
            serde_json::to_value(self).map_err(|error| format!("序列化运行状态失败：{error}"))?;
        let object = root.as_object_mut().ok_or("运行状态必须是对象")?;
        object.insert("version".into(), Value::from(VERSION));
        let text = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
        atomic_write(&path, text.as_bytes())
            .map_err(|error| format!("写入会话运行状态失败：{error}"))
    }

    pub fn transition(
        &mut self,
        id: &str,
        phase: RunPhase,
        reason: &str,
        code: u32,
        now: i64,
    ) -> bool {
        if let Some(old) = self.records.get(id) {
            if old.updated_at > now {
                return false;
            }
            if old.phase == phase {
                return false;
            }
            if old.phase.terminal() {
                return false;
            }
            if !phase.terminal() {
                let order = |phase: RunPhase| match phase {
                    RunPhase::Sent => 0,
                    RunPhase::Accepted => 1,
                    RunPhase::Running => 2,
                    _ => 3,
                };
                if order(phase) <= order(old.phase) {
                    return false;
                }
            }
        }
        let seen_at = self.records.get(id).and_then(|record| record.seen_at);
        let extra = self
            .records
            .get(id)
            .map(|record| record.extra.clone())
            .unwrap_or_default();
        self.records.insert(
            id.to_owned(),
            RunRecord {
                phase,
                reason: reason.to_owned(),
                code,
                updated_at: now,
                seen_at,
                extra,
            },
        );
        true
    }

    pub fn mark_seen(&mut self, id: &str, now: i64) -> bool {
        let Some(record) = self.records.get_mut(id) else {
            return false;
        };
        if record.updated_at > now {
            return false;
        }
        if record.seen_at.is_some_and(|seen| seen >= now) {
            return false;
        }
        record.seen_at = Some(now);
        true
    }

    /// The UI owns failure expiry; this only applies the viewed watermark.
    pub fn visible_failure(&self, id: &str) -> Option<&RunRecord> {
        self.records.get(id).filter(|record| {
            record.phase == RunPhase::Failed
                && record.seen_at.is_none_or(|seen| record.updated_at > seen)
        })
    }

    /// `files` contains session file paths; plain ids are also accepted for in-memory callers.
    /// A present but unreadable session is treated the same as a missing one after restart.
    pub fn reconcile(&mut self, live_ids: &[String], now: i64) -> Vec<String> {
        let mut live = BTreeMap::new();
        for file in live_ids {
            let path = Path::new(file);
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(file);
            let readable = path
                .parent()
                .is_none_or(|parent| parent.as_os_str().is_empty())
                || fs::File::open(path).is_ok();
            let any_readable = live.insert(id, readable).unwrap_or(false) || readable;
            live.insert(id, any_readable);
        }
        let mut changed = Vec::new();
        for (id, record) in &mut self.records {
            if !record.phase.terminal() && !live.get(id.as_str()).copied().unwrap_or(false) {
                record.phase = RunPhase::Crashed;
                record.reason = "应用退出时会话尚未结束".into();
                record.updated_at = now;
                changed.push(id.clone());
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(temp: &std::path::Path) -> AppDirs {
        AppDirs::new(
            "run-state-test",
            temp.join("data"),
            temp.join("config"),
            temp.join("local"),
            Some(temp.to_path_buf()),
        )
    }

    #[test]
    fn transitions_are_idempotent_and_terminal() {
        let mut store = RunStateStore::default();
        assert!(store.transition("a", RunPhase::Sent, "", 0, 1));
        assert!(store.transition("a", RunPhase::Accepted, "", 0, 2));
        assert!(!store.transition("a", RunPhase::Accepted, "", 0, 3));
        assert!(!store.transition("a", RunPhase::Sent, "duplicate", 1, 3));
        assert!(store.transition("a", RunPhase::Running, "", 0, 3));
        assert!(store.transition("a", RunPhase::Failed, "boom", 500, 4));
        assert!(!store.transition("a", RunPhase::Done, "", 0, 5));
        assert!(!store.transition("a", RunPhase::Failed, "duplicate", 0, 5));
        assert!(store.visible_failure("a").is_some());
        assert!(store.mark_seen("a", 6));
        assert!(!store.mark_seen("a", 5));
        assert!(store.visible_failure("a").is_none());
        assert!(store.transition("b", RunPhase::Running, "", 0, 1));
        assert!(store.transition("b", RunPhase::Failed, "boom", 1, 7));
        assert!(store.visible_failure("b").is_some());
        assert!(!store.mark_seen("b", 6));
        assert!(store.mark_seen("b", 7));
        assert!(store.visible_failure("b").is_none());
        assert!(!store.mark_seen("missing", 7));
    }

    #[test]
    fn reconcile_marks_missing_and_unreadable_files_only() {
        let mut store = RunStateStore::default();
        store.transition("a", RunPhase::Running, "", 0, 1);
        store.transition("b", RunPhase::Done, "", 0, 1);
        store.transition("c", RunPhase::Sent, "", 0, 1);
        let temp = tempfile::tempdir().unwrap();
        let sessions = temp.path().join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::write(sessions.join("b.jsonl"), "").unwrap();
        fs::create_dir(sessions.join("c.jsonl")).unwrap();
        let files = vec![
            sessions.join("b.jsonl").display().to_string(),
            sessions.join("c.jsonl").display().to_string(),
            sessions.join("b.jsonl").display().to_string(),
        ];
        assert_eq!(store.reconcile(&files, 2), vec!["a", "c"]);
        assert_eq!(store.records["a"].phase, RunPhase::Crashed);
        assert_eq!(store.records["c"].phase, RunPhase::Crashed);
        assert_eq!(store.records["b"].phase, RunPhase::Done);
        assert_eq!(store.reconcile(&files, 3), Vec::<String>::new());
    }

    #[test]
    fn save_preserves_unknown_fields_and_rejects_corruption() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "run-state-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(crate::app_state::initialize(&dirs));
        let path = path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"version":1,"records":{"a":{"phase":"failed","reason":"x","code":0,"updatedAt":1,"future":7}},"futureTop":9}"#).unwrap();
        let store = RunStateStore::load(&dirs).unwrap();
        assert_eq!(store.extra["futureTop"], 9);
        assert_eq!(store.records["a"].extra["future"], 7);
        store.save(&dirs).unwrap();
        let value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["futureTop"], 9);
        assert_eq!(value["records"]["a"]["future"], 7);
        fs::write(&path, "{broken").unwrap();
        assert!(RunStateStore::load(&dirs).is_err());
        fs::write(&path, r#"{"version":2,"records":{}}"#).unwrap();
        assert!(RunStateStore::load(&dirs).is_err());
        fs::write(&path, r#"{"version":1,"records":[]}"#).unwrap();
        assert!(RunStateStore::load(&dirs).is_err());
        crate::app_state::release_writer(&dirs);
    }

    #[test]
    fn restart_restores_failure_and_seen_watermark() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(crate::app_state::initialize(&dirs));
        let mut store = RunStateStore::default();
        store.transition("a", RunPhase::Sent, "", 0, 1);
        assert!(store.transition("a", RunPhase::Failed, "boom", 7, 2));
        assert!(store.mark_seen("a", 3));
        assert!(store.transition("b", RunPhase::Running, "", 0, 1));
        store.save(&dirs).unwrap();
        drop(store);

        let mut restored = RunStateStore::load(&dirs).unwrap();
        assert_eq!(restored.records["a"].code, 7);
        assert!(restored.visible_failure("a").is_none());
        assert_eq!(restored.reconcile(&["a".into()], 4), vec!["b"]);
        assert_eq!(restored.records["b"].phase, RunPhase::Crashed);
        restored.save(&dirs).unwrap();
        let restarted = RunStateStore::load(&dirs).unwrap();
        assert_eq!(restarted.records["a"].code, 7);
        assert_eq!(restarted.records["b"].phase, RunPhase::Crashed);
        crate::app_state::release_writer(&dirs);
    }

    #[test]
    fn save_requires_shared_writer() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(crate::app_state::initialize(&dirs));
        crate::app_state::release_writer(&dirs);
        assert!(RunStateStore::default().save(&dirs).is_err());
    }
}
