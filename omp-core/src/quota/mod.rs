//! 配额源配置、提取脚本与查询引擎（GPUI 本地实现）。
//!
//! 配置落在应用数据目录的 `quota-sources.json`；凭据来自 `models.yml`
//! （`providerKey`）、`account-tokens.json`（`accountToken` / 控制台会话）或
//! 源自身的 `customCredential`。查询链路：preset 分派 → 适配器发请求拿原始
//! JSON → JS 提取脚本（QuickJS）产出统一 metric。

mod adapters;
mod extract;
mod script;
mod scripts;
mod step;
mod tokens;

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::file_storage;
use crate::host::AppDirs;
use crate::lock_util::lock;
use crate::model_catalog;

static QUOTA_LOCK: Mutex<()> = Mutex::new(());
const TIMEOUT_BOUNDS: (u64, u64) = (1, 60);
/// 声明式请求未填 `timeoutSec`（serde 默认 0）时的实际超时：10 秒，够 TLS 握手与慢网关。
const DEFAULT_REQUEST_TIMEOUT_SEC: u64 = 10;

/// 声明式请求的生效超时：0 视为未填走默认值，其余夹到边界内。
fn effective_timeout_sec(requested: u64) -> u64 {
    if requested == 0 {
        DEFAULT_REQUEST_TIMEOUT_SEC
    } else {
        requested.clamp(TIMEOUT_BOUNDS.0, TIMEOUT_BOUNDS.1)
    }
}

/// 默认脚本与适配器通道（如 StepFun planUsage）不匹配时，空脚本结果不能覆盖
/// 适配器已解析出的指标；用户自定义脚本保持覆盖语义（空就是空）。
fn should_apply_script_output(
    using_default_script: bool,
    script_empty: bool,
    snapshot_has_metrics: bool,
) -> bool {
    !using_default_script || !script_empty || !snapshot_has_metrics
}

/// 只有「通用配置」且用户显式填了 request（spec.url 非空）才忽略脚本声明块走单接口；
/// 其他预设（newapi 的 spec.url 是合成出来的）不能顶掉默认脚本的多接口声明。
fn prefer_single_declarative(preset: &str, extractor: &str, spec_url: &str) -> bool {
    preset == adapters::PRESET_GENERIC && extractor.trim().is_empty() && !spec_url.trim().is_empty()
}
const ERRORS_KEY: &str = "$errors";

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
    pub request: Option<HttpRequestSpec>,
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

impl QuotaSource {
    fn uses_provider_key(&self) -> bool {
        !matches!(self.credential.as_str(), "custom" | "accountToken")
    }

