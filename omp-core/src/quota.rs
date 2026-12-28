//! 配额源配置、提取脚本变量预览与试查询（GPUI 本地实现）。
//!
//! 配额源配置落在应用数据目录的 `quota-sources.json`；凭据通过 `model_catalog`
//! 与登录捕获档案解析，不复制进前端状态。真实 HTTP 查询适配器未内置于 GPUI
//! 后端（共享的 Tauri 后端持有适配器实现），因此试查询返回结构化的未接通错误。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::file_storage;
use crate::host::AppDirs;
use crate::lock_util::lock;
use crate::model_catalog;

static QUOTA_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QuotaSource {
    pub provider_id: String,
    pub provider_name: String,
    pub enabled: bool,
    pub preset: String,
    pub international: bool,
    pub credential: String,
    pub custom_credential: String,
    pub auth_flow: Option<String>,
    pub account_username: Option<String>,
    pub account_password: Option<String>,
    pub base_url: String,
    pub extractor: String,
    pub request: Option<Value>,
    pub extra_vars: BTreeMap<String, String>,
    pub account_profile: Option<String>,
}

impl Default for QuotaSource {
    fn default() -> Self {
        Self {
            provider_id: String::new(),
            provider_name: String::new(),
            enabled: false,
            preset: "generic-http".into(),
            international: false,
            credential: "providerKey".into(),
            custom_credential: String::new(),
            auth_flow: None,
            account_username: None,
            account_password: None,
            base_url: String::new(),
            extractor: String::new(),
            request: None,
            extra_vars: BTreeMap::new(),
            account_profile: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaScriptVar {
    pub name: String,
    pub value: String,
    pub origin: String,
    pub secret: bool,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaRequestPreview {
    pub name: String,
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaScriptVars {
    pub vars: Vec<QuotaScriptVar>,
    pub requests: Vec<QuotaRequestPreview>,
    pub custom_script: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaMetric {
    pub key: String,
    pub kind: String,
    pub window: String,
    pub label: String,
    pub unit: String,
    pub used_percent: Option<f64>,
    pub used: Option<f64>,
    pub total: Option<f64>,
    pub remaining: Option<f64>,
    pub resets_at: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSnapshot {
    pub provider_id: String,
    pub provider_name: String,
    pub plan_name: String,
    pub base_url: String,
    pub account_label: String,
    pub metrics: Vec<QuotaMetric>,
    pub fetched_at: String,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaScriptError {
    pub message: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaQueryTrace {
    pub snapshot: QuotaSnapshot,
    pub response: Option<Value>,
    pub logs: Vec<String>,
    pub script_error: Option<QuotaScriptError>,
    pub requests: Vec<QuotaRequestPreview>,
}

fn sources_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("quota-sources.json")
}

fn read_sources_file(path: &PathBuf) -> Result<Vec<QuotaSource>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取配额源配置失败：{}：{error}", path.display())),
    };
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| format!("解析配额源配置失败：{}：{error}", path.display()))?;
    let list = value
        .get("sources")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| value.as_array().cloned())
        .ok_or_else(|| format!("配额源配置格式无效：{}", path.display()))?;
    list.into_iter()
        .map(|item| {
            serde_json::from_value(item).map_err(|error| format!("解析配额源条目失败：{error}"))
        })
        .collect()
}

fn validate_sources(sources: &[QuotaSource]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for source in sources {
        let id = source.provider_id.trim();
        if id.is_empty() {
            return Err("配额源的供应商 ID 不能为空".into());
        }
        if !seen.insert(id.to_string()) {
            return Err(format!("配额源供应商 ID 重复：{id}"));
        }
    }
    Ok(())
}

pub fn load_sources(dirs: &AppDirs) -> Result<Vec<QuotaSource>, String> {
    read_sources_file(&sources_path(dirs))
}

pub fn save_sources(dirs: &AppDirs, sources: &[QuotaSource]) -> Result<(), String> {
    validate_sources(sources)?;
    crate::app_state::require_writer(dirs)?;
    let _guard = lock(&QUOTA_LOCK);
    let path = sources_path(dirs);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建配额源配置目录失败：{error}"))?;
    }
    let text = serde_json::to_string_pretty(&json!({
        "version": 1,
        "sources": sources,
    }))
    .map_err(|error| format!("序列化配额源配置失败：{error}"))?;
    file_storage::atomic_write_credential(&path, text.as_bytes())
        .map_err(|error| format!("保存配额源配置失败：{error}"))
}

fn provider_lookup(dirs: &AppDirs, provider_id: &str) -> Option<model_catalog::ProviderEntry> {
    let providers = model_catalog::load_providers(dirs).ok()?;
    providers.into_iter().find(|entry| entry.id == provider_id)
}

fn account_token(dirs: &AppDirs, profile: &str) -> Option<String> {
    let path = dirs.data_file("account-tokens.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value
        .get(profile)
        .and_then(|entry| entry.get("token"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn resolve_base_url(source: &QuotaSource, provider: Option<&model_catalog::ProviderEntry>) -> String {
    let explicit = source.base_url.trim();
    if !explicit.is_empty() {
        return explicit.trim_end_matches('/').to_string();
    }
    provider
        .map(|entry| entry.base_url.trim().trim_end_matches('/').to_string())
        .unwrap_or_default()
}

fn default_script(preset: &str, credential: &str) -> String {
    let auth = match credential {
        "accountToken" => r#"const token = vars.token; if (!token) throw new Error('登录 token 尚未捕获'); return { token };"#,
        "custom" | "both" => r#"const token = vars.customCredential; if (!token) throw new Error('未填写自定义凭据'); return { token };"#,
        _ => r#"const token = vars.apiKey; if (!token) throw new Error('供应商未配置 API Key'); return { token };"#,
    };
    format!(
        "(function ({{ vars, response }}) {{\n  // preset: {preset}\n  {auth}\n}})"
    )
}

/// 该 preset 的默认提取脚本（Rust 侧生成，供编辑器重置与变量弹窗使用）。
pub fn script_vars(
    dirs: &AppDirs,
    _preset: &str,
    source: &QuotaSource,
) -> Result<QuotaScriptVars, String> {
    let provider = provider_lookup(dirs, source.provider_id.trim());
    let base_url = resolve_base_url(source, provider.as_ref());
    let api_key = provider
        .as_ref()
        .map(|entry| entry.api_key.trim().to_string())
        .unwrap_or_default();
    let token = source
        .account_profile
        .as_deref()
        .filter(|profile| !profile.trim().is_empty())
        .and_then(|profile| account_token(dirs, profile))
        .unwrap_or_default();

    let mut vars = Vec::new();
    let mut push = |name: &str, value: String, origin: &str, secret: bool, note: &str| {
        let missing = value.is_empty();
        vars.push(QuotaScriptVar {
            name: name.to_string(),
            value,
            origin: origin.to_string(),
            secret,
            note: if missing { note.to_string() } else { String::new() },
        });
    };
    push("providerId", source.provider_id.trim().to_string(), "builtin", false, "缺少供应商 ID");
    push("baseUrl", base_url.clone(), "builtin", false, "未配置接口地址");
    push("apiKey", api_key.clone(), "credential", true, "供应商未配置 API Key");
    push("token", token.clone(), "credential", true, "登录 token 尚未捕获");
    push(
        "customCredential",
        source.custom_credential.trim().to_string(),
        "credential",
        true,
        "未填写自定义凭据",
    );
    for (name, value) in &source.extra_vars {
        push(name, value.clone(), "extra", false, "");
    }

    let credential_value = match source.credential.as_str() {
        "accountToken" => token,
        "custom" | "both" => source.custom_credential.trim().to_string(),
        _ => api_key,
    };
    let mut headers = BTreeMap::new();
    let (url, error) = if base_url.is_empty() {
        (String::new(), "未配置接口地址".to_string())
    } else if credential_value.is_empty() {
        let message = if source.credential == "accountToken" {
            "登录 token 尚未捕获"
        } else {
            "缺少凭据"
        };
        (format!("{base_url}/user/balance"), message.to_string())
    } else {
        if !credential_value.is_empty() {
            headers.insert("Authorization".into(), format!("Bearer {credential_value}"));
        }
        let url = if source.international && !base_url.ends_with("/intl") {
            format!("{base_url}/intl/user/balance")
        } else {
            format!("{base_url}/user/balance")
        };
        (url, String::new())
    };
    let custom_script = !source.extractor.trim().is_empty();
    Ok(QuotaScriptVars {
        vars,
        requests: vec![QuotaRequestPreview {
            name: String::new(),
            method: "GET".into(),
            url,
            headers,
            body: String::new(),
            error,
        }],
        custom_script,
    })
}

pub fn default_script_for(_preset: &str, source: &QuotaSource) -> String {
    default_script(&source.preset, &source.credential)
}

/// 试查询：不落盘。GPUI 后端当前不包含各供应商适配器，返回带错误原因的快照与
/// 渲染后的请求预览，供用户核对地址/凭据/脚本。
pub fn query_test(
    dirs: &AppDirs,
    source: &QuotaSource,
    include_trace: bool,
) -> Result<QuotaQueryTrace, String> {
    if source.provider_id.trim().is_empty() {
        return Err("供应商 ID 不能为空".into());
    }
    let vars = script_vars(dirs, &source.preset, source)?;
    let requests = if include_trace { vars.requests.clone() } else { Vec::new() };
    let preview_error = vars
        .requests
        .first()
        .map(|request| request.error.clone())
        .unwrap_or_default();
    let error = if !preview_error.is_empty() {
        preview_error
    } else {
        "GPUI 桌面端暂未内置配额查询适配器，未发起网络请求".into()
    };
    let snapshot = QuotaSnapshot {
        provider_id: source.provider_id.trim().to_string(),
        provider_name: if source.provider_name.trim().is_empty() {
            source.provider_id.trim().to_string()
        } else {
            source.provider_name.trim().to_string()
        },
        plan_name: source.preset.clone(),
        base_url: vars
            .vars
            .iter()
            .find(|item| item.name == "baseUrl")
            .map(|item| item.value.clone())
            .unwrap_or_default(),
        account_label: source.account_username.clone().unwrap_or_default(),
        metrics: Vec::new(),
        fetched_at: String::new(),
        error,
    };
    Ok(QuotaQueryTrace {
        snapshot,
        response: None,
        logs: Vec::new(),
        script_error: None,
        requests,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn dirs(root: &std::path::Path) -> AppDirs {
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        let dirs = AppDirs::new(
            "quota-test",
            root.join("data"),
            root.join("config"),
            root.join("local"),
            Some(home),
        );
        assert!(crate::app_state::initialize(&dirs));
        dirs
    }

    fn source() -> QuotaSource {
        QuotaSource {
            provider_id: "zhipu".into(),
            provider_name: "智谱".into(),
            enabled: true,
            preset: "zhipu-coding-plan".into(),
            credential: "custom".into(),
            custom_credential: "sk-test".into(),
            base_url: "https://open.bigmodel.cn/api/paas/v4".into(),
            extra_vars: BTreeMap::from([("month".into(), "2026-12".into())]),
            ..QuotaSource::default()
        }
    }

    #[test]
    fn sources_roundtrip_and_validate_duplicates() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        assert!(load_sources(&dirs).unwrap().is_empty());
        let list = vec![source()];
        save_sources(&dirs, &list).unwrap();
        assert_eq!(load_sources(&dirs).unwrap(), list);
        let duplicate = vec![source(), source()];
        let error = save_sources(&dirs, &duplicate).unwrap_err();
        assert!(error.contains("重复"));
        assert_eq!(load_sources(&dirs).unwrap(), list);
    }

    #[test]
    fn script_vars_render_request_and_notes_missing_credentials() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let vars = script_vars(&dirs, "zhipu-coding-plan", &source()).unwrap();
        assert_eq!(vars.requests.len(), 1);
        assert_eq!(vars.requests[0].url, "https://open.bigmodel.cn/api/paas/v4/user/balance");
        assert_eq!(
            vars.requests[0].headers.get("Authorization").map(String::as_str),
            Some("Bearer sk-test")
        );
        assert_eq!(vars.vars.iter().find(|v| v.name == "month").unwrap().origin, "extra");
        assert_eq!(vars.vars.iter().find(|v| v.name == "token").unwrap().note, "登录 token 尚未捕获");

        let mut empty = source();
        empty.credential = "providerKey".into();
        let vars = script_vars(&dirs, "zhipu-coding-plan", &empty).unwrap();
        assert_eq!(vars.requests[0].error, "缺少凭据");

        let mut account = source();
        account.credential = "accountToken".into();
        let vars = script_vars(&dirs, "zhipu-coding-plan", &account).unwrap();
        assert_eq!(vars.requests[0].error, "登录 token 尚未捕获");
    }

    #[test]
    fn query_test_returns_snapshot_error_without_network() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let trace = query_test(&dirs, &source(), true).unwrap();
        assert!(trace.snapshot.error.contains("未发起网络请求"));
        assert_eq!(trace.requests.len(), 1);
        assert!(query_test(&dirs, &source(), false).unwrap().requests.is_empty());
        let mut bad = source();
        bad.provider_id.clear();
        assert!(query_test(&dirs, &bad, false).is_err());
    }
}
