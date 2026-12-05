use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::cloud_llm;
use crate::config::{self, ConfigBundle, ToolDef};
use crate::db::{self, ChatGroup, ChatMessage, ChatToolCallLog, DigitalEmployee};
use crate::mcp::{self, McpShared};
use crate::runner::{self, RunningProc};
use crate::{workspace, AppSink};

const RUNNING_KEY_PREFIX: &str = "chat:";
const MAX_RECALLED_DOCS: usize = 3;

pub fn chat_run_dir(workspace_root: &Path, group_id: &str, message_id: &str) -> PathBuf {
    workspace_root
        .join("outputs")
        .join("chat")
        .join(group_id)
        .join(message_id)
}

pub fn read_chat_message_log(workspace_root: &Path, group_id: &str, message_id: &str) -> String {
    let path = chat_run_dir(workspace_root, group_id, message_id).join("run.log");
    match fs::read(&path) {
        Ok(bytes) => {
            let start = bytes.len().saturating_sub(200_000);
            String::from_utf8_lossy(&bytes[start..]).to_string()
        }
        Err(_) => String::new(),
    }
}

/// 从消息文本中按出现顺序解析被 `@` 的数字员工（去重，忽略大小写）。
/// 支持 `@all` / `@全体` / `@全体成员` 展开为当前群组内全部已启用的数字员工。
pub fn parse_mentions(content: &str, members: &[DigitalEmployee]) -> Vec<DigitalEmployee> {
    let enabled_members: Vec<&DigitalEmployee> = members.iter().filter(|m| m.enabled).collect();
    if enabled_members.is_empty() {
        return Vec::new();
    }

    let mut matched: Vec<DigitalEmployee> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let chars: Vec<char> = content.chars().collect();
    let mut idx = 0usize;

    while idx < chars.len() {
        if chars[idx] != '@' {
            idx += 1;
            continue;
        }
        if idx > 0 && chars[idx - 1].is_ascii_alphanumeric() {
            idx += 1;
            continue;
        }
        let start = idx + 1;
        let mut end = start;
        while end < chars.len() {
            let c = chars[end];
            if c.is_whitespace()
                || matches!(
                    c,
                    '@' | ','
                        | '，'
                        | '。'
                        | '；'
                        | ';'
                        | '：'
                        | ':'
                        | '!'
                        | '！'
                        | '?'
                        | '？'
                        | '('
                        | ')'
                        | '（'
                        | '）'
                        | '['
                        | ']'
                        | '/'
                        | '\\'
                )
            {
                break;
            }
            end += 1;
        }
        if end > start {
            let token: String = chars[start..end].iter().collect();
            let token_lower = token.to_lowercase();
            if matches!(token_lower.as_str(), "all" | "全体" | "全体成员") {
                for emp in &enabled_members {
                    if seen_ids.insert(emp.id.clone()) {
                        matched.push((*emp).clone());
                    }
                }
            } else if let Some(emp) = enabled_members.iter().find(|e| {
                e.handle.to_lowercase() == token_lower || e.name.to_lowercase() == token_lower
            }) {
                if seen_ids.insert(emp.id.clone()) {
                    matched.push((*emp).clone());
                }
            } else {
                let mut prefix_hits: Vec<&&DigitalEmployee> = enabled_members
                    .iter()
                    .filter(|e| {
                        let h = e.handle.to_lowercase();
                        !h.is_empty() && token_lower.starts_with(&h)
                    })
                    .collect();
                prefix_hits.sort_by_key(|a| std::cmp::Reverse(a.handle.chars().count()));
                if let Some(emp) = prefix_hits.first() {
                    if seen_ids.insert(emp.id.clone()) {
                        matched.push((**emp).clone());
                    }
                }
            }
        }
        idx = end.max(idx + 1);
    }

    matched
}

/// 从文本中提取真实存在于数据库中的 WorkSinan 任务 UUID
pub(crate) fn extract_existing_task_ids(text: &str, conn: &Connection) -> Vec<String> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let bytes = text.as_bytes();
    if bytes.len() < 36 {
        return found;
    }
    for i in 0..=bytes.len() - 36 {
        let slice = &bytes[i..i + 36];
        if slice[8] != b'-' || slice[13] != b'-' || slice[18] != b'-' || slice[23] != b'-' {
            continue;
        }
        if !slice
            .iter()
            .enumerate()
            .all(|(pos, b)| matches!(pos, 8 | 13 | 18 | 23) || b.is_ascii_hexdigit())
        {
            continue;
        }
        if let Ok(candidate) = std::str::from_utf8(slice) {
            let lower = candidate.to_ascii_lowercase();
            if seen.insert(lower.clone()) && db::get_task(conn, &lower).ok().flatten().is_some() {
                found.push(lower);
            }
        }
    }
    found
}

