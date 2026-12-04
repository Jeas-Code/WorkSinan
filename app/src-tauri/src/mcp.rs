use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Value};

use crate::config::{self, ConfigBundle};
use crate::db;
use crate::runner::{self, EventSink, RunningProc};
use crate::workspace;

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
    #[allow(dead_code)]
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
            post(handle_rpc)
                .get(handle_get)
                .options(handle_options),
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
            return;
        }
    };

    if let Ok(mut guard) = status.lock() {
        guard.running = true;
        guard.started_at = Some(db::now_string());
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
        "name": "WorkAssistant MCP Server",
        "version": env!("CARGO_PKG_VERSION"),
        "endpoint": format!("/mcp"),
        "port": port
    }))
    .into_response()
}

async fn handle_get() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, "POST, OPTIONS")],
        "WorkAssistant MCP Server 使用 Streamable HTTP，请使用 POST 调用 /mcp",
    )
        .into_response()
}

async fn handle_options() -> Response {
    (
        StatusCode::NO_CONTENT,
        [
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
            (header::ACCESS_CONTROL_ALLOW_METHODS, "POST, GET, OPTIONS"),
            (
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                "content-type, accept, mcp-session-id, mcp-protocol-version",
            ),
        ],
        "",
    )
        .into_response()
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}

fn sse_response(value: Value) -> Response {
    let body = format!("event: message\ndata: {}\n\n", value);
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        ],
        body,
    )
        .into_response()
}

async fn handle_rpc(
    State(state): State<Arc<McpShared>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(e) => {
            return Json(rpc_error(Value::Null, -32700, &format!("JSON 解析失败: {e}")))
                .into_response()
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
                sse_response(value)
            } else {
                Json(value).into_response()
            }
        }
        Value::Object(_) => match process_message(&state, parsed).await {
            Some(resp) => {
                if wants_sse {
                    sse_response(resp)
                } else {
                    Json(resp).into_response()
                }
            }
            None => StatusCode::ACCEPTED.into_response(),
        },
        _ => Json(rpc_error(Value::Null, -32600, "Invalid Request")).into_response(),
    }
}

async fn process_message(state: &Arc<McpShared>, message: Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or_default()
        .to_string();
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));

    if id.is_none() {
        // 通知消息，无需响应
        return None;
    }
    let id = id.unwrap();

    match method.as_str() {
        "initialize" => {
            let protocol_version = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26")
                .to_string();
            Some(rpc_result(
                id,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": "workassistant",
                        "title": "WorkAssistant 本地工作台",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "WorkAssistant 本地任务与知识库服务。可列出待办、读取知识/会议文档、领取并完成任务。"
                }),
            ))
        }
        "ping" => Some(rpc_result(id, json!({}))),
        "tools/list" => Some(rpc_result(id, tool_list())),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = call_tool(state, &name, &arguments).await;
            Some(rpc_result(id, result))
        }
        _ => Some(rpc_error(id, -32601, &format!("未知方法: {method}"))),
    }
}

fn tool_list() -> Value {
    json!({
        "tools": [
            {
                "name": "list_pending_tasks",
                "description": "获取 WorkAssistant 中待处理的任务列表（todo / queued）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "description": "最多返回数量，默认 20" }
                    }
                }
            },
            {
                "name": "read_workspace_doc",
                "description": "按相对路径读取知识库或会议 Markdown 文档内容",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "rel_path": {
                            "type": "string",
                            "description": "相对路径，例如 knowledge/产品.md 或 meetings/2026-12-04.md"
                        }
                    },
                    "required": ["rel_path"]
                }
            },
            {
                "name": "claim_task",
                "description": "领取一个待办任务，创建 outputs/<task_id>/ 产物目录并生成上下文文件，状态改为 running",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": { "type": "string", "description": "任务 ID" }
                    },
                    "required": ["task_id"]
                }
            },
            {
                "name": "complete_task",
                "description": "提交任务完成摘要，写入 RESULT.md 并把状态改为 waiting_review",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": { "type": "string", "description": "任务 ID" },
                        "summary": { "type": "string", "description": "完成摘要" }
                    },
                    "required": ["task_id"]
                }
            }
        ]
    })
}

