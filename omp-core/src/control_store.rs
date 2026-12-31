//! 控制层持久化：异步作业与回收站（逻辑删除）。

use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::file_storage;
use crate::host::AppDirs;

const JOBS_FILE: &str = "app-control-jobs.json";
const TRASH_FILE: &str = "app-control-trash.json";
const JOB_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const TRASH_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

static LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

fn load_json<T: for<'de> Deserialize<'de>>(dirs: &AppDirs, file: &str) -> Result<T, String>
where
    T: Default,
{
    let path = dirs.data_file(file);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => return Err(format!("读取控制数据失败 {file}: {error}")),
    };
    serde_json::from_str(&text).map_err(|error| format!("解析控制数据失败 {file}: {error}"))
}

fn save_json<T: Serialize>(dirs: &AppDirs, file: &str, value: &T) -> Result<(), String> {
    let path = dirs.data_file(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建控制数据目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(value)
        .map_err(|error| format!("序列化控制数据失败 {file}: {error}"))?;
    let result = if file == TRASH_FILE {
        file_storage::atomic_write_credential(&path, text.as_bytes())
    } else {
        file_storage::atomic_write(&path, text.as_bytes())
    };
    result.map_err(|error| format!("写入控制数据失败 {file}: {error}"))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct JobFile {
    #[serde(default)]
    jobs: Vec<JobRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub id: String,
    pub action: String,
    pub args: Value,
    #[serde(default)]
    pub tab_id: Option<String>,
    /// queued | running | succeeded | failed | cancelled
    pub status: String,
    pub created_at: i64,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
}

fn new_id(prefix: &str) -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{prefix}-{}-{seq}", now_ms())
}

fn prune_jobs(jobs: &mut Vec<JobRecord>, now: i64) {
    jobs.retain(|job| {
        job.finished_at
            .map(|finished| now - finished < JOB_RETENTION_MS)
            .unwrap_or(true)
    });
}

pub fn jobs_list(dirs: &AppDirs) -> Result<Vec<JobRecord>, String> {
    let _guard = lock();
    let mut file: JobFile = load_json(dirs, JOBS_FILE)?;
    prune_jobs(&mut file.jobs, now_ms());
    Ok(file.jobs)
}

pub fn job_get(dirs: &AppDirs, id: &str) -> Result<JobRecord, String> {
    jobs_list(dirs)?
        .into_iter()
        .find(|job| job.id == id)
        .ok_or_else(|| format!("作业不存在：{id}"))
}

pub fn job_create(
    dirs: &AppDirs,
    action: &str,
    args: &Value,
    tab_id: Option<&str>,
) -> Result<JobRecord, String> {
    let _guard = lock();
    let mut file: JobFile = load_json(dirs, JOBS_FILE)?;
    let now = now_ms();
    prune_jobs(&mut file.jobs, now);
    let job = JobRecord {
        id: new_id("job"),
        action: action.into(),
        args: crate::control::redact_value(args),
        tab_id: tab_id.map(str::to_owned),
        status: "queued".into(),
        created_at: now,
        started_at: None,
        finished_at: None,
        result: None,
        error: None,
    };
    file.jobs.push(job.clone());
    save_json(dirs, JOBS_FILE, &file)?;
    Ok(job)
}

pub fn job_update<F>(dirs: &AppDirs, id: &str, update: F) -> Result<JobRecord, String>
where
    F: FnOnce(&mut JobRecord),
{
    let _guard = lock();
    let mut file: JobFile = load_json(dirs, JOBS_FILE)?;
    let job = file
        .jobs
        .iter_mut()
        .find(|job| job.id == id)
        .ok_or_else(|| format!("作业不存在：{id}"))?;
    update(job);
    let result = job.clone();
    save_json(dirs, JOBS_FILE, &file)?;
    Ok(result)
}

pub fn job_finish(
    dirs: &AppDirs,
    id: &str,
    status: &str,
    result: Option<Value>,
    error: Option<String>,
) -> Result<JobRecord, String> {
    job_update(dirs, id, |job| {
        job.status = status.into();
        job.finished_at = Some(now_ms());
        job.result = result;
        job.error = error;
    })
}

/// 只允许取消尚未开始的排队作业。
pub fn job_cancel(dirs: &AppDirs, id: &str) -> Result<JobRecord, String> {
    let _guard = lock();
    let mut file: JobFile = load_json(dirs, JOBS_FILE)?;
    let job = file
        .jobs
        .iter_mut()
        .find(|job| job.id == id)
        .ok_or_else(|| format!("作业不存在：{id}"))?;
    if job.status != "queued" {
        return Err(format!("作业已开始或已结束，无法取消：{id}（{}）", job.status));
    }
    job.status = "cancelled".into();
    job.finished_at = Some(now_ms());
    let result = job.clone();
    save_json(dirs, JOBS_FILE, &file)?;
    Ok(result)
}

/// 应用重启后，上次遗留的排队/运行中作业标记为中断失败。
pub fn jobs_recover_interrupted(dirs: &AppDirs) -> Result<(), String> {
    let _guard = lock();
    let mut file: JobFile = load_json(dirs, JOBS_FILE)?;
    let mut changed = false;
    let now = now_ms();
    for job in &mut file.jobs {
        if job.status == "queued" || job.status == "running" {
            job.status = "failed".into();
            job.finished_at = Some(now);
            job.error = Some("应用已重启，作业中断".into());
            changed = true;
        }
    }
    prune_jobs(&mut file.jobs, now);
    if changed {
        save_json(dirs, JOBS_FILE, &file)?;
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct TrashFile {
    #[serde(default)]
    entries: Vec<TrashEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashEntry {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub saved_at: i64,
    pub expires_at: i64,
    /// 仅恢复时在内部使用；对外列表与结果永远不返回该字段。
    #[serde(default)]
    pub payload: Value,
}

fn prune_trash(entries: &mut Vec<TrashEntry>, now: i64) {
    entries.retain(|entry| entry.expires_at > now);
}

pub fn trash_push(
    dirs: &AppDirs,
    kind: &str,
    name: &str,
    payload: Value,
) -> Result<TrashEntry, String> {
    let _guard = lock();
    let mut file: TrashFile = load_json(dirs, TRASH_FILE)?;
    let now = now_ms();
    prune_trash(&mut file.entries, now);
    let entry = TrashEntry {
        id: new_id("trash"),
        kind: kind.into(),
        name: name.into(),
        saved_at: now,
        expires_at: now + TRASH_RETENTION_MS,
        payload,
    };
    file.entries.push(entry.clone());
    save_json(dirs, TRASH_FILE, &file)?;
    Ok(entry)
}

/// 对外展示的回收站条目（不含 payload）。
pub fn trash_list(dirs: &AppDirs) -> Result<Vec<Value>, String> {
    let _guard = lock();
    let mut file: TrashFile = load_json(dirs, TRASH_FILE)?;
    let now = now_ms();
    let before = file.entries.len();
    prune_trash(&mut file.entries, now);
    if file.entries.len() != before {
        save_json(dirs, TRASH_FILE, &file)?;
    }
    Ok(file
        .entries
        .iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "kind": entry.kind,
                "name": entry.name,
                "savedAt": entry.saved_at,
                "expiresAt": entry.expires_at,
            })
        })
        .collect())
}

