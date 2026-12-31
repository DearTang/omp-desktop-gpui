//! 应用控制接口设置、状态查询与审计日志（对应 Tauri `app_actions` 命令）。

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::file_storage;
use crate::host::AppDirs;
use crate::lock_util::lock;

static CONTROL_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppControlSettings {
    pub enabled: bool,
    pub write_enabled: bool,
    pub admin_enabled: bool,
}

impl Default for AppControlSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            write_enabled: true,
            admin_enabled: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStateStatus {
    pub dir: String,
    pub read_only: bool,
    pub schema_version: u32,
    pub lock_pid: Option<u32>,
    pub last_error: Option<String>,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub ts: i64,
    pub tab_id: String,
    pub action: String,
    pub risk: String,
    pub outcome: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub args: Option<Value>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

fn settings_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("app-control.json")
}

fn audit_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("app-control-audit.jsonl")
}

pub fn settings_get(dirs: &AppDirs) -> Result<AppControlSettings, String> {
    let path = settings_path(dirs);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AppControlSettings::default())
        }
        Err(error) => return Err(format!("读取应用控制设置失败：{error}")),
    };
    serde_json::from_str(&text).map_err(|error| format!("解析应用控制设置失败：{error}"))
}

pub fn settings_set(
    dirs: &AppDirs,
    settings: AppControlSettings,
) -> Result<AppControlSettings, String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONTROL_LOCK);
    let path = settings_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建应用控制设置目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(&settings)
        .map_err(|error| format!("序列化应用控制设置失败：{error}"))?;
    file_storage::atomic_write(&path, text.as_bytes())
        .map_err(|error| format!("保存应用控制设置失败：{error}"))?;
    Ok(settings)
}

pub fn state_status(dirs: &AppDirs) -> Result<AppStateStatus, String> {
    let dir = crate::app_state::state_dir(dirs)?;
    let files = crate::app_state::DOMAINS
        .iter()
        .filter_map(|domain| crate::app_state::domain_path(dirs, domain).ok())
        .filter(|path| path.is_file())
        .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().to_string()))
        .collect();
    Ok(AppStateStatus {
        read_only: crate::app_state::is_read_only(dirs),
        dir: dir.display().to_string(),
        schema_version: 1,
        lock_pid: None,
        last_error: None,
        files,
    })
}

const AUDIT_MAX_BYTES: u64 = 4 * 1024 * 1024;
const AUDIT_KEEP_LINES: usize = 1000;

pub fn append_audit(dirs: &AppDirs, entry: AuditEntry) -> Result<(), String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONTROL_LOCK);
    let path = audit_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建应用审计目录失败：{error}"))?;
    }
    // 追加写而不是整文件重写：控制作业轮询会频繁写审计，整文件读写是 O(n²)。
    if std::fs::metadata(&path)
        .map(|meta| meta.len() > AUDIT_MAX_BYTES)
        .unwrap_or(false)
    {
        if let Ok(existing) = std::fs::read_to_string(&path) {
            let kept: Vec<&str> = existing.lines().rev().take(AUDIT_KEEP_LINES).collect();
            let mut text: String = kept.into_iter().rev().collect::<Vec<_>>().join("\n");
            if !text.is_empty() {
                text.push('\n');
            }
            let _ = file_storage::atomic_write(&path, text.as_bytes());
        }
    }
    let line = serde_json::to_string(&entry)
        .map_err(|error| format!("序列化应用审计记录失败：{error}"))?;
    use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| format!("打开应用审计日志失败：{error}"))?;
    // 上次写入中断或外部截断可能让文件尾缺换行：先补一个，否则新记录会拼在残行后一起解析失败。
    if file.metadata().map(|meta| meta.len() > 0).unwrap_or(false) {
        let mut last = [0u8; 1];
        if file.seek(SeekFrom::End(-1)).is_ok()
            && file.read_exact(&mut last).is_ok()
            && last[0] != b'\n'
        {
            let _ = file.write_all(b"\n");
        }
    }
    writeln!(file, "{line}").map_err(|error| format!("保存应用审计记录失败：{error}"))
}

pub fn audit_tail(dirs: &AppDirs, limit: usize) -> Result<Vec<AuditEntry>, String> {
    let path = audit_path(dirs);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取应用审计日志失败：{error}")),
    };
    let mut entries: Vec<AuditEntry> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<AuditEntry>(line).ok())
        .collect();
    let limit = limit.min(500);
    if entries.len() > limit {
        entries.drain(..entries.len() - limit);
    }
    Ok(entries)
}

pub fn audit_clear(dirs: &AppDirs) -> Result<(), String> {
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CONTROL_LOCK);
    let path = audit_path(dirs);
    if path.is_file() {
        file_storage::atomic_write(&path, b"")
            .map_err(|error| format!("清空应用审计日志失败：{error}"))?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn dirs(root: &std::path::Path) -> AppDirs {
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        let dirs = AppDirs::new(
            "app-control-test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(home),
        );
        assert!(crate::app_state::initialize(&dirs));
        dirs
    }

    #[test]
    fn settings_defaults_and_roundtrip() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert_eq!(settings_get(&dirs).unwrap(), AppControlSettings::default());
        let next = AppControlSettings {
            enabled: true,
            write_enabled: false,
            admin_enabled: true,
        };
        assert_eq!(settings_set(&dirs, next.clone()).unwrap(), next);
        assert_eq!(settings_get(&dirs).unwrap(), next);
    }

    #[test]
    fn audit_tail_respects_limit_and_clear() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(audit_tail(&dirs, 30).unwrap().is_empty());
        for index in 0..5 {
            append_audit(
                &dirs,
                AuditEntry {
                    ts: index,
                    tab_id: "tab".into(),
                    action: format!("act-{index}"),
                    risk: "low".into(),
                    outcome: "ok".into(),
                    error: None,
                    args: None,
                    duration_ms: Some(1),
                },
            )
            .unwrap();
        }
        let tail = audit_tail(&dirs, 2).unwrap();
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[0].action, "act-3");
        assert_eq!(tail[1].action, "act-4");
        audit_clear(&dirs).unwrap();
        assert!(audit_tail(&dirs, 30).unwrap().is_empty());
    }

    #[test]
    fn append_audit_repairs_missing_trailing_newline() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let first = AuditEntry {
            ts: 1,
            tab_id: "tab".into(),
            action: "first".into(),
            risk: "low".into(),
            outcome: "ok".into(),
            error: None,
            args: None,
            duration_ms: Some(1),
        };
        let path = audit_path(&dirs);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // 模拟写入中断留下的无换行尾行。
        std::fs::write(&path, serde_json::to_string(&first).unwrap()).unwrap();
        append_audit(
            &dirs,
            AuditEntry {
                ts: 2,
                tab_id: "tab".into(),
                action: "second".into(),
                risk: "low".into(),
                outcome: "ok".into(),
                error: None,
                args: None,
                duration_ms: Some(1),
            },
        )
        .unwrap();
        let tail = audit_tail(&dirs, 10).unwrap();
        assert_eq!(
            tail.iter().map(|entry| entry.action.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
    }

    #[test]
    fn state_status_reports_dirs_and_domain_files() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let status = state_status(&dirs).unwrap();
        assert_eq!(status.schema_version, 1);
        assert!(status.dir.contains("ompdesktop"));
        assert!(status.files.is_empty());
        crate::app_state::write_data(&dirs, "settings", serde_json::json!({})).unwrap();
        let status = state_status(&dirs).unwrap();
        assert!(status.files.iter().any(|file| file == "settings.json"));
    }
}
