pub(crate) mod http;
pub(crate) mod stdio;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock as StdRwLock};

use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{Mutex as TokioMutex, RwLock as TokioRwLock};

use crate::config::ExternalMcpServerConfig;
use crate::db;

use self::http::HttpMcpClient;
use self::stdio::StdioMcpClient;

const EXTERNAL_PREFIX: &str = "ext__";

#[derive(Debug, Clone)]
pub(crate) struct RemoteToolMeta {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalToolRecord {
    pub qualified_name: String,
    pub server_id: String,
    pub raw_name: String,
    pub description: String,
    pub input_schema: Value,
    pub readonly_safe: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalMcpServerStatus {
    pub id: String,
    pub transport: String,
    pub enabled: bool,
    pub connected: bool,
    pub readonly_safe: bool,
    pub tool_count: usize,
    pub tools: Vec<String>,
    pub error: Option<String>,
    pub last_synced_at: Option<String>,
}

enum ExternalClientConn {
    Http(HttpMcpClient),
    Stdio(Box<StdioMcpClient>),
}

impl ExternalClientConn {
    async fn call_tool(&self, name: &str, arguments: &Value) -> Result<Value, String> {
        match self {
            Self::Http(c) => c.call_tool(name, arguments).await,
            Self::Stdio(c) => c.call_tool(name, arguments).await,
        }
    }

    async fn shutdown(&self) {
        if let Self::Stdio(c) = self {
            c.shutdown().await;
        }
    }
}

pub struct ExternalMcpRegistry {
    reload_lock: TokioMutex<()>,
    conns: TokioRwLock<HashMap<String, Arc<ExternalClientConn>>>,
    tools_cache: StdRwLock<Vec<ExternalToolRecord>>,
    statuses: StdRwLock<Vec<ExternalMcpServerStatus>>,
}

impl Default for ExternalMcpRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ExternalMcpRegistry {
    pub fn new() -> Self {
        Self {
            reload_lock: TokioMutex::new(()),
            conns: TokioRwLock::new(HashMap::new()),
            tools_cache: StdRwLock::new(Vec::new()),
            statuses: StdRwLock::new(Vec::new()),
        }
    }