    fn auth_flow_name(&self) -> &str {
        self.auth_flow.as_deref().unwrap_or("").trim()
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSnapshot {
    pub provider_id: String,
    pub provider_name: String,
    pub plan_name: String,
    pub base_url: String,
    pub account_label: String,
    pub metrics: Vec<QuotaMetric>,
    #[serde(default)]
    pub supplements: Vec<QuotaMetric>,
    pub fetched_at: String,
    pub error: String,
    #[serde(default)]
    pub account_profile: String,
    #[serde(default)]
    pub capture_template: String,
}

impl QuotaSnapshot {
    pub fn new(provider_id: &str, provider_name: &str) -> Self {
        Self {
            provider_id: provider_id.to_string(),
            provider_name: provider_name.to_string(),
            fetched_at: extract::now_rfc3339(),
            ..Self::default()
        }
    }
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

/* ---------- 请求配置类型（供适配器与声明式查询） ---------- */

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PathSpec {
    pub paths: Vec<String>,
    pub scale: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct MetricSpec {
    pub key: String,
    pub kind: String,
    pub window: String,
    pub label: String,
    pub unit: String,
    pub used_percent: PathSpec,
    pub used: PathSpec,
    pub total: PathSpec,
    pub remaining: PathSpec,
    pub resets_at: PathSpec,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct HttpRequestSpec {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub auth_header: String,
    pub body: String,
    pub timeout_sec: u64,
    pub plan_name: Vec<String>,
    pub account_label: Vec<String>,
    pub metrics: Vec<MetricSpec>,
    #[serde(default)]
    pub supplements: Vec<MetricSpec>,
}

/* ---------- 配置存储 ---------- */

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
    let (sources, changed) = migrate_sources(read_sources_file(&sources_path(dirs))?);
    if changed {
        // 只读副实例写盘会被 require_writer 拒绝；内存迁移仍生效，下次保存时落盘。
        let _ = save_sources(dirs, &sources);
    }
    Ok(sources)
}

/// 存量配置迁移（幂等）：废弃预设 `newapi-account` → `newapi-balance` + 登录器，
/// 老声明式 `request` → 等价提取脚本。
fn migrate_sources(mut sources: Vec<QuotaSource>) -> (Vec<QuotaSource>, bool) {
    let mut changed = false;
    for source in &mut sources {
        if source.preset == adapters::PRESET_NEWAPI_ACCOUNT {
            source.preset = adapters::PRESET_NEWAPI.to_string();
            if source.auth_flow.as_deref().unwrap_or("").trim().is_empty() {
                source.auth_flow = Some("newapi-encrypted".to_string());
            }
            changed = true;
        }
        if source.extractor.trim().is_empty() {
            if let Some(request) = &source.request {
                if let Some(script) = scripts::migrate_request_to_script(request) {
                    source.extractor = script;
                    changed = true;
                }
            }
        }
    }
    (sources, changed)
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

/* ---------- 账号档案与默认端点 ---------- */

fn builtin_account_profile(preset: &str) -> Option<&'static str> {
    match preset {
        adapters::PRESET_ZHIPU => Some("zcode"),
        p if adapters::is_step_preset(p) => Some("stepfun"),
        _ => None,
    }
}

pub fn capture_template_profile(preset: &str) -> Option<&'static str> {
    match preset {
        adapters::PRESET_ZHIPU => Some("zcode"),
        adapters::PRESET_MINIMAX => Some("minimax"),
        p if adapters::is_step_preset(p) => Some("stepfun"),
        _ => None,
    }
}

pub fn account_profile_of(source: &QuotaSource) -> String {
    let explicit = source.account_profile.as_deref().unwrap_or("").trim();
    if !explicit.is_empty() {
        return explicit.to_string();
    }
    builtin_account_profile(&source.preset)
        .map(str::to_string)
        .unwrap_or_else(|| source.provider_id.trim().to_string())
}

fn default_base_url(source: &QuotaSource) -> &'static str {
    match source.preset.as_str() {
        adapters::PRESET_ZHIPU => {
            if source.international {
                "https://api.z.ai"
            } else {
                "https://bigmodel.cn"
            }
        }
        adapters::PRESET_MINIMAX => {
            if source.international {
                "https://api.minimax.io"
            } else {
                "https://api.minimaxi.com"
            }
        }
        adapters::PRESET_STEP => "https://api.stepfun.com",
        adapters::PRESET_STEP_INTL => "https://api.stepfun.ai",
        _ => "",
    }
}

fn effective_base_url(source: &QuotaSource) -> String {
    let configured = source.base_url.trim().trim_end_matches('/');
    if !configured.is_empty() {
        return configured.to_string();
    }
    default_base_url(source).to_string()
}

/* ---------- HTTP 客户端 ---------- */

pub(crate) fn http_client() -> reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        let mut builder = reqwest::Client::builder();
        if let Some(url) = crate::proxy::effective_url(None) {
            match reqwest::Proxy::all(&url) {
                Ok(proxy) => {
                    builder = builder.proxy(
                        proxy.no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,::1")),
                    )
                }
                Err(error) => log::warn!("配额查询代理地址不合法，改用直连：{error}"),
            }
        }
        builder
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    });
    CLIENT.clone()
}

fn block_on<F: Future>(future: F) -> Result<F::Output, String> {
    // 复用一个多线程运行时：每次刷新/试查询都新建 runtime 既浪费，构建失败返回错误。
    static RUNTIME: LazyLock<Result<tokio::runtime::Runtime, String>> = LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("创建配额查询运行时失败：{error}"))
    });
    RUNTIME
        .as_ref()
        .map_err(|error| error.clone())
        .map(|runtime| runtime.block_on(future))
}

/* ---------- 模板渲染与声明式查询 ---------- */

fn render_template(
    text: &str,
    source: &QuotaSource,
    credential: &str,
    login_vars: &BTreeMap<String, String>,
) -> String {
    let mut out = text
        .replace("{{apiKey}}", credential)
        .replace("{{token}}", credential)
        .replace("{{baseUrl}}", effective_base_url(source).as_str())
        .replace("{{providerId}}", source.provider_id.trim());
    for (name, value) in login_vars {
        out = out.replace(&format!("{{{{{name}}}}}"), value);
    }
    for (name, value) in &source.extra_vars {
        out = out.replace(&format!("{{{{{name}}}}}"), value);
    }
    out
}