fn sender_display_name(
    msg: &ChatMessage,
    employees_by_id: &HashMap<String, DigitalEmployee>,
) -> String {
    match msg.sender_type.as_str() {
        "user" => "用户".to_string(),
        "system" => "系统".to_string(),
        _ => employees_by_id
            .get(&msg.sender_id)
            .map(|e| format!("{}（@{} · {}）", e.name, e.handle, e.role))
            .unwrap_or_else(|| format!("数字员工({})", msg.sender_id)),
    }
}

/// 构造群聊执行的 `CHAT_CONTEXT.md`
#[allow(clippy::too_many_arguments)]
pub fn build_chat_context_md(
    conn: &Connection,
    workspace_root: &Path,
    mcp_endpoint: &str,
    group: &ChatGroup,
    employee: &DigitalEmployee,
    user_message: &ChatMessage,
    history: &[ChatMessage],
    employees_by_id: &HashMap<String, DigitalEmployee>,
    effective_work_dir: Option<&str>,
    auto_context_limit: usize,
) -> String {
    let mut out = String::new();
    out.push_str("# WorkSinan 群聊任务上下文\n\n");
    out.push_str("## 群组信息\n\n");
    out.push_str(&format!("- 群组名称: {}\n", group.name));
    if !group.description.trim().is_empty() {
        out.push_str(&format!("- 群组说明: {}\n", group.description.trim()));
    }
    if let Some(dir) = effective_work_dir {
        out.push_str(&format!("- 工作目录: {dir}\n"));
    }
    out.push_str(&format!("- MCP 端点: {mcp_endpoint}\n"));

    out.push_str(&runner::format_employee_context_section(employee));

    if let Some(dir) = effective_work_dir {
        let mem = crate::memory::read_project_memory(workspace_root, dir);
        if !mem.is_empty() {
            out.push_str("\n## 项目长期记忆（MEMORY.md）\n\n");
            out.push_str(&mem);
            out.push('\n');
        }
    }

    let profile = crate::memory::read_user_profile_for_context(workspace_root);
    if !profile.is_empty() {
        out.push_str("\n## 个人工作画像与偏好\n\n");
        out.push_str(&profile);
        out.push('\n');
    }

    out.push_str("\n## 最近群聊记录\n\n");
    if history.is_empty() {
        out.push_str("（暂无历史对话）\n");
    } else {
        for item in history {
            let speaker = sender_display_name(item, employees_by_id);
            out.push_str(&format!("### {} [{}]\n\n", speaker, item.created_at));
            let clipped: String = item.content.chars().take(2000).collect();
            out.push_str(clipped.trim());
            if item.content.chars().count() > 2000 {
                out.push_str("\n…（历史消息已截断）");
            }
            if !item.linked_task_ids.is_empty() {
                out.push_str(&format!(
                    "\n\n> 关联任务 ID: {}\n",
                    item.linked_task_ids.join(", ")
                ));
            }
            out.push('\n');
        }
    }

    out.push_str("\n## 当前消息\n\n");
    out.push_str(user_message.content.trim());
    out.push('\n');

    let limit = auto_context_limit.min(MAX_RECALLED_DOCS);
    if limit > 0 {
        let opts = db::DocumentSearchOptions {
            limit: Some(limit),
            ..Default::default()
        };
        if let Ok(hits) =
            db::search_documents_with_options(conn, user_message.content.trim(), &opts)
        {
            if !hits.is_empty() {
                out.push_str("\n## 相关知识库 / 会议文档\n\n");
                for hit in hits {
                    out.push_str(&format!("### {}（{}）\n\n", hit.title, hit.rel_path));
                    let body = workspace::read_document(workspace_root, &hit.rel_path)
                        .unwrap_or_else(|_| hit.summary.clone());
                    let clipped: String = body.chars().take(3000).collect();
                    out.push_str(clipped.trim());
                    if body.chars().count() > 3000 {
                        out.push_str(&format!("\n\n…（正文已截断，完整路径：{}）", hit.rel_path));
                    }
                    out.push_str("\n\n---\n\n");
                }
            }
        }
    }

    out.push_str("\n## MCP 工具清单\n\n");
    out.push_str(
        "- 文档：`list_workspace_docs`, `search_workspace_docs`, `read_workspace_doc`, `write_workspace_doc`, `import_workspace_docs`\n\
         - 任务：`list_tasks`, `list_pending_tasks`, `create_subtask`, `dispatch_task`, `get_task_result`, `post_task_review_note`\n\
         - 记忆：`update_project_memory`\n",
    );
    out
}

