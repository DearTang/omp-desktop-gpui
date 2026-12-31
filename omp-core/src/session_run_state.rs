//! 会话运行结果持久化：发送、接收、运行、完成、失败、停止与异常退出分开记录。

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::file_storage::atomic_write;
use crate::host::AppDirs;
use crate::lock_util::lock;

const VERSION: u32 = 1;
/// 未查看的失败/崩溃记录保留 24 小时（对齐 Tauri FAILURE_TTL_MS）。
pub const FAILURE_TTL_MS: i64 = 86_400_000;
/// 上次未正常结束的会话原因标记（对齐 Tauri INTERRUPTED_REASON）。
pub const INTERRUPTED_REASON: &str = "@interrupted";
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

    /// 新回合开始：覆盖旧回合（含终态）记录并清掉已读水位。
    pub fn start_run(&mut self, id: &str, now: i64) -> bool {
        let extra = self
            .records
            .get(id)
            .map(|record| record.extra.clone())
            .unwrap_or_default();
        self.records.insert(
            id.to_owned(),
            RunRecord {
                phase: RunPhase::Sent,
                reason: String::new(),
                code: 0,
                updated_at: now,
                seen_at: None,
                extra,
            },
        );
        true
    }

    /// 失败/崩溃、未查看且在 24h TTL 内：侧栏红点与启动弹窗异常段同源判定。
    pub fn is_abnormal(&self, id: &str, now: i64) -> bool {
        self.records.get(id).is_some_and(|record| {
            matches!(record.phase, RunPhase::Failed | RunPhase::Crashed)
                && record.seen_at.is_none_or(|seen| record.updated_at > seen)
                && now.saturating_sub(record.updated_at) <= FAILURE_TTL_MS
        })
    }

    /// 清掉超过 TTL 的失败/崩溃记录。
    pub fn prune_expired(&mut self, now: i64) -> bool {
        let before = self.records.len();
        self.records.retain(|_, record| {
            !matches!(record.phase, RunPhase::Failed | RunPhase::Crashed)
                || now.saturating_sub(record.updated_at) <= FAILURE_TTL_MS
        });
        self.records.len() != before
    }

    /// 未结束记录的 id 列表（供启动时尾部探测）。
    pub fn unfinished_ids(&self) -> Vec<String> {
        self.records
            .iter()
            .filter(|(_, record)| !record.phase.terminal())
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// 该会话是否有一条未结束（非终态）的运行记录。
    pub fn is_unfinished(&self, id: &str) -> bool {
        self.records
            .get(id)
            .is_some_and(|record| !record.phase.terminal())
    }

    /// 临时会话 id → 真实会话 id 迁移运行状态。
    pub fn rekey(&mut self, old: &str, new: &str) -> bool {
        if old == new {
            return false;
        }
        let Some(record) = self.records.remove(old) else {
            return false;
        };
        let keep_new = self
            .records
            .get(new)
            .is_some_and(|existing| existing.updated_at >= record.updated_at);
        if !keep_new {
            self.records.insert(new.to_owned(), record);
        }
        true
    }

    /// `files` contains session file paths; plain ids are also accepted for in-memory callers.
    /// A present but unreadable session is treated the same as a missing one after restart.
    pub fn reconcile(&mut self, live_ids: &[String], now: i64) -> Vec<String> {
        let mut live = BTreeMap::new();
        for file in live_ids {
            let path = Path::new(file);
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(file);
            // 真实会话文件名是 `<timestamp>_<id>.jsonl`：key 必须取会话 id，否则与 records 键对不上。
            let id = if name.ends_with(".jsonl") && name.contains('_') {
                name.rsplit('_')
                    .next()
                    .and_then(|tail| tail.strip_suffix(".jsonl"))
                    .filter(|id| !id.is_empty())
                    .unwrap_or(name)
            } else {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or(file)
            };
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
                record.reason = INTERRUPTED_REASON.into();
                record.updated_at = now;
                changed.push(id.clone());
            }
        }
        changed
    }
}

