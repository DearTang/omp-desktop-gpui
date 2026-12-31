//! 两版桌面端共享的模型偏好：`~/.omp/agent/.ompdesktop/model-preferences.json`。
//!
//! 只放用户选择（默认模型、默认思考档、每模型默认档），不放模型能力缓存或界面设置。
//! 文件由正式版与测试版、Tauri 版与 GPUI 版共同读写，更新必须走读改写并保留未知字段。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SCHEMA_VERSION: u32 = 1;
const LOCK_STALE_AFTER: Duration = Duration::from_secs(15);

pub const DEFAULT_THINKING: &str = "medium";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPreferences {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub default_model: String,
    #[serde(default = "default_thinking")]
    pub default_thinking: String,
    #[serde(default)]
    pub active_selector: String,
    #[serde(default)]
    pub model_profiles: BTreeMap<String, ModelProfilePreference>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProfilePreference {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

fn default_thinking() -> String {
    DEFAULT_THINKING.to_string()
}

impl Default for ModelPreferences {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            default_model: String::new(),
            default_thinking: default_thinking(),
            active_selector: String::new(),
            model_profiles: BTreeMap::new(),
            extra: BTreeMap::new(),
        }
    }
}

pub fn path(dirs: &crate::host::AppDirs) -> Result<PathBuf, String> {
    Ok(dirs.omp_dir()?.join(".ompdesktop").join("model-preferences.json"))
}

fn lock_path(dirs: &crate::host::AppDirs) -> Result<PathBuf, String> {
    Ok(dirs
        .omp_dir()?
        .join(".ompdesktop")
        .join("model-preferences.lock"))
}

struct FileLock {
    path: PathBuf,
    token: String,
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // 只删除自己持有的锁：stale 抢占后旧持有者的 Drop 不能删掉新持有者的锁。
        if std::fs::read_to_string(&self.path).is_ok_and(|content| content == self.token) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn acquire_lock(dirs: &crate::host::AppDirs) -> Result<FileLock, String> {
    let path = lock_path(dirs)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建偏好目录失败：{error}"))?;
    }
    // 等待预算必须覆盖 LOCK_STALE_AFTER：否则崩溃留下的锁还没到 stale 阈值就提前放弃
    let deadline = std::time::Instant::now() + LOCK_STALE_AFTER + Duration::from_millis(250);
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let token = format!("{}-{}", std::process::id(), crate::control::new_token());
                let _ = write!(file, "{token}");
                return Ok(FileLock { path, token });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if std::time::Instant::now() >= deadline {
                    return Err("等待模型偏好锁超时".into());
                }
                let observed = std::fs::read_to_string(&path).ok();
                let stale = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age >= LOCK_STALE_AFTER);
                // 只有锁文件内容仍是观察到的同一把过期锁才删除，避免误删别的进程刚抢到的新锁。
                let same_lock = observed.as_deref().is_some_and(|token| {
                    std::fs::read_to_string(&path).is_ok_and(|current| current == token)
                });
                if stale && same_lock && std::fs::remove_file(&path).is_ok() {
                    continue;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(format!("锁定模型偏好失败：{error}")),
        }
    }
}

enum ReadState {
    Missing,
    Valid(ModelPreferences),
    Corrupt,
    Unsupported(String),
}

fn inspect(dirs: &crate::host::AppDirs) -> ReadState {
    let Ok(file_path) = path(dirs) else {
        return ReadState::Corrupt;
    };
    let text = match std::fs::read_to_string(&file_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return ReadState::Missing,
        Err(_) => return ReadState::Corrupt,
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => return ReadState::Corrupt,
    };
    if let Some(version) = value.get("schemaVersion") {
        match version.as_u64() {
            Some(version) if version <= SCHEMA_VERSION as u64 => {}
            Some(version) => {
                return ReadState::Unsupported(format!(
                    "共享模型偏好由更高版本写入（schemaVersion={version}），当前版本不会覆盖"
                ));
            }
            None => {
                return ReadState::Unsupported(
                    "共享模型偏好 schemaVersion 不是受支持的整数，当前版本不会覆盖".into(),
                );
            }
        }
    }
    let prefs: ModelPreferences = match serde_json::from_value(value) {
        Ok(prefs) => prefs,
        Err(_) => return ReadState::Corrupt,
    };
    ReadState::Valid(normalize_prefs(prefs))
}