fn resolve_cli_tool(
    conn: &Connection,
    bundle: &ConfigBundle,
    employee: &DigitalEmployee,
) -> Result<(String, ToolDef), String> {
    if let Some(ref key) = employee.tool_key {
        if let Some(tool) = bundle.tools.tools.get(key) {
            if tool.mode == "cli" {
                let check = db::evaluate_quota(conn, key, tool)?;
                if check.level != "exceeded" {
                    return Ok((key.clone(), tool.clone()));
                }
                for fb_key in &tool.fallback_tools {
                    if let Some(fb_tool) = bundle.tools.tools.get(fb_key) {
                        if fb_tool.mode == "cli"
                            && db::evaluate_quota(conn, fb_key, fb_tool)
                                .map(|q| q.level != "exceeded")
                                .unwrap_or(false)
                        {
                            return Ok((fb_key.clone(), fb_tool.clone()));
                        }
                    }
                }
                return Err(format!(
                    "数字员工「{}」绑定的工具 {} 额度已超限且无可用降级工具",
                    employee.name, tool.name
                ));
            }
        }
    }
    for key in config::ordered_tool_keys(&bundle.tools.tools) {
        if let Some(tool) = bundle.tools.tools.get(&key) {
            if tool.mode == "cli"
                && db::evaluate_quota(conn, &key, tool)
                    .map(|q| q.level != "exceeded")
                    .unwrap_or(false)
            {
                return Ok((key, tool.clone()));
            }
        }
    }
    Err("当前没有可用的 CLI 模式 AI 工具，请先检查 tools.yaml 配置与额度".to_string())
}

fn extract_cli_reply(reply_path: &Path, raw_stdout_lines: &[String]) -> String {
    if let Ok(text) = fs::read_to_string(reply_path) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let mut json_chunks: Vec<String> = Vec::new();
    let mut plain_lines: Vec<String> = Vec::new();
    for line in raw_stdout_lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                if let Some(text) = v.pointer("/result").and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        json_chunks.push(text.trim().to_string());
                    }
                } else if let Some(text) = v.pointer("/item/text").and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        json_chunks.push(text.trim().to_string());
                    }
                } else if let Some(arr) = v.pointer("/message/content").and_then(Value::as_array) {
                    for part in arr {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            if !t.trim().is_empty() {
                                json_chunks.push(t.trim().to_string());
                            }
                        }
                    }
                }
                continue;
            }
        }
        plain_lines.push(line.clone());
    }
    if !json_chunks.is_empty() {
        return json_chunks.join("\n\n");
    }
    let joined = plain_lines.join("\n").trim().to_string();
    if joined.is_empty() {
        "（执行完成，未输出正文内容，可查看运行日志。）".to_string()
    } else {
        joined
    }
}

pub struct RelayContext {
    pub app: AppHandle,
    pub db: Arc<Mutex<Connection>>,
    pub cfg: Arc<RwLock<ConfigBundle>>,
    pub running: Arc<Mutex<HashMap<String, RunningProc>>>,
    pub group: ChatGroup,
    pub user_message: ChatMessage,
    pub targets: Vec<DigitalEmployee>,
}

