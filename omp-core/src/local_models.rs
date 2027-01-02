//! 本地模型一键接入：探测 Ollama / LM Studio，拉取模型清单并写入 `models.yml`。
//!
//! 只做本机回环地址探测（127.0.0.1），不访问外网；已有同 id 供应商时合并模型、
//! 保留既有字段（apiKey / baseUrl 等），不覆盖用户配置。

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::{json, Value};

use crate::host::AppDirs;
use crate::model_catalog::{self, ModelEntry, ProviderEntry};

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_MODELS: usize = 500;

static RUNTIME: LazyLock<Result<tokio::runtime::Runtime, String>> = LazyLock::new(|| {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("创建本地模型探测运行时失败：{error}"))
});

fn block_on<F: Future>(future: F) -> Result<F::Output, String> {
    RUNTIME
        .as_ref()
        .map_err(|error| error.clone())
        .map(|runtime| runtime.block_on(future))
}

/// 内置本地推理服务预设。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalPreset {
    Ollama,
    LmStudio,
}

impl LocalPreset {
    pub const ALL: [LocalPreset; 2] = [Self::Ollama, Self::LmStudio];

    pub fn id(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
        }
    }

    pub fn base_url(self) -> &'static str {
        match self {
            Self::Ollama => "http://127.0.0.1:11434",
            Self::LmStudio => "http://127.0.0.1:1234/v1",
        }
    }

    /// 写入 `models.yml` 的接口协议名（与 omp 配置一致）。
    pub fn api(self) -> &'static str {
        match self {
            Self::Ollama => "ollama-chat",
            Self::LmStudio => "openai-completions",
        }
    }

    fn models_url(self) -> String {
        match self {
            Self::Ollama => format!("{}/api/tags", self.base_url()),
            Self::LmStudio => format!("{}/models", self.base_url()),
        }
    }

    fn new_provider(self) -> ProviderEntry {
        ProviderEntry {
            id: self.id().to_string(),
            alias: format!("{}（本地）", self.label()),
            base_url: self.base_url().to_string(),
            api_key: String::new(),
            api: self.api().to_string(),
            auth_header: false,
            auth: None,
            headers: BTreeMap::new(),
            models: Vec::new(),
            enabled: None,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportOutcome {
    pub provider_id: String,
    pub label: String,
    /// 本次新增的模型数（已存在的不重复计）。
    pub added: usize,
    /// 合并后该供应商的模型总数。
    pub total: usize,
    pub provider: ProviderEntry,
}

fn model_entry(id: &str) -> ModelEntry {
    serde_json::from_value::<ModelEntry>(json!({ "id": id, "name": id })).unwrap_or_else(|_| ModelEntry {
        id: id.to_string(),
        alias: String::new(),
        name: id.to_string(),
        context_window: 0,
        max_tokens: 0,
        reasoning: false,
        thinking_levels: Vec::new(),
        input: Vec::new(),
        supports_tools: false,
        api: None,
        thinking: None,
        extra: BTreeMap::new(),
    })
}

/// 解析 Ollama `/api/tags` 与 LM Studio `/v1/models` 两种响应里的模型 id。
fn collect_models(preset: LocalPreset, payload: &Value) -> Vec<String> {
    let mut out = Vec::new();
    match preset {
        LocalPreset::Ollama => {
            for entry in payload
                .get("models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let name = entry
                    .get("name")
                    .and_then(Value::as_str)
                    .or_else(|| entry.get("model").and_then(Value::as_str));
                if let Some(name) = name {
                    out.push(name.trim().to_string());
                }
            }
        }
        LocalPreset::LmStudio => {
            for entry in payload
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(id) = entry.get("id").and_then(Value::as_str) {
                    out.push(id.trim().to_string());
                }
            }
        }
    }
    out.retain(|id| !id.is_empty());
    out.sort();
    out.dedup();
    out.truncate(MAX_MODELS);
    out
}

async fn fetch_models(preset: LocalPreset, url: &str) -> Result<Vec<String>, String> {
    let response = crate::quota::http_client()
        .get(url)
        .timeout(PROBE_TIMEOUT)
        .send()
        .await
        .map_err(|error| {
            format!(
                "未检测到 {}（{url}）：{}",
                preset.label(),
                crate::redact::scrub(&error.to_string())
            )
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "{} 返回 HTTP {}（{url}）",
            preset.label(),
            response.status().as_u16()
        ));
    }
    let payload: Value = response
        .json()
        .await
        .map_err(|error| format!("解析 {} 模型列表失败：{error}", preset.label()))?;
    Ok(collect_models(preset, &payload))
}

