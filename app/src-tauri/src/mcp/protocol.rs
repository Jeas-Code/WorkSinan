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
                    "instructions": "WorkSinan 本地任务、知识库、原生联网检索与外部 MCP 聚合服务。可浏览/检索/精读/批量导入知识库与会议纪要（list_workspace_docs、search_workspace_docs、read_workspace_doc、write_workspace_doc、import_workspace_docs）；联网搜索与抓取公网网页（web_search、fetch_webpage）；查询任意状态任务（list_tasks、list_pending_tasks、get_task_result）、拆解建单并立即派发给本地 CLI（create_subtask、dispatch_task）、向任务回写结构化代码审查结论与带权限/返工护栏的打回返工（post_task_review_note、reject_and_requeue_task）；读取或实时修改外观（get_app_appearance、update_app_appearance）；以及透明调用已挂载的外部 MCP 工具（ext__<server>__<tool>）。"
                }),
            ))
        }
        "ping" => Some(rpc_result(id, json!({}))),
        "tools/list" => Some(rpc_result(id, tool_list_with_external())),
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
            if let Err(reason) = super::scope::check_external(state, &name, &arguments) {
                return Some(rpc_result(id, tool_error(reason)));
            }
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
                        "verify_cmd": { "type": "string", "description": "可选：普通任务的自动验收命令。长期目标须通过计划审批设置阶段命令" },
                        "auto_approve": { "type": "boolean", "description": "验收通过后是否自动完成，默认 false" },
                        "max_retries": { "type": "integer", "description": "最大自动重试次数（0-5）" },
                        "max_reworks": { "type": "integer", "description": "审查打回最大自动返工次数（0-5，默认 2；达到上限后升级人工处理）" },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "可选：任务标签列表"
                        },
                        "request_id":{"type":"string","description":"同一目标内重试复用此编号，参数相同返回原任务"},
                        "employee_id":{"type":"string","description":"执行员工 ID，受目标授权约束"},
                        "source_group_id": { "type": "string", "description": "来源群组 ID" },
                        "source_message_id": { "type": "string", "description": "来源消息 ID" },
                        "goal_id": { "type": "string", "description": "可选：所属长期目标 ID（绑定后纳入目标看板与事件驱动推进）" },
                        "milestone_id": { "type": "string", "description": "可选：所属长期目标里程碑 ID" }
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
            },
            {
                "name": "import_workspace_docs",
                "description": "将本机指定文件或目录批量转换并导入 WorkSinan 知识库（knowledge）或会议中心（meeting），支持 .md / .txt / .csv / .docx / .xlsx，自动写入 frontmatter 并同步 SQLite 与 FTS5 全文索引（绝不覆盖同名文档）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "doc_type": {
                            "type": "string",
                            "enum": ["knowledge", "meeting"],
                            "description": "目标分类：knowledge（知识库）或 meeting（会议中心）"
                        },
                        "paths": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "要导入的本地文件或目录绝对路径列表"
                        },
                        "path": {
                            "type": "string",
                            "description": "可选简写：单个本地文件或目录绝对路径（与 paths 二选一）"
                        },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "可选：附加给所有导入文档的标签列表"
                        }
                    },
                    "required": ["doc_type"]
                }
            },
            {
                "name": "list_workspace_docs",
                "description": "列出本地知识库与会议纪要文档清单（按更新时间倒序），支持按类型、标签与更新时间过滤，适合在不知关键词时全局浏览文档目录",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "doc_type": {
                            "type": "string",
                            "enum": ["knowledge", "meeting"],
                            "description": "可选：只列出知识库（knowledge）或会议纪要（meeting）"
                        },
                        "tag": {
                            "type": "string",
                            "description": "可选：按标签过滤"
                        },
                        "updated_after": {
                            "type": "string",
                            "description": "可选：只返回此时间之后更新的文档（如 2026-12-01）"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "最多返回条数，默认 50，最大 200"
                        }
                    }
                }
            },
            {
                "name": "list_tasks",
                "description": "查询 WorkSinan 中的任务列表（支持任意状态 todo / running / waiting_review / done / failed / closed / all），可按关键词、工作目录、指派数字员工过滤",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "status": {
                            "type": "string",
                            "enum": ["all", "todo", "running", "waiting_review", "done", "failed", "closed"],
                            "description": "可选：按状态筛选，默认 all"
                        },
                        "keyword": {
                            "type": "string",
                            "description": "可选：按标题、描述或工具 key 关键词筛选"
                        },
                        "work_dir": {
                            "type": "string",
                            "description": "可选：按本地工作目录绝对路径筛选"
                        },
                        "employee_id": {
                            "type": "string",
                            "description": "可选：按指派的数字员工 ID 筛选"
                        },
                        "employee_handle": {
                            "type": "string",
                            "description": "可选：按指派的数字员工 @handle 筛选（如 Jase、晓诗）"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "最多返回条数，默认 30，最大 200"
                        },
                        "offset": {
                            "type": "integer",
                            "description": "分页偏移量，默认 0"
                        }
                    }
                }
            },
            {
                "name": "post_task_review_note",
                "description": "向指定任务回写结构化审查与验证结论（同步追加写入 outputs/<task_id>/REVIEW.md 与任务审核备注）。默认仅写入备注（comment_only）；当任务处于 waiting_review 且调用方为具备审查权限的数字员工时，可执行 approve（通过并流转 done，待核实或待补证时须由桌面用户复核）或 reject（走最大返工次数护栏打回返工，达上限则升级人工）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": {
                            "type": "string",
                            "description": "目标任务 ID"
                        },
                        "note": {
                            "type": "string",
                            "description": "结构化审查与测试结论正文"
                        },
                        "decision": {
                            "type": "string",
                            "enum": ["comment_only", "approve", "reject"],
                            "description": "审查动作：comment_only（默认，仅写入备注不改状态）/ approve（需审查员权限，通过并流转 done）/ reject（需审查员权限，带最大返工护栏打回 todo）"
                        },
                        "reviewer": {
                            "type": "string",
                            "description": "可选：审查数字员工名称或 @handle（例如 晓诗；approve/reject 需具备审查员权限）"
                        },
                        "reviewer_employee_id": {
                            "type": "string",
                            "description": "可选：审查数字员工 ID（云端数字员工调用时自动注入）"
                        }
                    },
                    "required": ["task_id", "note"]
                }
            },
            {
                "name": "reject_and_requeue_task",
                "description": "【审查员专用】对处于 waiting_review 的任务执行带权限校验与最大返工次数护栏（max_reworks）的打回返工。仅允许已启用且非只读的审查/测试类数字员工（或白名单显式授予本工具的员工）调用。未达上限时递增 rework_count、写入 REVIEW.md 与修改指引、重置为 todo 并开启 auto_run（可选 auto_dispatch 立即派发）；达到上限后自动升级人工处理并保持 waiting_review，防止无限循环",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "task_id": {
                            "type": "string",
                            "description": "处于 waiting_review 状态的目标任务 ID"
                        },
                        "reason": {
                            "type": "string",
                            "description": "审查打回的具体原因与问题清单（建议标注 Blocker / Major）"
                        },
                        "fix_instructions": {
                            "type": "string",
                            "description": "可选：给开发者的具体修复与复测指引（同步写入 REVIEW.md 与打回备注）"
                        },
                        "reviewer": {
                            "type": "string",
                            "description": "可选：审查数字员工名称或 @handle（例如 晓诗）"
                        },
                        "reviewer_employee_id": {
                            "type": "string",
                            "description": "可选：审查数字员工 ID（云端数字员工调用时自动注入）"
                        },
                        "auto_dispatch": {
                            "type": "boolean",
                            "description": "可选：打回入队后是否立即尝试通过本地 CLI 派发返工（默认 false；即使当前繁忙也会保留在 todo 队列由调度器自动接管）"
                        }
                    },
                    "required": ["task_id", "reason"]
                }
            },
            {
                "name": "get_app_appearance",
                "description": "读取本机 WorkSinan 当前外观主题配置（当前皮肤 skin、明暗模式 mode、是否启用自定义背景图片 hasWallpaper、毛玻璃透明度与模糊参数），并返回全部可用浅色/深色主题皮肤列表",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            },
            {
                "name": "update_app_appearance",
                "description": "实时修改本机 WorkSinan 的主题皮肤、明暗模式、清除自定义背景壁纸或调整毛玻璃/模糊参数，修改后立即热更新到正在运行的 WorkSinan 界面并持久化（无需重启应用或手动改 WebKit 数据库）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "skin": {
                            "type": "string",
                            "enum": ["ocean", "maple", "rainforest", "starry", "desert", "sakura", "cyberpunk", "snow_mountain", "racing", "spacex", "classic"],
                            "description": "可选：目标主题皮肤。浅色皮肤：ocean(海洋)、maple(枫叶)、rainforest(雨林)、desert(沙漠)、sakura(樱雾)、snow_mountain(白皑雪山)、classic(极简)；深色皮肤：starry(星空)、cyberpunk(赛博夜景)、racing(竞速赛车)、spacex(SpaceX)"
                        },
                        "mode": {
                            "type": "string",
                            "enum": ["light", "dark", "system"],
                            "description": "可选：明暗模式（light / dark / system）；省略时若切换了 skin 将自动采用该皮肤的默认明暗模式"
                        },
                        "clear_wallpaper": {
                            "type": "boolean",
                            "description": "可选：设为 true 时立即清除当前自定义背景图片并恢复主题默认背景"
                        },
                        "reset_effects": {
                            "type": "boolean",
                            "description": "可选：设为 true 时将毛玻璃透明度与模糊参数恢复为默认值"
                        },
                        "wallpaper_blur": {
                            "type": "number",
                            "description": "可选：壁纸模糊半径（0-24）"
                        },
                        "wallpaper_overlay": {
                            "type": "number",
                            "description": "可选：壁纸遮罩浓度（0-0.78）"
                        },
                        "glass_opacity": {
                            "type": "number",
                            "description": "可选：卡片毛玻璃不透明度（0.35-0.96）"
                        },
                        "stage_opacity": {
                            "type": "number",
                            "description": "可选：主舞台不透明度（0.25-0.94）"
                        },
                        "sidebar_opacity": {
                            "type": "number",
                            "description": "可选：侧边栏不透明度（0.35-0.96）"
                        }
                    }
                }
            },
            {
                "name": "web_search",
                "description": "使用已配置的联网搜索引擎（Tavily / Brave / Serper / SearXNG）检索互联网实时信息，返回标题、链接与摘要列表",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "搜索关键词或问题"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "可选：返回结果数量（1-10，默认 5）"
                        },
                        "topic": {
                            "type": "string",
                            "enum": ["general", "news"],
                            "description": "可选：检索主题（general 或 news，默认 general）"
                        }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "fetch_webpage",
                "description": "抓取指定公网 URL 的文本内容并自动清洗 HTML 标签（内置 SSRF 私网与回环地址拦截），可选将抓取结果保存至知识库 knowledge/web/",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "url": {
                            "type": "string",
                            "description": "目标公网 http/https 网址"
                        },
                        "max_chars": {
                            "type": "integer",
                            "description": "可选：返回正文最大字符数（500-16000，默认 8000）"
                        },
                        "save_to_knowledge": {
                            "type": "boolean",
                            "description": "可选：是否自动沉淀到工作区知识库 knowledge/web/ 目录（默认 false）"
                        }
                    },
                    "required": ["url"]
                }
            },
            {
                "name": "submit_fact_candidate",
                "description": "提交一条从知识库或会议纪要提取的 L2 候选业务事实。服务端会在 Rust 侧确定性核验 source_quote 是否原文命中 source_rel_path：未命中仅存为待核验 pending（严禁晋升或造工单）；普通事实须有已核实证据且无冲突才能自动晋升，关键候选交桌面用户确认；命中但与现有 L1 冲突时自动生成待裁决冲突工单（conflict_tickets）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "subject_key": {
                            "type": "string",
                            "description": "规范化事实主题键，如 erp.settlement.tolerance"
                        },
                        "predicate": {
                            "type": "string",
                            "description": "可选：可读字段/规则名称，如 尾差容忍阈值"
                        },
                        "fact_value": {
                            "type": "string",
                            "description": "提取的业务事实取值，如 0.01 元"
                        },
                        "source_rel_path": {
                            "type": "string",
                            "description": "来源文档相对路径（knowledge/... 或 meetings/...）"
                        },
                        "source_quote": {
                            "type": "string",
                            "description": "源文档中的原文逐字引用（至少 4 个字符），用于服务端确定性防幻觉核验"
                        },
                        "confidence": {
                            "type": "number",
                            "description": "可选：提取置信度（0.0-1.0，默认 0.8）"
                        },
                        "severity": {
                            "type": "string",
                            "enum": ["info", "warn", "high"],
                            "description": "可选：发生冲突时的工单严重度，默认 warn"
                        },
                        "work_dir": {
                            "type": "string",
                            "description": "可选：关联的本地项目工作目录"
                        },
                        "goal_id": {
                            "type": "string",
                            "description": "可选：关联的长期目标 ID（多领域/非代码目标可按目标隔离与优先召回）"
                        },
                        "created_by": {
                            "type": "string",
                            "description": "可选：提交来源/数字员工名称，默认 agent"
                        },
                        "auto_promote_if_new": {
                            "type": "boolean",
                            "description": "可选：允许普通候选在有已核实依据时自动晋升，默认 true，关键项仍需桌面复核"
                        }
                    },
                    "required": ["subject_key", "fact_value", "source_rel_path", "source_quote"]
                }
            },
            {
                "name": "list_canonical_facts",
                "description": "查询已核验晋升的 L1 规范业务事实列表（canonical_facts），支持按长期目标、工作目录、关键词与状态过滤",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "goal_id": {
                            "type": "string",
                            "description": "可选：按关联长期目标 ID 优先过滤"
                        },
                        "work_dir": {
                            "type": "string",
                            "description": "可选：按关联项目工作目录过滤"
                        },
                        "query": {
                            "type": "string",
                            "description": "可选：按 subject_key / predicate / fact_value 模糊检索"
                        },
                        "status": {
                            "type": "string",
                            "enum": ["active", "all", "superseded"],
                            "description": "可选：状态筛选，默认 active"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "可选：最多返回条数（1-200，默认 50）"
                        }
                    }
                }
            },
            {
                "name": "list_conflict_tickets",
                "description": "查询 L1/L2 业务事实冲突工单列表（conflict_tickets），默认返回待裁决（open）工单并按严重度排序",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "goal_id": {
                            "type": "string",
                            "description": "可选：按关联长期目标 ID 过滤"
                        },
                        "status": {
                            "type": "string",
                            "enum": ["open", "accepted_new", "kept_old", "dismissed", "all"],
                            "description": "可选：状态筛选，默认 open"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "可选：最多返回条数（1-200，默认 50）"
                        }
                    }
                }
            },
            {
                "name": "resolve_conflict_ticket",
                "description": "裁决非关键且非高风险冲突工单，关键项转交桌面用户。accept_new（采纳新值并递增 L1 canonical_facts 版本号）、keep_old（保留旧值）或 dismiss（忽略）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "ticket_id": {
                            "type": "string",
                            "description": "冲突工单 ID"
                        },
                        "decision": {
                            "type": "string",
                            "enum": ["accept_new", "keep_old", "dismiss"],
                            "description": "裁决结论"
                        },
                        "resolution_note": {
                            "type": "string",
                            "description": "可选：裁决依据或备注"
                        },
                        "resolved_by": {
                            "type": "string",
                            "description": "兼容字段，实际身份由后端记为 external，不能代替本人确认"
                        }
                    },
                    "required": ["ticket_id", "decision"]
                }
            },
            {"name": "submit_goal_evidence", "description": "提交已登记的交付文件或当期运营证据，使用产物目录中约定的文件名", "inputSchema": {"type": "object", "properties": {"goal_id": {"type": "string"}, "objective_id": {"type": "string"}, "task_id": {"type": "string"}, "request_id": {"type": "string"}, "note": {"type": "string"}}, "required": ["goal_id", "objective_id", "task_id", "request_id", "note"]}},
            {"name": "record_metric_observation", "description": "提交指标 JSON 文件，内含 day、unit、source、complete=true、numerator 和正数 denominator", "inputSchema": {"type": "object", "properties": {"goal_id": {"type": "string"}, "objective_id": {"type": "string"}, "task_id": {"type": "string"}, "request_id": {"type": "string"}, "note": {"type": "string"}}, "required": ["goal_id", "objective_id", "task_id", "request_id", "note"]}},
            {"name": "request_goal_decision", "description": "提交需用户决策的事项和理由，不能赋予新权限", "inputSchema": {"type": "object", "properties": {"goal_id": {"type": "string"}, "reason": {"type": "string"}}, "required": ["goal_id", "reason"]}},
            {
                "name": "get_goal_board",
                "description": "查询长期目标的结构化看板，包括目标详情、规划阶段（planning_phase）、里程碑列表（goal_milestones）、强绑定子任务汇总与待处理事件",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "goal_id": {
                            "type": "string",
                            "description": "可选：长期目标 ID；未传时可按 group_id 自动定位该群唯一活跃目标"
                        },
                        "group_id": {
                            "type": "string",
                            "description": "可选：当未指定 goal_id 时，按群组 ID 查找活跃目标"
                        },
                        "task_limit": {
                            "type": "integer",
                            "description": "可选：最多返回多少条绑定子任务（1-200，默认 50）"
                        }
                    }
                }
            },
            {
                "name": "upsert_goal_milestones",
                "description": "为长期目标批量创建或更新阶段性里程碑（goal_milestones），支持设置序号、验收标准、自动验收命令 verify_cmd、状态与可选同步更新目标规划阶段（planning_phase）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "goal_id": {
                            "type": "string",
                            "description": "长期目标 ID"
                        },
                        "revision_reason":{"type":"string","description":"授权内调整未开始阶段时提供原因。仅同时提交 id、原 title、seq 或 owner_employee_id，不传 planning_phase"},
                        "planning_phase": {
                            "type": "string",
                            "enum": ["planning", "awaiting_approval"],
                            "description": "可选：同步更新目标规划阶段"
                        },
                        "milestones": {
                            "type": "array",
                            "description": "要创建或更新的里程碑列表（传入 id 则更新原里程碑，否则新增）",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "id": { "type": "string", "description": "可选：已有里程碑 ID（留空则新建）" },
                                    "seq": { "type": "integer", "description": "可选：阶段序号（从 1 开始）" },
                                    "title": { "type": "string", "description": "里程碑标题" },
                                    "description": { "type": "string", "description": "可选：里程碑目标说明" },
                                    "acceptance_criteria": { "type": "string", "description": "可选：验收标准" },
                                    "verify_cmd": { "type": "string", "description": "可选：自动验收命令，例如 cargo test" },
                                    "status": {
                                        "type": "string",
                                        "enum": ["pending", "in_progress", "blocked"],
                                        "description": "可选：里程碑状态，默认 pending"
                                    },
                                    "blocked_reason": { "type": "string", "description": "可选：阻塞原因（仅 blocked 状态需要）" },
                                    "owner_employee_id": { "type": "string", "description": "可选：阶段负责数字员工 ID，留空时按团队技能和负荷匹配" },
                                    "reviewer_employee_id": { "type": "string", "description": "可选：指定验收审查员数字员工 ID（留空自动匹配群内审查员）" },
                                    "require_review": { "type": "boolean", "description": "可选：是否要求独立复核，工具提交计划时默认开启" }
                                },
                                "required": ["title"]
                            }
                        }
                    },
                    "required": ["goal_id", "milestones"]
                }
            },
            {
                "name": "resolve_milestone_review",
                "description": "由具备审查员权限的数字员工对处于验收阶段的长期目标里程碑做出通过（approve，冻结权威基线产物并推进下一阶段）或打回（reject，允许自动执行且未到返工上限时重新派发，否则阻塞并请求用户决策）裁决",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "milestone_id": {
                            "type": "string",
                            "description": "待裁决的里程碑 ID"
                        },
                        "review_task_id":{"type":"string","description":"本次被指派的审核任务 ID"},
                        "review_ticket":{"type":"string","description":"当前审核任务上下文中的单次凭据"},
                        "decision": {
                            "type": "string",
                            "enum": ["approve", "reject"],
                            "description": "裁决结论：approve 通过放行 / reject 打回修复"
                        },
                        "summary": {
                            "type": "string",
                            "description": "验收意见或逐条核验摘要"
                        },
                        "blocked_reason": {
                            "type": "string",
                            "description": "可选：当 decision=reject 时填写具体阻塞/打回原因"
                        },
                        "reviewer": {
                            "type": "string",
                            "description": "审查数字员工名称或 @handle（例如 晓诗）"
                        },
                        "reviewer_employee_id": {
                            "type": "string",
                            "description": "可选：审查数字员工 ID"
                        },
                        "baseline_paths": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "可选：approve 时指定要冻结为下游权威基线的产物文件路径列表；留空则自动收录本里程碑已完成任务的 RESULT.md"
                        }
                    },
                    "required": ["milestone_id","review_task_id","review_ticket","decision","summary"]
                }
            },
            {
                "name": "compile_goal_report",
                "description": "为长期目标汇编结构化终版交付报告（汇总各里程碑验收结论、冻结基线产物、任务清单、已核验 L1 事实与未决冲突工单）并落盘至 outputs/goals/<goal_id>/FINAL_REPORT.md",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "goal_id": {
                            "type": "string",
                            "description": "长期目标 ID"
                        }
                    },
                    "required": ["goal_id"]
                }
            },
            {
                "name": "distill_sop_draft",
                "description": "【只读提炼】从已完成任务、多步流水线批次或群聊记录反向提炼可复用的结构化 SOP（CustomPlaybook）草案，包含输入变量（inputVars）、执行步骤（steps）、验收清单（checklist）与反例库（antiPatterns）。不会直接写入数据库，仅返回草案 JSON 供人工审阅或后续调用 propose_playbook_sop 提交提案",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "source_kind": {
                            "type": "string",
                            "enum": ["task", "pipeline_batch", "chat_group"],
                            "description": "提炼来源类型：task（单任务）、pipeline_batch（多步流水线）或 chat_group（群聊协作记录）"
                        },
                        "task_id": {
                            "type": "string",
                            "description": "当 source_kind=task 时必填：目标任务 ID"
                        },
                        "task_ids": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "当 source_kind=pipeline_batch 时可选：流水线包含的任务 ID 列表"
                        },
                        "root_task_id": {
                            "type": "string",
                            "description": "当 source_kind=pipeline_batch 时可选：末端/任意任务 ID，服务端会自动沿 depends_on 回溯整条流水线"
                        },
                        "group_id": {
                            "type": "string",
                            "description": "当 source_kind=chat_group 时必填：群聊 ID"
                        },
                        "limit_messages": {
                            "type": "integer",
                            "description": "当 source_kind=chat_group 时可选：采样的最近消息条数（5-60，默认 30）"
                        },
                        "hint_name": {
                            "type": "string",
                            "description": "可选：期望的 SOP 模板名称提示"
                        },
                        "include_anti_patterns": {
                            "type": "boolean",
                            "description": "可选：是否从返工/审查记录中提炼反例库，默认 true"
                        },
                        "include_verify_cmd": {
                            "type": "boolean",
                            "description": "可选：是否保留自动化验收命令，默认 true"
                        }
                    },
                    "required": ["source_kind"]
                }
            },
            {
                "name": "propose_playbook_sop",
                "description": "【受控提案】将提炼好的结构化 SOP 草案提交至司南主动参谋收件箱（proactive_insights，kind=playbook_sop_proposal，action_type=create_playbook），必须经人工点击「采纳」后才会落盘为正式 CustomPlaybook。内置只读权限拦截、密钥脱敏、14 天指纹去重冷却期与 24 小时频控上限",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "draft": {
                            "type": "object",
                            "description": "distill_sop_draft 返回的 SOP 草案对象（或符合同结构的对象，必须含 name、steps 与 sourceRefs）",
                            "properties": {
                                "name": { "type": "string" },
                                "description": { "type": "string" },
                                "tags": { "type": "array", "items": { "type": "string" } },
                                "inputVars": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "key": { "type": "string" },
                                            "label": { "type": "string" },
                                            "defaultValue": { "type": ["string", "null"] },
                                            "required": { "type": "boolean" }
                                        },
                                        "required": ["key", "label"]
                                    }
                                },
                                "steps": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "title": { "type": "string" },
                                            "role": { "type": "string" },
                                            "promptTemplate": { "type": "string" },
                                            "autoApprove": { "type": "boolean" },
                                            "verifyCmd": { "type": ["string", "null"] },
                                            "assignedTool": { "type": ["string", "null"] },
                                            "employeeId": { "type": ["string", "null"] },
                                            "checklist": { "type": "array", "items": { "type": "string" } },
                                            "antiPatterns": { "type": "array", "items": { "type": "string" } }
                                        },
                                        "required": ["title", "role"]
                                    }
                                },
                                "checklist": { "type": "array", "items": { "type": "string" } },
                                "antiPatterns": { "type": "array", "items": { "type": "string" } },
                                "sourceKind": { "type": "string" },
                                "sourceRefs": { "type": "array", "items": { "type": "string" } }
                            },
                            "required": ["name", "steps", "sourceRefs"]
                        },
                        "rationale": {
                            "type": "string",
                            "description": "为何建议将此流程沉淀为可复用 SOP 的简明理由"
                        },
                        "severity": {
                            "type": "string",
                            "enum": ["info", "warn", "high"],
                            "description": "可选：提案优先级，默认 info"
                        },
                        "proposer_employee_id": {
                            "type": "string",
                            "description": "可选：提案数字员工 ID（用于权限与白名单校验）"
                        },
                        "proposer_handle": {
                            "type": "string",
                            "description": "可选：提案数字员工 @handle（如 资料官）"
                        }
                    },
                    "required": ["draft", "rationale"]
                }
            }
        ]
    })
}

