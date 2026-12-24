//! 会话计划落盘：`app_data/plans/<safe_session_id>.md`，压缩后仍可恢复续做依据。

use std::path::{Path, PathBuf};

use crate::file_storage::atomic_write;
use crate::host::AppDirs;

fn safe_session_id(session_id: &str) -> Result<String, String> {
    if session_id.trim().is_empty() {
        return Err("会话 ID 为空，无法保存计划".into());
    }
    let mut safe = session_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect::<String>();
    let upper = safe.to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit());
    if reserved {
        safe.insert(0, '_');
    }
    Ok(safe)
}

pub fn plan_path(dirs: &AppDirs, session_id: &str) -> Result<PathBuf, String> {
    let safe = safe_session_id(session_id)?;
    Ok(dirs.data_dir().join("plans").join(format!("{safe}.md")))
}

fn write_plan_file(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建计划目录失败：{error}"))?;
    }
    atomic_write(path, content.as_bytes())
}

/// 保存计划正文；空内容视作删除（与 Tauri 端一致）。
pub fn save_plan(dirs: &AppDirs, session_id: &str, text: &str) -> Result<(), String> {
    let path = plan_path(dirs, session_id)?;
    if text.trim().is_empty() {
        return remove_plan(dirs, session_id);
    }
    write_plan_file(&path, text)
}

pub fn load_plan(dirs: &AppDirs, session_id: &str) -> Result<String, String> {
    let path = plan_path(dirs, session_id)?;
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(format!("读取计划失败：{error}")),
    }
}

pub fn remove_plan(dirs: &AppDirs, session_id: &str) -> Result<(), String> {
    let path = plan_path(dirs, session_id)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("删除计划失败：{error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(temp: &tempfile::TempDir) -> AppDirs {
        AppDirs::new(
            "plan-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        )
    }

    #[test]
    fn plan_round_trip_and_empty_deletes() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        save_plan(&dirs, "session/1", "## 实施计划\n1. A").unwrap();
        assert_eq!(
            load_plan(&dirs, "session/1").unwrap(),
            "## 实施计划\n1. A"
        );
        assert!(plan_path(&dirs, "session/1")
            .unwrap()
            .to_string_lossy()
            .contains("session_1.md"));
        save_plan(&dirs, "session/1", "   ").unwrap();
        assert!(load_plan(&dirs, "session/1").unwrap().is_empty());
    }

    #[test]
    fn empty_and_reserved_ids_are_safe() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        assert!(save_plan(&dirs, "  ", "x").is_err());
        let path = plan_path(&dirs, "CON").unwrap();
        assert_eq!(path.file_name().unwrap(), "_CON.md");
    }
}