fn render_url_template(text: &str, source: &QuotaSource) -> String {
    let mut out = text
        .replace("{{baseUrl}}", effective_base_url(source).as_str())
        .replace("{{providerId}}", source.provider_id.trim());
    for (name, value) in &source.extra_vars {
        out = out.replace(&format!("{{{{{name}}}}}"), value);
    }
    out
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct DeclaredRequest {
    pub name: String,
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub auth_header: String,
    pub body: String,
    pub timeout_sec: u64,
}

const MAX_DECLARED_REQUESTS: usize = 8;

fn parse_declared_requests(script: &str) -> Result<Vec<DeclaredRequest>, String> {
    let mut requests: Vec<DeclaredRequest> = Vec::new();
    let mut names = std::collections::HashSet::new();
    let mut in_block = false;
    for (index, raw_line) in script.lines().enumerate() {
        let line = raw_line.trim();
        if !in_block {
            if line == "// @quota-requests" {
                in_block = true;
            }
            continue;
        }
        let Some(payload) = line.strip_prefix("//") else {
            break;
        };
        let payload = payload.trim();
        if payload.is_empty() {
            continue;
        }
        let line_no = index + 1;
        let request: DeclaredRequest = serde_json::from_str(payload)
            .map_err(|error| format!("脚本第 {line_no} 行的接口声明不是合法 JSON：{error}"))?;
        let name = request.name.trim();
        if name.is_empty() {
            return Err(format!(
                "脚本第 {line_no} 行的接口声明缺少 name（响应合并对象用它做键）"
            ));
        }
        if name == ERRORS_KEY {
            return Err(format!(
                "脚本第 {line_no} 行的接口名不能是 {ERRORS_KEY}：这是保留键，失败原因挂在它下面"
            ));
        }
        if requests.len() >= MAX_DECLARED_REQUESTS {
            return Err(format!(
                "脚本第 {line_no} 行超出接口声明上限（最多 {MAX_DECLARED_REQUESTS} 个）"
            ));
        }
        if !names.insert(name.to_string()) {
            return Err(format!(
                "脚本第 {line_no} 行的接口名「{name}」重复：每个接口的名字要唯一"
            ));
        }
        if request.url.trim().is_empty() {
            return Err(format!("脚本第 {line_no} 行的接口「{name}」没有 url"));
        }
        requests.push(request);
    }
    Ok(requests)
}

async fn run_declarative(
    source: &QuotaSource,
    spec: &HttpRequestSpec,
    credential: &str,
    script: &str,
    login_vars: &BTreeMap<String, String>,
    prefer_single: bool,
) -> Result<(QuotaSnapshot, Value), String> {
    // prefer_single：用户填了「通用配置」request 且没写自定义脚本时，不能被默认模板里的
    // 示例声明块顶掉（否则配置的地址完全没被请求）。
    let declared = if prefer_single {
        Vec::new()
    } else {
        parse_declared_requests(script)?
    };
    if declared.is_empty() {
        return run_single_declarative(source, spec, credential, login_vars).await;
    }
    let mut handles = Vec::with_capacity(declared.len());
    for request in &declared {
        handles.push(fetch_one(source, request, credential, login_vars));
    }
    let results = futures_util::future::join_all(handles).await;

    let mut merged = serde_json::Map::new();
    let mut errors = serde_json::Map::new();
    let mut failures = Vec::new();
    for (request, result) in declared.iter().zip(results) {
        match result {
            Ok(value) => {
                merged.insert(request.name.trim().to_string(), value);
            }
            Err(error) => {
                failures.push(format!("{}：{}", request.name.trim(), error));
                errors.insert(request.name.trim().to_string(), Value::String(error));
            }
        }
    }
    if merged.is_empty() {
        return Err(format!("全部接口查询失败：{}", failures.join("；")));
    }
    if !errors.is_empty() {
        merged.insert(ERRORS_KEY.to_string(), Value::Object(errors));
    }

    let mut snapshot = QuotaSnapshot::new(&source.provider_id, &source.provider_name);
    snapshot.base_url = effective_base_url(source);
    Ok((snapshot, Value::Object(merged)))
}

async fn run_single_declarative(
    source: &QuotaSource,
    spec: &HttpRequestSpec,
    credential: &str,
    login_vars: &BTreeMap<String, String>,
) -> Result<(QuotaSnapshot, Value), String> {
    for placeholder in ["{{apiKey}}", "{{token}}"] {
        if spec.url.contains(placeholder) {
            return Err(format!(
                "查询地址里不能放 {placeholder}：凭据会随 URL 出现在错误信息与日志中，请改用请求头"
            ));
        }
    }
    let url = render_url_template(&spec.url, source);
    if url.trim().is_empty() {
        return Err("未配置查询地址".into());
    }
    let root = fetch_one(
        source,
        &DeclaredRequest {
            name: String::new(),
            method: spec.method.clone(),
            url: spec.url.clone(),
            headers: spec.headers.clone(),
            auth_header: spec.auth_header.clone(),
            body: spec.body.clone(),
            timeout_sec: spec.timeout_sec,
        },
        credential,
        login_vars,
    )
    .await?;

    let mut snapshot = QuotaSnapshot::new(&source.provider_id, &source.provider_name);
    snapshot.base_url = effective_base_url(source);
    if let Some(plan) = extract::text_at(&root, &spec.plan_name) {
        snapshot.plan_name = plan;
    }
    if let Some(account) = extract::text_at(&root, &spec.account_label) {
        snapshot.account_label = account;
    }
    for (index, metric_spec) in spec.metrics.iter().enumerate() {
        snapshot
            .metrics
            .push(extract_metric(&root, metric_spec, index));
    }
    for (index, metric_spec) in spec.supplements.iter().enumerate() {
        snapshot
            .supplements
            .push(extract_metric(&root, metric_spec, index));
    }
    Ok((snapshot, root))
}

fn validate_request(
    source: &QuotaSource,
    request: &DeclaredRequest,
    login_vars: &BTreeMap<String, String>,
) -> Result<(), String> {
    let where_ = if request.name.trim().is_empty() {
        String::new()
    } else {
        format!("接口「{}」的", request.name.trim())
    };
    for placeholder in ["{{apiKey}}", "{{token}}"] {
        if request.url.contains(placeholder) {
            return Err(format!(
                "{where_}查询地址里不能放 {placeholder}：凭据会随 URL 出现在错误信息与日志中，请改用请求头"
            ));
        }
    }
    let url = render_url_template(&request.url, source);
    if url.trim().is_empty() {
        return Err(format!("{where_}未配置查询地址"));
    }
    if let Some(variable) = unresolved_template_var(&url) {
        return Err(format!(
            "{where_}查询地址里有未填写的变量 {variable}，请在自定义变量里填写"
        ));
    }
    let parsed = reqwest::Url::parse(&url).map_err(|error| {
        if source.base_url.trim().is_empty() && url.starts_with('/') {
            return format!(
                "{where_}未配置查询地址：Base URL 为空。请在配置里填写完整地址，如 https://relay.example.com"
            );
        }
        format!(
            "{where_}查询地址不是合法的 URL：{url}（{error}）。Base URL 需填完整地址，如 https://relay.example.com"
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "{where_}查询地址只支持 http/https，当前是 {}：{url}",
            parsed.scheme()
        ));
    }
    for (name, value) in &request.headers {
        if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err() {
            return Err(format!("{where_}请求头名不合法：{name}"));
        }
        let rendered = render_template(value, source, "", login_vars);
        if let Some(variable) = unresolved_template_var(&rendered) {
            return Err(format!(
                "{where_}请求头 {name} 有未填写的变量 {variable}，请在自定义变量里填写"
            ));
        }
        if reqwest::header::HeaderValue::from_str(&rendered).is_err() {
            return Err(format!(
                "{where_}请求头 {name} 的值含非法字符（控制字符或非 ASCII）：{}",
                crate::redact::scrub(&rendered)
            ));
        }
    }
    Ok(())
}

/// 模板渲染后仍残留的 `{{变量}}`：说明 extraVars 缺键，发出去会把字面量当值。
fn unresolved_template_var(rendered: &str) -> Option<&str> {
    let start = rendered.find("{{")?;
    let end = rendered[start + 2..].find("}}")? + start + 4;
    Some(&rendered[start..end])
}

const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// 读取响应体并限制大小：上游/中转站返回超大响应不能把进程内存吃满。
pub(crate) async fn read_limited_text(response: reqwest::Response) -> Result<String, String> {
    use futures_util::StreamExt as _;
    if response
        .content_length()
        .is_some_and(|length| length as usize > MAX_RESPONSE_BYTES)
    {
        return Err("配额响应过大（超过 8 MB）".into());
    }
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("配额响应读取失败：{error}"))?;
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err("配额响应过大（超过 8 MB）".into());
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| "配额响应不是 UTF-8 文本".into())
}