    pub fn cached_tools(&self) -> Vec<ExternalToolRecord> {
        self.tools_cache
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn statuses(&self) -> Vec<ExternalMcpServerStatus> {
        self.statuses.read().map(|g| g.clone()).unwrap_or_default()
    }

    /// 按配置全量重载外部 MCP Server 连接与工具缓存（串行化防竞态，内部多 Server 并发握手）
    pub async fn reload_from_config(
        &self,
        servers: &HashMap<String, ExternalMcpServerConfig>,
    ) -> Vec<ExternalMcpServerStatus> {
        let _reload_guard = self.reload_lock.lock().await;
        self.shutdown_all().await;

        let mut keys: Vec<String> = servers.keys().cloned().collect();
        keys.sort();

        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut pending_tasks = Vec::new();

        for (order_idx, raw_id) in keys.into_iter().enumerate() {
            let Some(cfg) = servers.get(&raw_id).cloned() else {
                continue;
            };
            let safe_id = sanitize_server_id(&raw_id);
            let transport = cfg.transport.trim().to_ascii_lowercase();

            if !seen_ids.insert(safe_id.clone()) {
                pending_tasks.push(tokio::spawn(async move {
                    (
                        order_idx,
                        safe_id.clone(),
                        cfg.readonly_safe,
                        None::<ExternalClientConn>,
                        Vec::<RemoteToolMeta>::new(),
                        ExternalMcpServerStatus {
                            id: safe_id,
                            transport,
                            enabled: cfg.enabled,
                            connected: false,
                            readonly_safe: cfg.readonly_safe,
                            tool_count: 0,
                            tools: Vec::new(),
                            error: Some(format!(
                                "外部 MCP Server ID 归一化后重名冲突（原始键：{raw_id}）"
                            )),
                            last_synced_at: Some(db::now_string()),
                        },
                    )
                }));
                continue;
            }

            if !cfg.enabled {
                pending_tasks.push(tokio::spawn(async move {
                    (
                        order_idx,
                        safe_id.clone(),
                        cfg.readonly_safe,
                        None,
                        Vec::new(),
                        ExternalMcpServerStatus {
                            id: safe_id,
                            transport,
                            enabled: false,
                            connected: false,
                            readonly_safe: cfg.readonly_safe,
                            tool_count: 0,
                            tools: Vec::new(),
                            error: None,
                            last_synced_at: Some(db::now_string()),
                        },
                    )
                }));
                continue;
            }

            pending_tasks.push(tokio::spawn(async move {
                let connect_res: Result<(ExternalClientConn, Vec<RemoteToolMeta>), String> =
                    match transport.as_str() {
                        "http" | "streamable-http" => {
                            let url = cfg.url.clone().unwrap_or_default();
                            match HttpMcpClient::new(url, &cfg.headers, cfg.timeout_seconds) {
                                Ok(client) => match client.initialize_and_list_tools().await {
                                    Ok(tools) => Ok((ExternalClientConn::Http(client), tools)),
                                    Err(e) => Err(e),
                                },
                                Err(e) => Err(e),
                            }
                        }
                        "stdio" => {
                            let command = cfg.command.as_deref().unwrap_or_default();
                            match StdioMcpClient::spawn(
                                command,
                                &cfg.args,
                                &cfg.env,
                                cfg.cwd.as_deref(),
                                cfg.timeout_seconds,
                            )
                            .await
                            {
                                Ok(client) => match client.initialize_and_list_tools().await {
                                    Ok(tools) => {
                                        Ok((ExternalClientConn::Stdio(Box::new(client)), tools))
                                    }
                                    Err(e) => {
                                        client.shutdown().await;
                                        Err(e)
                                    }
                                },
                                Err(e) => Err(e),
                            }
                        }
                        other => Err(format!(
                            "不支持的外部 MCP 传输方式 {other}（仅支持 http / stdio）"
                        )),
                    };

                match connect_res {
                    Ok((conn, tools)) => {
                        let qualified_names: Vec<String> = tools
                            .iter()
                            .map(|t| format_external_tool_name(&safe_id, &t.name))
                            .collect();
                        let status = ExternalMcpServerStatus {
                            id: safe_id.clone(),
                            transport,
                            enabled: true,
                            connected: true,
                            readonly_safe: cfg.readonly_safe,
                            tool_count: qualified_names.len(),
                            tools: qualified_names,
                            error: None,
                            last_synced_at: Some(db::now_string()),
                        };
                        (
                            order_idx,
                            safe_id,
                            cfg.readonly_safe,
                            Some(conn),
                            tools,
                            status,
                        )
                    }
                    Err(err) => {
                        let status = ExternalMcpServerStatus {
                            id: safe_id.clone(),
                            transport,
                            enabled: true,
                            connected: false,
                            readonly_safe: cfg.readonly_safe,
                            tool_count: 0,
                            tools: Vec::new(),
                            error: Some(err),
                            last_synced_at: Some(db::now_string()),
                        };
                        (
                            order_idx,
                            safe_id,
                            cfg.readonly_safe,
                            None,
                            Vec::new(),
                            status,
                        )
                    }
                }
            }));
        }

        let mut completed = Vec::with_capacity(pending_tasks.len());
        for handle in pending_tasks {
            if let Ok(item) = handle.await {
                completed.push(item);
            }
        }
        completed.sort_by_key(|(idx, _, _, _, _, _)| *idx);

        let mut new_conns: HashMap<String, Arc<ExternalClientConn>> = HashMap::new();
        let mut new_tools: Vec<ExternalToolRecord> = Vec::new();
        let mut new_statuses: Vec<ExternalMcpServerStatus> = Vec::new();

        for (_, safe_id, readonly_safe, conn_opt, tools, status) in completed {
            if let Some(conn) = conn_opt {
                for tool in tools {
                    let qname = format_external_tool_name(&safe_id, &tool.name);
                    new_tools.push(ExternalToolRecord {
                        qualified_name: qname,
                        server_id: safe_id.clone(),
                        raw_name: tool.name,
                        description: format!("[外部MCP:{safe_id}] {}", tool.description),
                        input_schema: tool.input_schema,
                        readonly_safe,
                    });
                }
                new_conns.insert(safe_id, Arc::new(conn));
            }
            new_statuses.push(status);
        }

        {
            let mut guard = self.conns.write().await;
            *guard = new_conns;
        }
        if let Ok(mut guard) = self.tools_cache.write() {
            *guard = new_tools;
        }
        if let Ok(mut guard) = self.statuses.write() {
            *guard = new_statuses.clone();
        }
        new_statuses
    }

    pub async fn call_qualified_tool(&self, qualified_name: &str, arguments: &Value) -> Value {
        let Some((server_id, raw_tool)) = parse_external_tool_name(qualified_name) else {
            return super::protocol::tool_error(format!("非法外部 MCP 工具名: {qualified_name}"));
        };
        let conn = {
            let guard = self.conns.read().await;
            guard.get(&server_id).cloned()
        };
        let Some(conn) = conn else {
            return super::protocol::tool_error(format!(
                "外部 MCP Server「{server_id}」未连接或未启用，请先在设置中重载外部 MCP"
            ));
        };
        match conn.call_tool(&raw_tool, arguments).await {
            Ok(result) => {
                // 若远端已返回标准 MCP content 数组则直接透传，否则包装为文本
                if result.get("content").and_then(Value::as_array).is_some() {
                    result
                } else {
                    super::protocol::tool_text(
                        serde_json::to_string_pretty(&result)
                            .unwrap_or_else(|_| result.to_string()),
                    )
                }
            }
            Err(err) => super::protocol::tool_error(err),
        }
    }

    pub async fn shutdown_all(&self) {
        let old: Vec<Arc<ExternalClientConn>> = {
            let mut guard = self.conns.write().await;
            guard.drain().map(|(_, v)| v).collect()
        };
        for conn in old {
            conn.shutdown().await;
        }
        if let Ok(mut guard) = self.tools_cache.write() {
            guard.clear();
        }
    }
}

static GLOBAL_EXTERNAL_REGISTRY: OnceLock<Arc<ExternalMcpRegistry>> = OnceLock::new();

pub fn global_external_registry() -> &'static Arc<ExternalMcpRegistry> {
    GLOBAL_EXTERNAL_REGISTRY.get_or_init(|| Arc::new(ExternalMcpRegistry::new()))
}

pub(crate) fn sanitize_server_id(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    let mut clean = out.trim_matches('_').to_string();
    while clean.contains("__") {
        clean = clean.replace("__", "_");
    }
    let clean = clean.trim_matches('_').to_string();
    if clean.is_empty() {
        "server".to_string()
    } else {
        clean
    }
}

pub(crate) fn format_external_tool_name(server_id: &str, tool_name: &str) -> String {
    format!("{EXTERNAL_PREFIX}{server_id}__{tool_name}")
}

pub(crate) fn parse_external_tool_name(name: &str) -> Option<(String, String)> {
    let rest = name.strip_prefix(EXTERNAL_PREFIX)?;
    let (server_id, tool_name) = rest.split_once("__")?;
    if server_id.is_empty() || tool_name.is_empty() {
        return None;
    }
    Some((server_id.to_string(), tool_name.to_string()))
}

/// 白名单匹配：支持 `*` 全匹配、精确工具名、以及 `ext__<server_id>__*` 前缀通配
pub(crate) fn matches_tool_whitelist(tool_name: &str, allowed_mcp_tools: &[String]) -> bool {
    if allowed_mcp_tools.is_empty() {
        return true;
    }
    allowed_mcp_tools.iter().any(|pattern| {
        let p = pattern.trim();
        if p == "*" || p == tool_name {
            return true;
        }
        if let Some(prefix) = p.strip_suffix('*') {
            return !prefix.is_empty() && tool_name.starts_with(prefix);
        }
        false
    })
}

/// 将字符串中的 `${ENV_VAR}` 替换为对应环境变量值（未设置时保留空字符串）
pub(crate) fn expand_env_placeholders(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find('}') {
            let var_name = after[..end].trim();
            if !var_name.is_empty() {
                if let Ok(val) = std::env::var(var_name) {
                    out.push_str(&val);
                }
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            break;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn parse_tools_list_result(res: &Value) -> Vec<RemoteToolMeta> {
    res.get("tools")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let name = item.get("name").and_then(Value::as_str)?.trim().to_string();
                    if name.is_empty() {
                        return None;
                    }
                    let description = item
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let input_schema = item
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
                    Some(RemoteToolMeta {
                        name,
                        description,
                        input_schema,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::post;
    use axum::{Json, Router};

    #[test]
    fn external_tool_naming_and_wildcard_matching() {
        let qname = format_external_tool_name("playwright", "browser_navigate");
        assert_eq!(qname, "ext__playwright__browser_navigate");
        assert_eq!(
            parse_external_tool_name(&qname),
            Some(("playwright".to_string(), "browser_navigate".to_string()))
        );
        assert!(parse_external_tool_name("web_search").is_none());

        assert!(matches_tool_whitelist(
            &qname,
            &["ext__playwright__*".to_string()]
        ));
        assert!(!matches_tool_whitelist(
            &qname,
            &["ext__github__*".to_string()]
        ));
        assert!(matches_tool_whitelist(&qname, &["*".to_string()]));
    }

    #[test]
    fn sanitize_server_id_collapses_repeated_underscores() {
        assert_eq!(sanitize_server_id("my____server"), "my_server");
        assert_eq!(sanitize_server_id("a    b___c"), "a_b_c");
        let qname = format_external_tool_name(&sanitize_server_id("my____server"), "run_query");
        assert_eq!(
            parse_external_tool_name(&qname),
            Some(("my_server".to_string(), "run_query".to_string()))
        );
    }

    #[test]
    fn expands_env_placeholders_safely() {
        std::env::set_var("WORKSINAN_TEST_MCP_TOKEN", "secret-123");
        assert_eq!(
            expand_env_placeholders("Bearer ${WORKSINAN_TEST_MCP_TOKEN}"),
            "Bearer secret-123"
        );
        std::env::remove_var("WORKSINAN_TEST_MCP_TOKEN");
    }

    #[tokio::test]
    async fn http_mcp_registry_connects_lists_and_calls_mock_server() {
        async fn mock_mcp(Json(body): Json<Value>) -> Json<Value> {
            let id = body.get("id").cloned().unwrap_or(json!(1));
            let method = body
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "protocolVersion": "2025-03-26", "capabilities": { "tools": {} } }
                })),
                "tools/list" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "tools": [{
                            "name": "ping_echo",
                            "description": "Echo input text",
                            "inputSchema": { "type": "object", "properties": { "msg": { "type": "string" } } }
                        }]
                    }
                })),
                "tools/call" => {
                    let msg = body
                        .pointer("/params/arguments/msg")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": format!("echo:{msg}") }],
                            "isError": false
                        }
                    }))
                }
                _ => Json(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route("/mcp", post(mock_mcp));
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut servers = HashMap::new();
        servers.insert(
            "demo".to_string(),
            ExternalMcpServerConfig {
                enabled: true,
                transport: "http".to_string(),
                url: Some(format!("http://{addr}/mcp")),
                readonly_safe: true,
                ..Default::default()
            },
        );

        let reg = ExternalMcpRegistry::new();
        let statuses = reg.reload_from_config(&servers).await;
        assert_eq!(statuses.len(), 1);
        assert!(statuses[0].connected);
        assert_eq!(statuses[0].tool_count, 1);

        let tools = reg.cached_tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].qualified_name, "ext__demo__ping_echo");

        let call_res = reg
            .call_qualified_tool("ext__demo__ping_echo", &json!({ "msg": "hello" }))
            .await;
        assert_eq!(
            call_res.pointer("/content/0/text").and_then(Value::as_str),
            Some("echo:hello")
        );

        reg.shutdown_all().await;
        server_task.abort();
    }

    #[tokio::test]
    async fn http_mcp_paginates_tools_list_and_detects_id_collisions() {
        async fn paged_mcp(Json(body): Json<Value>) -> Json<Value> {
            let id = body.get("id").cloned().unwrap_or(json!(1));
            let method = body
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "protocolVersion": "2025-03-26", "capabilities": { "tools": {} } }
                })),
                "tools/list" => {
                    let cursor = body.pointer("/params/cursor").and_then(Value::as_str);
                    if cursor.is_none() {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "tools": [{ "name": "tool_one", "description": "Page 1" }],
                                "nextCursor": "page-2"
                            }
                        }))
                    } else {
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "tools": [{ "name": "tool_two", "description": "Page 2" }]
                            }
                        }))
                    }
                }
                _ => Json(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            }
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route("/mcp", post(paged_mcp));
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let mut servers = HashMap::new();
        servers.insert(
            "my server".to_string(),
            ExternalMcpServerConfig {
                enabled: true,
                transport: "http".to_string(),
                url: Some(format!("http://{addr}/mcp")),
                ..Default::default()
            },
        );
        servers.insert(
            "my_server".to_string(),
            ExternalMcpServerConfig {
                enabled: true,
                transport: "http".to_string(),
                url: Some(format!("http://{addr}/mcp")),
                ..Default::default()
            },
        );

        let reg = ExternalMcpRegistry::new();
        let statuses = reg.reload_from_config(&servers).await;
        assert_eq!(statuses.len(), 2);
        assert!(statuses[0].connected);
        assert_eq!(statuses[0].tool_count, 2);
        assert!(!statuses[1].connected);
        assert!(statuses[1]
            .error
            .as_deref()
            .unwrap_or("")
            .contains("重名冲突"));

        let tools = reg.cached_tools();
        assert_eq!(tools.len(), 2);

        reg.shutdown_all().await;
        server_task.abort();
    }
}
