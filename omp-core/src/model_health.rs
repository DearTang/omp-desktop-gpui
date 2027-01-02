//! Model availability probes using only `models.yml` credentials.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_yaml::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelHealthResult {
    pub ok: bool,
    pub kind: String,
    pub status: Option<u16>,
    pub latency_ms: u64,
    pub message: String,
}

impl ModelHealthResult {
    fn unsupported(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            kind: "unsupported".into(),
            status: None,
            latency_ms: 0,
            message: message.into(),
        }
    }
}

fn configured_in(agent_dir: Option<&Path>) -> bool {
    agent_dir.is_some_and(|dir| dir.join("models.yml").is_file())
}

pub fn configured() -> bool {
    configured_in(crate::capabilities::agent_dir().as_deref())
}

fn read_root(agent_dir: &Path) -> Result<Value, String> {
    let path = agent_dir.join("models.yml");
    let text = fs::read_to_string(&path).map_err(|_| "读取 models.yml 失败".to_string())?;
    if text.trim().is_empty() {
        return Ok(Value::Mapping(Default::default()));
    }
    let root: Value =
        serde_yaml::from_str(&text).map_err(|_| "解析 models.yml 失败".to_string())?;
    if !root.is_mapping() {
        return Err("解析 models.yml 失败：根节点必须是映射".into());
    }
    Ok(root)
}

fn validate_configuration_in(agent_dir: &Path) -> Result<(), String> {
    read_root(agent_dir).map(|_| ())
}

pub fn validate_configuration() -> Result<(), String> {
    let dir = crate::capabilities::agent_dir().ok_or("无法定位 models.yml")?;
    validate_configuration_in(&dir)
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Resolve the `${NAME}` placeholders used by models.yml without exposing values.
fn resolve_env(value: &str, env: &Regex) -> Result<String, String> {
    let mut result = String::with_capacity(value.len());
    let mut end = 0;
    for captures in env.captures_iter(value) {
        let Some(whole) = captures.get(0) else {
            continue;
        };
        result.push_str(&value[end..whole.start()]);
        let Some(name) = captures.get(1).map(|capture| capture.as_str()) else {
            continue;
        };
        let resolved = std::env::var(name).map_err(|_| format!("环境变量 {name} 未设置"))?;
        if resolved.trim().is_empty() {
            return Err(format!("环境变量 {name} 为空"));
        }
        result.push_str(&resolved);
        end = whole.end();
    }
    result.push_str(&value[end..]);
    Ok(result)
}

fn join_api_path(base: &str, path: &str) -> Result<String, String> {
    let url = reqwest::Url::parse(base).map_err(|_| "baseUrl 无效".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("baseUrl 必须是 HTTP(S) 地址".into());
    }
    let base = base.trim_end_matches('/');
    Ok(if base.ends_with("/v1") {
        format!("{base}{path}")
    } else {
        format!("{base}/v1{path}")
    })
}

fn model_id(value: &Value) -> &str {
    value.get("id").and_then(Value::as_str).unwrap_or_default()
}

fn find_model<'a>(root: &'a Value, selector: &'a str) -> Option<(&'a Value, &'a str)> {
    let providers = root.get("providers")?.as_mapping()?;
    if let Some((provider_id, id)) = selector.split_once('/') {
        if provider_id.is_empty() || id.is_empty() || id.contains('/') {
            return None;
        }
        let provider = providers.get(provider_id)?;
        provider
            .get("models")?
            .as_sequence()?
            .iter()
            .find(|model| model_id(model) == id)?;
        return Some((provider, id));
    }
    for provider in providers.values() {
        let Some(models) = provider.get("models").and_then(Value::as_sequence) else {
            continue;
        };
        for model in models {
            let id = model_id(model);
            if id == selector {
                return Some((provider, id));
            }
        }
    }
    None
}

fn classify(status: u16) -> &'static str {
    match status {
        200..=299 => "ok",
        401 | 403 => "auth",
        404 => "unsupported",
        _ => "transient",
    }
}