fn tool_list_with_external() -> Value {
    let mut base = tool_list();
    let ext_tools = super::client::global_external_registry().cached_tools();
    if !ext_tools.is_empty() {
        if let Some(arr) = base.get_mut("tools").and_then(Value::as_array_mut) {
            for ext in ext_tools {
                arr.push(json!({
                    "name": ext.qualified_name,
                    "description": ext.description,
                    "inputSchema": ext.input_schema
                }));
            }
        }
    }
    base
}

/// 适合云端大模型 Function Calling 的工作台工具集合（排除外部客户端专用的 claim/complete 底层协议）
const CLOUD_ASSISTANT_TOOLS: &[&str] = &[
    "list_workspace_docs",
    "search_workspace_docs",
    "read_workspace_doc",
    "write_workspace_doc",
    "import_workspace_docs",
    "list_tasks",
    "list_pending_tasks",
    "create_subtask",
    "dispatch_task",
    "get_task_result",
    "post_task_review_note",
    "reject_and_requeue_task",
    "update_project_memory",
    "submit_advisor_insights",
    "get_app_appearance",
    "update_app_appearance",
    "web_search",
    "fetch_webpage",
    "submit_fact_candidate",
    "list_canonical_facts",
    "list_conflict_tickets",
    "resolve_conflict_ticket",
    "get_goal_board",
    "request_goal_decision",
    "submit_goal_evidence",
    "record_metric_observation",
    "upsert_goal_milestones",
    "resolve_milestone_review",
    "compile_goal_report",
    "distill_sop_draft",
    "propose_playbook_sop",
];