/// 读取并解析 JSON 响应（同样带大小上限）。
pub(crate) async fn read_limited_json(response: reqwest::Response) -> Result<Value, String> {
    let text = read_limited_text(response).await?;
    serde_json::from_str(&text).map_err(|error| format!("配额响应解析失败：{error}"))
}

async fn fetch_one(
    source: &QuotaSource,
    request: &DeclaredRequest,
    credential: &str,
    login_vars: &BTreeMap<String, String>,
) -> Result<Value, String> {
    validate_request(source, request, login_vars)?;
    let where_ = if request.name.trim().is_empty() {
        String::new()
    } else {
        format!("接口「{}」的", request.name.trim())
    };
    let url = render_url_template(&request.url, source);
    let method = match request.method.trim().to_ascii_uppercase().as_str() {
        "" | "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        other => return Err(format!("{where_}不支持的请求方法：{other}")),
    };
    let timeout = effective_timeout_sec(request.timeout_sec);
    let mut builder = http_client()
        .request(method, &url)
        .timeout(Duration::from_secs(timeout));
    let explicit_auth = request
        .headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("authorization"));
    if !explicit_auth && !credential.is_empty() {
        match request.auth_header.as_str() {
            "bearer" => builder = builder.header("Authorization", format!("Bearer {credential}")),
            "raw" => builder = builder.header("Authorization", credential),
            _ => {}
        }
    }
    for (name, value) in &request.headers {
        builder = builder.header(
            name.as_str(),
            render_template(value, source, credential, login_vars),
        );
    }
    if !request.body.trim().is_empty() {
        builder = builder.body(render_template(
            &request.body,
            source,
            credential,
            login_vars,
        ));
    }

    let response = builder
        .send()
        .await
        .map_err(|error| format!("配额请求失败：{}", crate::redact::scrub(&error.to_string())))?;
    let status = response.status();
    let text = read_limited_text(response).await?;
    if !status.is_success() {
        if matches!(status.as_u16(), 401 | 403) {
            let snippet: String = text.chars().take(200).collect();
            return Err(format!(
                "配额接口返回 HTTP {status}：{}",
                crate::redact::scrub(&snippet)
            ));
        }
        return Err(format!("配额接口返回 HTTP {status}"));
    }
    serde_json::from_str(&text).map_err(|error| format!("配额响应不是合法 JSON：{error}"))
}

