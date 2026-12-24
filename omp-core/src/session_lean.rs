//! 桌面会话级简洁模式标记，格式与 Tauri `session-lean.json` 兼容。

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::Value;

use crate::file_storage::atomic_write;
use crate::host::AppDirs;
use crate::lock_util::lock;

const VERSION: u32 = 1;
static STORE_LOCK: LazyLock<std::sync::Mutex<()>> = LazyLock::new(|| std::sync::Mutex::new(()));

fn path(dirs: &AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop/session-lean.json"))
}

fn read_at(path: &std::path::Path) -> Result<HashSet<String>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(error) => return Err(format!("读取简洁模式标记失败：{error}")),
    };
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("解析简洁模式标记失败：{error}"))?;
    value
        .get("ids")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .ok_or_else(|| "简洁模式标记的 ids 必须是数组".into())
}

fn write_at(path: &std::path::Path, ids: &HashSet<String>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建标记目录失败：{error}"))?;
    }
    let mut ids: Vec<_> = ids.iter().cloned().collect();
    ids.sort();
    let text = serde_json::to_string_pretty(&serde_json::json!({
        "version": VERSION,
        "ids": ids,
    }))
    .map_err(|error| format!("序列化简洁模式标记失败：{error}"))?;
    atomic_write(path, text.as_bytes()).map_err(|error| format!("写入简洁模式标记失败：{error}"))
}

pub fn lean_ids(dirs: &AppDirs) -> Result<HashSet<String>, String> {
    read_at(&path(dirs)?)
}

pub fn set_lean(dirs: &AppDirs, ids: &[String], lean: bool) -> Result<(), String> {
    crate::app_state::ensure_writable(dirs)?;
    let _guard = lock(&STORE_LOCK);
    let path = path(dirs)?;
    let mut stored = read_at(&path)?;
    for id in ids
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        if lean {
            stored.insert(id.to_owned());
        } else {
            stored.remove(id);
        }
    }
    write_at(&path, &stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lean_marks_round_trip_and_remove() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "lean-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(crate::app_state::initialize(&dirs));
        set_lean(&dirs, &["a".into(), "b".into()], true).unwrap();
        assert_eq!(
            lean_ids(&dirs).unwrap(),
            HashSet::from(["a".into(), "b".into()])
        );
        set_lean(&dirs, &["a".into()], false).unwrap();
        assert_eq!(lean_ids(&dirs).unwrap(), HashSet::from(["b".into()]));
        crate::app_state::release_writer(&dirs);
    }

    #[test]
    fn corrupt_marks_are_not_silently_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "lean-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        assert!(crate::app_state::initialize(&dirs));
        let path = path(&dirs).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{broken").unwrap();
        assert!(lean_ids(&dirs).is_err());
        assert!(set_lean(&dirs, &["a".into()], true).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "{broken");
        crate::app_state::release_writer(&dirs);
    }
}
