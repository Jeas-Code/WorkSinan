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
                    "instructions": "WorkSinan 本地任务与知识库服务。可列出待办、用 search_workspace_docs 检索知识/会议文档、用 read_workspace_doc 精读原文、领取与完成任务；也可作为总控编排器调用 create_subtask 拆解子任务、用 dispatch_task 立即派发给本地 CLI AI 工具，并通过 get_task_result 查询执行状态与回收产物。"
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
                "name": "search_workspace_docs",
                "description": "按关键词全文检索本地知识库与会议纪要（FTS5 + BM25 相关性排序），返回匹配文档的相对路径、摘要与命中片段；需要全文时再调用 read_workspace_doc",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "检索关键词，支持空格分隔多个词（例如 'ERP 对账'）"
                        },
                        "doc_type": {
                            "type": "string",
                            "enum": ["knowledge", "meeting"],
                            "description": "可选：只检索知识库（knowledge）或会议纪要（meeting）"
                        },
                        "tag": {
                            "type": "string",
                            "description": "可选：按标签过滤"
                        },
                        "updated_after": {
                            "type": "string",
                            "description": "可选：起始更新时间，如 2026-11-01"
                        },
                        "updated_before": {
                            "type": "string",
                            "description": "可选：截止更新时间，如 2026-12-05"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "最多返回条数，默认 10，最大 30"
                        }
                    },
                    "required": ["query"]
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
            },
            {
                "name": "create_subtask",
                "description": "在 WorkSinan 中拆解并创建一个新任务或下游依赖任务（支持设置优先级、depends_on 依赖、自动验收命令 verify_cmd、失败重试 max_retries、自动执行 auto_run）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": "任务标题" },
                        "description": { "type": "string", "description": "任务详细描述" },
                        "assigned_tool": { "type": "string", "description": "可选：指定工具 key，例如 codex_cli / claude_cli" },
                        "auto_run": { "type": "boolean", "description": "是否允许巡检自动执行，默认 false" },
                        "priority": { "type": "integer", "description": "优先级：0 普通 / 1 高 / 2 紧急" },
                        "depends_on": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "可选：前置依赖任务 ID 列表"
                        },
                        "work_dir": { "type": "string", "description": "可选：本地工作目录绝对路径" },
                        "verify_cmd": { "type": "string", "description": "可选：自动验收命令，如 cargo test" },
                        "auto_approve": { "type": "boolean", "description": "验收通过后是否自动完成，默认 false" },
                        "max_retries": { "type": "integer", "description": "最大自动重试次数（0-5）" },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "可选：任务标签列表"
                        }
                    },
                    "required": ["title"]
                }
            },
            {
                "name": "write_workspace_doc",
                "description": "将调研结论、架构决策或排障经验沉淀为 Markdown 文档写入本地知识库（data/knowledge/），并自动同步 SQLite 与 FTS5 全文索引（绝不覆盖已有同名文档）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": "知识文档标题" },
                        "content": { "type": "string", "description": "Markdown 正文内容" },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "可选：文档标签列表"
                        }
                    },
                    "required": ["title", "content"]
                }
            },
            {
                "name": "request_clarification",
                "description": "当任务存在关键需求歧义或高风险决策需要人工拍板时，挂起当前任务、释放并发位并向用户弹窗提问；用户回复后任务会自动恢复执行",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": { "type": "string", "description": "任务 ID" },
                        "claim_token": { "type": "string", "description": "claim_task 返回的 claimToken" },
                        "question": { "type": "string", "description": "需要用户确认的具体问题（建议给出 2-3 个可选方案）" }
                    },
                    "required": ["task_id", "claim_token", "question"]
                }
            },
            {
                "name": "update_project_memory",
                "description": "向指定本地工作目录（work_dir）的长期项目记忆卡（MEMORY.md）追加一条结构化约定、架构决策或排障经验；后续派发到该目录的任务会自动挂载",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "work_dir": { "type": "string", "description": "本地工作目录绝对路径" },
                        "entry": { "type": "string", "description": "需要长期记住的约定、规范或排障经验" },
                        "section": { "type": "string", "description": "可选：归属二级标题，默认「项目约定与经验」" }
                    },
                    "required": ["work_dir", "entry"]
                }
            },
            {
                "name": "dispatch_task",
                "description": "立即把指定任务派发给本地 CLI 模式 AI 工具执行（无需等待后台巡检周期）。支持指定 tool_key 或自动路由首个额度未超限的 CLI 工具，受并发上限与前置依赖链约束",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": {
                            "type": "string",
                            "description": "要派发的任务 ID（通常来自 create_subtask 或 list_pending_tasks）"
                        },
                        "tool_key": {
                            "type": "string",
                            "description": "可选：指定 CLI 工具 key（如 codex_cli / claude_cli / antigravity_cli）；省略时使用任务已分配工具或自动路由可用 CLI 工具"
                        }
                    },
                    "required": ["task_id"]
                }
            },
            {
                "name": "get_task_result",
                "description": "查询任意任务的最新状态、进度、审核备注、澄清问答、执行历史、最近运行日志、产物清单及 RESULT.md 交付内容，也可按 artifact_path 读取指定文本产物",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": {
                            "type": "string",
                            "description": "任务 ID"
                        },
                        "include_log_lines": {
                            "type": "integer",
                            "description": "可选：返回最近运行日志末尾行数（0-200，默认 40）"
                        },
                        "artifact_path": {
                            "type": "string",
                            "description": "可选：读取产物目录下某个交付文件的相对路径（例如 report.md）"
                        }
                    },
                    "required": ["task_id"]
                }
            },
            {
                "name": "submit_advisor_insights",
                "description": "向司南（WorkSinan）主动参谋收件箱提交结构化改进建议与长期记忆提案（记忆提案默认进入待用户确认状态）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "insights": {
                            "type": "array",
                            "description": "主动改进建议列表（建议每次 2~5 条，宁缺毋滥）",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "kind": { "type": "string", "description": "missing_todo / task_optimize / tool_routing / playbook_suggest / knowledge_conflict / work_rhythm" },
                                    "severity": { "type": "string", "enum": ["info", "warn", "high"] },
                                    "title": { "type": "string" },
                                    "rationale": { "type": "string" },
                                    "action_type": { "type": "string", "description": "create_task / create_trigger / update_memory / none" },
                                    "action_payload": { "type": "object" },
                                    "fingerprint": { "type": "string" }
                                },
                                "required": ["title", "rationale"]
                            }
                        },
                        "memories": {
                            "type": "array",
                            "description": "提炼出的长期工作偏好、项目约定或避坑经验提案",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "scope": { "type": "string", "enum": ["user_profile", "project", "workflow", "tool_routing"] },
                                    "scope_key": { "type": "string" },
                                    "category": { "type": "string" },
                                    "content": { "type": "string" },
                                    "confidence": { "type": "number" }
                                },
                                "required": ["content"]
                            }
                        }
                    }
                }
            }
        ]
    })
}
