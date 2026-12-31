//! 登录捕获档案与已捕获账号 token 元数据（不向前端返回 token 明文）。
//!
//! 档案与凭据分别存放在应用数据目录的 `login-capture-profiles.json` 与
//! `account-tokens.json`；打开登录捕获窗口由桌面壳层执行，这里负责校验并解析
//! 目标档案与登录页地址。

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::file_storage;
use crate::host::AppDirs;
use crate::lock_util::lock;

pub(crate) static CAPTURE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LoginCaptureProfile {
    pub provider_id: String,
    pub label: String,
    pub login_url: String,
    pub token_keys: Vec<String>,
    pub detect_jwt: bool,
    pub min_length: usize,
    pub window_title: String,
}

impl Default for LoginCaptureProfile {
    fn default() -> Self {
        Self {
            provider_id: String::new(),
            label: String::new(),
            login_url: String::new(),
            token_keys: Vec::new(),
            detect_jwt: true,
            min_length: 0,
            window_title: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedLoginCapture {
    pub profile: String,
    pub label: String,
    pub login_url: String,
    pub window_title: String,
}

fn profiles_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("login-capture-profiles.json")
}

fn tokens_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("account-tokens.json")
}

fn default_profiles() -> Vec<LoginCaptureProfile> {
    vec![
        LoginCaptureProfile {
            provider_id: "zai".into(),
            label: "智谱 / Z.ai".into(),
            login_url: "https://chat.z.ai".into(),
            token_keys: vec!["token".into()],
            detect_jwt: true,
            min_length: 16,
            window_title: "登录智谱账号".into(),
        },
        LoginCaptureProfile {
            provider_id: "minimax".into(),
            label: "MiniMax".into(),
            login_url: "https://platform.minimaxi.com".into(),
            token_keys: vec!["token".into(), "access_token".into()],
            detect_jwt: true,
            min_length: 16,
            window_title: "登录 MiniMax 账号".into(),
        },
    ]
}

fn validate_profile(profile: &LoginCaptureProfile) -> Result<(), String> {
    let id = profile.provider_id.trim();
    if id.is_empty() {
        return Err("登录捕获档案的供应商 ID 不能为空".into());
    }
    if id.chars().any(|ch| ch.is_whitespace() || matches!(ch, '/' | '\\' | ':')) {
        return Err(format!("登录捕获档案 ID 含非法字符：{id}"));
    }
    let url = profile.login_url.trim();
    if url.is_empty() {
        return Err(format!("登录捕获档案 {id} 缺少登录页地址"));
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(format!("登录捕获档案 {id} 的登录页地址必须以 http(s) 开头"));
    }
    Ok(())
}

pub fn load_profiles(dirs: &AppDirs) -> Result<Vec<LoginCaptureProfile>, String> {
    let path = profiles_path(dirs);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(default_profiles()),
        Err(error) => return Err(format!("读取登录捕获档案失败：{error}")),
    };
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("解析登录捕获档案失败：{error}"))?;
    let list = value
        .get("profiles")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| value.as_array().cloned())
        .ok_or_else(|| "登录捕获档案格式无效".to_string())?;
    list.into_iter()
        .map(|item| {
            serde_json::from_value(item).map_err(|error| format!("解析登录捕获档案条目失败：{error}"))
        })
        .collect()
}

pub fn save_profiles(dirs: &AppDirs, profiles: &[LoginCaptureProfile]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for profile in profiles {
        validate_profile(profile)?;
        if !seen.insert(profile.provider_id.trim().to_string()) {
            return Err(format!("登录捕获档案重复：{}", profile.provider_id.trim()));
        }
    }
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CAPTURE_LOCK);
    let path = profiles_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建登录捕获档案目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(&json!({ "version": 1, "profiles": profiles }))
        .map_err(|error| format!("序列化登录捕获档案失败：{error}"))?;
    file_storage::atomic_write(&path, text.as_bytes())
        .map_err(|error| format!("保存登录捕获档案失败：{error}"))
}

/// 解析打开目标档案；若目标为空且给了模板，则按模板派生同家第二个账号档案。
pub fn resolve_open_target(
    dirs: &AppDirs,
    provider_id: &str,
    template_provider_id: Option<&str>,
) -> Result<OpenedLoginCapture, String> {
    let target = provider_id.trim();
    if target.is_empty() {
        return Err("缺少要登录的供应商 ID".into());
    }
    let profiles = load_profiles(dirs)?;
    if let Some(found) = profiles.iter().find(|profile| profile.provider_id == target) {
        return Ok(OpenedLoginCapture {
            profile: found.provider_id.clone(),
            label: found.label.clone(),
            login_url: found.login_url.clone(),
            window_title: found.window_title.clone(),
        });
    }
    let template = template_provider_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("未找到登录捕获档案：{target}"))?;
    let found = profiles
        .iter()
        .find(|profile| profile.provider_id == template)
        .ok_or_else(|| format!("未找到登录捕获模板档案：{template}"))?;
    validate_profile(&LoginCaptureProfile {
        provider_id: target.to_string(),
        ..found.clone()
    })?;
    Ok(OpenedLoginCapture {
        profile: target.to_string(),
        label: format!("{}（{target}）", found.label),
        login_url: found.login_url.clone(),
        window_title: found.window_title.clone(),
    })
}