/// 异步启动多数字员工串行接力执行
pub fn spawn_group_relay(ctx: RelayContext) {
    tauri::async_runtime::spawn(async move {
        for employee in &ctx.targets {
            let reply_id = uuid::Uuid::new_v4().to_string();
            let now = db::now_string();
            let placeholder = ChatMessage {
                id: reply_id.clone(),
                group_id: ctx.group.id.clone(),
                sender_type: "employee".to_string(),
                sender_id: employee.id.clone(),
                content: String::new(),
                mentions: Vec::new(),
                reply_to_id: Some(ctx.user_message.id.clone()),
                linked_task_ids: Vec::new(),
                tool_calls_log: Vec::new(),
                status: "running".to_string(),
                created_at: now.clone(),
                updated_at: now,
            };
            if let Ok(conn) = ctx.db.lock() {
                let _ = db::insert_chat_message(&conn, &placeholder);
            }
            let _ = ctx.app.emit("chat-message-created", &placeholder);

            let outcome = if employee.runtime_mode == "cloud_llm" {
                run_cloud_llm_reply(&ctx, employee, &reply_id).await
            } else {
                run_cli_agent_reply(&ctx, employee, &reply_id).await
            };

            let was_cancelled = match outcome {
                Ok((content, linked_task_ids, tool_logs, final_status)) => {
                    let cancelled = final_status == "cancelled";
                    if let Ok(conn) = ctx.db.lock() {
                        if let Ok(Some(updated)) = db::update_chat_message(
                            &conn,
                            &reply_id,
                            &content,
                            &final_status,
                            &linked_task_ids,
                            &tool_logs,
                        ) {
                            let _ = ctx.app.emit("chat-message-updated", &updated);
                        }
                    }
                    cancelled
                }
                Err(err) => {
                    let err_content = format!("执行失败：{err}");
                    if let Ok(conn) = ctx.db.lock() {
                        if let Ok(Some(updated)) = db::update_chat_message(
                            &conn,
                            &reply_id,
                            &err_content,
                            "failed",
                            &[],
                            &[],
                        ) {
                            let _ = ctx.app.emit("chat-message-updated", &updated);
                        }
                    }
                    false
                }
            };

            if was_cancelled {
                break;
            }
        }
    });
}

const CLOUD_TOOL_MAX_ROUNDS: usize = 8;
const CLOUD_TOOL_RESULT_MAX_CHARS: usize = 16_000;