/// 探测指定预设并返回模型 id 清单（同步）。
pub fn probe(preset: LocalPreset) -> Result<Vec<String>, String> {
    block_on(fetch_models(preset, &preset.models_url()))?
}

fn merge_models(provider: &mut ProviderEntry, models: &[String]) -> usize {
    let mut added = 0usize;
    for id in models {
        if provider.models.iter().any(|model| model.id == *id) {
            continue;
        }
        provider.models.push(model_entry(id));
        added += 1;
    }
    added
}

fn import_with(dirs: &AppDirs, preset: LocalPreset, url: &str) -> Result<ImportOutcome, String> {
    let models = block_on(fetch_models(preset, url))??;
    if models.is_empty() {
        return Err(format!(
            "{} 已响应但没有可用模型（{url}）",
            preset.label()
        ));
    }
    let providers = model_catalog::load_providers(dirs)?;
    let mut provider = providers
        .into_iter()
        .find(|provider| provider.id == preset.id())
        .unwrap_or_else(|| preset.new_provider());
    if provider.base_url.trim().is_empty() {
        provider.base_url = preset.base_url().to_string();
    }
    if provider.api.trim().is_empty() {
        provider.api = preset.api().to_string();
    }
    let added = merge_models(&mut provider, &models);
    let total = provider.models.len();
    model_catalog::save_provider(dirs, provider.clone())?;
    log::info!(
        "本地模型已接入 provider={} added={added} total={total}",
        preset.id()
    );
    Ok(ImportOutcome {
        provider_id: preset.id().to_string(),
        label: preset.label().to_string(),
        added,
        total,
        provider,
    })
}