pub(crate) fn extract_metric(root: &Value, spec: &MetricSpec, index: usize) -> QuotaMetric {
    let key = match spec.key.trim() {
        "" => format!("m{index}"),
        key => key.to_string(),
    };
    let kind = match spec.kind.trim() {
        "" if !spec.used_percent.paths.is_empty() => "percent",
        "" => "amount",
        kind => kind,
    };
    let window = match spec.window.trim() {
        "" => "none",
        window => window,
    };
    QuotaMetric {
        key,
        kind: kind.to_string(),
        window: window.to_string(),
        label: spec.label.trim().to_string(),
        unit: spec.unit.trim().to_string(),
        used_percent: extract::number_at(root, &spec.used_percent),
        used: extract::number_at(root, &spec.used),
        total: extract::number_at(root, &spec.total),
        remaining: extract::number_at(root, &spec.remaining),
        resets_at: spec
            .resets_at
            .paths
            .iter()
            .filter_map(|path| extract::value_at(root, path))
            .find_map(extract::timestamp_to_rfc3339)
            .unwrap_or_default(),
    }
}

fn apply_script_output(
    snapshot: &mut QuotaSnapshot,
    out: script::ScriptOutput,
    preserve_adapter_plan: bool,
) {
    // 默认脚本不覆盖适配器已解析出的套餐名（如智谱订阅接口优先于 data.level）。
    if !out.plan_name.is_empty()
        && !(preserve_adapter_plan && !snapshot.plan_name.is_empty())
    {
        snapshot.plan_name = out.plan_name;
    }
    if !out.account_label.is_empty() {
        snapshot.account_label = out.account_label;
    }
    snapshot.metrics = out.metrics;
    snapshot.supplements = out.supplements;
    extract::normalize(snapshot);
}

/* ---------- 统一入口 ---------- */

fn resolve_credential(dirs: &AppDirs, source: &QuotaSource) -> String {
    let profile = account_profile_of(source);
    if source.credential == "accountToken" {
        return tokens::read_token(dirs, &profile).unwrap_or_default();
    }
    if source.uses_provider_key() {
        return model_catalog::load_providers(dirs)
            .ok()
            .and_then(|providers| {
                providers
                    .into_iter()
                    .find(|entry| entry.id == source.provider_id.trim())
            })
            .map(|entry| entry.api_key.trim().to_string())
            .unwrap_or_default();
    }
    source.custom_credential.trim().to_string()
}

async fn run_query_once(
    source: &QuotaSource,
    dirs: &AppDirs,
    credential: &str,
    script: &str,
    login_vars: &BTreeMap<String, String>,
    profile: &str,
    step_site: Option<bool>,
) -> Result<(QuotaSnapshot, Value), String> {
    match source.preset.as_str() {
        adapters::PRESET_ZHIPU => adapters::query_zhipu(source, credential).await,
        adapters::PRESET_MINIMAX => {
            adapters::query_minimax(source, credential, profile, dirs).await
        }
        p if adapters::is_step_preset(p) => {
            step::query_step(source, credential, profile, dirs, step_site.unwrap_or(false)).await
        }
        _ => {
            let spec = adapters::resolve_request(source);
            let prefer_single =
                prefer_single_declarative(&source.preset, &source.extractor, &spec.url);
            run_declarative(source, &spec, credential, script, login_vars, prefer_single).await
        }
    }
}