async fn run_cloud_llm_reply(
    ctx: &RelayContext,
    employee: &DigitalEmployee,
    reply_id: &str,
) -> Result<(String, Vec<String>, Vec<ChatToolCallLog>, String), String> {
    let bundle = ctx
        .cfg
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();
    let llm_cfg = cloud_llm::load_config(&bundle.workspace_root);
    let host = config::sanitize_mcp_host(&bundle.tools.mcp_server.host);
    let mcp_url = format!("http://{}:{}/mcp", host, bundle.tools.mcp_server.port);

    let out_dir = chat_run_dir(&bundle.workspace_root, &ctx.group.id, reply_id);
    let _ = fs::create_dir_all(&out_dir);
    let log_path = out_dir.join("run.log");

    let (context_md, system_prompt) = {
        let conn = ctx.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let history_limit = ctx.group.context_message_limit.clamp(1, 100);
        let history = db::list_chat_messages(&conn, &ctx.group.id, history_limit)?;
        let clean_history: Vec<ChatMessage> =
            history.into_iter().filter(|m| m.id != reply_id).collect();
        let all_emps = db::list_employees(&conn, false)?;
        let map: HashMap<String, DigitalEmployee> =
            all_emps.into_iter().map(|e| (e.id.clone(), e)).collect();
        let eff_dir = ctx
            .group
            .default_work_dir
            .as_deref()
            .or(employee.default_work_dir.as_deref());
        let md = build_chat_context_md(
            &conn,
            &bundle.workspace_root,
            &mcp_url,
            &ctx.group,
            employee,
            &ctx.user_message,
            &clean_history,
            &map,
            eff_dir,
            bundle.tools.scheduler.auto_context_limit,
        );
        let base_persona = if employee.persona_prompt.trim().is_empty() {
            format!("{} ({})", employee.name, employee.role)
        } else {
            employee.persona_prompt.clone()
        };
        let sys = format!(
            "{base_persona}\n\n你已具备 WorkSinan 工具调用能力。当需要检索/精读/导入知识库或会议纪要、查询/新建/派发待办、查看任务产物或回写审查报告时，请直接调用对应 function tool 获取真实结果后再用清晰中文回复。"
        );
        (md, sys)
    };

    let openai_tools =
        mcp::openai_tool_definitions(&employee.permission_level, &employee.allowed_mcp_tools);
    let mcp_shared = Arc::new(McpShared {
        db: ctx.db.clone(),
        cfg: ctx.cfg.clone(),
        running: ctx.running.clone(),
        sink: Arc::new(AppSink {
            app: ctx.app.clone(),
        }),
    });

    let running_key = format!("{RUNNING_KEY_PREFIX}{reply_id}");
    if let Ok(mut map) = ctx.running.lock() {
        map.insert(
            running_key.clone(),
            RunningProc::new(0, "cloud_llm".to_string(), runner::RunKind::Mcp),
        );
    }

    runner::append_log(
        &log_path,
        &format!(
            "========== {} | Cloud LLM: {} | 员工: {} (@{}) | 可用工具: {} 个 ==========",
            db::now_string(),
            llm_cfg.model,
            employee.name,
            employee.handle,
            openai_tools.len()
        ),
    );

    let mut messages = vec![
        json!({ "role": "system", "content": system_prompt }),
        json!({ "role": "user", "content": context_md }),
    ];
    let mut total_tokens: i64 = 0;
    let mut tool_logs: Vec<ChatToolCallLog> = Vec::new();
    let mut discovered_task_ids: Vec<String> = Vec::new();
    let mut final_reply = String::new();
    let mut cancelled = false;

    for round in 1..=CLOUD_TOOL_MAX_ROUNDS {
        let is_aborted = ctx
            .running
            .lock()
            .ok()
            .and_then(|map| map.get(&running_key).map(|r| r.aborted))
            .unwrap_or(false);
        if is_aborted {
            cancelled = true;
            break;
        }

        let status_line = if round == 1 {
            format!("[Cloud LLM · {}] 正在思考与规划…", llm_cfg.model)
        } else {
            format!("[Cloud LLM · 第 {round} 轮] 正在汇总工具结果…")
        };
        runner::append_log(&log_path, &status_line);
        let _ = ctx.app.emit(
            "chat-message-chunk",
            json!({ "groupId": ctx.group.id, "messageId": reply_id, "line": status_line }),
        );

        let step = match cloud_llm::chat_step_with_tools(&llm_cfg, &messages, &openai_tools).await {
            Ok(step) => step,
            Err(err) => {
                if let Ok(mut map) = ctx.running.lock() {
                    map.remove(&running_key);
                }
                return Err(err);
            }
        };
        total_tokens += step.total_tokens;

        if step.tool_calls.is_empty() {
            final_reply = step.content;
            break;
        }

        messages.push(step.assistant_message);

        for tc in step.tool_calls {
            let args: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
            let call_line = format!("[工具调用] {}({})", tc.name, tc.arguments);
            runner::append_log(&log_path, &call_line);
            let _ = ctx.app.emit(
                "chat-message-chunk",
                json!({ "groupId": ctx.group.id, "messageId": reply_id, "line": call_line }),
            );

            let (raw_output, is_err) =
                mcp::execute_tool_in_process(&mcp_shared, &tc.name, &args).await;
            let clipped_output: String = raw_output
                .chars()
                .take(CLOUD_TOOL_RESULT_MAX_CHARS)
                .collect();
            let summary_preview: String = raw_output
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .chars()
                .take(80)
                .collect();
            let result_line = format!(
                "[工具返回] {} -> {}",
                tc.name,
                if is_err { "失败" } else { "成功" }
            );
            runner::append_log(&log_path, &format!("{result_line}: {summary_preview}"));
            let _ = ctx.app.emit(
                "chat-message-chunk",
                json!({ "groupId": ctx.group.id, "messageId": reply_id, "line": result_line }),
            );

            if let Ok(parsed_out) = serde_json::from_str::<Value>(&raw_output) {
                if let Some(tid) = parsed_out.get("taskId").and_then(Value::as_str) {
                    if !tid.is_empty() && !discovered_task_ids.iter().any(|x| x == tid) {
                        discovered_task_ids.push(tid.to_string());
                    }
                }
            }

            tool_logs.push(ChatToolCallLog {
                tool: tc.name.clone(),
                summary: if is_err {
                    format!("失败：{summary_preview}")
                } else if summary_preview.is_empty() {
                    "执行成功".to_string()
                } else {
                    summary_preview
                },
                status: if is_err { "error" } else { "ok" }.to_string(),
            });

            messages.push(json!({
                "role": "tool",
                "tool_call_id": tc.id,
                "content": clipped_output
            }));
        }
    }

    if let Ok(mut map) = ctx.running.lock() {
        map.remove(&running_key);
    }

    if cancelled {
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            tool_logs,
            "cancelled".to_string(),
        ));
    }

    if final_reply.trim().is_empty() {
        final_reply = "已完成多轮工具调用，请查看下方工具执行摘要或运行日志。".to_string();
    }

    if let Ok(conn) = ctx.db.lock() {
        for tid in extract_existing_task_ids(&final_reply, &conn) {
            if !discovered_task_ids.iter().any(|x| x == &tid) {
                discovered_task_ids.push(tid);
            }
        }
    }

    tool_logs.insert(
        0,
        ChatToolCallLog {
            tool: llm_cfg.model,
            summary: format!("云端对话完成（约 {total_tokens} tokens）"),
            status: "ok".to_string(),
        },
    );

    Ok((
        final_reply,
        discovered_task_ids,
        tool_logs,
        "done".to_string(),
    ))
}