/// 会话文件尾部探测（对齐 Tauri `get_session_tail_state`）：从 4KB 起翻倍至 1MB，
/// 找最后一条 `type == "message"` 记录。`Some(true)` = 未收尾（user/toolResult 结尾或
/// assistant 无终止 stopReason），`Some(false)` = 已收尾，`None` = 窗口内无消息记录。
pub fn tail_incomplete(path: &Path) -> Option<bool> {
    const START_WINDOW: u64 = 4096;
    const MAX_WINDOW: u64 = 1024 * 1024;
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut window = START_WINDOW;
    loop {
        let start = len.saturating_sub(window);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut buf = vec![0u8; (len - start) as usize];
        file.read_exact(&mut buf).ok()?;
        let text = String::from_utf8_lossy(&buf);
        let mut lines: Vec<&str> = text.lines().collect();
        // 窗口起点落在行中间时，首行是残缺行，不能当作消息判定。
        if start > 0 && !lines.is_empty() {
            lines.remove(0);
        }
        for line in lines.iter().rev() {
            if let Some(incomplete) = message_line_incomplete(line) {
                return Some(incomplete);
            }
        }
        if start == 0 || window >= MAX_WINDOW {
            return None;
        }
        window = (window * 2).min(MAX_WINDOW);
    }
}

fn message_line_incomplete(line: &str) -> Option<bool> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    if value.get("type").and_then(Value::as_str) != Some("message") {
        return None;
    }
    let message = value.get("message").unwrap_or(&value);
    let role = message.get("role").and_then(Value::as_str)?;
    match role {
        "user" | "toolResult" | "tool_result" => Some(true),
        "assistant" => {
            let stop = message
                .get("stopReason")
                .or_else(|| message.get("stop_reason"))
                .and_then(Value::as_str);
            Some(!matches!(
                stop,
                Some("stop" | "aborted" | "error" | "length" | "content_filter" | "max_tokens")
            ))
        }
        _ => Some(false),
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
    fn reconcile_recognizes_timestamp_prefixed_session_files() {
        let mut store = RunStateStore::default();
        store.transition("real-5", RunPhase::Running, "", 0, 1);
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("2026-12-20T02-59-00-000Z_real-5.jsonl");
        fs::write(&file, "").unwrap();
        let files = vec![file.display().to_string()];
        assert_eq!(store.reconcile(&files, 2), Vec::<String>::new());
        assert_eq!(store.records["real-5"].phase, RunPhase::Running);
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
        assert_eq!(restarted.records["b"].reason, INTERRUPTED_REASON);
        crate::app_state::release_writer(&dirs);
    }

    #[test]
    fn tail_probe_reports_incomplete_and_complete_messages() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("s.jsonl");
        fs::write(&file, "").unwrap();
        assert_eq!(tail_incomplete(&file), None);
        fs::write(
            &file,
            "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"stop\"}}\n",
        )
        .unwrap();
        assert_eq!(tail_incomplete(&file), Some(false));
        fs::write(
            &file,
            "{\"type\":\"message\",\"message\":{\"role\":\"user\"}}\n",
        )
        .unwrap();
        assert_eq!(tail_incomplete(&file), Some(true));
        fs::write(
            &file,
            "{\"type\":\"message\",\"message\":{\"role\":\"assistant\"}}\n",
        )
        .unwrap();
        assert_eq!(tail_incomplete(&file), Some(true));
        // 超过 4KB 的头部噪声不影响尾部消息识别。
        let mut content = String::from("{\"type\":\"other\",\"pad\":\"");
        content.push_str(&"x".repeat(5000));
        content.push_str("\"}\n");
        content.push_str(
            "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"end_turn\"}}\n",
        );
        fs::write(&file, content).unwrap();
        assert_eq!(tail_incomplete(&file), Some(true));
    }

    #[test]
    fn ttl_rekey_and_start_run() {
        let mut store = RunStateStore::default();
        assert!(store.start_run("a", 10));
        assert!(store.transition("a", RunPhase::Failed, "boom", 0, 20));
        assert!(store.is_abnormal("a", 30));
        assert!(!store.is_abnormal("a", 20 + FAILURE_TTL_MS + 1));
        assert!(store.prune_expired(20 + FAILURE_TTL_MS + 1));
        assert!(!store.records.contains_key("a"));
        assert!(store.start_run("b", 10));
        assert!(store.transition("b", RunPhase::Running, "", 0, 11));
        assert!(store.rekey("b", "real"));
        assert!(!store.records.contains_key("b"));
        assert_eq!(store.records["real"].phase, RunPhase::Running);
        // 新回合覆盖终态并清掉已读水位。
        store.start_run("c", 10);
        store.transition("c", RunPhase::Failed, "boom", 0, 11);
        store.mark_seen("c", 12);
        assert!(!store.is_abnormal("c", 13));
        store.start_run("c", 14);
        assert_eq!(store.records["c"].phase, RunPhase::Sent);
        assert!(store.records["c"].seen_at.is_none());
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
