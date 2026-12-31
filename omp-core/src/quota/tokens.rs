//! account-tokens.json 读取与 JWT 辅助（GPUI 本地实现，替代 Tauri 的 auth_capture）。

use std::path::PathBuf;

use base64::Engine;
use serde_json::Value;

use crate::host::AppDirs;

fn tokens_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("account-tokens.json")
}

fn load_all(dirs: &AppDirs) -> Option<serde_json::Map<String, Value>> {
    let text = std::fs::read_to_string(tokens_path(dirs)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.as_object().cloned()
}

/// 主 token（account-tokens.json 里 entry.token）。
pub fn read_token(dirs: &AppDirs, profile: &str) -> Option<String> {
    load_all(dirs)?
        .get(profile)?
        .get("token")?
        .as_str()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

/// 字段名提取：`localStorage:<key>` / `cookie:<key>` / `cookiejar:<key>` → `<key>`。
fn credential_key(source: &str) -> Option<String> {
    let (kind, key) = source.split_once(':')?;
    if kind != "localStorage" && kind != "cookie" && kind != "cookiejar" {
        return None;
    }
    let key = key.trim();
    (!key.is_empty()).then(|| key.to_string())
}

/// 按字段名取凭据：先查 extras，再退回主 token（当 source 字段名正是该 key 时）。
pub fn read_credential(dirs: &AppDirs, profile: &str, key: &str) -> Option<String> {
    let saved = load_all(dirs)?;
    let item = saved.get(profile)?;
    if let Some(value) = item
        .get("extras")
        .and_then(|extras| extras.get(key))
        .and_then(Value::as_str)
    {
        let value = value.trim().to_string();
        if !value.is_empty() {
            return Some(value);
        }
    }
    let source = item.get("source").and_then(Value::as_str).unwrap_or("");
    if credential_key(source).as_deref() == Some(key) {
        return item
            .get("token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_string);
    }
    None
}

/// 写回凭据字段（StepFun 续期后用）：先改 extras；若主 token 的 source 就是该 key，token 一并改。
pub fn update_credential(dirs: &AppDirs, profile: &str, key: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("拒绝写入空的凭据字段 {key}"));
    }
    // 与登录捕获共用单写者闸与锁：只读副实例不得改写凭据，并发写入不能互相覆盖。
    crate::app_state::require_writer(dirs)?;
    let _guard = crate::lock_util::lock(&crate::login_capture::CAPTURE_LOCK);
    let path = tokens_path(dirs);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("读取账号凭据文件失败：{error}"))?;
    let mut all: serde_json::Map<String, Value> = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .ok_or_else(|| "账号凭据文件格式无效".to_string())?;
    let entry = all
        .entry(profile.to_string())
        .or_insert_with(|| serde_json::json!({}));
    let Some(entry) = entry.as_object_mut() else {
        return Err(format!("凭据档案 {profile} 不是对象"));
    };
    let source_is_key = entry
        .get("source")
        .and_then(Value::as_str)
        .and_then(credential_key)
        .as_deref()
        == Some(key);
    if source_is_key {
        entry.insert("token".into(), Value::String(value.to_string()));
    }
    let extras = entry
        .entry("extras".to_string())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if !extras.is_object() {
        // 历史/手改档案可能把 extras 写成 null 或字符串：替换成空对象，不能静默丢写入
        *extras = Value::Object(serde_json::Map::new());
    }
    if let Some(extras) = extras.as_object_mut() {
        extras.insert(key.to_string(), Value::String(value.to_string()));
    }
    let text = serde_json::to_string_pretty(&Value::Object(all))
        .map_err(|error| format!("序列化账号凭据失败：{error}"))?;
    crate::file_storage::atomic_write_credential(&path, text.as_bytes())
        .map_err(|error| format!("保存账号凭据失败：{error}"))
}

fn jwt_payload(segment: &str) -> Option<Value> {
    let payload_part = segment.trim().split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload_part)
        .ok()
        .or_else(|| {
            base64::engine::general_purpose::STANDARD
                .decode(payload_part)
                .ok()
        })?;
    serde_json::from_slice(&decoded).ok()
}

/// 会话段（第一个 `...` 半段）的 `exp`，unix 秒。
pub fn session_exp_unix(token: &str) -> Option<i64> {
    let payload = jwt_payload(token.split("...").next()?)?;
    payload.get("exp").and_then(Value::as_i64).or_else(|| {
        payload
            .get("exp")
            .and_then(Value::as_str)
            .and_then(|raw| raw.trim().parse().ok())
    })
}

/// 会话段的 `oasis_id`（账号标识），数字或字符串都认。
pub fn token_oasis_id(token: &str) -> Option<String> {
    let payload = jwt_payload(token.split("...").next()?)?;
    match payload.get("oasis_id")? {
        Value::String(value) => Some(value.trim().to_string()).filter(|value| !value.is_empty()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

pub fn is_anonymous_device_token(token: &str) -> bool {
    token
        .split("...")
        .filter_map(jwt_payload)
        .any(|payload| payload.get("activated").and_then(Value::as_bool) == Some(false))
}
