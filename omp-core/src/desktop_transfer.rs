//! Tauri 与 GPUI 之间的本地数据桥。只迁移缺失目标，不覆盖已有共享文件。

use serde_json::{json, Value};

use crate::app_state;
use crate::host::AppDirs;
use crate::prompt_data;

fn prompts_root(dirs: &AppDirs) -> std::path::PathBuf {
    dirs.data_dir().join("ompdesktop")
}

/// 导出可由 GPUI 导入的共享数据；文件缺失时返回空对象。
pub fn export(dirs: &AppDirs) -> Result<Value, String> {
    export_with_welcome(dirs, None)
}

/// Tauri 可附加本机欢迎草稿；GPUI 直接使用 `export`。
pub fn export_with_welcome(
    dirs: &AppDirs,
    welcome_drafts: Option<&Value>,
) -> Result<Value, String> {
    if welcome_drafts.is_some_and(|value| !value.is_object()) {
        return Err("welcomeDrafts 必须是对象".into());
    }
    let root = prompts_root(dirs);
    let settings = app_state::read_data_or_default(dirs, "settings")?;
    let owners = crate::worktree_owners::WorktreeOwners::load(dirs)?;
    Ok(json!({
        "schemaVersion": 1,
        "prompts": prompt_data::load_prompts(&root)?,
        "personas": prompt_data::load_personas(&root)?,
        "memories": prompt_data::load_memories(&root)?,
        "worktreeOwners": owners.entries(),
        "welcomeDrafts": welcome_drafts.cloned().unwrap_or(Value::Null),
        "settings": settings,
    }))
}

/// 导入旧版导出值。已有目标不覆盖；损坏文件直接报错。
pub fn import(dirs: &AppDirs, payload: &Value) -> Result<Value, String> {
    app_state::require_writer(dirs)?;
    let root = prompts_root(dirs);
    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    for (field, key) in [
        ("prompts", prompt_data::PROMPTS_KEY),
        ("personas", prompt_data::PERSONAS_KEY),
        ("memories", prompt_data::MEMORIES_KEY),
    ] {
        let Some(value) = payload.get(field) else {
            continue;
        };
        let object = value
            .as_object()
            .ok_or_else(|| format!("导入字段 {field} 必须是对象"))?;
        if root.join(format!("{key}.json")).exists() {
            skipped.push(field);
            continue;
        }
        prompt_data::save_for_key(&root, key, object.clone())?;
        imported.push(field);
    }

    if let Some(drafts) = payload
        .get("welcomeDrafts")
        .or_else(|| payload.get("gpuiWelcomeDrafts"))
    {
        let drafts = drafts
            .as_object()
            .ok_or_else(|| "welcomeDrafts 必须是对象".to_string())?;
        let projects = drafts
            .get("projects")
            .and_then(Value::as_object)
            .ok_or_else(|| "welcomeDrafts.projects 必须是对象".to_string())?;
        let added = std::rc::Rc::new(std::cell::Cell::new(false));
        let added_in_update = added.clone();
        app_state::update_data(dirs, "settings", move |data| {
            let settings = data
                .as_object_mut()
                .ok_or("settings.json 的 data 必须是对象")?;
            let stored = settings
                .entry("gpuiWelcomeDrafts")
                .or_insert_with(|| json!({ "projects": {} }));
            let stored = stored
                .as_object_mut()
                .ok_or("gpuiWelcomeDrafts 必须是对象")?;
            let stored_projects = stored.entry("projects").or_insert_with(|| json!({}));
            let stored_projects = stored_projects
                .as_object_mut()
                .ok_or("gpuiWelcomeDrafts.projects 必须是对象")?;
            for (cwd, draft) in projects {
                if !draft.is_object() {
                    return Err(format!("欢迎草稿 {cwd} 必须是对象"));
                }
                if !stored_projects.contains_key(cwd) {
                    stored_projects.insert(cwd.clone(), draft.clone());
                    added_in_update.set(true);
                }
            }
            Ok(())
        })?;
        if added.get() {
            imported.push("welcomeDrafts");
        } else {
            skipped.push("welcomeDrafts");
        }
    }

    if let Some(owners) = payload.get("worktreeOwners").and_then(Value::as_object) {
        let path = dirs.omp_dir()?.join(".ompdesktop/worktree-owners.json");
        if path.exists() {
            skipped.push("worktreeOwners");
        } else {
            let mut ledger = crate::worktree_owners::WorktreeOwners::default();
            for (worktree, source) in owners {
                let Some(source) = source.as_str() else {
                    return Err("worktreeOwners 的值必须是字符串".into());
                };
                ledger.remember(worktree, source);
            }
            ledger.save(dirs)?;
            imported.push("worktreeOwners");
        }
    }

    if let Some(settings) = payload.get("settings").and_then(Value::as_object) {
        let existing = app_state::read_data_or_default(dirs, "settings")?;
        let missing: serde_json::Map<String, Value> = settings
            .iter()
            .filter(|(key, _)| !existing.get(*key).is_some())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let skipped_settings: Vec<&str> = settings
            .keys()
            .map(String::as_str)
            .filter(|key| existing.get(*key).is_some())
            .collect();
        if !missing.is_empty() {
            app_state::update_data(dirs, "settings", move |data| {
                let object = data
                    .as_object_mut()
                    .ok_or("settings.json 的 data 必须是对象")?;
                object.extend(missing);
                Ok(())
            })?;
            imported.extend(
                settings
                    .keys()
                    .filter(|key| !existing.get(*key).is_some())
                    .map(String::as_str),
            );
        }
        skipped.extend(skipped_settings);
    }
    Ok(json!({ "imported": imported, "skipped": skipped }))
}

