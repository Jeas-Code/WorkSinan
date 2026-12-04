mod protocol;
mod tools;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::config::{self, ConfigBundle};
use crate::db;
use crate::runner::{EventSink, RunningProc};

use self::protocol::{process_message, rpc_error};

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub running: bool,
    pub url: String,
    pub error: Option<String>,
    pub started_at: Option<String>,
}

pub struct McpShared {
    pub db: Arc<Mutex<Connection>>,
    pub cfg: Arc<RwLock<ConfigBundle>>,
    pub running: Arc<Mutex<HashMap<String, RunningProc>>>,
    pub sink: Arc<dyn EventSink>,
}

async fn bind_with_retry(addr: &str) -> Result<tokio::net::TcpListener, std::io::Error> {
    let mut last_error = None;
    for _ in 0..8 {
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => return Ok(listener),
            Err(e) => {
                last_error = Some(e);
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
    }
    Err(last_error.unwrap_or_else(|| std::io::Error::other("bind failed")))
}

pub async fn serve<F>(shared: Arc<McpShared>, status: Arc<Mutex<McpStatus>>, shutdown: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    serve_with_ready(shared, status, shutdown, None).await;
}

/// 启动 MCP Streamable HTTP 服务，并在端口绑定完成（或失败）时通过 `ready` 通知调用方
pub async fn serve_with_ready<F>(
    shared: Arc<McpShared>,
    status: Arc<Mutex<McpStatus>>,
    shutdown: F,
    mut ready: Option<oneshot::Sender<()>>,
) where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let (host, port) = match shared.cfg.read() {
        Ok(bundle) => (
            config::sanitize_mcp_host(&bundle.tools.mcp_server.host),
            bundle.tools.mcp_server.port,
        ),
        Err(_) => ("127.0.0.1".to_string(), 18765),
    };
    let url = format!("http://{host}:{port}/mcp");
    if let Ok(mut guard) = status.lock() {
        guard.url = url.clone();
        guard.running = false;
        guard.error = None;
        guard.started_at = None;
    }

    let router = Router::new()
        .route(
            "/mcp",
            post(handle_rpc).get(handle_get).options(handle_options),
        )
        .route("/health", get(handle_health))
        .with_state(shared);

    let addr = format!("{host}:{port}");
    let listener = match bind_with_retry(&addr).await {
        Ok(listener) => listener,
        Err(e) => {
            if let Ok(mut guard) = status.lock() {
                guard.running = false;
                guard.error = Some(format!("监听 {addr} 失败: {e}"));
            }
            if let Some(tx) = ready.take() {
                let _ = tx.send(());
            }
            return;
        }
    };

    if let Ok(mut guard) = status.lock() {
        guard.running = true;
        guard.started_at = Some(db::now_string());
    }
    if let Some(tx) = ready.take() {
        let _ = tx.send(());
    }

    let result = axum::serve(listener, router)
        .with_graceful_shutdown(shutdown)
        .await;

    if let Ok(mut guard) = status.lock() {
        guard.running = false;
        if let Err(e) = result {
            guard.error = Some(format!("MCP 服务异常退出: {e}"));
        }
    }
}

async fn handle_health(State(state): State<Arc<McpShared>>) -> Response {
    let port = state
        .cfg
        .read()
        .map(|c| c.tools.mcp_server.port)
        .unwrap_or(18765);
    Json(json!({
        "status": "ok",
        "name": "WorkSinan MCP Server",
        "version": env!("CARGO_PKG_VERSION"),
        "endpoint": "/mcp",
        "port": port
    }))
    .into_response()
}

async fn handle_get() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, "POST, OPTIONS")],
        "WorkSinan MCP Server 使用 Streamable HTTP，请使用 POST 调用 /mcp",
    )
        .into_response()
}

/// 判断 Origin 是否来自本机回环地址。空 Origin（原生客户端、curl、stdio 桥接）放行。
fn loopback_origin(origin: &str) -> Option<String> {
    let lower = origin.trim().to_ascii_lowercase();
    for prefix in [
        "http://127.0.0.1",
        "https://127.0.0.1",
        "http://localhost",
        "https://localhost",
        "http://[::1]",
        "https://[::1]",
    ] {
        if lower == prefix {
            return Some(origin.trim().to_string());
        }
        // 只接受 `host:port` 形式，拒绝 `http://127.0.0.1.evil.com` 这类前缀伪装
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.starts_with(':')
                && rest.len() > 1
                && rest[1..].chars().all(|c| c.is_ascii_digit())
            {
                return Some(origin.trim().to_string());
            }
        }
    }
    None
}