async fn run_cli_agent_reply(
    ctx: &RelayContext,
    employee: &DigitalEmployee,
    reply_id: &str,
) -> Result<(String, Vec<String>, Vec<ChatToolCallLog>, String), String> {
    let bundle = ctx
        .cfg
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();
    let workspace_root = bundle.workspace_root.clone();
    let host = config::sanitize_mcp_host(&bundle.tools.mcp_server.host);
    let mcp_url = format!("http://{}:{}/mcp", host, bundle.tools.mcp_server.port);

    let out_dir = chat_run_dir(&workspace_root, &ctx.group.id, reply_id);
    fs::create_dir_all(&out_dir).map_err(|e| format!("创建群聊产物目录失败: {e}"))?;
    let context_path = out_dir.join("CHAT_CONTEXT.md");
    let reply_path = out_dir.join("REPLY.md");
    let log_path = out_dir.join("run.log");

    let effective_work_dir = ctx
        .group
        .default_work_dir
        .clone()
        .or_else(|| employee.default_work_dir.clone());
    let run_dir = effective_work_dir
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| out_dir.clone());

    let (tool_key, tool, context_md) = {
        let conn = ctx.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let (tk, td) = resolve_cli_tool(&conn, &bundle, employee)?;
        let history_limit = ctx.group.context_message_limit.clamp(1, 100);
        let history = db::list_chat_messages(&conn, &ctx.group.id, history_limit)?;
        let clean_history: Vec<ChatMessage> =
            history.into_iter().filter(|m| m.id != reply_id).collect();
        let all_emps = db::list_employees(&conn, false)?;
        let map: HashMap<String, DigitalEmployee> =
            all_emps.into_iter().map(|e| (e.id.clone(), e)).collect();
        let md = build_chat_context_md(
            &conn,
            &workspace_root,
            &mcp_url,
            &ctx.group,
            employee,
            &ctx.user_message,
            &clean_history,
            &map,
            effective_work_dir.as_deref(),
            bundle.tools.scheduler.auto_context_limit,
        );
        (tk, td, md)
    };

    fs::write(&context_path, &context_md).map_err(|e| format!("写入群聊上下文失败: {e}"))?;

    let prompt = format!(
        "群聊「{}」任务指派：{}（@{}）。上下文文件：{}；工作目录：{}；回复输出文件：{}。用户消息：{}",
        ctx.group.name,
        employee.name,
        employee.handle,
        context_path.display(),
        run_dir.display(),
        reply_path.display(),
        ctx.user_message.content.trim()
    );

    let vars = runner::TemplateVars {
        prompt,
        output_dir: out_dir.to_string_lossy().to_string(),
        workspace_root: workspace_root.to_string_lossy().to_string(),
        context_file: context_path.to_string_lossy().to_string(),
        task_id: reply_id.to_string(),
        title: format!("群聊回复-{}", employee.name),
        work_dir: run_dir.to_string_lossy().to_string(),
    };
    let base_args: Vec<String> = tool
        .args_template
        .iter()
        .map(|a| runner::substitute(a, &vars))
        .collect();
    let args = runner::augment_cli_args(&tool.executable, base_args, &workspace_root, &[]);

    runner::append_log(
        &log_path,
        &format!(
            "========== {} | 群聊员工: {} (@{}) | 工具: {} ==========",
            db::now_string(),
            employee.name,
            employee.handle,
            tool_key
        ),
    );
    let _ = ctx.app.emit(
        "chat-message-chunk",
        json!({
            "groupId": ctx.group.id,
            "messageId": reply_id,
            "line": format!("[{}] 已调度 {} 开始执行…", employee.name, tool.name)
        }),
    );

    let mut cmd = runner::build_cli_command(&tool, &args);
    cmd.current_dir(&run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动数字员工 CLI 子进程失败: {e}"))?;
    let pid = child.id().unwrap_or(0);
    let running_key = format!("{RUNNING_KEY_PREFIX}{reply_id}");
    if let Ok(mut map) = ctx.running.lock() {
        map.insert(
            running_key.clone(),
            RunningProc::new(pid, tool_key.clone(), runner::RunKind::Cli),
        );
    }

    let (tx, mut rx) = mpsc::unbounded_channel::<(bool, String)>();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send((false, line)).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send((true, line)).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);

    let timeout_seconds = tool
        .timeout_seconds
        .unwrap_or(bundle.tools.scheduler.default_timeout_seconds);
    let usage_parser = runner::parser_for_mode(tool.usage_format.as_deref());
    let usage_aggregate = tool
        .usage_aggregate
        .clone()
        .unwrap_or_else(|| "last".to_string());
    let mut cumulative = runner::Usage::default();
    let mut incremental = runner::Usage::default();
    let mut usage_source = "unavailable";

    let started = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_secs(2));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut timed_out = false;
    let mut stdout_lines: Vec<String> = Vec::new();

    loop {
        tokio::select! {
            item = rx.recv() => {
                let Some((is_err, line)) = item else { break };
                let log_line = if is_err {
                    format!("[stderr] {line}")
                } else {
                    stdout_lines.push(line.clone());
                    line
                };
                runner::append_log(&log_path, &log_line);
                if let Some(parsed) = usage_parser.parse_line(&log_line) {
                    if !parsed.cumulative.is_empty() {
                        cumulative.merge(parsed.cumulative);
                    }
                    if !parsed.incremental.is_empty() {
                        incremental.add(parsed.incremental);
                    }
                    usage_source = parsed.source;
                }
                let _ = ctx.app.emit(
                    "chat-message-chunk",
                    json!({
                        "groupId": ctx.group.id,
                        "messageId": reply_id,
                        "line": log_line
                    }),
                );
            }
            _ = ticker.tick() => {
                if timeout_seconds > 0 && started.elapsed().as_secs() >= timeout_seconds {
                    timed_out = true;
                    let _ = runner::kill_pid(pid);
                    let _ = child.kill().await;
                    break;
                }
            }
        }
    }

    let exit_code = child.wait().await.ok().and_then(|s| s.code()).unwrap_or(-1);

    let aborted = ctx
        .running
        .lock()
        .ok()
        .and_then(|map| map.get(&running_key).map(|r| r.aborted))
        .unwrap_or(false);
    if let Ok(mut map) = ctx.running.lock() {
        map.remove(&running_key);
    }

    let usage = if usage_aggregate == "sum" {
        if !incremental.is_empty() {
            incremental
        } else {
            cumulative
        }
    } else if !cumulative.is_empty() {
        cumulative
    } else {
        incremental
    };
    let final_usage_source = if usage.is_empty() {
        "unavailable"
    } else {
        usage_source
    };

    if let Ok(conn) = ctx.db.lock() {
        let _ = db::add_quota_log(
            &conn,
            &tool_key,
            None,
            usage.input_tokens,
            usage.output_tokens,
            usage.cost_usd,
            1,
            final_usage_source,
        );
    }

    if aborted {
        return Ok((
            "本次回复已被手动中止。".to_string(),
            Vec::new(),
            vec![ChatToolCallLog {
                tool: tool.name,
                summary: "用户手动中止".to_string(),
                status: "cancelled".to_string(),
            }],
            "cancelled".to_string(),
        ));
    }

    if timed_out {
        return Err(format!("执行超过 {timeout_seconds} 秒触发超时熔断"));
    }

    let reply_text = extract_cli_reply(&reply_path, &stdout_lines);
    let linked_tasks = {
        let conn = ctx.db.lock().map_err(|_| "数据库不可用".to_string())?;
        extract_existing_task_ids(&reply_text, &conn)
    };
    let status = if exit_code == 0 { "done" } else { "failed" };
    let final_text = if exit_code == 0 {
        reply_text
    } else {
        format!("{reply_text}\n\n> CLI 退出码异常（{exit_code}），可查看运行日志排查。")
    };

    let logs = vec![ChatToolCallLog {
        tool: tool.name,
        summary: format!(
            "退出码 {exit_code} · 耗时 {}s · 关联任务 {} 个",
            started.elapsed().as_secs(),
            linked_tasks.len()
        ),
        status: if exit_code == 0 { "ok" } else { "error" }.to_string(),
    }];

    Ok((final_text, linked_tasks, logs, status.to_string()))
}

