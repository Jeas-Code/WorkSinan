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

pub(crate) use self::protocol::openai_tool_definitions;

/// 进程内直接执行 MCP 工具并返回 `(文本结果, 是否错误)`，供云端模型 Function Calling 复用
pub(crate) async fn execute_tool_in_process(
    state: &Arc<McpShared>,
    name: &str,
    arguments: &Value,
) -> (String, bool) {
    let res = tools::call_tool(state, name, arguments).await;
    let is_error = res.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let text = res
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    (text, is_error)
}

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
        .route(
            "/webhook/task",
            post(handle_webhook_task).options(handle_options),
        )
        .route(
            "/webhook/task/reply",
            post(handle_webhook_task_reply).options(handle_options),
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
            "content-type, accept, authorization, x-worksinan-token, mcp-session-id, mcp-protocol-version",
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

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn extract_webhook_token(headers: &HeaderMap) -> Option<&str> {
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = auth.trim();
        if let Some(rest) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            let token = rest.trim();
            if !token.is_empty() {
                return Some(token);
            }
        }
    }
    headers
        .get("x-worksinan-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebhookTaskPayload {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default, alias = "assigned_tool")]
    assigned_tool: Option<String>,
    #[serde(default, alias = "auto_run")]
    auto_run: bool,
    #[serde(default)]
    priority: i64,
    #[serde(default, alias = "depends_on")]
    depends_on: Vec<String>,
    #[serde(default, alias = "work_dir")]
    work_dir: Option<String>,
    #[serde(default, alias = "verify_cmd")]
    verify_cmd: Option<String>,
    #[serde(default, alias = "auto_approve")]
    auto_approve: bool,
    #[serde(default, alias = "max_retries")]
    max_retries: i64,
    #[serde(default)]
    tags: Vec<String>,
}

async fn handle_webhook_task(
    State(state): State<Arc<McpShared>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let origin = match origin_guard(&headers) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let origin_ref = origin.as_deref();

    let expected_token = state
        .cfg
        .read()
        .ok()
        .and_then(|b| b.tools.mcp_server.webhook_token.clone())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let Some(expected) = expected_token else {
        let mut resp = (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Webhook 尚未启用，请先在设置页生成 webhook_token" })),
        )
            .into_response();
        if let Some(o) = origin_ref.and_then(|v| v.parse().ok()) {
            resp.headers_mut()
                .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
        }
        return resp;
    };

    let provided = extract_webhook_token(&headers).unwrap_or_default();
    if !constant_time_eq(&expected, provided) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Webhook Token 鉴权失败" })),
        )
            .into_response();
    }

    let payload: WebhookTaskPayload = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("JSON 请求体解析失败: {e}") })),
            )
                .into_response();
        }
    };
    let title = payload.title.trim().to_string();
    if title.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "title 不能为空" })),
        )
            .into_response();
    }

    let mut raw_tags = payload.tags;
    if !raw_tags.iter().any(|t| t == "Webhook") {
        raw_tags.push("Webhook".to_string());
    }
    let tags = match db::normalize_tags(&raw_tags) {
        Ok(t) => t,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response();
        }
    };

    let mut task = db::Task::new(
        title.clone(),
        payload.description.trim().to_string(),
        payload.assigned_tool.filter(|s| !s.trim().is_empty()),
        payload.auto_run,
        Vec::new(),
    );
    task.priority = payload.priority.clamp(0, 2);
    task.depends_on = db::normalize_depends_on(&payload.depends_on, Some(&task.id));
    task.work_dir = payload.work_dir.filter(|s| !s.trim().is_empty());
    task.verify_cmd = payload.verify_cmd.filter(|s| !s.trim().is_empty());
    task.auto_approve = payload.auto_approve;
    task.max_retries = payload.max_retries.clamp(0, 5);
    task.tags = tags;

    let insert_res = match state.db.lock() {
        Ok(conn) => db::insert_task(&conn, &task),
        Err(_) => Err("数据库不可用".to_string()),
    };
    if let Err(e) = insert_res {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response();
    }

    state
        .sink
        .notify("Webhook 已创建任务", &format!("已收到外部任务「{title}」"));
    let mut resp = (
        StatusCode::CREATED,
        Json(json!({
            "taskId": task.id,
            "title": task.title,
            "status": task.status,
            "autoRun": task.auto_run
        })),
    )
        .into_response();
    if let Some(o) = origin_ref.and_then(|v| v.parse().ok()) {
        resp.headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
    }
    resp
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebhookTaskReplyPayload {
    #[serde(alias = "task_id")]
    task_id: String,
    action: String,
    #[serde(default)]
    message: Option<String>,
}