async fn query_traced_inner(
    source: &QuotaSource,
    dirs: &AppDirs,
    with_preview: bool,
) -> Result<QuotaQueryTrace, String> {
    let credential = resolve_credential(dirs, source);
    let login_vars = BTreeMap::new();
    let profile = account_profile_of(source);
    let using_default_script = source.extractor.trim().is_empty();
    let script = if using_default_script {
        scripts::default_script(&source.preset, source).unwrap_or_default()
    } else {
        source.extractor.clone()
    };
    let step_site =
        adapters::is_step_preset(&source.preset).then(|| adapters::step_international(&source.preset));
    let (mut snapshot, raw) = run_query_once(
        source,
        dirs,
        &credential,
        &script,
        &login_vars,
        &profile,
        step_site,
    )
    .await?;
    let mut logs = Vec::new();
    let mut script_error = None;
    if !script.trim().is_empty() {
        // QuickJS 脚本同步执行（最长 2 秒）；放到阻塞线程池，避免占住 async 运行时
        // 唯一线程拖慢同一批查询里的其他 HTTP 请求与超时计时器。
        let script_for_task = script.clone();
        let raw_for_task = raw.clone();
        let executed = tokio::task::spawn_blocking(move || {
            script::run_extractor_detailed(&script_for_task, &raw_for_task)
        })
        .await;
        let executed = executed
            .map_err(|error| format!("配额脚本执行任务异常：{error}"))?;
        match executed {
            Ok((out, captured)) => {
                // 默认脚本与适配器通道（如 StepFun planUsage）不匹配时，空脚本结果不能
                // 覆盖适配器已解析出的指标；用户自定义脚本保持覆盖语义（空就是空）。
                let script_empty = out.metrics.is_empty() && out.supplements.is_empty();
                if should_apply_script_output(
                    using_default_script,
                    script_empty,
                    !snapshot.metrics.is_empty(),
                ) {
                    apply_script_output(&mut snapshot, out, using_default_script);
                }
                logs = captured;
            }
            Err(error) => {
                if snapshot.error.trim().is_empty() {
                    snapshot.error = error.to_string();
                }
                script_error = Some(QuotaScriptError {
                    message: error.message.clone(),
                    line: error.line,
                    column: error.column,
                });
            }
        }
    }
    snapshot.provider_id = source.provider_id.trim().to_string();
    if snapshot.provider_name.trim().is_empty() {
        snapshot.provider_name = source.provider_name.trim().to_string();
    }
    if snapshot.fetched_at.is_empty() {
        snapshot.fetched_at = extract::now_rfc3339();
    }
    snapshot.account_profile = profile;
    snapshot.capture_template = capture_template_profile(&source.preset)
        .unwrap_or_default()
        .to_string();
    extract::normalize(&mut snapshot);
    Ok(QuotaQueryTrace {
        snapshot,
        response: Some(raw),
        logs,
        script_error,
        requests: if with_preview {
            preview_requests(source, &credential, &login_vars)
        } else {
            Vec::new()
        },
    })
}

fn preview_requests(
    source: &QuotaSource,
    credential: &str,
    login_vars: &BTreeMap<String, String>,
) -> Vec<QuotaRequestPreview> {
    let script = if source.extractor.trim().is_empty() {
        scripts::default_script(&source.preset, source).unwrap_or_default()
    } else {
        source.extractor.clone()
    };
    let spec = adapters::resolve_request(source);
    // 与 run_query_once 同口径：通用配置显式填了 request 时实际走单接口，预览也不能展示模板声明。
    let prefer_single = prefer_single_declarative(&source.preset, &source.extractor, &spec.url);
    let declared = if prefer_single {
        Vec::new()
    } else {
        match parse_declared_requests(&script) {
            Ok(declared) => declared,
            Err(error) => {
                return vec![QuotaRequestPreview {
                    name: String::new(),
                    method: String::new(),
                    url: String::new(),
                    headers: BTreeMap::new(),
                    body: String::new(),
                    error,
                }]
            }
        }
    };
    let requests: Vec<DeclaredRequest> = if declared.is_empty() {
        if spec.url.trim().is_empty() {
            return Vec::new();
        }
        vec![DeclaredRequest {
            name: String::new(),
            method: spec.method,
            url: spec.url,
            headers: spec.headers,
            auth_header: spec.auth_header,
            body: spec.body,
            timeout_sec: spec.timeout_sec,
        }]
    } else {
        declared
    };
    requests
        .into_iter()
        .map(|request| {
            let mut error = String::new();
            for placeholder in ["{{apiKey}}", "{{token}}"] {
                if request.url.contains(placeholder) {
                    error = format!("查询地址里不能放 {placeholder}：凭据会随 URL 出现在错误信息与日志中，请改用请求头");
                }
            }
            let mut headers = BTreeMap::new();
            for (name, value) in &request.headers {
                headers.insert(name.clone(), render_template(value, source, credential, login_vars));
            }
            let explicit_auth = headers
                .keys()
                .any(|name| name.eq_ignore_ascii_case("authorization"));
            if !explicit_auth && !credential.is_empty() {
                match request.auth_header.as_str() {
                    "bearer" => {
                        headers.insert("Authorization".into(), format!("Bearer {credential}"));
                    }
                    "raw" => {
                        headers.insert("Authorization".into(), credential.to_string());
                    }
                    _ => {}
                }
            }
            QuotaRequestPreview {
                name: request.name.trim().to_string(),
                method: if request.method.trim().is_empty() {
                    "GET".to_string()
                } else {
                    request.method.trim().to_ascii_uppercase()
                },
                url: render_url_template(&request.url, source),
                headers,
                body: render_template(&request.body, source, credential, login_vars),
                error,
            }
        })
        .collect()
}

pub async fn query(dirs: &AppDirs, source: &QuotaSource) -> Result<QuotaSnapshot, String> {
    query_traced_inner(source, dirs, false)
        .await
        .map(|trace| trace.snapshot)
}

pub async fn query_traced(dirs: &AppDirs, source: &QuotaSource) -> Result<QuotaQueryTrace, String> {
    query_traced_inner(source, dirs, true).await
}