fn normalize_prefs(mut prefs: ModelPreferences) -> ModelPreferences {
    prefs.schema_version = SCHEMA_VERSION;
    prefs.default_thinking = crate::model_catalog::canonical_thinking_level(&prefs.default_thinking)
        .filter(|level| crate::model_catalog::is_known_thinking_level(level))
        .unwrap_or_else(default_thinking);
    prefs
}

fn backup_corrupt_file(dirs: &crate::host::AppDirs) -> Result<(), String> {
    let Ok(source) = path(dirs) else {
        return Ok(());
    };
    if !source.exists() {
        return Ok(());
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    let mut backup = source.with_file_name(format!("model-preferences.corrupt-{millis}.json"));
    let mut suffix = 1;
    while backup.exists() {
        backup = source.with_file_name(format!(
            "model-preferences.corrupt-{millis}-{suffix}.json"
        ));
        suffix += 1;
    }
    std::fs::copy(&source, &backup)
        .map(|_| ())
        .map_err(|error| format!("备份损坏的共享模型偏好失败：{}：{error}", backup.display()))
}

fn write_file(dirs: &crate::host::AppDirs, prefs: &ModelPreferences) -> Result<(), String> {
    let path = path(dirs)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建偏好目录失败：{error}"))?;
    }
    let mut bytes = serde_json::to_vec_pretty(prefs)
        .map_err(|error| format!("序列化模型偏好失败：{error}"))?;
    bytes.push(b'\n');
    crate::file_storage::atomic_write(&path, &bytes)
}

/// 读取共享偏好；文件缺失、损坏或由更高版本写入时安全降级为默认值，不写回。
pub fn load(dirs: &crate::host::AppDirs) -> ModelPreferences {
    match inspect(dirs) {
        ReadState::Valid(prefs) => prefs,
        ReadState::Unsupported(message) => {
            log::warn!("读取共享模型偏好跳过：{message}");
            ModelPreferences::default()
        }
        ReadState::Missing | ReadState::Corrupt => ModelPreferences::default(),
    }
}

/// 首次启动：文件缺失时写入旧设置种子，已存在则保留共享文件；损坏文件先备份，高版本文件只读。
pub fn load_or_seed(
    dirs: &crate::host::AppDirs,
    seed: ModelPreferences,
) -> ModelPreferences {
    let seed = normalize_prefs(seed);
    match inspect(dirs) {
        ReadState::Valid(existing) => return existing,
        ReadState::Unsupported(message) => {
            log::warn!("初始化共享模型偏好跳过：{message}");
            return seed;
        }
        ReadState::Missing | ReadState::Corrupt => {}
    }
    let Ok(_lock) = acquire_lock(dirs) else {
        return seed;
    };
    match inspect(dirs) {
        ReadState::Valid(existing) => return existing,
        ReadState::Unsupported(message) => {
            log::warn!("初始化共享模型偏好跳过：{message}");
            return seed;
        }
        ReadState::Missing => {}
        ReadState::Corrupt => {
            if let Err(error) = backup_corrupt_file(dirs) {
                log::warn!("{error}");
                return seed;
            }
        }
    }
    if let Err(error) = write_file(dirs, &seed) {
        log::warn!("初始化共享模型偏好失败：{error}");
    }
    seed
}

