//! 127.0.0.1 控制传输：仅回环地址，Bearer 令牌认证，业务执行交给宿主回调。

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::control::{self, ServiceInfo, PROTOCOL_VERSION};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallRequest {
    pub action: String,
    #[serde(default)]
    pub args: Value,
    #[serde(default)]
    pub tab_id: Option<String>,
    #[serde(default = "default_protocol_version")]
    pub version: u32,
}

fn default_protocol_version() -> u32 {
    PROTOCOL_VERSION
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub type HostHandler = Arc<dyn Fn(CallRequest) -> Result<Value, String> + Send + Sync>;

struct AppState {
    token: String,
    handler: HostHandler,
}

fn token_matches(expected: &str, headers: &HeaderMap) -> bool {
    let Some(value) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
    else {
        return false;
    };
    let (a, b) = (expected.as_bytes(), value.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn deny(error: &str, code: StatusCode) -> (StatusCode, Json<CallResponse>) {
    (
        code,
        Json(CallResponse { ok: false, result: None, error: Some(error.into()) }),
    )
}

async fn health() -> Json<Value> {
    Json(json!({"ok": true, "protocolVersion": PROTOCOL_VERSION}))
}

async fn call(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<CallRequest>,
) -> (StatusCode, Json<CallResponse>) {
    if !token_matches(&state.token, &headers) {
        return deny("未授权的控制请求", StatusCode::UNAUTHORIZED);
    }
    if request.version != PROTOCOL_VERSION {
        return deny(
            &format!(
                "协议版本不兼容：客户端 {}，服务端 {}",
                request.version, PROTOCOL_VERSION
            ),
            StatusCode::BAD_REQUEST,
        );
    }
    let handler = state.handler.clone();
    let result = tokio::task::spawn_blocking(move || handler(request)).await;
    match result {
        Ok(Ok(value)) => (
            StatusCode::OK,
            Json(CallResponse { ok: true, result: Some(value), error: None }),
        ),
        Ok(Err(error)) => {
            let status = if error.contains("管理员权限") || error.contains("只读") || error.contains("已关闭") {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::BAD_REQUEST
            };
            deny(&error, status)
        }
        Err(error) => deny(&format!("控制执行线程失败：{error}"), StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// 运行中的控制服务；释放时关闭监听并删除发现文件。
pub struct ControlServer {
    pub info: ServiceInfo,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    dirs: crate::host::AppDirs,
}

impl ControlServer {
    pub fn start(
        dirs: crate::host::AppDirs,
        handler: HostHandler,
    ) -> Result<Self, String> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
            .map_err(|error| format!("绑定应用控制端口失败：{error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("设置应用控制监听非阻塞失败：{error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("读取应用控制端口失败：{error}"))?
            .port();
        let info = ServiceInfo {
            protocol_version: PROTOCOL_VERSION,
            port,
            token: control::new_token(),
            pid: std::process::id(),
        };
        control::write_service(&dirs, &info)?;
        let state = Arc::new(AppState { token: info.token.clone(), handler });
        let app = Router::new()
            .route("/v1/health", get(health))
            .route("/v1/call", post(call))
            .with_state(state);
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let thread_info = info.clone();
        let thread_dirs = dirs.clone();
        std::thread::Builder::new()
            .name("omp-app-control".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        log::error!("创建应用控制运行时失败：{error}");
                        control::remove_service(&thread_dirs);
                        return;
                    }
                };
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(listener) => listener,
                        Err(error) => {
                            log::error!("启动应用控制监听失败：{error}");
                            control::remove_service(&thread_dirs);
                            return;
                        }
                    };
                    let serve = axum::serve(listener, app).with_graceful_shutdown(async move {
                        let _ = shutdown_rx.await;
                    });
                    if let Err(error) = serve.await {
                        log::error!("应用控制服务异常退出 port={}: {error}", thread_info.port);
                        control::remove_service(&thread_dirs);
                    }
                });
            })
            .map_err(|error| {
                control::remove_service(&dirs);
                format!("启动应用控制线程失败：{error}")
            })?;
        Ok(Self { info, shutdown: Some(shutdown_tx), dirs })
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        control::remove_service(&self.dirs);
    }
}

/// 客户端调用：读取发现文件，通过回环 HTTP 发送。
pub fn call_remote(dirs: &crate::host::AppDirs, request: CallRequest) -> Result<Value, String> {
    let info = control::read_service(dirs)?;
    let body = serde_json::to_vec(&request).map_err(|e| format!("序列化控制请求失败：{e}"))?;
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", info.port))
        .map_err(|error| format!("连接应用控制服务失败：{error}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(130)))
        .map_err(|error| format!("设置控制超时失败：{error}"))?;
    let head = format!(
        "POST /v1/call HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        info.port, info.token, body.len()
    );
    stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(&body))
        .map_err(|error| format!("发送应用控制请求失败：{error}"))?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).map_err(|error| format!("读取应用控制响应失败：{error}"))?;
    let split = response.windows(4).position(|w| w == b"\r\n\r\n")
        .ok_or("应用控制响应格式无效")?;
    let value: Value = serde_json::from_slice(&response[split + 4..])
        .map_err(|error| format!("解析应用控制响应失败：{error}"))?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(value.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("应用控制调用失败")
            .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn 回环服务完成调用并在释放后清理发现文件() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = crate::host::AppDirs::new(
            "test",
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("local"),
            Some(temp.path().to_path_buf()),
        );
        let server = ControlServer::start(
            dirs.clone(),
            Arc::new(|request| Ok(json!({"action": request.action, "args": request.args}))),
        )
        .unwrap();
        let result = call_remote(
            &dirs,
            CallRequest { action: "control.status".into(), args: json!({"x": 1}), tab_id: None, version: PROTOCOL_VERSION },
        )
        .unwrap();
        assert_eq!(result, json!({"action": "control.status", "args": {"x": 1}}));
        drop(server);
        assert!(control::read_service(&dirs).is_err());
    }

    #[test]
    fn 令牌必须完全匹配() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_static("Bearer secret"));
        assert!(token_matches("secret", &headers));
        assert!(!token_matches("secre", &headers));
        assert!(!token_matches("secret2", &headers));
    }
}