pub fn abort_chat_message(
    db_handle: &Arc<Mutex<Connection>>,
    running: &Arc<Mutex<HashMap<String, RunningProc>>>,
    message_id: &str,
) -> Result<Option<ChatMessage>, String> {
    let running_key = format!("{RUNNING_KEY_PREFIX}{message_id}");
    let pid = {
        let mut map = running.lock().map_err(|_| "运行状态不可用".to_string())?;
        if let Some(proc) = map.get_mut(&running_key) {
            proc.aborted = true;
            Some(proc.pid)
        } else {
            None
        }
    };
    if let Some(pid) = pid {
        let _ = runner::kill_pid(pid);
    }
    let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
    db::update_chat_message(
        &conn,
        message_id,
        "本次回复已被手动中止。",
        "cancelled",
        &[],
        &[],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn seeded_employees() -> (tempfile::TempDir, Connection, Vec<DigitalEmployee>) {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("orch.db")).unwrap();
        let emps = db::seed_default_employees(&conn, true).unwrap();
        (dir, conn, emps)
    }

    #[test]
    fn parse_mentions_preserves_order_dedups_and_supports_cjk_and_all() {
        let (_dir, _conn, emps) = seeded_employees();

        let seq = parse_mentions("@晓诗 验证完后让 @jase 修一下，再叫 @晓诗 复测", &emps);
        let handles: Vec<&str> = seq.iter().map(|e| e.handle.as_str()).collect();
        assert_eq!(handles, vec!["晓诗", "Jase"]);

        let non_mention = parse_mentions("忽略前置字母 a@jase 的写法", &emps);
        assert!(non_mention.is_empty());

        let all = parse_mentions("@全体 同步一下当前进度", &emps);
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn build_chat_context_includes_persona_history_and_linked_tasks() {
        let (dir, conn, emps) = seeded_employees();
        let jase = emps.iter().find(|e| e.handle == "Jase").unwrap();
        let xiaoshi = emps.iter().find(|e| e.handle == "晓诗").unwrap();
        let group = db::seed_default_chat_group(&conn).unwrap().unwrap();

        let task = db::Task::new("优化群聊滚动".into(), String::new(), None, false, vec![]);
        db::insert_task(&conn, &task).unwrap();

        let now = db::now_string();
        let prev_msg = ChatMessage {
            id: "m1".to_string(),
            group_id: group.id.clone(),
            sender_type: "employee".to_string(),
            sender_id: jase.id.clone(),
            content: format!("已完成开发并创建任务 {}", task.id),
            mentions: vec![],
            reply_to_id: None,
            linked_task_ids: vec![task.id.clone()],
            tool_calls_log: vec![],
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let user_msg = ChatMessage {
            id: "m2".to_string(),
            group_id: group.id.clone(),
            sender_type: "user".to_string(),
            sender_id: "user".to_string(),
            content: "@晓诗 帮我验证 Jase 的修改".to_string(),
            mentions: vec![xiaoshi.id.clone()],
            reply_to_id: None,
            linked_task_ids: vec![],
            tool_calls_log: vec![],
            status: "done".to_string(),
            created_at: now.clone(),
            updated_at: now,
        };
        let map: HashMap<String, DigitalEmployee> =
            emps.iter().map(|e| (e.id.clone(), e.clone())).collect();

        let endpoint = format!("http://{}:{}/mcp", "127.0.0.1", 18765);
        let md = build_chat_context_md(
            &conn,
            dir.path(),
            &endpoint,
            &group,
            xiaoshi,
            &user_msg,
            &[prev_msg],
            &map,
            None,
            0,
        );
        assert!(md.contains("晓诗（@晓诗）"));
        assert!(md.contains("代码 Diff 审查"));
        assert!(md.contains(&task.id));
        assert!(md.contains("post_task_review_note"));

        let extracted = extract_existing_task_ids(
            &format!(
                "已处理任务 {}，无关串 00000000-0000-0000-0000-000000000000",
                task.id
            ),
            &conn,
        );
        assert_eq!(extracted, vec![task.id]);
    }

    #[test]
    fn openai_tools_respects_permission_level_and_whitelist() {
        let readonly = mcp::openai_tool_definitions("readonly", &["*".to_string()]);
        let ro_names: Vec<&str> = readonly
            .iter()
            .filter_map(|v| v.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert!(ro_names.contains(&"search_workspace_docs"));
        assert!(ro_names.contains(&"list_tasks"));
        assert!(!ro_names.contains(&"create_subtask"));
        assert!(!ro_names.contains(&"import_workspace_docs"));

        let full = mcp::openai_tool_definitions("full_local", &["*".to_string()]);
        let full_names: Vec<&str> = full
            .iter()
            .filter_map(|v| v.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert!(full_names.contains(&"import_workspace_docs"));
        assert!(full_names.contains(&"create_subtask"));
        assert!(full_names.contains(&"dispatch_task"));
        assert!(full_names.contains(&"post_task_review_note"));

        let custom = mcp::openai_tool_definitions(
            "full_local",
            &[
                "list_tasks".to_string(),
                "post_task_review_note".to_string(),
            ],
        );
        assert_eq!(custom.len(), 2);
    }
}