fn tool_text(text: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn tool_error(message: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

async fn call_tool(state: &Arc<McpShared>, name: &str, arguments: &Value) -> Value {
    match name {
        "list_pending_tasks" => {
            let limit = arguments
                .get("limit")
                .and_then(|v| v.as_i64())
                .unwrap_or(20)
                .clamp(1, 100);
            let result = {
                match state.db.lock() {
                    Ok(conn) => db::pending_tasks(&conn, limit)
                        .and_then(|tasks| serde_json::to_string_pretty(&tasks).map_err(|e| e.to_string())),
                    Err(_) => Err("数据库不可用".to_string()),
                }
            };
            match result {
                Ok(text) => tool_text(text),
                Err(e) => tool_error(e),
            }
        }
        "read_workspace_doc" => {
            let rel_path = arguments
                .get("rel_path")
                .or_else(|| arguments.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let root = match state.cfg.read() {
                Ok(bundle) => bundle.workspace_root.clone(),
                Err(_) => return tool_error("读取配置失败".to_string()),
            };
            match workspace::read_document(&root, &rel_path) {
                Ok(content) => tool_text(content),
                Err(e) => tool_error(e),
            }
        }
        "claim_task" => {
            let task_id = arguments
                .get("task_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if task_id.is_empty() {
                return tool_error("缺少 task_id 参数".to_string());
            }
            let root = match state.cfg.read() {
                Ok(bundle) => bundle.workspace_root.clone(),
                Err(_) => return tool_error("读取配置失败".to_string()),
            };
            let result = claim_task_impl(state, &root, &task_id);
            match result {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "complete_task" => {
            let task_id = arguments
                .get("task_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if task_id.is_empty() {
                return tool_error("缺少 task_id 参数".to_string());
            }
            let summary = arguments
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or("任务已完成")
                .to_string();
            let root = match state.cfg.read() {
                Ok(bundle) => bundle.workspace_root.clone(),
                Err(_) => return tool_error("读取配置失败".to_string()),
            };
            let result = complete_task_impl(state, &root, &task_id, &summary);
            match result {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        _ => tool_error(format!("未知工具: {name}")),
    }
}

fn claim_task_impl(
    state: &Arc<McpShared>,
    root: &std::path::Path,
    task_id: &str,
) -> Result<Value, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
    if task.status == "running" {
        return Err("该任务已被领取或正在运行".to_string());
    }
    if task.status != "todo" && task.status != "queued" {
        return Err(format!("任务状态为 {}，无法领取", task.status));
    }

    let (out_dir, context_path) = runner::prepare_context(root, &conn, &task, "AGENTS.md")?;
    db::set_task_dispatch(&conn, &task.id, "mcp", &out_dir.to_string_lossy())?;
    let log_path = out_dir.join("run.log");
    let run_id = db::insert_run(&conn, &task.id, "mcp", "mcp", &log_path.to_string_lossy())?;
    let _ = db::set_run_pid(&conn, run_id, 0);

    state
        .sink
        .status(&task.id, "running", 5);
    state
        .sink
        .log(&task.id, "[MCP] 任务已被 MCP 客户端领取，正在执行");

    Ok(json!({
        "taskId": task.id,
        "title": task.title,
        "description": task.description,
        "outputDir": out_dir.to_string_lossy(),
        "contextFile": context_path.to_string_lossy(),
        "logPath": log_path.to_string_lossy(),
        "instruction": "请先阅读 contextFile，执行任务并把所有产物写入 outputDir，完成后调用 complete_task 提交摘要。"
    }))
}

fn complete_task_impl(
    state: &Arc<McpShared>,
    root: &std::path::Path,
    task_id: &str,
    summary: &str,
) -> Result<Value, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;

    let out_dir: PathBuf = task
        .output_dir
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| runner::output_dir_for(root, &task.id));
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("创建产物目录失败: {e}"))?;
    let result_path = out_dir.join("RESULT.md");
    let content = format!(
        "# 任务完成摘要\n\n- 任务 ID: {}\n- 任务标题: {}\n- 完成时间: {}\n- 提交来源: MCP\n\n## 摘要\n\n{}\n",
        task.id,
        task.title,
        db::now_string(),
        summary.trim()
    );
    std::fs::write(&result_path, content).map_err(|e| format!("写入 RESULT.md 失败: {e}"))?;

    if let Some(run_id) = db::latest_open_run(&conn, &task.id)? {
        let _ = db::finish_run(&conn, run_id, 0);
    }
    let _ = db::add_quota_log(&conn, "mcp", Some(&task.id), 0, 0, 0.0, 1);
    db::set_task_status(&conn, &task.id, "waiting_review", Some(100))?;

    state.sink.log(
        &task.id,
        &format!("[MCP] 客户端提交完成摘要：{}", summary.trim()),
    );
    state.sink.status(&task.id, "waiting_review", 100);
    state
        .sink
        .notify("MCP 任务已提交", &format!("「{}」已完成，等待审核", task.title));

    Ok(json!({
        "taskId": task.id,
        "status": "waiting_review",
        "resultPath": result_path.to_string_lossy()
    }))
}