/// 只读权限级别允许的工具集合
const READONLY_ASSISTANT_TOOLS: &[&str] = &[
    "list_workspace_docs",
    "search_workspace_docs",
    "read_workspace_doc",
    "list_tasks",
    "list_pending_tasks",
    "get_task_result",
    "get_app_appearance",
    "web_search",
    "fetch_webpage",
    "list_canonical_facts",
    "list_conflict_tickets",
    "get_goal_board",
    "distill_sop_draft",
];

/// 按数字员工的权限级别与 MCP 白名单，导出 OpenAI Function Calling 格式的 `tools` 数组（含已挂载外部 MCP 工具）
pub(crate) fn openai_tool_definitions(
    permission_level: &str,
    allowed_mcp_tools: &[String],
) -> Vec<Value> {
    let is_readonly = permission_level == "readonly";
    let base_pool = if is_readonly {
        READONLY_ASSISTANT_TOOLS
    } else {
        CLOUD_ASSISTANT_TOOLS
    };

    let list = tool_list();
    let Some(items) = list.get("tools").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        if !base_pool.contains(&name) {
            continue;
        }
        if !super::client::matches_tool_whitelist(name, allowed_mcp_tools) {
            continue;
        }
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut parameters = item
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
        if is_readonly && name == "fetch_webpage" {
            if let Some(props) = parameters
                .get_mut("properties")
                .and_then(Value::as_object_mut)
            {
                props.remove("save_to_knowledge");
            }
        }
        out.push(json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": parameters
            }
        }));
    }

    for ext in super::client::global_external_registry().cached_tools() {
        if is_readonly && !ext.readonly_safe {
            continue;
        }
        if !super::client::matches_tool_whitelist(&ext.qualified_name, allowed_mcp_tools) {
            continue;
        }
        out.push(json!({
            "type": "function",
            "function": {
                "name": ext.qualified_name,
                "description": ext.description,
                "parameters": ext.input_schema
            }
        }));
    }
    out
}