/// 探测本地服务并写入 `models.yml`；已有同 id 供应商时合并模型。
pub fn import(dirs: &AppDirs, preset: LocalPreset) -> Result<ImportOutcome, String> {
    import_with(dirs, preset, &preset.models_url())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread;

    struct Stub {
        url: String,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl Stub {
        fn start(body: &'static str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let handle = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let _ = stream.read(&mut request);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            });
            Self {
                url,
                handle: Some(handle),
            }
        }
    }

    impl Drop for Stub {
        fn drop(&mut self) {
            self.handle.take().unwrap().join().unwrap();
        }
    }

    fn dirs(temp: &tempfile::TempDir) -> AppDirs {
        let root = temp.path().to_path_buf();
        AppDirs::new("test", root.join("data"), root.join("config"), root.join("local"), Some(root))
    }

    #[test]
    fn preset_defaults_match_omp_protocols() {
        assert_eq!(LocalPreset::Ollama.id(), "ollama");
        assert_eq!(LocalPreset::Ollama.base_url(), "http://127.0.0.1:11434");
        assert_eq!(LocalPreset::Ollama.api(), "ollama-chat");
        assert_eq!(LocalPreset::LmStudio.id(), "lmstudio");
        assert_eq!(LocalPreset::LmStudio.base_url(), "http://127.0.0.1:1234/v1");
        assert_eq!(LocalPreset::LmStudio.api(), "openai-completions");
        assert_eq!(LocalPreset::Ollama.models_url(), "http://127.0.0.1:11434/api/tags");
        assert_eq!(LocalPreset::LmStudio.models_url(), "http://127.0.0.1:1234/v1/models");
    }

    #[test]
    fn collect_models_parses_both_payload_shapes() {
        let ollama = json!({"models": [{"name": "qwen2.5:7b"}, {"name": "llama3:latest"}, {"name": "  "}, {"model": "m1"}]});
        assert_eq!(
            collect_models(LocalPreset::Ollama, &ollama),
            vec!["llama3:latest", "m1", "qwen2.5:7b"]
        );
        let lm = json!({"data": [{"id": "b-model"}, {"id": "a-model"}, {"id": "b-model"}]});
        assert_eq!(
            collect_models(LocalPreset::LmStudio, &lm),
            vec!["a-model", "b-model"]
        );
        assert!(collect_models(LocalPreset::LmStudio, &json!({"models": [{"name": "x"}]})).is_empty());
    }

    #[test]
    fn probe_reads_ollama_tags_and_lmstudio_models() {
        let ollama = Stub::start(r#"{"models":[{"name":"qwen2.5:7b"},{"name":"llama3:latest"}]}"#);
        let models = block_on(fetch_models(LocalPreset::Ollama, &ollama.url))
            .unwrap()
            .unwrap();
        assert_eq!(models, vec!["llama3:latest", "qwen2.5:7b"]);

        let lm = Stub::start(r#"{"data":[{"id":"local-model"}]}"#);
        let models = block_on(fetch_models(LocalPreset::LmStudio, &lm.url))
            .unwrap()
            .unwrap();
        assert_eq!(models, vec!["local-model"]);
    }

    #[test]
    fn probe_reports_unreachable_service_in_chinese() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let error = block_on(fetch_models(LocalPreset::Ollama, &url))
            .unwrap()
            .unwrap_err();
        assert!(error.contains("未检测到 Ollama"), "{error}");
        assert!(error.contains(&url), "{error}");
    }

    #[test]
    fn import_creates_provider_then_merges_without_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        assert!(crate::app_state::initialize(&dirs));
        let stub = Stub::start(r#"{"models":[{"name":"qwen2.5:7b"},{"name":"llama3:latest"}]}"#);
        let first = import_with(&dirs, LocalPreset::Ollama, &stub.url).unwrap();
        assert_eq!(first.provider_id, "ollama");
        assert_eq!(first.added, 2);
        assert_eq!(first.total, 2);
        let saved = model_catalog::load_providers(&dirs).unwrap();
        let provider = saved.iter().find(|p| p.id == "ollama").expect("已写入 models.yml");
        assert_eq!(provider.base_url, "http://127.0.0.1:11434");
        assert_eq!(provider.api, "ollama-chat");
        assert_eq!(provider.models.len(), 2);

        // 用户手工补了 apiKey 后再导入：保留 apiKey，只合并新增模型。
        let mut edited = provider.clone();
        edited.api_key = "local-secret".into();
        model_catalog::save_provider(&dirs, edited).unwrap();
        let stub2 = Stub::start(r#"{"models":[{"name":"qwen2.5:7b"},{"name":"deepseek-r1:8b"}]}"#);
        let second = import_with(&dirs, LocalPreset::Ollama, &stub2.url).unwrap();
        assert_eq!(second.added, 1);
        assert_eq!(second.total, 3);
        let saved = model_catalog::load_providers(&dirs).unwrap();
        let provider = saved.iter().find(|p| p.id == "ollama").unwrap();
        assert_eq!(provider.api_key, "local-secret");
        let ids: Vec<&str> = provider.models.iter().map(|m| m.id.as_str()).collect();
        assert!(ids.contains(&"deepseek-r1:8b"));
        crate::app_state::release_writer(&dirs);
    }

    #[test]
    fn import_rejects_empty_model_list() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = dirs(&temp);
        let stub = Stub::start(r#"{"models":[]}"#);
        let error = import_with(&dirs, LocalPreset::Ollama, &stub.url).unwrap_err();
        assert!(error.contains("没有可用模型"), "{error}");
        assert!(model_catalog::load_providers(&dirs).unwrap().is_empty());
    }
}
