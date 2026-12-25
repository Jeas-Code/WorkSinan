use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE};
use serde_json::{json, Value};
use tokio::sync::RwLock;

use super::{expand_env_placeholders, parse_tools_list_result, RemoteToolMeta};

pub struct HttpMcpClient {
    url: String,
    client: reqwest::Client,
    headers: HeaderMap,
    session_id: RwLock<Option<String>>,
    next_id: AtomicU64,
}

impl HttpMcpClient {
    pub fn new(
        url: String,
        raw_headers: &HashMap<String, String>,
        timeout_secs: u64,
    ) -> Result<Self, String> {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            return Err("HTTP MCP Server 缺少 url 配置".to_string());
        }
        let mut headers = HeaderMap::new();
        for (k, v) in raw_headers {
            let name = HeaderName::from_bytes(k.trim().as_bytes())
                .map_err(|e| format!("无效请求头名称 {k}: {e}"))?;
            let expanded = expand_env_placeholders(v);
            let val =
                HeaderValue::from_str(&expanded).map_err(|e| format!("无效请求头值 ({k}): {e}"))?;
            headers.insert(name, val);
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs.clamp(5, 600)))
            .build()
            .map_err(|e| format!("构建 HTTP MCP 客户端失败: {e}"))?;
        Ok(Self {
            url: trimmed,
            client,
            headers,
            session_id: RwLock::new(None),
            next_id: AtomicU64::new(1),
        })
    }

    async fn rpc_call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });

        let mut req = self
            .client
            .post(&self.url)
            .headers(self.headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .json(&body);

        if let Some(sid) = self.session_id.read().await.clone() {
            req = req.header("Mcp-Session-Id", sid);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("HTTP MCP 调用 {method} 失败: {e}"))?;

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            *self.session_id.write().await = Some(sid.to_string());
        }

        let status = resp.status();
        let ct = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("读取 HTTP MCP 响应失败: {e}"))?;

        if !status.is_success() {
            return Err(format!("HTTP MCP 返回状态 {status}: {text}"));
        }

        let parsed = if ct.contains("text/event-stream") {
            extract_sse_jsonrpc_message(&text)
                .ok_or_else(|| format!("无法从 SSE 响应中提取 JSON-RPC 结果: {text}"))?
        } else {
            serde_json::from_str::<Value>(&text)
                .map_err(|e| format!("解析 HTTP MCP JSON 响应失败: {e}"))?
        };

        if let Some(err) = parsed.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("外部 MCP 返回未知错误");
            return Err(format!("外部 MCP 错误 ({method}): {msg}"));
        }

        parsed
            .get("result")
            .cloned()
            .ok_or_else(|| format!("外部 MCP 响应缺少 result 字段: {text}"))
    }

    pub async fn initialize_and_list_tools(&self) -> Result<Vec<RemoteToolMeta>, String> {
        let _ = self
            .rpc_call(
                "initialize",
                json!({
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": {
                        "name": "worksinan",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            )
            .await?;

        // 发送 notifications/initialized（带上规范 Accept 头，兼容严格 Streamable HTTP 服务端）
        let mut notify_req = self
            .client
            .post(&self.url)
            .headers(self.headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .json(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized",
                "params": {}
            }));
        if let Some(sid) = self.session_id.read().await.clone() {
            notify_req = notify_req.header("Mcp-Session-Id", sid);
        }
        let _ = notify_req.send().await;

        const MAX_TOOL_LIST_PAGES: usize = 20;
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_TOOL_LIST_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let res = self.rpc_call("tools/list", params).await?;
            all_tools.extend(parse_tools_list_result(&res));
            let next = res
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if next.is_none() || next == cursor {
                break;
            }
            cursor = next;
        }
        Ok(all_tools)
    }

    pub async fn call_tool(&self, name: &str, arguments: &Value) -> Result<Value, String> {
        self.rpc_call(
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments
            }),
        )
        .await
    }
}

/// 从 Streamable HTTP 的 SSE 事件流中提取最后一条 JSON-RPC 响应对象
pub(crate) fn extract_sse_jsonrpc_message(raw: &str) -> Option<Value> {
    let mut last_valid: Option<Value> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(data) = trimmed.strip_prefix("data:") {
            let payload = data.trim();
            if payload.is_empty() || payload == "[DONE]" {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(payload) {
                if val.get("result").is_some() || val.get("error").is_some() {
                    last_valid = Some(val);
                }
            }
        }
    }
    last_valid
}