/// 刷新全部启用源；单源失败也返回带 `error` 的快照。
pub fn refresh_all(dirs: &AppDirs) -> Vec<QuotaSnapshot> {
    let sources = match load_sources(dirs) {
        Ok(sources) => sources,
        Err(error) => {
            log::warn!("读取配额源配置失败：{error}");
            return Vec::new();
        }
    };
    let enabled: Vec<QuotaSource> = sources.into_iter().filter(|source| source.enabled).collect();
    block_on(async {
        let handles = enabled.iter().map(|source| async {
            match query_traced_inner(source, dirs, false).await {
                Ok(trace) => trace.snapshot,
                Err(error) => {
                    let mut snapshot =
                        QuotaSnapshot::new(&source.provider_id, &source.provider_name);
                    snapshot.plan_name = source.preset.clone();
                    snapshot.base_url = effective_base_url(source);
                    snapshot.account_label = source.account_username.clone().unwrap_or_default();
                    snapshot.account_profile = account_profile_of(source);
                    snapshot.error = error;
                    snapshot
                }
            }
        });
        futures_util::future::join_all(handles).await
    })
    .unwrap_or_else(|error| {
        log::error!("{error}");
        Vec::new()
    })
}

/// 该 preset 的默认提取脚本（Rust 侧生成，供编辑器重置与变量弹窗使用）。
pub fn script_vars(
    dirs: &AppDirs,
    preset: &str,
    source: &QuotaSource,
) -> Result<QuotaScriptVars, String> {
    let credential = resolve_credential(dirs, source);
    let mut vars = vec![
        QuotaScriptVar {
            name: "baseUrl".into(),
            value: effective_base_url(source),
            origin: "builtin".into(),
            secret: false,
            note: String::new(),
        },
        QuotaScriptVar {
            name: "providerId".into(),
            value: source.provider_id.trim().to_string(),
            origin: "builtin".into(),
            secret: false,
            note: String::new(),
        },
    ];
    let credential_note = if credential.trim().is_empty() {
        match source.credential.as_str() {
            "accountToken" => "尚未捕获登录 token：点「登录 token」旁的抓取按钮登录一次",
            "custom" => "自定义凭据还是空的",
            _ => "该供应商在模型配置里没有 API Key",
        }
        .to_string()
    } else {
        String::new()
    };
    for name in ["apiKey", "token"] {
        vars.push(QuotaScriptVar {
            name: name.into(),
            value: credential.clone(),
            origin: "credential".into(),
            secret: true,
            note: credential_note.clone(),
        });
    }
    for (name, value) in &source.extra_vars {
        vars.push(QuotaScriptVar {
            name: name.clone(),
            value: value.clone(),
            origin: "extra".into(),
            secret: false,
            note: if value.trim().is_empty() {
                "值为空"
            } else {
                ""
            }
            .to_string(),
        });
    }
    let _ = preset;
    Ok(QuotaScriptVars {
        vars,
        requests: preview_requests(source, &credential, &BTreeMap::new()),
        custom_script: !source.extractor.trim().is_empty(),
    })
}

pub fn default_script_for(preset: &str, source: &QuotaSource) -> String {
    scripts::default_script(preset, source).unwrap_or_default()
}