async fn handle_webhook_task_reply(
    State(state): State<Arc<McpShared>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let origin = match origin_guard(&headers) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let origin_ref = origin.as_deref();

    let expected_token = state
        .cfg
        .read()
        .ok()
        .and_then(|b| b.tools.mcp_server.webhook_token.clone())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let Some(expected) = expected_token else {
        return json_response(
            json!({ "error": "Webhook 尚未启用，请先在设置页生成 webhook_token" }),
            origin_ref,
        );
    };

    let provided = extract_webhook_token(&headers).unwrap_or_default();
    if !constant_time_eq(&expected, provided) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Webhook Token 鉴权失败" })),
        )
            .into_response();
    }

    let payload: WebhookTaskReplyPayload = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("JSON 请求体解析失败: {e}") })),
            )
                .into_response();
        }
    };
    let task_id = payload.task_id.trim().to_string();
    if task_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "taskId 不能为空" })),
        )
            .into_response();
    }
    let action = payload.action.trim().to_ascii_lowercase();
    let note = payload.message.unwrap_or_default().trim().to_string();

    let (title, new_status) = {
        let Ok(conn) = state.db.lock() else {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "数据库不可用" })),
            )
                .into_response();
        };
        let Ok(Some(task)) = db::get_task(&conn, &task_id) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("任务不存在: {task_id}") })),
            )
                .into_response();
        };
        let res = match action.as_str() {
            "clarify" => {
                if note.is_empty() {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "error": "clarify 动作必须提供 message" })),
                    )
                        .into_response();
                }
                db::answer_task_clarification(&conn, &task_id, &note).map(|()| "todo")
            }
            "approve" => {
                let text = if note.is_empty() {
                    "远程审核通过"
                } else {
                    &note
                };
                db::apply_review(&conn, &task_id, true, text).map(|()| "done")
            }
            "reject" => {
                let text = if note.is_empty() {
                    "远程打回重做"
                } else {
                    &note
                };
                db::apply_review(&conn, &task_id, false, text).map(|()| "todo")
            }
            other => {
                let msg = format!("不支持的 action: {other}（可选 clarify / approve / reject）");
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
            }
        };
        if let Err(e) = res {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e })),
            )
                .into_response();
        }
        (task.title, res.unwrap_or("todo"))
    };

    let progress = if new_status == "done" { 100 } else { 0 };
    state.sink.status(&task_id, new_status, progress);
    state.sink.notify(
        "收到远程回复",
        &format!("任务「{title}」已执行远程操作：{action}"),
    );

    json_response(
        json!({
            "ok": true,
            "taskId": task_id,
            "action": action,
            "status": new_status
        }),
        origin_ref,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NullSink;
    impl EventSink for NullSink {
        fn log(&self, _task_id: &str, _line: &str) {}
        fn status(&self, _task_id: &str, _status: &str, _progress: i64) {}
        fn notify(&self, _title: &str, _body: &str) {}
    }

    fn webhook_test_state(token: Option<&str>) -> (tempfile::TempDir, Arc<McpShared>) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).unwrap();
        let mut bundle = config::load_config(root).unwrap();
        bundle.tools.mcp_server.webhook_token = token.map(ToString::to_string);
        let conn = db::init(&root.join("data").join("work_assistant.db")).unwrap();
        let state = Arc::new(McpShared {
            db: Arc::new(Mutex::new(conn)),
            cfg: Arc::new(RwLock::new(bundle)),
            running: Arc::new(Mutex::new(HashMap::new())),
            sink: Arc::new(NullSink),
        });
        (dir, state)
    }

    #[test]
    fn loopback_origin_only_accepts_local_hosts() {
        assert!(loopback_origin("http://127.0.0.1:1420").is_some());
        assert!(loopback_origin("http://localhost").is_some());
        assert!(loopback_origin("https://[::1]:8080").is_some());
        assert!(loopback_origin("HTTP://LOCALHOST:3000").is_some());
        assert!(loopback_origin("http://127.0.0.1.evil.com").is_none());
        assert!(loopback_origin("http://localhost.evil.com:80").is_none());
        assert!(loopback_origin("https://example.com").is_none());
        assert!(loopback_origin("http://127.0.0.1:abc").is_none());
    }

    #[tokio::test]
    async fn webhook_rejects_unconfigured_and_unauthorized_requests() {
        let (_dir, unconfigured) = webhook_test_state(None);
        let resp = handle_webhook_task(
            State(unconfigured),
            HeaderMap::new(),
            Bytes::from_static(r#"{"title":"未启用"}"#.as_bytes()),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        let (_dir2, configured) = webhook_test_state(Some("secret-token-123"));
        let mut bad_headers = HeaderMap::new();
        bad_headers.insert(header::AUTHORIZATION, "Bearer wrong".parse().unwrap());
        let resp2 = handle_webhook_task(
            State(configured),
            bad_headers,
            Bytes::from_static(r#"{"title":"鉴权失败"}"#.as_bytes()),
        )
        .await;
        assert_eq!(resp2.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn webhook_creates_task_with_valid_bearer_token() {
        let (_dir, state) = webhook_test_state(Some("wsn_test_token"));
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            "Bearer wsn_test_token".parse().unwrap(),
        );
        let body = Bytes::from_static(
            r#"{"title":"CI 构建失败自动修复","autoRun":true,"priority":2,"verify_cmd":"cargo test"}"#
                .as_bytes(),
        );
        let resp = handle_webhook_task(State(state.clone()), headers, body).await;
        assert_eq!(resp.status(), StatusCode::CREATED);

        let conn = state.db.lock().unwrap();
        let tasks = db::pending_tasks(&conn, 10).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].title, "CI 构建失败自动修复");
        assert!(tasks[0].auto_run);
        assert_eq!(tasks[0].priority, 2);
        assert_eq!(tasks[0].verify_cmd.as_deref(), Some("cargo test"));
        assert!(tasks[0].tags.contains(&"Webhook".to_string()));
    }
}