pub fn probe_model_health_blocking(
    agent_dir: &Path,
    selector: &str,
) -> Result<ModelHealthResult, String> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Ok(ModelHealthResult::unsupported("selector 不能为空"));
    }
    let root = read_root(agent_dir)?;
    let Some((provider, id)) = find_model(&root, selector) else {
        return Ok(ModelHealthResult::unsupported(
            "模型不在 models.yml 的供应商列表中",
        ));
    };
    if text(provider, "auth") == "oauth" {
        return Ok(ModelHealthResult::unsupported(
            "OAuth 供应商无法用 API Key 探测",
        ));
    }
    let key = text(provider, "apiKey");
    if key.is_empty() {
        return Ok(ModelHealthResult::unsupported("供应商没有配置 API Key"));
    }
    let base = text(provider, "baseUrl");
    if base.is_empty() {
        return Ok(ModelHealthResult::unsupported("供应商没有配置 baseUrl"));
    }
    let env = Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}")
        .map_err(|_| "初始化环境变量解析失败".to_string())?;
    let key = resolve_env(&key, &env)?;
    let base = resolve_env(&base, &env)?;
    let api = provider
        .get("models")
        .and_then(Value::as_sequence)
        .and_then(|models| models.iter().find(|model| model_id(model) == id))
        .map(|model| text(model, "api"))
        .filter(|api| !api.is_empty())
        .unwrap_or_else(|| text(provider, "api"));
    let (path, request) = match api.as_str() {
        "anthropic-messages" => (
            "/messages",
            serde_json::json!({
                "model": id,
                "max_tokens": 1,
                "messages": [{ "role": "user", "content": "ping" }]
            }),
        ),
        _ => (
            "/chat/completions",
            serde_json::json!({
                "model": id,
                "max_tokens": 1,
                "stream": false,
                "messages": [{ "role": "user", "content": "ping" }]
            }),
        ),
    };
    let url = join_api_path(&base, path)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| "构建 HTTP 客户端失败".to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "创建异步运行时失败".to_string())?;
    let started = Instant::now();
    let response = runtime.block_on(async {
        let builder = if api == "anthropic-messages" {
            client
                .post(url)
                .header("x-api-key", &key)
                .header("anthropic-version", "2023-06-01")
        } else {
            client.post(url).bearer_auth(&key)
        };
        builder.json(&request).send().await
    });
    let latency_ms = started.elapsed().as_millis() as u64;
    match response {
        Ok(response) => {
            let status = response.status().as_u16();
            let kind = classify(status);
            Ok(ModelHealthResult {
                ok: kind == "ok",
                kind: kind.into(),
                status: Some(status),
                latency_ms,
                message: format!("HTTP {status}"),
            })
        }
        // reqwest errors can contain URLs; return only their broad category.
        Err(error) if error.is_timeout() => Ok(ModelHealthResult {
            ok: false,
            kind: "transient".into(),
            status: None,
            latency_ms,
            message: "请求失败：超时".into(),
        }),
        Err(error) if error.is_connect() => Ok(ModelHealthResult {
            ok: false,
            kind: "transient".into(),
            status: None,
            latency_ms,
            message: "请求失败：连接失败".into(),
        }),
        Err(_) => Ok(ModelHealthResult {
            ok: false,
            kind: "transient".into(),
            status: None,
            latency_ms,
            message: "请求失败".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    const KEY: &str = "test-secret-must-not-leak";

    struct Server {
        url: String,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl Server {
        fn start(status: u16, delay: Duration) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let thread = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                thread::sleep(delay);
                let mut request = [0; 4096];
                let _ = stream.read(&mut request);
                let response = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                );
                let _ = stream.write_all(response.as_bytes());
            });
            Self {
                url,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.thread.take().unwrap().join().unwrap();
        }
    }

    fn config(dir: &Path, url: &str, key: &str) {
        fs::write(
            dir.join("models.yml"),
            format!(
                "providers:\n  test:\n    baseUrl: {url}\n    apiKey: '{key}'\n    api: openai-completions\n    models:\n      - id: test-model\n"
            ),
        )
        .unwrap();
    }

    fn probe_status(status: u16) -> ModelHealthResult {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(status, Duration::ZERO);
        config(dir.path(), &server.url, KEY);
        probe_model_health_blocking(dir.path(), "test-model").unwrap()
    }

    #[test]
    fn success_and_failure_statuses() {
        let success = probe_status(200);
        assert!(success.ok);
        assert_eq!(success.kind, "ok");
        assert_eq!(success.status, Some(200));
        assert!(!success.message.contains(KEY));

        let auth = probe_status(401);
        assert!(!auth.ok);
        assert_eq!(auth.kind, "auth");
        assert_eq!(auth.status, Some(401));

        let missing = probe_status(404);
        assert!(!missing.ok);
        assert_eq!(missing.kind, "unsupported");
        assert_eq!(missing.status, Some(404));

        let transient = probe_status(500);
        assert_eq!(transient.kind, "transient");
        assert_eq!(transient.status, Some(500));
    }

    #[test]
    fn timeout_is_transient() {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(200, Duration::from_secs(11));
        config(dir.path(), &server.url, KEY);
        let result = probe_model_health_blocking(dir.path(), "test/test-model").unwrap();
        assert_eq!(result.kind, "transient");
        assert_eq!(result.status, None);
        assert!(result.message.contains("超时"));
    }

    #[test]
    fn connection_failure_and_secret_redaction() {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        config(dir.path(), &format!("{url}?token={KEY}"), KEY);
        drop(listener);
        let result = probe_model_health_blocking(dir.path(), "test/test-model").unwrap();
        assert_eq!(result.kind, "transient");
        assert_eq!(result.status, None);
        assert!(!result.message.contains(KEY));
        assert!(!result.message.contains("Authorization"));
        assert!(!result.message.contains('?'));
    }

    #[test]
    fn unknown_model_and_missing_key_are_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        config(dir.path(), "http://127.0.0.1:1", KEY);
        let unknown = probe_model_health_blocking(dir.path(), "test/unknown").unwrap();
        assert_eq!(unknown.kind, "unsupported");
        assert_eq!(unknown.status, None);

        config(dir.path(), "http://127.0.0.1:1", "");
        let missing = probe_model_health_blocking(dir.path(), "test/test-model").unwrap();
        assert_eq!(missing.kind, "unsupported");
        assert!(missing.message.contains("API Key"));
    }

    #[test]
    fn missing_and_invalid_config_return_errors() {
        let dir = tempfile::tempdir().unwrap();
        assert!(probe_model_health_blocking(dir.path(), "test/test-model").is_err());
        assert!(!configured_in(Some(dir.path())));
        fs::write(dir.path().join("models.yml"), "providers: [").unwrap();
        assert!(validate_configuration_in(dir.path()).is_err());
        config(dir.path(), "http://127.0.0.1:1", KEY);
        assert!(configured_in(Some(dir.path())));
        assert!(validate_configuration_in(dir.path()).is_ok());
    }
}