/// 校验请求来源：有 Origin 时必须来自回环地址，否则直接拒绝。
/// 回环监听不等于安全——本机任意网页都能向 127.0.0.1 发请求。
fn origin_guard(headers: &HeaderMap) -> Result<Option<String>, Response> {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if origin.is_empty() || origin == "null" {
        // 无 Origin 的请求没有浏览器同源上下文（原生 MCP 客户端、桥接器），放行
        return Ok(None);
    }
    match loopback_origin(origin) {
        Some(allowed) => Ok(Some(allowed)),
        None => Err((
            StatusCode::FORBIDDEN,
            "仅允许来自本机回环地址的跨域请求；请在客户端直接连接 http://127.0.0.1",
        )
            .into_response()),
    }
}

async fn handle_options(headers: HeaderMap) -> Response {
    let origin = match origin_guard(&headers) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let mut builder = Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header(header::HeaderName::from_static("vary"), "Origin")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "POST, GET, OPTIONS")
        .header(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            "content-type, accept, mcp-session-id, mcp-protocol-version",
        );
    if let Some(origin) = origin {
        builder = builder.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    builder
        .body(Body::empty())
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "构造响应失败").into_response())
}

fn sse_response(value: Value, origin: Option<&str>) -> Response {
    let body = format!("event: message\ndata: {}\n\n", value);
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache");
    if let Some(origin) = origin {
        builder = builder
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin)
            .header(header::HeaderName::from_static("vary"), "Origin");
    }
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "构造响应失败").into_response())
}

/// 给普通 JSON 响应补上 CORS 头：只有校验通过的来源才会被回显
fn json_response(value: Value, origin: Option<&str>) -> Response {
    let mut response = Json(value).into_response();
    if let Some(origin) = origin {
        if let Ok(value) = origin.parse() {
            response
                .headers_mut()
                .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
            response.headers_mut().insert(
                header::HeaderName::from_static("vary"),
                header::HeaderValue::from_static("Origin"),
            );
        }
    }
    response
}

async fn handle_rpc(
    State(state): State<Arc<McpShared>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // 先校验来源再解析请求体：非法来源不该有机会触发任何任务操作
    let origin = match origin_guard(&headers) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let origin_ref = origin.as_deref();

    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(e) => {
            return json_response(
                rpc_error(Value::Null, -32700, &format!("JSON 解析失败: {e}")),
                origin_ref,
            )
        }
    };

    let wants_sse = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.contains("text/event-stream") && !v.contains("application/json"))
        .unwrap_or(false);

    match parsed {
        Value::Array(items) => {
            let mut responses = Vec::new();
            for item in items {
                if let Some(resp) = process_message(&state, item).await {
                    responses.push(resp);
                }
            }
            if responses.is_empty() {
                return StatusCode::ACCEPTED.into_response();
            }
            let value = Value::Array(responses);
            if wants_sse {
                sse_response(value, origin_ref)
            } else {
                json_response(value, origin_ref)
            }
        }
        Value::Object(_) => match process_message(&state, parsed).await {
            Some(resp) => {
                if wants_sse {
                    sse_response(resp, origin_ref)
                } else {
                    json_response(resp, origin_ref)
                }
            }
            None => StatusCode::ACCEPTED.into_response(),
        },
        _ => json_response(
            rpc_error(Value::Null, -32600, "Invalid Request"),
            origin_ref,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::loopback_origin;

    #[test]
    fn loopback_origin_only_accepts_local_hosts() {
        assert!(loopback_origin("http://127.0.0.1:1420").is_some());
        assert!(loopback_origin("http://localhost").is_some());
        assert!(loopback_origin("https://[::1]:8080").is_some());
        assert!(loopback_origin("HTTP://LOCALHOST:3000").is_some());
        // 前缀伪装与外部站点必须被拒绝
        assert!(loopback_origin("http://127.0.0.1.evil.com").is_none());
        assert!(loopback_origin("http://localhost.evil.com:80").is_none());
        assert!(loopback_origin("https://example.com").is_none());
        assert!(loopback_origin("http://127.0.0.1:abc").is_none());
    }
}
