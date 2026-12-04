use std::sync::Arc;

use serde_json::{json, Value};

use super::tools::call_tool;
use super::McpShared;

pub(super) fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub(super) fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}

pub(super) fn tool_text(text: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

pub(super) fn tool_error(message: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

pub(super) async fn process_message(state: &Arc<McpShared>, message: Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or_default()
        .to_string();
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));

    // 通知消息没有 id，无需响应
    let id = id?;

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
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "subscribe": false, "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "worksinan",
                        "title": "WorkSinan 本地工作台",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "WorkSinan 本地任务与知识库服务。可列出待办、读取知识/会议文档、领取并完成任务。"
                }),
            ))
        }
        "ping" => Some(rpc_result(id, json!({}))),
        "tools/list" => Some(rpc_result(id, tool_list())),
        // 本服务不提供资源/提示词，但需按协议返回空列表而非 -32601，
        // 否则客户端（如 Codex）探测能力时会刷出 "未知方法" 错误。
        "resources/list" => Some(rpc_result(id, json!({ "resources": [] }))),
        "resources/templates/list" => Some(rpc_result(id, json!({ "resourceTemplates": [] }))),
        "prompts/list" => Some(rpc_result(id, json!({ "prompts": [] }))),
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
                "description": "获取 WorkSinan 中待处理的任务列表（todo）",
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
                "description": "领取一个待办任务，创建 outputs/<task_id>/ 产物目录并生成上下文文件，状态改为 running。返回的 claimToken 需要传给 complete_task / report_progress / fail_task",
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
                "description": "提交任务完成，写入 RESULT.md 并把状态改为 waiting_review。summary 与产物目录至少需要一项有内容",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": { "type": "string", "description": "任务 ID" },
                        "claim_token": { "type": "string", "description": "claim_task 返回的 claimToken" },
                        "summary": { "type": "string", "description": "完成摘要（可选，但摘要与产物不能同时为空）" }
                    },
                    "required": ["task_id", "claim_token"]
                }
            },
            {
                "name": "report_progress",
                "description": "上报任务执行进度（5-95），写入运行日志并同步到 WorkSinan 界面",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": { "type": "string", "description": "任务 ID" },
                        "claim_token": { "type": "string", "description": "claim_task 返回的 claimToken" },
                        "progress": { "type": "integer", "description": "进度百分比，5-95" },
                        "message": { "type": "string", "description": "可选的过程说明" }
                    },
                    "required": ["task_id", "claim_token", "progress"]
                }
            },
            {
                "name": "fail_task",
                "description": "标记任务失败并写入失败原因，结束当前执行记录",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": { "type": "string", "description": "任务 ID" },
                        "claim_token": { "type": "string", "description": "claim_task 返回的 claimToken" },
                        "reason": { "type": "string", "description": "失败原因" }
                    },
                    "required": ["task_id", "claim_token", "reason"]
                }
            }
        ]
    })
}