pub fn trash_take(dirs: &AppDirs, id: &str) -> Result<TrashEntry, String> {
    let _guard = lock();
    let mut file: TrashFile = load_json(dirs, TRASH_FILE)?;
    let now = now_ms();
    prune_trash(&mut file.entries, now);
    let index = file
        .entries
        .iter()
        .position(|entry| entry.id == id)
        .ok_or_else(|| format!("回收站条目不存在或已过期：{id}"))?;
    let entry = file.entries.remove(index);
    save_json(dirs, TRASH_FILE, &file)?;
    Ok(entry)
}

pub fn trash_purge(dirs: &AppDirs, id: &str) -> Result<(), String> {
    let _guard = lock();
    let mut file: TrashFile = load_json(dirs, TRASH_FILE)?;
    let now = now_ms();
    prune_trash(&mut file.entries, now);
    let before = file.entries.len();
    file.entries.retain(|entry| entry.id != id);
    if file.entries.len() == before {
        return Err(format!("回收站条目不存在或已过期：{id}"));
    }
    save_json(dirs, TRASH_FILE, &file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn dirs(root: &std::path::Path) -> AppDirs {
        AppDirs::new(
            "test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(root.join("home")),
        )
    }

    #[test]
    fn 作业创建排队取消并拒绝取消运行中() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let job = job_create(&dirs, "sessions.active.send", &json!({"message": "hi", "apiKey": "x"}), Some("tab-1")).unwrap();
        assert_eq!(job.status, "queued");
        assert_eq!(job.args["apiKey"], "[REDACTED]");
        let cancelled = job_cancel(&dirs, &job.id).unwrap();
        assert_eq!(cancelled.status, "cancelled");
        let second = job_create(&dirs, "flows.run_entry", &json!({"kind": "skill", "id": "a"}), None).unwrap();
        job_update(&dirs, &second.id, |item| item.status = "running".into()).unwrap();
        assert!(job_cancel(&dirs, &second.id).is_err());
        job_finish(&dirs, &second.id, "succeeded", Some(json!({"tabId": "t"})), None).unwrap();
        assert_eq!(job_get(&dirs, &second.id).unwrap().status, "succeeded");
    }

    #[test]
    fn 回收站只列出元数据并可取出恢复() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let entry = trash_push(&dirs, "provider", "p1", json!({"apiKey": "secret"})).unwrap();
        let listed = trash_list(&dirs).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].get("payload").is_none());
        assert!(!listed[0].to_string().contains("secret"));
        let taken = trash_take(&dirs, &entry.id).unwrap();
        assert_eq!(taken.payload["apiKey"], "secret");
        assert!(trash_list(&dirs).unwrap().is_empty());
    }
}