/// 加锁读改写，保留文件里其他字段与已有模型档案。
pub fn update(
    dirs: &crate::host::AppDirs,
    mutate: impl FnOnce(&mut ModelPreferences),
) -> Result<ModelPreferences, String> {
    let _lock = acquire_lock(dirs)?;
    let mut prefs = match inspect(dirs) {
        ReadState::Valid(prefs) => prefs,
        ReadState::Missing => ModelPreferences::default(),
        ReadState::Corrupt => {
            backup_corrupt_file(dirs)?;
            ModelPreferences::default()
        }
        ReadState::Unsupported(message) => return Err(message),
    };
    mutate(&mut prefs);
    let prefs = normalize_prefs(prefs);
    write_file(dirs, &prefs)?;
    Ok(prefs)
}

pub fn temp_lock_exists(dirs: &crate::host::AppDirs) -> bool {
    lock_path(dirs).is_ok_and(|path| Path::new(&path).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, crate::host::AppDirs) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_path_buf();
        (
            temp,
            crate::host::AppDirs::new(
                "test",
                home.join("data"),
                home.join("config"),
                home.join("local"),
                Some(home),
            ),
        )
    }

    fn write_raw(dirs: &crate::host::AppDirs, text: &str) -> PathBuf {
        let path = path(dirs).unwrap();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn future_schema_is_not_overwritten() {
        let (_temp, dirs) = dirs();
        let raw = r#"{"schemaVersion":2,"defaultModel":"p/m","future":true}"#;
        let path = write_raw(&dirs, raw);
        assert_eq!(load(&dirs).default_model, "");
        let mut seed = ModelPreferences::default();
        seed.default_model = "seed/model".into();
        assert_eq!(load_or_seed(&dirs, seed).default_model, "seed/model");
        assert!(update(&dirs, |prefs| prefs.default_model = "x/y".into()).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
    }

    #[test]
    fn corrupt_file_is_backed_up_before_seeding() {
        let (_temp, dirs) = dirs();
        let path = write_raw(&dirs, "{broken json");
        let mut seed = ModelPreferences::default();
        seed.default_model = "p/m".into();
        assert_eq!(load_or_seed(&dirs, seed).default_model, "p/m");
        let backup = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("model-preferences.corrupt-")
            })
            .expect("损坏文件应被备份");
        assert_eq!(
            std::fs::read_to_string(backup.path()).unwrap(),
            "{broken json"
        );
        assert_eq!(load(&dirs).default_model, "p/m");
    }

    #[test]
    fn stale_lock_is_taken_over() {
        let (_temp, dirs) = dirs();
        let path = lock_path(&dirs).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "dead-holder").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(30);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let lock = acquire_lock(&dirs).expect("过期锁应能被抢占");
        let current = std::fs::read_to_string(&path).unwrap();
        assert_ne!(current, "dead-holder");
        assert!(current.starts_with(&format!("{}-", std::process::id())));
        drop(lock);
        assert!(!path.exists());
    }

    #[test]
    fn seeds_once_and_keeps_unknown_fields() {
        let (_temp, dirs) = dirs();
        let mut seed = ModelPreferences::default();
        seed.default_model = "p/m".into();
        let first = load_or_seed(&dirs, seed.clone());
        assert_eq!(first.default_model, "p/m");
        let mut changed = seed.clone();
        changed.default_model = "other/model".into();
        assert_eq!(load_or_seed(&dirs, changed).default_model, "p/m");

        let updated = update(&dirs, |prefs| {
            prefs
                .model_profiles
                .entry("p/m".into())
                .or_default()
                .thinking_level = Some("high".into());
            prefs.extra.insert("future".into(), Value::Bool(true));
        })
        .unwrap();
        assert_eq!(
            updated.model_profiles["p/m"].thinking_level.as_deref(),
            Some("high")
        );
        let reloaded = load(&dirs);
        assert_eq!(reloaded.extra["future"], Value::Bool(true));
        assert!(!temp_lock_exists(&dirs));
    }
}