/// 兼容直接传入旧 localStorage 原始字符串的一次性迁移。
pub fn import_legacy(dirs: &AppDirs, key: &str, raw: &str) -> Result<(), String> {
    app_state::require_writer(dirs)?;
    prompt_data::migrate_from_localstorage_values(&prompts_root(dirs), key, raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: &std::path::Path) -> AppDirs {
        AppDirs::new(
            "transfer-test",
            home.join("data"),
            home.join("config"),
            home.join("local"),
            Some(home.to_path_buf()),
        )
    }

    #[test]
    fn import_preserves_existing_targets_and_unknown_fields() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let root = prompts_root(&dirs);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join(format!("{}.json", prompt_data::PROMPTS_KEY)),
            r#"{"global":[],"future":{"keep":true}}"#,
        )
        .unwrap();
        let report = import(
            &dirs,
            &json!({
                "prompts": {"global": [{"id": "new"}]},
                "personas": {"personas": [{"id": "p", "future": 1}]},
                "settings": {"activeWorkspace": "F:/demo", "future": 2}
            }),
        )
        .unwrap();
        assert_eq!(
            report["imported"],
            json!(["personas", "activeWorkspace", "future"])
        );
        assert_eq!(report["skipped"], json!(["prompts"]));
        let prompts: Value = serde_json::from_slice(
            &std::fs::read(root.join(format!("{}.json", prompt_data::PROMPTS_KEY))).unwrap(),
        )
        .unwrap();
        assert_eq!(prompts["future"]["keep"], true);
        assert_eq!(prompts["global"], json!([]));
        let settings = app_state::read_data(&dirs, "settings").unwrap();
        assert_eq!(settings["activeWorkspace"], "F:/demo");
        assert_eq!(settings["future"], 2);
        app_state::release_writer(&dirs);
    }

    #[test]
    fn welcome_drafts_merge_by_project_and_preserve_future_fields() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        app_state::update_data(&dirs, "settings", |data| {
            data["gpuiWelcomeDrafts"] = json!({
                "future": { "keep": true },
                "projects": {
                    "F:/existing": { "text": "旧稿", "future": 1 }
                }
            });
            Ok(())
        })
        .unwrap();
        let report = import(
            &dirs,
            &json!({
                "welcomeDrafts": {
                    "projects": {
                        "F:/existing": { "text": "新稿", "attachments": ["a.txt"] },
                        "F:/new": { "text": "另一个项目" }
                    }
                }
            }),
        )
        .unwrap();
        assert_eq!(report["imported"], json!(["welcomeDrafts"]));
        let settings = app_state::read_data(&dirs, "settings").unwrap();
        let drafts = &settings["gpuiWelcomeDrafts"];
        assert_eq!(drafts["future"]["keep"], true);
        assert_eq!(drafts["projects"]["F:/existing"]["text"], "旧稿");
        assert_eq!(drafts["projects"]["F:/existing"]["future"], 1);
        assert_eq!(drafts["projects"]["F:/new"]["text"], "另一个项目");
        let second = import(
            &dirs,
            &json!({ "welcomeDrafts": { "projects": { "F:/existing": { "text": "忽略" } } } }),
        )
        .unwrap();
        assert_eq!(second["skipped"], json!(["welcomeDrafts"]));
        app_state::release_writer(&dirs);
    }

    #[test]
    fn export_includes_optional_welcome_drafts() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        let drafts = json!({ "projects": { "F:/demo": { "text": "草稿" } } });
        let exported = export_with_welcome(&dirs, Some(&drafts)).unwrap();
        assert_eq!(exported["welcomeDrafts"], drafts);
        assert_eq!(export(&dirs).unwrap()["welcomeDrafts"], Value::Null);
        assert!(export_with_welcome(&dirs, Some(&json!([]))).is_err());
        app_state::release_writer(&dirs);
    }

    #[test]
    fn import_rejects_malformed_payload_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(app_state::initialize(&dirs));
        assert!(import(&dirs, &json!({"prompts": []})).is_err());
        assert!(!prompts_root(&dirs)
            .join(format!("{}.json", prompt_data::PROMPTS_KEY))
            .exists());
        app_state::release_writer(&dirs);
    }
}