/// 试查询：同步包装（设置页与单测调用）。不落盘。
pub fn query_test(
    dirs: &AppDirs,
    source: &QuotaSource,
    include_trace: bool,
) -> Result<QuotaQueryTrace, String> {
    if source.provider_id.trim().is_empty() {
        return Err("供应商 ID 不能为空".into());
    }
    let mut trace = block_on(query_traced_inner(source, dirs, include_trace))??;
    if !include_trace {
        trace.response = None;
        trace.requests.clear();
    }
    Ok(trace)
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
    fn load_sources_migrates_legacy_preset_and_request() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let legacy = serde_json::json!({
            "version": 1,
            "sources": [{
                "providerId": "relay",
                "providerName": "Relay",
                "enabled": true,
                "preset": "newapi-account",
                "credential": "custom",
                "customCredential": "token",
                "request": {
                    "url": "https://relay.example.com/api/user/self",
                    "metrics": [{
                        "key": "balance", "kind": "amount", "window": "none",
                        "remaining": { "paths": ["data.quota"], "scale": 0.000002 }
                    }]
                }
            }]
        });
        let path = sources_path(&dirs);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, legacy.to_string()).unwrap();
        let sources = load_sources(&dirs).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].preset, adapters::PRESET_NEWAPI);
        assert_eq!(sources[0].auth_flow.as_deref(), Some("newapi-encrypted"));
        assert!(
            sources[0].extractor.contains("function extract"),
            "老 request 应迁移成提取脚本：{}",
            sources[0].extractor
        );
        // 写者实例会把迁移结果落盘，再次读入不再变化。
        let reloaded = load_sources(&dirs).unwrap();
        assert_eq!(reloaded[0].preset, adapters::PRESET_NEWAPI);
        assert_eq!(reloaded[0].extractor, sources[0].extractor);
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
    fn script_vars_render_declared_requests_and_note_missing_credentials() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let mut generic = source();
        generic.preset = "generic-http".into();
        generic.extractor = "// @quota-requests\n// {\"name\":\"balance\",\"method\":\"GET\",\"url\":\"{{baseUrl}}/api/user/self\",\"authHeader\":\"bearer\"}\n".into();
        let vars = script_vars(&dirs, "generic-http", &generic).unwrap();
        assert_eq!(vars.requests.len(), 1);
        assert_eq!(
            vars.requests[0].url,
            "https://open.bigmodel.cn/api/paas/v4/api/user/self"
        );
        assert_eq!(
            vars.requests[0].headers.get("Authorization").map(String::as_str),
            Some("Bearer sk-test")
        );
        assert_eq!(vars.vars.iter().find(|v| v.name == "month").unwrap().origin, "extra");

        let mut empty = source();
        empty.credential = "providerKey".into();
        let vars = script_vars(&dirs, "zhipu-coding-plan", &empty).unwrap();
        assert!(vars.vars.iter().find(|v| v.name == "apiKey").unwrap().note.contains("API Key"));

        let mut account = source();
        account.credential = "accountToken".into();
        let vars = script_vars(&dirs, "zhipu-coding-plan", &account).unwrap();
        assert!(vars.vars.iter().find(|v| v.name == "token").unwrap().note.contains("登录 token"));
    }

    #[test]
    fn query_test_rejects_empty_provider_id() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let mut bad = source();
        bad.provider_id.clear();
        assert!(query_test(&dirs, &bad, false).is_err());
    }

    #[test]
    fn query_test_reports_empty_base_url_for_generic_script() {
        let temp = tempdir().unwrap();
        let dirs = dirs(temp.path());
        let mut generic = source();
        generic.preset = "generic-http".into();
        generic.base_url.clear();
        generic.extractor = "// @quota-requests\n// {\"name\":\"balance\",\"method\":\"GET\",\"url\":\"{{baseUrl}}/api/user/self\"}\n".into();
        let error = query_test(&dirs, &generic, true).unwrap_err();
        assert!(error.contains("未配置查询地址"), "{error}");
    }

    #[test]
    fn 声明式超时未填时用默认十秒() {
        assert_eq!(effective_timeout_sec(0), DEFAULT_REQUEST_TIMEOUT_SEC);
        assert_eq!(effective_timeout_sec(1), 1);
        assert_eq!(effective_timeout_sec(5), 5);
        assert_eq!(effective_timeout_sec(999), TIMEOUT_BOUNDS.1);
    }

    #[test]
    fn 通用配置显式请求才走单接口() {
        assert!(prefer_single_declarative(
            adapters::PRESET_GENERIC,
            "",
            "https://relay.example.com/api/user/self"
        ));
        // newapi 的 spec.url 是 resolve_request 合成出来的，不能顶掉账号密码脚本的两接口声明
        assert!(!prefer_single_declarative(
            adapters::PRESET_NEWAPI,
            "",
            "https://relay.example.com/api/user/self"
        ));
        assert!(!prefer_single_declarative(
            adapters::PRESET_GENERIC,
            "function extract(r) { return { metrics: [], supplements: [] } }",
            "https://relay.example.com/api/user/self"
        ));
        assert!(!prefer_single_declarative(adapters::PRESET_GENERIC, "", ""));
    }

    #[test]
    fn validate_request_rejects_unresolved_placeholder() {
        let mut generic = source();
        generic.preset = adapters::PRESET_GENERIC.into();
        generic.extractor = scripts::newapi_account_password_script();
        let request = parse_declared_requests(&generic.extractor).unwrap()[0].clone();
        let error = validate_request(&generic, &request, &BTreeMap::new()).unwrap_err();
        assert!(error.contains("userId"), "{error}");
        generic.extra_vars.insert("userId".into(), "42".into());
        validate_request(&generic, &request, &BTreeMap::new()).expect("填写 userId 后应通过");
    }

    #[test]
    fn preview_requests_prefers_explicit_request_for_generic_preset() {
        let mut generic = source();
        generic.preset = adapters::PRESET_GENERIC.into();
        generic.base_url.clear();
        generic.extractor.clear();
        generic.request = Some(HttpRequestSpec {
            url: "https://relay.example.com/api/user/self".into(),
            ..Default::default()
        });
        let previews = preview_requests(&generic, "", &BTreeMap::new());
        assert_eq!(previews.len(), 1, "应只预览显式单接口：{previews:?}");
        assert_eq!(previews[0].url, "https://relay.example.com/api/user/self");
    }

    #[test]
    fn 默认脚本空输出不覆盖适配器指标() {
        // 用户自定义脚本：空就是空（覆盖）
        assert!(should_apply_script_output(false, true, true));
        // 默认脚本 + 空输出 + 适配器已有指标：保留适配器结果
        assert!(!should_apply_script_output(true, true, true));
        // 默认脚本 + 非空输出：正常覆盖
        assert!(should_apply_script_output(true, false, true));
        // 默认脚本 + 空输出 + 适配器也没指标：apply 无影响
        assert!(should_apply_script_output(true, true, false));
    }
}
