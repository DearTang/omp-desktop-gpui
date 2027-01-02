//! 供应商模型清单拉取与 OpenRouter 模型元数据目录。
//!
//! 供应商 `GET {baseUrl}/models` 只返回模型 id；上下文长度、输出上限、
//! 输入/输出模态与推理能力从 OpenRouter 公开目录按模型名模糊匹配补全，
//! 目录缓存到数据目录 `openrouter-catalog.json`（20 小时 TTL，失败沿用旧缓存）。

use std::future::Future;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::host::AppDirs;

const CATALOG_URL: &str = "https://openrouter.ai/api/v1/models";
const CATALOG_TTL_MS: i64 = 20 * 60 * 60 * 1000;
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
const LIST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_MODELS: usize = 500;
/// 输出长度兜底值（接口未提供 `top_provider.max_completion_tokens` 时）。
pub const DEFAULT_OUTPUT_LENGTH: u64 = 131_072;

static RUNTIME: LazyLock<Result<tokio::runtime::Runtime, String>> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| format!("创建模型目录运行时失败：{error}"))
});

fn block_on<F: Future>(future: F) -> Result<F::Output, String> {
    RUNTIME
        .as_ref()
        .map_err(|error| error.clone())
        .map(|runtime| runtime.block_on(future))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/* ---------- 供应商模型列表 ---------- */

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelsResult {
    pub ok: bool,
    pub message: String,
    /// 去重排序后的模型 id 清单
    pub models: Vec<String>,
    /// 其中属于生图端点的模型 id（OpenRouter 的 `/images/models` 补充而来）
    #[serde(default)]
    pub image_models: Vec<String>,
}

/// 兼容三种 `GET /models` 响应形态：`{data:[{id}]}` / `{models:[{id}|"id"]}` / 裸数组。
fn collect_model_ids(payload: &Value) -> Vec<String> {
    fn push(entry: &Value, out: &mut Vec<String>) {
        let id = entry
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                entry
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .or_else(|| {
                entry
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        if let Some(id) = id {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
    }
    let candidates = payload
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| payload.get("models").and_then(Value::as_array))
        .or_else(|| payload.as_array());
    let mut out = Vec::new();
    if let Some(entries) = candidates {
        for entry in entries {
            push(entry, &mut out);
        }
    }
    out.sort();
    out.dedup();
    out
}

async fn fetch_provider_models(
    base_url: &str,
    api_key: Option<&str>,
    api: Option<&str>,
) -> Result<ProviderModelsResult, String> {
    let base = base_url.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err("Base URL 不能为空".into());
    }
    let client = crate::quota::http_client();
    let mut request = client
        .get(format!("{base}/models"))
        .timeout(LIST_TIMEOUT);
    let anthropic = api == Some("anthropic-messages") || base.to_lowercase().contains("anthropic");
    if let Some(key) = api_key.map(str::trim).filter(|value| !value.is_empty()) {
        request = request.bearer_auth(key);
        if anthropic {
            request = request
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01");
        }
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("请求失败：{}", crate::redact::scrub(&error.to_string())))?;
    let status = response.status();
    if !status.is_success() {
        return Ok(ProviderModelsResult {
            ok: false,
            message: format!("HTTP {}（检查 Base URL / API Key）", status.as_u16()),
            models: Vec::new(),
            image_models: Vec::new(),
        });
    }
    let payload: Value = response
        .json()
        .await
        .map_err(|error| format!("解析响应失败：{error}"))?;
    let mut models = collect_model_ids(&payload);

    // 生图模型不在 `/models` 里：OpenRouter 的 `/images/models` 才完整。
    // 该端点是 OpenRouter 专有，其它供应商返回 404 时静默忽略。
    let mut image_models: Vec<String> = Vec::new();
    if base.contains("openrouter") {
        if let Ok(ids) = fetch_openrouter_image_models(&client, &base, api_key).await {
            image_models = ids;
        }
        for id in &image_models {
            if !models.contains(id) {
                models.push(id.clone());
            }
        }
        models.sort();
    }
    models.truncate(MAX_MODELS);
    let message = if image_models.is_empty() {
        format!("{} 个模型", models.len())
    } else {
        format!("{} 个模型（含 {} 个生图）", models.len(), image_models.len())
    };
    log::info!("拉取供应商模型 base={base} → {message}");
    Ok(ProviderModelsResult {
        ok: true,
        message,
        models,
        image_models,
    })
}

async fn fetch_openrouter_image_models(
    client: &reqwest::Client,
    base: &str,
    api_key: Option<&str>,
) -> Result<Vec<String>, String> {
    let mut request = client
        .get(format!("{base}/images/models"))
        .timeout(LIST_TIMEOUT);
    if let Some(key) = api_key.map(str::trim).filter(|value| !value.is_empty()) {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let payload: Value = response.json().await.map_err(|error| error.to_string())?;
    Ok(collect_model_ids(&payload))
}

/// 拉取供应商模型列表（同步包装，供设置页后台线程调用）。
pub fn list_provider_models(
    base_url: &str,
    api_key: Option<&str>,
    api: Option<&str>,
) -> Result<ProviderModelsResult, String> {
    block_on(fetch_provider_models(base_url, api_key, api))?
}

/* ---------- OpenRouter 元数据目录 ---------- */

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub name: String,
    pub context_length: u64,
    #[serde(default = "default_output_length")]
    pub output_length: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_modalities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_modalities: Vec<String>,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

fn default_output_length() -> u64 {
    DEFAULT_OUTPUT_LENGTH
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub saved_at: i64,
    pub models: Vec<CatalogEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMetadata {
    pub matched: bool,
    pub context_length: Option<u64>,
    pub output_length: Option<u64>,
    pub images: Option<bool>,
    pub reasoning: Option<bool>,
    #[serde(default)]
    pub input_modalities: Vec<String>,
    #[serde(default)]
    pub output_modalities: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMetadataResult {
    pub fetched: bool,
    pub saved_at: i64,
    pub models: Vec<(String, ModelMetadata)>,
}

fn catalog_path(dirs: &AppDirs) -> PathBuf {
    dirs.data_file("openrouter-catalog.json")
}

fn read_catalog(dirs: &AppDirs) -> Option<Catalog> {
    let text = std::fs::read_to_string(catalog_path(dirs)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_catalog(dirs: &AppDirs, catalog: &Catalog) {
    let path = catalog_path(dirs);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string(catalog) {
        let _ = std::fs::write(path, text);
    }
}

/// 解析 OpenRouter `/api/v1/models` 响应。
fn parse_catalog(payload: &Value, saved_at: i64) -> Result<Catalog, String> {
    let array = payload
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "响应缺少 data 数组".to_string())?;
    let mut models: Vec<CatalogEntry> = array
        .iter()
        .filter_map(|item| {
            let raw_id = item.get("id").and_then(Value::as_str)?;
            // `~` 前缀是 OpenRouter 的动态别名，能力字段取路由里最大的那个，会虚高。
            if raw_id.starts_with('~') {
                return None;
            }
            let name = raw_id.rsplit('/').next()?.trim().to_lowercase();
            if name.is_empty() {
                return None;
            }
            let context_length = item
                .get("context_length")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if context_length == 0 {
                return None;
            }
            let output_length = item
                .get("top_provider")
                .and_then(|top| top.get("max_completion_tokens"))
                .and_then(Value::as_u64)
                .filter(|value| *value > 0)
                .unwrap_or(DEFAULT_OUTPUT_LENGTH);
            let modalities = |key: &str| {
                item.get("architecture")
                    .and_then(|arch| arch.get(key))
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|entry| entry.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let reasoning = item
                .get("supported_parameters")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter().any(|entry| {
                        entry
                            .as_str()
                            .map(|text| text.contains("reasoning"))
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
            let created_at = item
                .get("created")
                .and_then(Value::as_i64)
                .filter(|value| *value > 0)
                .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
                .map(|dt| dt.to_rfc3339());
            Some(CatalogEntry {
                name,
                context_length,
                output_length,
                input_modalities: modalities("input_modalities"),
                output_modalities: modalities("output_modalities"),
                reasoning,
                display_name: item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                created_at,
            })
        })
        .collect();
    if models.is_empty() {
        return Err("目录为空，保留上一次数据".into());
    }
    // 从新到旧：模糊匹配时优先命中新版模型
    models.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(Catalog { saved_at, models })
}

/// 在目录里为模型 id 找最贴切的一条：精确同名 > id 含目录名（最长）> 目录名含 id（最短）。
fn find_entry<'a>(catalog: &'a [CatalogEntry], model_id: &str) -> Option<&'a CatalogEntry> {
    let id = model_id.trim().to_lowercase();
    if id.is_empty() {
        return None;
    }
    if let Some(exact) = catalog.iter().find(|entry| entry.name == id) {
        return Some(exact);
    }
    let longest_contained = catalog
        .iter()
        .filter(|entry| !entry.name.is_empty() && id.contains(&entry.name))
        .max_by_key(|entry| entry.name.len());
    if longest_contained.is_some() {
        return longest_contained;
    }
    catalog
        .iter()
        .filter(|entry| !entry.name.is_empty() && entry.name.contains(&id))
        .min_by_key(|entry| entry.name.len())
}

fn metadata_for(catalog: &[CatalogEntry], id: &str) -> ModelMetadata {
    match find_entry(catalog, id) {
        Some(entry) => ModelMetadata {
            matched: true,
            context_length: Some(entry.context_length),
            output_length: Some(entry.output_length),
            images: Some(entry.input_modalities.iter().any(|item| item == "image")),
            reasoning: Some(entry.reasoning),
            input_modalities: entry.input_modalities.clone(),
            output_modalities: entry.output_modalities.clone(),
        },
        None => ModelMetadata::default(),
    }
}

async fn fetch_catalog(dirs: &AppDirs, force: bool) -> Result<Option<Catalog>, String> {
    let cached = read_catalog(dirs);
    if !force {
        if let Some(catalog) = &cached {
            if now_ms().saturating_sub(catalog.saved_at) < CATALOG_TTL_MS
                && !catalog.models.is_empty()
            {
                return Ok(Some(catalog.clone()));
            }
        }
    }
    let response = crate::quota::http_client()
        .get(CATALOG_URL)
        .timeout(FETCH_TIMEOUT)
        .send()
        .await;
    match response {
        Ok(resp) if resp.status().is_success() => {
            let payload: Value = resp
                .json()
                .await
                .map_err(|error| format!("解析响应失败：{error}"))?;
            let parsed = parse_catalog(&payload, now_ms())?;
            log::info!("OpenRouter 模型目录已更新：{} 条", parsed.models.len());
            write_catalog(dirs, &parsed);
            Ok(Some(parsed))
        }
        Ok(resp) => {
            let status = resp.status().as_u16();
            if let Some(catalog) = cached.filter(|catalog| !catalog.models.is_empty()) {
                log::warn!("OpenRouter 目录 HTTP {status}，沿用上一次缓存");
                return Ok(Some(catalog));
            }
            Err(format!("OpenRouter 目录 HTTP {status}"))
        }
        Err(error) => {
            let reason = crate::redact::scrub(&error.to_string());
            if let Some(catalog) = cached.filter(|catalog| !catalog.models.is_empty()) {
                log::warn!("OpenRouter 目录拉取失败（{reason}），沿用上一次缓存");
                return Ok(Some(catalog));
            }
            Err(format!("OpenRouter 目录拉取失败：{reason}"))
        }
    }
}

/// 按模型 id 批量查询 OpenRouter 目录元数据（目录不可用时返回 fetched=false，不阻断导入）。
pub fn lookup_model_metadata(
    dirs: &AppDirs,
    ids: &[String],
    refresh: bool,
) -> Result<ModelMetadataResult, String> {
    let catalog = block_on(fetch_catalog(dirs, refresh))??;
    let Some(catalog) = catalog else {
        return Ok(ModelMetadataResult::default());
    };
    let models = ids
        .iter()
        .map(|id| (id.clone(), metadata_for(&catalog.models, id)))
        .collect();
    Ok(ModelMetadataResult {
        fetched: true,
        saved_at: catalog.saved_at,
        models,
    })
}

/// 把目录输出上限收敛进「不超过上下文窗口 1/3」的区间，避免写入越界值。
pub fn clamp_output_tokens(value: u64, context_window: u64, ceiling: Option<u64>) -> u64 {
    if value == 0 {
        return 0;
    }
    let by_context = if context_window > 0 {
        context_window / 3
    } else {
        u64::MAX
    };
    let limit = match ceiling.filter(|ceiling| *ceiling > 0) {
        Some(ceiling) => by_context.min(ceiling),
        None => by_context,
    };
    value.min(limit)
}

/// 按供应商 Base URL 预选查询模板（只影响新配置初值）。
pub fn suggest_quota_preset(base_url: &str) -> &'static str {
    let raw = base_url.trim();
    if raw.is_empty() {
        return "generic-http";
    }
    let normalized = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let host = reqwest::Url::parse(&normalized)
        .ok()
        .and_then(|url| url.host_str().map(|host| host.to_lowercase()))
        .unwrap_or_default();
    if let Some(rest) = host.strip_prefix("api.minimax") {
        if let Some((middle, tld)) = rest.rsplit_once('.') {
            if middle.chars().all(|ch| ch.is_ascii_lowercase())
                && matches!(tld, "com" | "cn" | "io")
            {
                return "minimax-coding-plan";
            }
        }
    }
    if host == "api.stepfun.com" {
        return "step-plan";
    }
    if host == "api.stepfun.ai" {
        return "step-plan-intl";
    }
    if host == "api.z.ai" || host.ends_with("bigmodel.cn") {
        return "zhipu-coding-plan";
    }
    "generic-http"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(name: &str, ctx: u64, out: u64, created: &str) -> CatalogEntry {
        CatalogEntry {
            name: name.to_string(),
            context_length: ctx,
            output_length: out,
            input_modalities: vec![],
            output_modalities: vec![],
            reasoning: false,
            display_name: String::new(),
            created_at: Some(created.to_string()),
        }
    }

    #[test]
    fn collect_model_ids_handles_three_shapes_and_dedupes() {
        assert_eq!(
            collect_model_ids(&json!({"data":[{"id":"b"},{"id":"a"},{"id":"a"}]})),
            vec!["a", "b"]
        );
        assert_eq!(
            collect_model_ids(&json!({"models":[{"id":"m1"}, "m2"]})),
            vec!["m1", "m2"]
        );
        assert_eq!(collect_model_ids(&json!(["z", {"name": "y"}])), vec!["y", "z"]);
        assert!(collect_model_ids(&json!({})).is_empty());
    }

    #[test]
    fn parse_catalog_skips_alias_and_defaults_output() {
        let payload = json!({
            "data": [
                {"id": "~vendor/dynamic-latest", "context_length": 999999},
                {"id": "vendor/GLM-5.3-Flash", "context_length": 1048576,
                 "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
                 "supported_parameters": ["reasoning"], "created": 100},
                {"id": "vendor/no-ctx"},
            ]
        });
        let catalog = parse_catalog(&payload, 42).unwrap();
        assert_eq!(catalog.saved_at, 42);
        assert_eq!(catalog.models.len(), 1);
        let model = &catalog.models[0];
        assert_eq!(model.name, "glm-5.3-flash");
        assert_eq!(model.context_length, 1_048_576);
        assert_eq!(model.output_length, DEFAULT_OUTPUT_LENGTH);
        assert_eq!(model.input_modalities, vec!["text", "image"]);
        assert!(model.reasoning);
    }

    #[test]
    fn exact_name_wins_over_longer_newer_variant() {
        let catalog = vec![
            entry("glm-5.3-flashx", 1_048_576, 131_072, "2026-09-01T00:00:00Z"),
            entry("glm-5.3-flash", 200_000, 16_384, "2026-08-01T00:00:00Z"),
        ];
        let meta = metadata_for(&catalog, "glm-5.3-flash");
        assert_eq!(meta.context_length, Some(200_000));
        assert_eq!(meta.output_length, Some(16_384));
    }

    #[test]
    fn fuzzy_match_prefers_specific_and_handles_misses() {
        let catalog = vec![
            entry("qwen3.8-27b", 262_144, 8_192, "2026-08-14T00:00:00Z"),
            entry("qwen3.8-27b-20260801", 131_072, 4_096, "2026-08-01T00:00:00Z"),
        ];
        assert_eq!(
            metadata_for(&catalog, "Qwen/Qwen3.8-27B").context_length,
            Some(262_144)
        );
        assert_eq!(
            metadata_for(&catalog, "qwen3.8-27b-instruct").context_length,
            Some(262_144)
        );
        assert!(!metadata_for(&catalog, "no-such-model").matched);
    }

    #[test]
    fn lookup_uses_fresh_cache_without_network() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = AppDirs::new(
            "model-discovery-test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let catalog = Catalog {
            saved_at: now_ms(),
            models: vec![CatalogEntry {
                name: "glm-5.3-flash".into(),
                context_length: 1_048_576,
                output_length: 349_525,
                input_modalities: vec!["text".into(), "image".into()],
                output_modalities: vec!["text".into()],
                reasoning: true,
                ..CatalogEntry::default()
            }],
        };
        write_catalog(&dirs, &catalog);
        let result = lookup_model_metadata(&dirs, &["GLM-5.3-Flash".into()], false).unwrap();
        assert!(result.fetched);
        let (_, meta) = &result.models[0];
        assert!(meta.matched);
        assert_eq!(meta.context_length, Some(1_048_576));
        assert_eq!(meta.output_length, Some(349_525));
        assert_eq!(meta.images, Some(true));
        assert_eq!(meta.reasoning, Some(true));
    }

    #[test]
    fn clamp_output_tokens_respects_context_third_and_ceiling() {
        assert_eq!(clamp_output_tokens(349_525, 1_048_576, Some(349_525)), 349_525);
        assert_eq!(clamp_output_tokens(500_000, 300_000, None), 100_000);
        assert_eq!(clamp_output_tokens(500_000, 1_000_000, Some(64_000)), 64_000);
        assert_eq!(clamp_output_tokens(0, 100_000, None), 0);
    }

    #[test]
    fn suggest_quota_preset_matches_known_hosts() {
        assert_eq!(
            suggest_quota_preset("https://api.minimaxi.com/v1"),
            "minimax-coding-plan"
        );
        assert_eq!(
            suggest_quota_preset("https://api.minimax.cn/v1"),
            "minimax-coding-plan"
        );
        assert_eq!(
            suggest_quota_preset("https://api.minimax.cn.example.com/v1"),
            "generic-http"
        );
        assert_eq!(
            suggest_quota_preset("https://api.stepfun.com/v1"),
            "step-plan"
        );
        assert_eq!(
            suggest_quota_preset("https://api.stepfun.ai/v1"),
            "step-plan-intl"
        );
        assert_eq!(
            suggest_quota_preset("https://open.bigmodel.cn/api/paas/v4"),
            "zhipu-coding-plan"
        );
        assert_eq!(suggest_quota_preset("https://relay.example.com/v1"), "generic-http");
        assert_eq!(suggest_quota_preset(""), "generic-http");
    }
}