/// 已捕获账号的 token 元数据（按档案 ID，不含 token 值）。
pub fn account_token_status(dirs: &AppDirs) -> Result<Value, String> {
    let path = tokens_path(dirs);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(error) => return Err(format!("读取已捕获登录凭据失败：{error}")),
    };
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("解析已捕获登录凭据失败：{error}"))?;
    let mut out = serde_json::Map::new();
    if let Some(map) = value.as_object() {
        for (profile, entry) in map {
            let Some(object) = entry.as_object() else { continue };
            let mut meta = serde_json::Map::new();
            if let Some(source) = object.get("source").and_then(Value::as_str) {
                meta.insert("source".into(), Value::String(source.to_string()));
            }
            if let Some(at) = object.get("capturedAt").and_then(Value::as_str) {
                meta.insert("capturedAt".into(), Value::String(at.to_string()));
            }
            if let Some(label) = object.get("accountLabel").and_then(Value::as_str) {
                meta.insert("accountLabel".into(), Value::String(label.to_string()));
            }
            out.insert(profile.clone(), Value::Object(meta));
        }
    }
    Ok(Value::Object(out))
}

/// 写入一条已捕获 token（由登录捕获窗口或测试调用）。
pub fn save_account_token(
    dirs: &AppDirs,
    profile: &str,
    token: &str,
    source: &str,
    account_label: &str,
) -> Result<(), String> {
    let profile = profile.trim();
    if profile.is_empty() || token.trim().is_empty() {
        return Err("登录档案与 token 不能为空".into());
    }
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&CAPTURE_LOCK);
    let path = tokens_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建已捕获登录凭据目录失败：{error}"))?;
    }
    let mut map = match std::fs::read_to_string(&path) {
        Ok(text) if !text.trim().is_empty() => {
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| format!("解析已捕获登录凭据失败：{error}"))?;
            value
                .as_object()
                .cloned()
                .ok_or_else(|| "已捕获登录凭据格式非法".to_string())?
        }
        Ok(_) => serde_json::Map::new(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(error) => return Err(format!("读取已捕获登录凭据失败：{error}")),
    };
    map.insert(
        profile.to_string(),
        json!({
            "token": token,
            "source": source,
            "capturedAt": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs())
                .unwrap_or(0)
                .to_string(),
            "accountLabel": account_label,
        }),
    );
    let text = serde_json::to_string_pretty(&Value::Object(map))
        .map_err(|error| format!("序列化已捕获登录凭据失败：{error}"))?;
    file_storage::atomic_write_credential(&path, text.as_bytes())
        .map_err(|error| format!("保存已捕获登录凭据失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn dirs(root: &std::path::Path) -> AppDirs {
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        let dirs = AppDirs::new(
            "capture-test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(home),
        );
        assert!(crate::app_state::initialize(&dirs));
        dirs
    }

    #[test]
    fn defaults_and_profile_roundtrip() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let defaults = load_profiles(&dirs).unwrap();
        assert!(defaults.iter().any(|profile| profile.provider_id == "zai"));
        let mut custom = defaults.clone();
        custom.push(LoginCaptureProfile {
            provider_id: "zai-2".into(),
            label: "智谱小号".into(),
            login_url: "https://chat.z.ai".into(),
            token_keys: vec!["token".into()],
            detect_jwt: true,
            min_length: 16,
            window_title: "登录小号".into(),
        });
        save_profiles(&dirs, &custom).unwrap();
        assert_eq!(load_profiles(&dirs).unwrap(), custom);

        let mut bad = custom.clone();
        bad.push(LoginCaptureProfile {
            provider_id: "../evil".into(),
            ..LoginCaptureProfile::default()
        });
        assert!(save_profiles(&dirs, &bad).is_err());
        assert_eq!(load_profiles(&dirs).unwrap(), custom);
    }

    #[test]
    fn open_target_resolves_profile_and_template() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let opened = resolve_open_target(&dirs, "zai", None).unwrap();
        assert_eq!(opened.profile, "zai");
        assert!(opened.login_url.starts_with("https://"));
        let derived = resolve_open_target(&dirs, "zai-2", Some("zai")).unwrap();
        assert_eq!(derived.profile, "zai-2");
        assert!(derived.login_url.starts_with("https://"));
        assert!(resolve_open_target(&dirs, "unknown", None).is_err());
        assert!(resolve_open_target(&dirs, "unknown", Some("missing")).is_err());
    }

    #[test]
    fn account_token_status_hides_token_value() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        save_account_token(&dirs, "zai", "secret-token-value", "webview", "user@example.com").unwrap();
        let status = account_token_status(&dirs).unwrap();
        let text = serde_json::to_string(&status).unwrap();
        assert!(!text.contains("secret-token-value"));
        assert!(text.contains("user@example.com"));
        assert_eq!(status["zai"]["source"], "webview");
    }
}
