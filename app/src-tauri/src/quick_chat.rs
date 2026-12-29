//! 悬浮助手 / AI 私聊对话引擎：
//! 支持向选定的 AI CLI、云端大模型、桌面 AI 应用或数字员工发起持久化多轮私聊，
//! 按需接入 WorkSinan 知识库、会议纪要与项目 MCP 工具，并通过 `quick-chat-event` 实时推送进度。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::attachments::{self, AttachmentInput};
use crate::cloud_llm;
use crate::config::{self, ConfigBundle, ToolDef};
use crate::db::{
    self, ChatToolCallLog, DigitalEmployee, QuickChatAttachmentMeta, QuickChatMessage,
    QuickChatSession, QuickChatSessionPatch,
};
use crate::mcp::{self, McpShared};
use crate::runner::{self, context, process, RunningProc};
use crate::{workspace, AppSink};

const QUICK_CLOUD_TOOL_MAX_ROUNDS: usize = 8;
const QUICK_CLOUD_TOOL_RESULT_MAX_CHARS: usize = 16_000;
const QUICK_CLOUD_TASK_WAIT_MAX_SECS: u64 = 90;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChatHistoryItem {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChatRequest {
    pub request_id: String,
    pub prompt: String,
    pub tool_key: Option<String>,
    pub employee_id: Option<String>,
    pub session_id: Option<String>,
    pub enable_workspace_mcp: Option<bool>,
    #[serde(default)]
    pub history: Vec<QuickChatHistoryItem>,
    #[serde(default)]
    pub attachments: Vec<AttachmentInput>,
    pub work_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickChatLaunchResult {
    pub session_id: String,
    pub user_message_id: String,
    pub assistant_message_id: String,
    pub engine_label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct QuickChatEvent {
    request_id: String,
    session_id: Option<String>,
    message_id: Option<String>,
    kind: String,
    content: String,
    engine_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls_log: Option<Vec<ChatToolCallLog>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    linked_task_ids: Option<Vec<String>>,
}

#[allow(clippy::too_many_arguments)]
fn emit_event(
    app: &AppHandle,
    request_id: &str,
    session_id: &str,
    message_id: &str,
    kind: &str,
    content: String,
    label: Option<&str>,
    tool_calls_log: Option<Vec<ChatToolCallLog>>,
    linked_task_ids: Option<Vec<String>>,
) {
    let _ = app.emit(
        "quick-chat-event",
        QuickChatEvent {
            request_id: request_id.to_string(),
            session_id: Some(session_id.to_string()),
            message_id: Some(message_id.to_string()),
            kind: kind.to_string(),
            content,
            engine_label: label.map(ToString::to_string),
            tool_calls_log,
            linked_task_ids,
        },
    );
}

fn emit_sessions_changed(app: &AppHandle, session_id: &str) {
    let _ = app.emit(
        "quick-chat-sessions-changed",
        json!({ "sessionId": session_id }),
    );
}

#[allow(clippy::too_many_arguments)]
fn persist_assistant_outcome(
    db_handle: &Arc<Mutex<Connection>>,
    app: &AppHandle,
    request_id: &str,
    session_id: &str,
    message_id: &str,
    kind: &str,
    content: String,
    engine_label: &str,
    tool_calls_log: Vec<ChatToolCallLog>,
    linked_task_ids: Vec<String>,
) {
    let db_status = match kind {
        "done" => "done",
        "aborted" => "aborted",
        _ => "error",
    };
    if let Ok(conn) = db_handle.lock() {
        let _ = db::update_quick_chat_message(
            &conn,
            message_id,
            &content,
            db_status,
            Some(engine_label),
            &tool_calls_log,
            &linked_task_ids,
        );
    }
    emit_event(
        app,
        request_id,
        session_id,
        message_id,
        kind,
        content,
        Some(engine_label),
        Some(tool_calls_log),
        Some(linked_task_ids),
    );
    emit_sessions_changed(app, session_id);
}

struct SavedQuickFile {
    name: String,
    abs_path: PathBuf,
    is_image: bool,
    mime: String,
}

fn guess_mime(name: &str) -> (&'static str, bool) {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => ("image/png", true),
        "jpg" | "jpeg" => ("image/jpeg", true),
        "webp" => ("image/webp", true),
        "gif" => ("image/gif", true),
        "bmp" => ("image/bmp", true),
        _ => ("application/octet-stream", false),
    }
}

fn sanitize_filename(raw: &str, idx: usize) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    let cleaned: String = base
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    if cleaned.is_empty() {
        format!("attachment_{idx}.bin")
    } else {
        cleaned
    }
}

fn stage_quick_attachments(
    workspace_root: &Path,
    request_id: &str,
    inputs: &[AttachmentInput],
) -> Result<(PathBuf, Vec<SavedQuickFile>), String> {
    let dir = workspace_root
        .join("data")
        .join("quick_chat")
        .join(request_id);
    fs::create_dir_all(&dir).map_err(|e| format!("创建快捷对话附件目录失败: {e}"))?;

    let mut saved = Vec::new();
    for (idx, item) in inputs.iter().enumerate() {
        let name = sanitize_filename(
            item.name
                .as_deref()
                .or(item.path.as_deref())
                .unwrap_or("attachment"),
            idx + 1,
        );
        let dest = dir.join(format!("{}_{}", idx + 1, name));
        if let Some(src_path) = item.path.as_deref().filter(|s| !s.trim().is_empty()) {
            fs::copy(src_path, &dest).map_err(|e| format!("复制附件「{name}」失败: {e}"))?;
        } else if let Some(b64) = item.data_base64.as_deref().filter(|s| !s.trim().is_empty()) {
            let bytes = attachments::base64_decode(b64)?;
            fs::write(&dest, bytes).map_err(|e| format!("写入附件「{name}」失败: {e}"))?;
        } else {
            continue;
        }
        let (mime, is_image) = guess_mime(&name);
        saved.push(SavedQuickFile {
            name,
            abs_path: dest,
            is_image,
            mime: mime.to_string(),
        });
    }
    Ok((dir, saved))
}

fn quick_task_ids(text: &str, c: &Connection) -> Vec<String> {
    let mut ids = crate::chat_orchestrator::extract_existing_task_ids(text, c);
    if db::chat_topics::partitioned(c) {
        ids.retain(|id| {
            db::get_task(c, id)
                .ok()
                .flatten()
                .is_some_and(|t| t.project_id.is_none())
        });
    }
    ids
}

fn effective_work_dir_str<'a>(
    req_work_dir: Option<&'a str>,
    employee: Option<&'a DigitalEmployee>,
) -> Option<&'a str> {
    req_work_dir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            employee
                .and_then(|e| e.default_work_dir.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
}

fn build_employee_prompt_block(emp: &DigitalEmployee) -> String {
    let section = runner::format_employee_context_section(emp);
    let trimmed = section.trim();
    if !trimmed.is_empty() {
        trimmed.to_string()
    } else {
        emp.persona_prompt.trim().to_string()
    }
}

fn prompt_mentions_meeting(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    prompt.contains("会议")
        || prompt.contains("纪要")
        || prompt.contains("例会")
        || prompt.contains("周会")
        || prompt.contains("站会")
        || lower.contains("meeting")
        || lower.contains("minutes")
}

/// 为 CLI / 桌面应用快捷对话构建按需 WorkSinan 工作区、MCP 与知识库/会议纪要上下文块
pub(crate) fn build_workspace_context_block(
    conn: &Connection,
    workspace_root: &Path,
    mcp_endpoint: &str,
    prompt: &str,
    work_dir: Option<&str>,
    auto_context_limit: usize,
) -> String {
    if db::chat_topics::partitioned(conn) {
        return "项目分区已开启。私聊与快记只允许访问未归属文档，禁止读取项目目录、项目记忆与跨项目资料。".into();
    }
    let mut sections: Vec<String> = Vec::new();
    let mut info = vec![
        format!("- WorkSinan 工作区根目录：`{}`", workspace_root.display()),
        format!("- WorkSinan MCP 端点：`{mcp_endpoint}`（已内置知识库、会议纪要、任务创建/派发、项目记忆、应用外观设置等工具）"),
        "- 如需查询知识库或会议纪要，可优先调用 WorkSinan MCP（`list_workspace_docs` / `search_workspace_docs` / `read_workspace_doc`），或直接读取工作区下的 `knowledge/`、`meetings/` 目录。".to_string(),
        "- 如需查询或修改 WorkSinan 本机外观（主题皮肤、浅色/深色模式、清除自定义背景图片、毛玻璃/透明度），直接调用 WorkSinan MCP 的 `get_app_appearance` / `update_app_appearance` 即可实时热生效，无需手工修改浏览器存储。".to_string(),
        "- 如需修改项目配置或源码文件，可在当前工作目录内直接操作或通过 MCP 工具完成。".to_string(),
    ];
    if let Some(dir) = work_dir.map(str::trim).filter(|s| !s.is_empty()) {
        info.push(format!("- 当前绑定项目目录：`{dir}`"));
    }
    sections.push(format!(
        "【WorkSinan 工作区与 MCP 接入】\n{}",
        info.join("\n")
    ));

    if let Some(dir) = work_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let mem = crate::memory::read_project_memory(workspace_root, dir);
        if !mem.is_empty() {
            let clipped: String = mem.chars().take(2000).collect();
            sections.push(format!("【项目长期记忆（MEMORY.md）】\n{clipped}"));
        }
    }

    let limit = auto_context_limit.clamp(1, 3);
    let mut recalled_blocks: Vec<String> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    if prompt_mentions_meeting(prompt) {
        if let Ok(meetings) = db::list_documents(conn, Some("meeting")) {
            for doc in meetings.into_iter().take(limit) {
                if !seen_paths.insert(doc.rel_path.clone()) {
                    continue;
                }
                let body = workspace::read_document(workspace_root, &doc.rel_path)
                    .unwrap_or_else(|_| doc.summary.clone());
                let clipped: String = body.chars().take(2200).collect();
                recalled_blocks.push(format!(
                    "### [会议纪要] {}（{} · 更新于 {}）\n{}",
                    doc.title, doc.rel_path, doc.updated_at, clipped
                ));
            }
        }
    }

    let opts = db::DocumentSearchOptions {
        limit: Some(limit),
        ..Default::default()
    };
    if let Ok(hits) = db::search_documents_with_options(conn, prompt.trim(), &opts) {
        for hit in hits {
            if recalled_blocks.len() >= limit {
                break;
            }
            if !seen_paths.insert(hit.rel_path.clone()) {
                continue;
            }
            let body = workspace::read_document(workspace_root, &hit.rel_path)
                .unwrap_or_else(|_| hit.summary.clone());
            let clipped: String = body.chars().take(2200).collect();
            recalled_blocks.push(format!(
                "### [{}] {}（{} · 更新于 {}）\n{}",
                if hit.doc_type == "meeting" {
                    "会议纪要"
                } else {
                    "知识库"
                },
                hit.title,
                hit.rel_path,
                hit.updated_at,
                clipped
            ));
        }
    }

    if !recalled_blocks.is_empty() {
        sections.push(format!(
            "【自动召回的工作区文档片段】\n{}",
            recalled_blocks.join("\n\n---\n\n")
        ));
    }

    sections.join("\n\n")
}

fn build_combined_prompt(
    prompt: &str,
    history: &[QuickChatHistoryItem],
    files: &[SavedQuickFile],
    employee: Option<&DigitalEmployee>,
    work_dir: Option<&str>,
    workspace_context: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(emp) = employee {
        let block = build_employee_prompt_block(emp);
        if !block.is_empty() {
            parts.push(block);
        }
    }
    if let Some(dir) = effective_work_dir_str(work_dir, employee) {
        parts.push(format!("【当前绑定工作目录】\n{dir}"));
    }
    if let Some(ws_ctx) = workspace_context.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(ws_ctx.to_string());
    }
    if !history.is_empty() {
        let recent: Vec<String> = history
            .iter()
            .rev()
            .take(8)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|h| {
                let role = if h.role == "user" { "用户" } else { "助手" };
                format!("{role}：{}", h.content.trim())
            })
            .collect();
        parts.push(format!("【近期对话上下文】\n{}", recent.join("\n\n")));
    }
    if !files.is_empty() {
        let list = files
            .iter()
            .map(|f| format!("- {} ({})", f.name, f.abs_path.display()))
            .collect::<Vec<_>>()
            .join("\n");
        parts.push(format!("【附带图片/文件】\n{list}"));
    }
    parts.push(format!("【当前提问】\n{}", prompt.trim()));
    parts.join("\n\n")
}

fn build_cloud_system_prompt(
    employee: Option<&DigitalEmployee>,
    enable_workspace_mcp: bool,
    workspace_root: &Path,
    effective_work_dir: Option<&str>,
) -> String {
    let base = employee
        .map(build_employee_prompt_block)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            "你是 WorkSinan 桌面快捷 AI 助手。请直接、清晰、有条理地回答用户问题，必要时给出可执行步骤或代码。"
                .to_string()
        });

    if !enable_workspace_mcp {
        return base;
    }

    let wd_line = effective_work_dir
        .map(|d| format!("- 当前绑定项目目录：`{d}`（派发代码或配置修改任务时优先使用该目录）\n"))
        .unwrap_or_default();

    format!(
        "{base}\n\n\
         【WorkSinan 本地工作区与项目 MCP 能力（已接入）】\n\
         你已直接接入用户的 WorkSinan 本地工作区（`{}`）及全部已授权 MCP 工具，**切勿**声称无法访问本地知识库、会议纪要或项目文件。\n\
         {wd_line}\
         请按需主动调用工具完成用户请求：\n\
         1. **查询会议纪要 / 知识库**：\n\
            - 查“最近的会议纪要”或按时间浏览时，先调用 `list_workspace_docs`（可传 `doc_type: \"meeting\"` 或 `\"knowledge\"`），再用 `read_workspace_doc` 读取具体文档正文；\n\
            - 按主题/关键词查找时，调用 `search_workspace_docs`，再按需 `read_workspace_doc`；\n\
            - 如需沉淀结论到知识库或会议文档，调用 `write_workspace_doc`。\n\
         2. **修改项目配置 / 代码 / 执行本地命令**：\n\
            - 需要修改本地项目配置、代码文件或运行终端命令时，先调用 `create_subtask`（填写准确的 `work_dir` 与清晰的修改步骤），再调用 `dispatch_task` 派发给本地 CLI 工具执行；系统会自动短暂等待短任务跑完并返回结果。\n\
            - 严禁对同一个正在运行的任务重复调用 `dispatch_task`。\n\
         3. **查询或修改 WorkSinan 本机外观**：\n\
            - 如用户要求切换主题皮肤、浅色/深色模式、清除自定义背景图片或调整透明度，先调用 `get_app_appearance` 查看当前外观与可用皮肤列表，再调用 `update_app_appearance` 修改并实时生效。\n\
         4. **基于真实工具结果作答**：\n\
            - 回答会议纪要或文档内容时，务必基于读取到的真实文档标题、日期与内容，切勿编造；若工作区确实没有对应记录，明确说明已检索但未找到。",
        workspace_root.display()
    )
}

#[allow(clippy::too_many_arguments)]
async fn wait_quick_task_completion(
    app: &AppHandle,
    db_handle: &Arc<Mutex<Connection>>,
    request_id: &str,
    session_id: &str,
    message_id: &str,
    engine_label: &str,
    task_id: &str,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<bool, ()> {
    let started = Instant::now();
    let short: String = task_id.chars().take(8).collect();
    for elapsed in 1..=QUICK_CLOUD_TASK_WAIT_MAX_SECS {
        if *cancel_rx.borrow() {
            return Err(());
        }
        let snapshot = db_handle
            .lock()
            .ok()
            .and_then(|conn| db::get_task(&conn, task_id).ok().flatten());
        let active = snapshot
            .as_ref()
            .map(|t| matches!(t.status.as_str(), "running" | "todo"))
            .unwrap_or(false);
        if !active {
            emit_event(
                app,
                request_id,
                session_id,
                message_id,
                "status",
                format!("后台任务 ({short}) 已执行结束，正在整理结果…"),
                Some(engine_label),
                None,
                None,
            );
            return Ok(true);
        }
        if elapsed == 1 || elapsed.is_multiple_of(3) {
            let (title, progress) = snapshot
                .as_ref()
                .map(|t| (t.title.clone(), t.progress))
                .unwrap_or_default();
            let msg = if title.is_empty() {
                format!(
                    "后台任务 ({short}) 执行中 · {progress}%（{}s）…",
                    started.elapsed().as_secs()
                )
            } else {
                format!(
                    "后台任务「{title}」执行中 · {progress}%（{}s）…",
                    started.elapsed().as_secs()
                )
            };
            emit_event(
                app,
                request_id,
                session_id,
                message_id,
                "status",
                msg,
                Some(engine_label),
                None,
                None,
            );
        }
        tokio::select! {
            _ = cancel_rx.changed() => return Err(()),
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
async fn run_cloud_quick_chat(
    app: AppHandle,
    db_handle: Arc<Mutex<Connection>>,
    cfg_lock: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    workspace_root: PathBuf,
    req: QuickChatRequest,
    session_id: String,
    assistant_message_id: String,
    enable_workspace_mcp: bool,
    history: Vec<QuickChatHistoryItem>,
    files: Vec<SavedQuickFile>,
    employee: Option<DigitalEmployee>,
    engine_label: String,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
) {
    let llm_cfg = cloud_llm::load_config(&workspace_root);
    if !llm_cfg.is_chat_ready() {
        persist_assistant_outcome(
            &db_handle,
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "error",
            "尚未配置云端大模型（请前往主窗口「系统设置 → 云端大模型」填写服务地址、模型与密钥）"
                .to_string(),
            &engine_label,
            Vec::new(),
            Vec::new(),
        );
        return;
    }

    let partitioned = db_handle
        .lock()
        .map(|c| db::chat_topics::partitioned(&c))
        .unwrap_or(true);
    let eff_work_dir = effective_work_dir_str(
        req.work_dir.as_deref(),
        employee.as_ref().filter(|_| !partitioned),
    )
    .map(ToString::to_string);
    let mut system_prompt = build_cloud_system_prompt(
        employee.as_ref(),
        enable_workspace_mcp && !partitioned,
        &workspace_root,
        eff_work_dir.as_deref(),
    );
    if enable_workspace_mcp && partitioned {
        system_prompt.push_str("\n私聊仅可检索、读取未归属项目的知识库文档与会议。请使用当前已授权工具，不推断项目资料。");
    }

    let mut messages: Vec<Value> = vec![json!({
        "role": "system",
        "content": system_prompt
    })];
    for item in history
        .iter()
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let role = if item.role == "assistant" {
            "assistant"
        } else {
            "user"
        };
        messages.push(json!({ "role": role, "content": item.content }));
    }

    let mut text_body = req.prompt.trim().to_string();
    if let Some(ref dir) = eff_work_dir {
        text_body.push_str(&format!("\n\n[关联目录] {dir}"));
        if enable_workspace_mcp && !partitioned {
            let mem = crate::memory::read_project_memory(&workspace_root, dir);
            if !mem.is_empty() {
                let clipped: String = mem.chars().take(1500).collect();
                text_body.push_str(&format!("\n\n[项目长期记忆]\n{clipped}"));
            }
        }
    }

    let mut image_parts: Vec<Value> = Vec::new();
    for f in &files {
        if f.is_image {
            if let Ok(bytes) = fs::read(&f.abs_path) {
                if bytes.len() <= 8 * 1024 * 1024 {
                    let b64 = attachments::base64_encode(&bytes);
                    image_parts.push(json!({
                        "type": "image_url",
                        "image_url": { "url": format!("data:{};base64,{b64}", f.mime) }
                    }));
                }
            }
        } else if let Ok(bytes) = fs::read(&f.abs_path) {
            if let Ok(text) = String::from_utf8(bytes) {
                let preview: String = text.chars().take(6000).collect();
                text_body.push_str(&format!("\n\n--- 附件：{} ---\n{}", f.name, preview));
            } else {
                text_body.push_str(&format!("\n\n[附件] {} ({})", f.name, f.abs_path.display()));
            }
        }
    }

    let has_images = !image_parts.is_empty();
    let user_msg_index = messages.len();
    if !has_images {
        messages.push(json!({ "role": "user", "content": text_body.clone() }));
    } else {
        let mut content_arr = vec![json!({ "type": "text", "text": text_body.clone() })];
        content_arr.extend(image_parts);
        messages.push(json!({ "role": "user", "content": content_arr }));
    }

    let mut openai_tools: Vec<Value> = if enable_workspace_mcp {
        if let Some(ref emp) = employee {
            mcp::openai_tool_definitions(&emp.permission_level, &emp.allowed_mcp_tools)
        } else {
            mcp::openai_tool_definitions("full_local", &["*".to_string()])
        }
    } else {
        Vec::new()
    };

    if partitioned {
        openai_tools.retain(|def| {
            def.pointer("/function/name")
                .and_then(Value::as_str)
                .is_some_and(|name| {
                    mcp::scope::is_document(name)
                        || matches!(name, "web_search" | "get_app_appearance")
                })
        });
    }
    let mcp_shared = if enable_workspace_mcp {
        Some(Arc::new(McpShared {
            db: db_handle.clone(),
            cfg: cfg_lock.clone(),
            running: running.clone(),
            sink: Arc::new(AppSink { app: app.clone() }),
        }))
    } else {
        None
    };

    let mut tool_logs: Vec<ChatToolCallLog> = Vec::new();
    let mut discovered_task_ids: Vec<String> = Vec::new();
    let mut waited_task_ids: HashSet<String> = HashSet::new();
    let mut final_reply = String::new();
    let mut cancelled = false;
    let max_rounds = if openai_tools.is_empty() {
        1
    } else {
        QUICK_CLOUD_TOOL_MAX_ROUNDS
    };

    for round in 1..=max_rounds {
        if *cancel_rx.borrow() {
            cancelled = true;
            break;
        }

        if round == 1 && !openai_tools.is_empty() {
            emit_event(
                &app,
                &req.request_id,
                &session_id,
                &assistant_message_id,
                "status",
                format!("正在思考并按需检索工作区（{}）…", llm_cfg.model),
                Some(&engine_label),
                None,
                None,
            );
        } else if round > 1 {
            crate::chat_orchestrator::compact_old_tool_messages(&mut messages, 4);
            emit_event(
                &app,
                &req.request_id,
                &session_id,
                &assistant_message_id,
                "status",
                format!("第 {round} 轮思考：正在汇总工作区工具结果…"),
                Some(&engine_label),
                None,
                None,
            );
        }

        let step_res = tokio::select! {
            _ = cancel_rx.changed() => {
                cancelled = true;
                break;
            }
            res = cloud_llm::chat_step_with_tools(&llm_cfg, &messages, &openai_tools) => res,
        };

        let step = match step_res {
            Ok(s) => s,
            Err(err)
                if round == 1
                    && has_images
                    && (err.contains("HTTP 400") || err.contains("HTTP 422")) =>
            {
                messages[user_msg_index] = json!({
                    "role": "user",
                    "content": format!("{text_body}\n\n> 注：当前云端模型不支持直接识图，图片附件已保存为本地路径。")
                });
                let retry_res = tokio::select! {
                    _ = cancel_rx.changed() => {
                        cancelled = true;
                        break;
                    }
                    res = cloud_llm::chat_step_with_tools(&llm_cfg, &messages, &openai_tools) => res,
                };
                match retry_res {
                    Ok(s) => s,
                    Err(retry_err) => {
                        persist_assistant_outcome(
                            &db_handle,
                            &app,
                            &req.request_id,
                            &session_id,
                            &assistant_message_id,
                            "error",
                            retry_err,
                            &engine_label,
                            tool_logs,
                            discovered_task_ids,
                        );
                        return;
                    }
                }
            }
            Err(err) => {
                persist_assistant_outcome(
                    &db_handle,
                    &app,
                    &req.request_id,
                    &session_id,
                    &assistant_message_id,
                    "error",
                    err,
                    &engine_label,
                    tool_logs,
                    discovered_task_ids,
                );
                return;
            }
        };

        if step.tool_calls.is_empty() || mcp_shared.is_none() {
            final_reply = step.content;
            break;
        }

        messages.push(step.assistant_message);
        let shared = mcp_shared.as_ref().expect("checked is_some");

        for tc in step.tool_calls {
            if *cancel_rx.borrow() {
                cancelled = true;
                break;
            }
            if !openai_tools.iter().any(|def| {
                def.pointer("/function/name").and_then(Value::as_str) == Some(tc.name.as_str())
            }) {
                messages.push(json!({"role":"tool","tool_call_id":tc.id,"content":"该工具不在当前私聊的授权范围内"}));
                continue;
            }
            let mut args: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
            if tc.name == "create_subtask" {
                if let Some(obj) = args.as_object_mut() {
                    if let Some(ref emp) = employee {
                        obj.entry("employee_id".to_string())
                            .or_insert_with(|| json!(emp.id));
                    }
                    if let Some(ref wd) = eff_work_dir {
                        obj.entry("work_dir".to_string())
                            .or_insert_with(|| json!(wd));
                    }
                }
            } else if matches!(
                tc.name.as_str(),
                "post_task_review_note" | "reject_and_requeue_task"
            ) {
                if let Some(obj) = args.as_object_mut() {
                    if let Some(ref emp) = employee {
                        obj.entry("reviewer_employee_id".to_string())
                            .or_insert_with(|| json!(emp.id));
                        obj.entry("reviewer".to_string())
                            .or_insert_with(|| json!(emp.name));
                    }
                }
            }

            let (friendly_title, _) =
                crate::chat_orchestrator::friendly_mcp_tool_call(&tc.name, &args);
            emit_event(
                &app,
                &req.request_id,
                &session_id,
                &assistant_message_id,
                "status",
                format!("正在{friendly_title}…"),
                Some(&engine_label),
                None,
                None,
            );

            let (mut raw_output, mut is_err) = tokio::select! {
                _ = cancel_rx.changed() => {
                    cancelled = true;
                    break;
                }
                res = mcp::execute_tool_in_process_scoped(
                    shared,
                    &tc.name,
                    &args,
                    employee
                        .as_ref()
                        .is_some_and(|e| e.permission_level == "readonly"),
                ) => res,
            };

            if let Ok(parsed_out) = serde_json::from_str::<Value>(&raw_output) {
                if let Some(tid) = parsed_out.get("taskId").and_then(Value::as_str) {
                    if !tid.is_empty() && !discovered_task_ids.iter().any(|x| x == tid) {
                        discovered_task_ids.push(tid.to_string());
                    }
                }
                if !is_err && matches!(tc.name.as_str(), "dispatch_task" | "get_task_result") {
                    let status = parsed_out
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let tid = parsed_out
                        .get("taskId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if status == "running" && !tid.is_empty() && waited_task_ids.insert(tid.clone())
                    {
                        match wait_quick_task_completion(
                            &app,
                            &db_handle,
                            &req.request_id,
                            &session_id,
                            &assistant_message_id,
                            &engine_label,
                            &tid,
                            &mut cancel_rx,
                        )
                        .await
                        {
                            Ok(true) => {
                                let (res_out, res_err) = mcp::execute_tool_in_process(
                                    shared,
                                    "get_task_result",
                                    &json!({ "task_id": tid, "include_log_lines": 50 }),
                                )
                                .await;
                                if !res_err {
                                    raw_output = res_out;
                                    is_err = false;
                                }
                            }
                            Ok(false) => {}
                            Err(()) => {
                                cancelled = true;
                                break;
                            }
                        }
                    }
                }
            }

            let summary =
                crate::chat_orchestrator::summarize_tool_call_output(&tc.name, &raw_output, is_err);
            tool_logs.push(ChatToolCallLog {
                tool: tc.name,
                summary,
                status: if is_err { "error" } else { "ok" }.to_string(),
            });

            let clipped_output: String = raw_output
                .chars()
                .take(QUICK_CLOUD_TOOL_RESULT_MAX_CHARS)
                .collect();
            messages.push(json!({
                "role": "tool",
                "tool_call_id": tc.id,
                "content": clipped_output
            }));
        }

        if cancelled {
            break;
        }
    }

    if !cancelled && final_reply.trim().is_empty() && !tool_logs.is_empty() {
        emit_event(
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "status",
            "正在汇总全部结果并生成最终回复…".to_string(),
            Some(&engine_label),
            None,
            None,
        );
        messages.push(json!({
            "role": "user",
            "content": "工具调用已结束，请不要再调用任何工具。请直接基于以上真实工具结果，用清晰简洁的中文回答用户问题。"
        }));
        let synth_res = tokio::select! {
            _ = cancel_rx.changed() => {
                cancelled = true;
                None
            }
            res = cloud_llm::chat_step_with_tools(&llm_cfg, &messages, &[]) => Some(res),
        };
        if let Some(Ok(step)) = synth_res {
            if !step.content.trim().is_empty() {
                final_reply = step.content;
            }
        }
    }

    if cancelled {
        persist_assistant_outcome(
            &db_handle,
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "aborted",
            "已停止生成".to_string(),
            &engine_label,
            tool_logs,
            discovered_task_ids,
        );
        return;
    }

    if final_reply.trim().is_empty() {
        final_reply = db_handle
            .lock()
            .map(|conn| {
                crate::chat_orchestrator::build_cloud_fallback_reply(
                    &conn,
                    &workspace_root,
                    &discovered_task_ids,
                    &tool_logs,
                )
            })
            .unwrap_or_else(|_| "模型未返回有效回复内容".to_string());
    }

    if let Ok(conn) = db_handle.lock() {
        for tid in quick_task_ids(&final_reply, &conn) {
            if !discovered_task_ids.iter().any(|x| x == &tid) {
                discovered_task_ids.push(tid);
            }
        }
    }

    persist_assistant_outcome(
        &db_handle,
        &app,
        &req.request_id,
        &session_id,
        &assistant_message_id,
        "done",
        final_reply,
        &engine_label,
        tool_logs,
        discovered_task_ids,
    );
}

const QUICK_CHAT_CLI_DEFAULT_TIMEOUT_SECS: u64 = 360;
const QUICK_CHAT_CLI_MAX_TIMEOUT_SECS: u64 = 600;
const QUICK_CHAT_CLI_IDLE_TIMEOUT_SECS: u64 = 120;
const QUICK_CHAT_CLI_TERMINAL_GRACE_SECS: u64 = 5;

fn augment_quick_chat_mcp_args(
    executable: &str,
    args: Vec<String>,
    stage_dir: &Path,
    mcp_endpoint: &str,
    enable_workspace_mcp: bool,
) -> (Vec<String>, Option<PathBuf>) {
    process::mount_claude_mcp_config(
        executable,
        args,
        stage_dir,
        mcp_endpoint,
        enable_workspace_mcp,
    )
}

fn quick_chat_fallback_cli_tools(
    tools: &HashMap<String, ToolDef>,
    primary_tool: &ToolDef,
    tried: &HashSet<String>,
) -> Vec<(String, ToolDef)> {
    let mut out: Vec<(String, ToolDef)> = Vec::new();
    let mut seen: HashSet<String> = tried.clone();
    let candidate_keys: Vec<String> = primary_tool
        .fallback_tools
        .iter()
        .cloned()
        .chain(config::ordered_tool_keys(tools))
        .collect();
    for key in candidate_keys {
        if !seen.insert(key.clone()) {
            continue;
        }
        let Some(tool) = tools.get(&key) else {
            continue;
        };
        if tool.mode.eq_ignore_ascii_case("cli") {
            out.push((key, tool.clone()));
            if out.len() >= 2 {
                break;
            }
        }
    }
    out
}

fn format_cli_timeout_message(
    reason: &str,
    partial_reply: Option<&str>,
    err_detail: Option<&str>,
    log_path: &Path,
) -> String {
    let mut msg = reason.to_string();
    if let Some(reply) = partial_reply.map(str::trim).filter(|s| !s.is_empty()) {
        let total_chars = reply.chars().count();
        let clipped: String = reply.chars().take(1500).collect();
        let suffix = if total_chars > 1500 {
            "\n…（已截断，完整内容见运行日志）"
        } else {
            ""
        };
        msg.push_str(&format!("\n\n超时前已输出的部分内容：\n{clipped}{suffix}"));
    }
    if let Some(detail) = err_detail.map(str::trim).filter(|s| !s.is_empty()) {
        msg.push_str(&format!(
            "\n\n最近错误 / 状态输出：\n```text\n{detail}\n```"
        ));
    }
    msg.push_str(&format!("\n\n> 完整运行日志：`{}`", log_path.display()));
    msg
}

fn resolve_quick_chat_cli_timeout_secs(tool_timeout: Option<u64>) -> u64 {
    match tool_timeout {
        Some(secs) if secs > 0 => secs.min(QUICK_CHAT_CLI_MAX_TIMEOUT_SECS),
        _ => QUICK_CHAT_CLI_DEFAULT_TIMEOUT_SECS,
    }
}

fn build_cli_error_detail(stdout_lines: &[String], stderr_lines: &[String]) -> Option<String> {
    if let Some(message) = stderr_lines.iter().rev().find_map(|line| {
        let raw = line.trim().strip_prefix("AGY_ERROR:")?;
        let error = serde_json::from_str::<serde_json::Value>(raw).ok()?;
        let message = error["short_error"].as_str()?;
        message
            .contains("RESOURCE_EXHAUSTED (code 429): Individual quota reached")
            .then(|| message.to_owned())
    }) {
        let model = stdout_lines.iter().find_map(|line| {
            let event = serde_json::from_str::<serde_json::Value>(line).ok()?;
            if event["event"] != "init" {
                return None;
            }
            event["init"]["model"]
                .as_str()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        });
        let model = model
            .map(|name| format!("模型 {name}"))
            .unwrap_or_else(|| "当前模型（CLI 未返回模型名）".to_string());
        let reset = message
            .split_once("Resets in ")
            .map(|(_, time)| format!("，预计 {} 后重置", time.trim_end_matches('.')))
            .unwrap_or_default();
        return Some(format!(
            "Antigravity CLI {model} 的个人额度已用尽（429）{reset}。\n请检查客户端最近选择的模型、CLI 默认设置或显式模型参数。"
        ));
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(json_err) = crate::chat_orchestrator::extract_cli_error_opt(stdout_lines) {
        parts.push(json_err);
    }
    let filtered_stderr: Vec<String> = stderr_lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !crate::chat_orchestrator::is_benign_cli_stderr_line(l))
        .map(ToString::to_string)
        .collect();
    if !filtered_stderr.is_empty() {
        let tail_start = filtered_stderr.len().saturating_sub(10);
        let tail = filtered_stderr[tail_start..].join("\n");
        if !parts.iter().any(|p| p == &tail) {
            parts.push(tail);
        }
    }
    let joined = parts.join("\n").trim().to_string();
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

struct QuickCliAttemptOutcome {
    exit_code: i32,
    stdout_lines: Vec<String>,
    stderr_lines: Vec<String>,
    aborted: bool,
    timeout_reason: Option<String>,
    spawn_error: Option<String>,
}

#[allow(clippy::too_many_arguments)]
async fn execute_quick_cli_attempt(
    app: &AppHandle,
    stage_dir: &Path,
    effective_work_dir: &Path,
    reply_path: &Path,
    log_path: &Path,
    mcp_endpoint: &str,
    enable_workspace_mcp: bool,
    tool: &ToolDef,
    args_with_images: Vec<String>,
    request_id: &str,
    session_id: &str,
    assistant_message_id: &str,
    engine_label: &str,
    attempt_tag: &str,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> QuickCliAttemptOutcome {
    let (args, mounted_mcp_cfg) = augment_quick_chat_mcp_args(
        &tool.executable,
        args_with_images,
        stage_dir,
        mcp_endpoint,
        enable_workspace_mcp,
    );

    let total_timeout_secs = resolve_quick_chat_cli_timeout_secs(tool.timeout_seconds);
    let idle_timeout_secs = QUICK_CHAT_CLI_IDLE_TIMEOUT_SECS.min(total_timeout_secs);
    runner::append_log(
        log_path,
        &format!(
            "========== {} | 快捷对话 ({attempt_tag}) | 工具: {} ({}) | 工作目录: {} | MCP上下文: {} | 超时: {}s (静默 {}s) ==========",
            db::now_string(),
            tool.name,
            tool.executable,
            effective_work_dir.display(),
            enable_workspace_mcp,
            total_timeout_secs,
            idle_timeout_secs
        ),
    );
    if let Some(ref cfg_path) = mounted_mcp_cfg {
        runner::append_log(
            log_path,
            &format!(
                "[WorkSinan] 已自动挂载本地 MCP 配置: {} -> {mcp_endpoint}",
                cfg_path.display()
            ),
        );
    }

    let mut cmd = process::build_cli_command(tool, &args);
    cmd.current_dir(effective_work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let err_msg = format!("启动 {} 失败: {e}", tool.name);
            runner::append_log(log_path, &format!("[WorkSinan] {err_msg}"));
            return QuickCliAttemptOutcome {
                exit_code: -1,
                stdout_lines: Vec::new(),
                stderr_lines: vec![err_msg.clone()],
                aborted: false,
                timeout_reason: None,
                spawn_error: Some(err_msg),
            };
        }
    };

    let pid = child.id().unwrap_or(0);
    runner::append_log(log_path, &format!("[WorkSinan] 子进程 PID: {pid}"));
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let stdout_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let stderr_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let last_activity = Arc::new(Mutex::new(Instant::now()));
    let (terminal_tx, mut terminal_rx) = tokio::sync::watch::channel(false);

    let out_buf = stdout_lines.clone();
    let app_out = app.clone();
    let req_id_out = request_id.to_string();
    let sess_id_out = session_id.to_string();
    let msg_id_out = assistant_message_id.to_string();
    let label_out = engine_label.to_string();
    let reply_path_out = reply_path.to_path_buf();
    let log_path_out = log_path.to_path_buf();
    let activity_out = last_activity.clone();
    let out_task = tokio::spawn(async move {
        if let Some(pipe) = stdout {
            let mut reader = BufReader::new(pipe).lines();
            let mut last_emitted_reply = String::new();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Ok(mut ts) = activity_out.lock() {
                    *ts = Instant::now();
                }
                runner::append_log(&log_path_out, &line);
                let preview_opt = {
                    let mut guard = out_buf.lock().unwrap_or_else(|e| e.into_inner());
                    guard.push(line.clone());
                    crate::chat_orchestrator::extract_cli_reply_opt(&reply_path_out, &guard)
                };
                if crate::chat_orchestrator::is_cli_terminal_json_line(&line) {
                    let _ = terminal_tx.send(true);
                }
                if let Some(preview) = preview_opt {
                    if preview != last_emitted_reply {
                        last_emitted_reply = preview.clone();
                        emit_event(
                            &app_out,
                            &req_id_out,
                            &sess_id_out,
                            &msg_id_out,
                            "chunk",
                            preview,
                            Some(&label_out),
                            None,
                            None,
                        );
                        continue;
                    }
                }
                if let Some(chunk) = crate::chat_orchestrator::format_cli_stream_chunk(&line, false)
                {
                    emit_event(
                        &app_out,
                        &req_id_out,
                        &sess_id_out,
                        &msg_id_out,
                        "status",
                        chunk.line,
                        Some(&label_out),
                        None,
                        None,
                    );
                }
            }
        }
    });

    let err_buf = stderr_lines.clone();
    let app_err = app.clone();
    let req_id_err = request_id.to_string();
    let sess_id_err = session_id.to_string();
    let msg_id_err = assistant_message_id.to_string();
    let label_err = engine_label.to_string();
    let log_path_err = log_path.to_path_buf();
    let activity_err = last_activity.clone();
    let err_task = tokio::spawn(async move {
        if let Some(pipe) = stderr {
            let mut reader = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if let Ok(mut ts) = activity_err.lock() {
                    *ts = Instant::now();
                }
                runner::append_log(&log_path_err, &format!("[stderr] {line}"));
                {
                    let mut guard = err_buf.lock().unwrap_or_else(|e| e.into_inner());
                    guard.push(line.clone());
                }
                if !crate::chat_orchestrator::is_benign_cli_stderr_line(&line) {
                    if let Some(chunk) =
                        crate::chat_orchestrator::format_cli_stream_chunk(&line, true)
                    {
                        emit_event(
                            &app_err,
                            &req_id_err,
                            &sess_id_err,
                            &msg_id_err,
                            "status",
                            chunk.line,
                            Some(&label_err),
                            None,
                            None,
                        );
                    }
                }
            }
        }
    });

    let started = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_secs(2));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut aborted = *cancel_rx.borrow();
    let mut timeout_reason: Option<String> = None;
    let mut exit_code: i32 = -1;
    let mut terminal_open = true;

    if aborted {
        if pid > 0 {
            exit_code = process::stop_child_process(&mut child, pid).await;
        } else {
            let _ = child.kill().await;
        }
    } else {
        loop {
            tokio::select! {
                _ = cancel_rx.changed() => {
                    aborted = true;
                    runner::append_log(log_path, "[WorkSinan] 收到停止生成指令，正在回收子进程组…");
                    if pid > 0 {
                        exit_code = process::stop_child_process(&mut child, pid).await;
                    } else {
                        let _ = child.kill().await;
                    }
                    break;
                }
                status = child.wait() => {
                    exit_code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
                    break;
                }
                res = terminal_rx.changed(), if terminal_open => {
                    if res.is_ok() && *terminal_rx.borrow() {
                        runner::append_log(
                            log_path,
                            &format!("[WorkSinan] 检测到 CLI 终态事件，最多等待 {}s 优雅退出…", QUICK_CHAT_CLI_TERMINAL_GRACE_SECS),
                        );
                        let grace = tokio::time::sleep(Duration::from_secs(QUICK_CHAT_CLI_TERMINAL_GRACE_SECS));
                        tokio::pin!(grace);
                        tokio::select! {
                            _ = cancel_rx.changed() => {
                                aborted = true;
                                if pid > 0 {
                                    exit_code = process::stop_child_process(&mut child, pid).await;
                                } else {
                                    let _ = child.kill().await;
                                }
                            }
                            status = child.wait() => {
                                exit_code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
                            }
                            _ = &mut grace => {
                                runner::append_log(
                                    log_path,
                                    "[WorkSinan] 子进程在终态事件后仍未退出（常见于 MCP 子进程未释放），已强制回收进程组",
                                );
                                if pid > 0 {
                                    let _ = process::stop_child_process(&mut child, pid).await;
                                } else {
                                    let _ = child.kill().await;
                                }
                                let has_cli_error = stdout_lines
                                    .lock()
                                    .ok()
                                    .and_then(|g| crate::chat_orchestrator::extract_cli_error_opt(&g))
                                    .is_some();
                                exit_code = if has_cli_error { 1 } else { 0 };
                            }
                        }
                        break;
                    } else if res.is_err() {
                        terminal_open = false;
                    }
                }
                _ = ticker.tick() => {
                    let total_elapsed = started.elapsed().as_secs();
                    let idle_elapsed = last_activity
                        .lock()
                        .map(|ts| ts.elapsed().as_secs())
                        .unwrap_or(total_elapsed);
                    if total_elapsed >= total_timeout_secs {
                        let reason = format!("{} 执行超过 {total_timeout_secs} 秒未完成，已自动超时中止", tool.name);
                        runner::append_log(log_path, &format!("[WorkSinan] {reason}"));
                        if pid > 0 {
                            let _ = process::stop_child_process(&mut child, pid).await;
                        } else {
                            let _ = child.kill().await;
                        }
                        timeout_reason = Some(reason);
                        break;
                    }
                    if idle_elapsed >= idle_timeout_secs {
                        let reason = format!("{} 连续 {idle_timeout_secs} 秒无输出（可能处于网络重试、鉴权阻塞或卡死），已自动超时中止", tool.name);
                        runner::append_log(log_path, &format!("[WorkSinan] {reason}"));
                        if pid > 0 {
                            let _ = process::stop_child_process(&mut child, pid).await;
                        } else {
                            let _ = child.kill().await;
                        }
                        timeout_reason = Some(reason);
                        break;
                    }
                }
            }
        }
    }

    let _ = tokio::time::timeout(Duration::from_secs(2), out_task).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), err_task).await;

    runner::append_log(
        log_path,
        &format!(
            "[WorkSinan] 快捷对话结束 ({attempt_tag})：exit_code={exit_code}, aborted={aborted}, timed_out={}, elapsed={}s",
            timeout_reason.is_some(),
            started.elapsed().as_secs()
        ),
    );

    let out_snapshot = stdout_lines.lock().map(|g| g.clone()).unwrap_or_default();
    let err_snapshot = stderr_lines.lock().map(|g| g.clone()).unwrap_or_default();

    QuickCliAttemptOutcome {
        exit_code,
        stdout_lines: out_snapshot,
        stderr_lines: err_snapshot,
        aborted,
        timeout_reason,
        spawn_error: None,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_cli_quick_chat(
    app: AppHandle,
    db_handle: Arc<Mutex<Connection>>,
    workspace_root: PathBuf,
    mcp_endpoint: String,
    auto_context_limit: usize,
    stage_dir: PathBuf,
    tool_key: String,
    tool: ToolDef,
    all_tools: HashMap<String, ToolDef>,
    req: QuickChatRequest,
    session_id: String,
    assistant_message_id: String,
    enable_workspace_mcp: bool,
    history: Vec<QuickChatHistoryItem>,
    files: Vec<SavedQuickFile>,
    employee: Option<DigitalEmployee>,
    engine_label: String,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
) {
    let partitioned = db_handle
        .lock()
        .map(|c| db::chat_topics::partitioned(&c))
        .unwrap_or(true);
    let mut employee = employee;
    if partitioned {
        if let Some(e) = employee.as_mut() {
            e.default_work_dir = None;
        }
    }
    let eff_dir_str = effective_work_dir_str(req.work_dir.as_deref(), employee.as_ref());
    let ws_ctx_block = if enable_workspace_mcp {
        db_handle.lock().ok().map(|conn| {
            build_workspace_context_block(
                &conn,
                &workspace_root,
                &mcp_endpoint,
                &req.prompt,
                eff_dir_str,
                auto_context_limit,
            )
        })
    } else {
        None
    };

    let enable_workspace_mcp = enable_workspace_mcp && !partitioned;
    let prompt_text = build_combined_prompt(
        &req.prompt,
        &history,
        &files,
        employee.as_ref(),
        req.work_dir.as_deref(),
        ws_ctx_block.as_deref(),
    );
    let reply_path = stage_dir.join("reply.md");
    let log_path = stage_dir.join("run.log");
    let effective_work_dir = eff_dir_str
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .unwrap_or_else(|| stage_dir.clone());
    let image_paths: Vec<PathBuf> = files
        .iter()
        .filter(|f| f.is_image)
        .map(|f| f.abs_path.clone())
        .collect();

    let build_args_for = |td: &ToolDef| -> Vec<String> {
        let ctx_path = stage_dir.join(context::context_file_name(td));
        let _ = fs::write(&ctx_path, &prompt_text);
        let vars = context::TemplateVars {
            prompt: prompt_text.clone(),
            context_file: ctx_path.to_string_lossy().to_string(),
            output_dir: stage_dir.to_string_lossy().to_string(),
            workspace_root: workspace_root.to_string_lossy().to_string(),
            task_id: req.request_id.clone(),
            title: "快捷对话".to_string(),
            work_dir: effective_work_dir.to_string_lossy().to_string(),
        };
        let raw_args: Vec<String> = td
            .args_template
            .iter()
            .map(|arg| context::substitute(arg, &vars))
            .collect();
        runner::augment_cli_args_with_image_paths(
            &td.executable,
            raw_args,
            &workspace_root,
            &image_paths,
        )
    };

    emit_event(
        &app,
        &req.request_id,
        &session_id,
        &assistant_message_id,
        "status",
        format!("已启动 {}，正在初始化会话…", tool.name),
        Some(&engine_label),
        None,
        None,
    );

    let primary_args = build_args_for(&tool);
    let mut attempt = execute_quick_cli_attempt(
        &app,
        &stage_dir,
        &effective_work_dir,
        &reply_path,
        &log_path,
        &mcp_endpoint,
        enable_workspace_mcp,
        &tool,
        primary_args.clone(),
        &req.request_id,
        &session_id,
        &assistant_message_id,
        &engine_label,
        "主引擎",
        &mut cancel_rx,
    )
    .await;

    let mut active_tool = tool.clone();
    let mut active_label = engine_label.clone();
    let mut recovery_logs: Vec<ChatToolCallLog> = Vec::new();
    let mut tried_tools: HashSet<String> = HashSet::from([tool_key.clone()]);

    let is_attempt_success = |a: &QuickCliAttemptOutcome| -> bool {
        a.spawn_error.is_none()
            && !a.aborted
            && a.timeout_reason.is_none()
            && a.exit_code == 0
            && crate::chat_orchestrator::extract_cli_reply_opt(&reply_path, &a.stdout_lines)
                .is_some()
    };

    // 1. Claude Code 模型配置异常自愈（先去 [1m] 后缀，再回退内置 sonnet 别名）
    if !attempt.aborted
        && attempt.timeout_reason.is_none()
        && attempt.spawn_error.is_none()
        && !is_attempt_success(&attempt)
    {
        if let Some(process::CliRuntimeFailure::ModelNotFound { failed_model }) =
            process::classify_cli_runtime_failure(&attempt.stdout_lines, &attempt.stderr_lines)
        {
            if process::is_claude_cli(&tool.executable) {
                let candidates = process::claude_model_retry_candidates(failed_model.as_deref());
                if !candidates.is_empty() {
                    recovery_logs.push(ChatToolCallLog {
                        tool: tool.name.clone(),
                        summary: format!(
                            "模型配置异常（{}），触发自动自愈",
                            failed_model.as_deref().unwrap_or("unrecognized_model")
                        ),
                        status: "error".to_string(),
                    });
                    for candidate in candidates {
                        let _ = fs::remove_file(&reply_path);
                        let notice = format!(
                            "检测到 {} 模型配置异常，自动以 --model {candidate} 重试…",
                            tool.name
                        );
                        runner::append_log(&log_path, &format!("[WorkSinan] {notice}"));
                        emit_event(
                            &app,
                            &req.request_id,
                            &session_id,
                            &assistant_message_id,
                            "status",
                            notice,
                            Some(&active_label),
                            None,
                            None,
                        );
                        let retry_args =
                            process::apply_cli_model_override(&primary_args, &candidate);
                        let retry = execute_quick_cli_attempt(
                            &app,
                            &stage_dir,
                            &effective_work_dir,
                            &reply_path,
                            &log_path,
                            &mcp_endpoint,
                            enable_workspace_mcp,
                            &tool,
                            retry_args,
                            &req.request_id,
                            &session_id,
                            &assistant_message_id,
                            &active_label,
                            &format!("模型自愈:{candidate}"),
                            &mut cancel_rx,
                        )
                        .await;
                        if retry.aborted || retry.timeout_reason.is_some() {
                            attempt = retry;
                            break;
                        }
                        if is_attempt_success(&retry) {
                            recovery_logs.push(ChatToolCallLog {
                                tool: format!("{} ({candidate})", tool.name),
                                summary: "自动自愈成功".to_string(),
                                status: "ok".to_string(),
                            });
                            attempt = retry;
                            break;
                        }
                        recovery_logs.push(ChatToolCallLog {
                            tool: format!("{} ({candidate})", tool.name),
                            summary: format!("自愈重试未通过（退出码 {}）", retry.exit_code),
                            status: "error".to_string(),
                        });
                    }
                }
            }
        }
    }

    // 2. 模型/鉴权/限流/启动异常时自动切换备用 CLI 引擎接管
    if !attempt.aborted && attempt.timeout_reason.is_none() && !is_attempt_success(&attempt) {
        let recoverable = attempt.spawn_error.is_some()
            || process::classify_cli_runtime_failure(&attempt.stdout_lines, &attempt.stderr_lines)
                .is_some();
        if recoverable {
            let fallbacks = quick_chat_fallback_cli_tools(&all_tools, &tool, &tried_tools);
            if !fallbacks.is_empty() && recovery_logs.is_empty() {
                recovery_logs.push(ChatToolCallLog {
                    tool: tool.name.clone(),
                    summary: format!("主引擎异常（退出码 {}），触发自动切换", attempt.exit_code),
                    status: "error".to_string(),
                });
            }
            for (fb_key, fb_tool) in fallbacks {
                tried_tools.insert(fb_key.clone());
                let _ = fs::remove_file(&reply_path);
                let notice = format!(
                    "{} 调用异常，自动切换 {} 继续执行…",
                    tool.name, fb_tool.name
                );
                runner::append_log(&log_path, &format!("[WorkSinan] {notice}"));
                emit_event(
                    &app,
                    &req.request_id,
                    &session_id,
                    &assistant_message_id,
                    "status",
                    notice,
                    Some(&active_label),
                    None,
                    None,
                );
                let fb_args = build_args_for(&fb_tool);
                let fb_label = if employee.is_some() {
                    engine_label.clone()
                } else {
                    format!("{}（已自动切换）", fb_tool.name)
                };
                let fb_attempt = execute_quick_cli_attempt(
                    &app,
                    &stage_dir,
                    &effective_work_dir,
                    &reply_path,
                    &log_path,
                    &mcp_endpoint,
                    enable_workspace_mcp,
                    &fb_tool,
                    fb_args,
                    &req.request_id,
                    &session_id,
                    &assistant_message_id,
                    &fb_label,
                    &format!("自动降级:{fb_key}"),
                    &mut cancel_rx,
                )
                .await;
                if fb_attempt.aborted || fb_attempt.timeout_reason.is_some() {
                    attempt = fb_attempt;
                    active_tool = fb_tool;
                    active_label = fb_label;
                    break;
                }
                if is_attempt_success(&fb_attempt) {
                    recovery_logs.push(ChatToolCallLog {
                        tool: fb_tool.name.clone(),
                        summary: "备用引擎接管成功".to_string(),
                        status: "ok".to_string(),
                    });
                    attempt = fb_attempt;
                    active_tool = fb_tool;
                    active_label = fb_label;
                    break;
                }
                recovery_logs.push(ChatToolCallLog {
                    tool: fb_tool.name,
                    summary: format!("备用引擎执行失败（退出码 {}）", fb_attempt.exit_code),
                    status: "error".to_string(),
                });
            }
        }
    }

    if attempt.aborted {
        persist_assistant_outcome(
            &db_handle,
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "aborted",
            "已停止当前回复".to_string(),
            &active_label,
            recovery_logs,
            Vec::new(),
        );
        return;
    }

    let err_detail = build_cli_error_detail(&attempt.stdout_lines, &attempt.stderr_lines);

    if let Some(reason) = attempt.timeout_reason {
        let partial_reply =
            crate::chat_orchestrator::extract_cli_reply_opt(&reply_path, &attempt.stdout_lines);
        let msg = format_cli_timeout_message(
            &reason,
            partial_reply.as_deref(),
            err_detail.as_deref(),
            &log_path,
        );
        persist_assistant_outcome(
            &db_handle,
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "error",
            msg,
            &active_label,
            recovery_logs,
            Vec::new(),
        );
        return;
    }

    if let Some(spawn_err) = attempt.spawn_error {
        persist_assistant_outcome(
            &db_handle,
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "error",
            spawn_err,
            &active_label,
            recovery_logs,
            Vec::new(),
        );
        return;
    }

    let model_hint = match process::classify_cli_runtime_failure(
        &attempt.stdout_lines,
        &attempt.stderr_lines,
    ) {
        Some(process::CliRuntimeFailure::ModelNotFound { failed_model }) => {
            let model_label = failed_model
                .as_deref()
                .map(|m| format!("（`{m}`）"))
                .unwrap_or_default();
            format!(
                "\n> 排查建议：当前 CLI 选用的模型{model_label}不存在或无访问权限，请检查本机 `~/.claude/settings.json`（或 CC Switch 当前供应商配置），或在「系统设置 → tools.yaml」中显式指定可用 `--model`。"
            )
        }
        _ => String::new(),
    };

    if let Some(final_reply) =
        crate::chat_orchestrator::extract_cli_reply_opt(&reply_path, &attempt.stdout_lines)
    {
        let linked_tasks = db_handle
            .lock()
            .map(|conn| quick_task_ids(&final_reply, &conn))
            .unwrap_or_default();
        if attempt.exit_code == 0 {
            persist_assistant_outcome(
                &db_handle,
                &app,
                &req.request_id,
                &session_id,
                &assistant_message_id,
                "done",
                final_reply,
                &active_label,
                recovery_logs,
                linked_tasks,
            );
        } else {
            let suffix = match err_detail {
                Some(detail) => format!(
                    "\n\n> {} 退出码异常（{}）：\n{detail}\n> 运行日志：`{}`{model_hint}",
                    active_tool.name,
                    attempt.exit_code,
                    log_path.display()
                ),
                None => format!(
                    "\n\n> {} 退出码异常（{}），运行日志：`{}`{model_hint}",
                    active_tool.name,
                    attempt.exit_code,
                    log_path.display()
                ),
            };
            persist_assistant_outcome(
                &db_handle,
                &app,
                &req.request_id,
                &session_id,
                &assistant_message_id,
                "error",
                format!("{final_reply}{suffix}"),
                &active_label,
                recovery_logs,
                linked_tasks,
            );
        }
    } else if let Some(detail) = err_detail {
        persist_assistant_outcome(
            &db_handle,
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "error",
            format!(
                "{} 执行结束但未返回正文：\n\n```text\n{detail}\n```\n\n> 完整运行日志：`{}`{model_hint}",
                active_tool.name,
                log_path.display()
            ),
            &active_label,
            recovery_logs,
            Vec::new(),
        );
    } else if attempt.exit_code != 0 {
        persist_assistant_outcome(
            &db_handle,
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "error",
            format!(
                "{} 执行失败（退出码 {}），未输出内容\n\n> 完整运行日志：`{}`{model_hint}",
                active_tool.name,
                attempt.exit_code,
                log_path.display()
            ),
            &active_label,
            recovery_logs,
            Vec::new(),
        );
    } else {
        persist_assistant_outcome(
            &db_handle,
            &app,
            &req.request_id,
            &session_id,
            &assistant_message_id,
            "done",
            "（执行完成，未输出正文内容）".to_string(),
            &active_label,
            recovery_logs,
            Vec::new(),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn run_desktop_quick_handoff(
    app: &AppHandle,
    db_handle: &Arc<Mutex<Connection>>,
    workspace_root: &Path,
    mcp_endpoint: &str,
    auto_context_limit: usize,
    stage_dir: &Path,
    tool: &ToolDef,
    req: &QuickChatRequest,
    session_id: &str,
    assistant_message_id: &str,
    enable_workspace_mcp: bool,
    history: &[QuickChatHistoryItem],
    files: &[SavedQuickFile],
    employee: Option<&DigitalEmployee>,
    engine_label: &str,
) {
    use tauri_plugin_clipboard_manager::ClipboardExt;

    let mut scoped_employee = employee.cloned();
    if db_handle
        .lock()
        .map(|c| db::chat_topics::partitioned(&c))
        .unwrap_or(true)
    {
        if let Some(emp) = scoped_employee.as_mut() {
            emp.default_work_dir = None;
        }
    }
    let employee = scoped_employee.as_ref();
    let eff_dir_str = effective_work_dir_str(req.work_dir.as_deref(), employee);
    let ws_ctx_block = if enable_workspace_mcp {
        db_handle.lock().ok().map(|conn| {
            build_workspace_context_block(
                &conn,
                workspace_root,
                mcp_endpoint,
                &req.prompt,
                eff_dir_str,
                auto_context_limit,
            )
        })
    } else {
        None
    };

    let prompt_text = build_combined_prompt(
        &req.prompt,
        history,
        files,
        employee,
        req.work_dir.as_deref(),
        ws_ctx_block.as_deref(),
    );
    let _ = app.clipboard().write_text(&prompt_text);

    let ctx_path = stage_dir.join(context::context_file_name(tool));
    let _ = fs::write(&ctx_path, &prompt_text);

    let effective_work_dir = eff_dir_str
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .unwrap_or_else(|| stage_dir.to_path_buf());

    let vars = context::TemplateVars {
        prompt: prompt_text,
        context_file: ctx_path.to_string_lossy().to_string(),
        output_dir: stage_dir.to_string_lossy().to_string(),
        workspace_root: workspace_root.to_string_lossy().to_string(),
        task_id: req.request_id.clone(),
        title: "快捷对话".to_string(),
        work_dir: effective_work_dir.to_string_lossy().to_string(),
    };
    let args: Vec<String> = tool
        .args_template
        .iter()
        .map(|arg| context::substitute(arg, &vars))
        .collect();

    let mut cmd = runner::build_desktop_command(tool, &args);
    cmd.current_dir(&effective_work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0008);
    }

    let pid = match cmd.spawn() {
        Ok(child) => child.id(),
        Err(e) => {
            persist_assistant_outcome(
                db_handle,
                app,
                &req.request_id,
                session_id,
                assistant_message_id,
                "error",
                format!(
                    "唤起 {} 失败（{}）: {e}；完整提问已复制到剪贴板，请检查 tools.yaml 中 executable 配置或改用完整路径",
                    tool.name, tool.executable
                ),
                engine_label,
                Vec::new(),
                Vec::new(),
            );
            return;
        }
    };

    if tool.auto_paste {
        let tool_clone = tool.clone();
        let delay_ms = tool
            .auto_paste_delay_ms
            .unwrap_or(config::DEFAULT_AUTO_PASTE_DELAY_MS)
            .clamp(300, 15_000);
        let auto_submit = tool.auto_submit;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(delay_ms));
            let _ = runner::perform_auto_paste(&tool_clone, pid, auto_submit);
        });
    }

    let file_note = if files.is_empty() {
        String::new()
    } else {
        let paths = files
            .iter()
            .map(|f| format!("- `{}`", f.abs_path.display()))
            .collect::<Vec<_>>()
            .join("\n");
        format!("\n\n已暂存附件路径：\n{paths}")
    };

    let paste_hint = if tool.auto_paste {
        if tool.auto_submit {
            "应用就绪后将自动粘贴并发送（如未触发也可直接按 `⌘/Ctrl + V` 手动粘贴）。"
        } else {
            "应用就绪后将自动粘贴到输入框（如未触发也可直接按 `⌘/Ctrl + V` 手动粘贴）。"
        }
    } else {
        "直接在窗口中按 `⌘/Ctrl + V` 粘贴即可开始对话。"
    };

    persist_assistant_outcome(
        db_handle,
        app,
        &req.request_id,
        session_id,
        assistant_message_id,
        "done",
        format!(
            "已将完整提问与上下文复制到剪贴板，并正在唤起 **{}**。\n\n{paste_hint}（桌面应用无终端标准输出，已保留本次提问记录）。{file_note}",
            tool.name
        ),
        engine_label,
        Vec::new(),
        Vec::new(),
    );
}

#[derive(Debug, Clone)]
enum QuickChatTarget {
    Cloud,
    Tool(String, Box<ToolDef>),
}

fn resolve_quick_chat_target(
    tools: &HashMap<String, ToolDef>,
    req_tool_key: Option<&str>,
    employee: Option<&DigitalEmployee>,
) -> Result<QuickChatTarget, String> {
    let explicit_key = req_tool_key.map(str::trim).filter(|s| !s.is_empty());

    if explicit_key == Some(config::CLOUD_LLM_TOOL_KEY) {
        return Ok(QuickChatTarget::Cloud);
    }

    if let Some(key) = explicit_key {
        let tool = tools
            .get(key)
            .ok_or_else(|| format!("未找到工具配置：{key}"))?;
        if tool.mode.eq_ignore_ascii_case("cloud") {
            return Ok(QuickChatTarget::Cloud);
        }
        return Ok(QuickChatTarget::Tool(
            key.to_string(),
            Box::new(tool.clone()),
        ));
    }

    if let Some(emp) = employee {
        if emp.runtime_mode == "cloud_llm" {
            return Ok(QuickChatTarget::Cloud);
        }
        if let Some(key) = emp
            .tool_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if key == config::CLOUD_LLM_TOOL_KEY {
                return Ok(QuickChatTarget::Cloud);
            }
            if let Some(tool) = tools.get(key) {
                if tool.mode.eq_ignore_ascii_case("cloud") {
                    return Ok(QuickChatTarget::Cloud);
                }
                return Ok(QuickChatTarget::Tool(
                    key.to_string(),
                    Box::new(tool.clone()),
                ));
            }
        }
        for key in config::ordered_tool_keys(tools) {
            if let Some(tool) = tools.get(&key) {
                if tool.mode.eq_ignore_ascii_case("cli") {
                    return Ok(QuickChatTarget::Tool(key, Box::new(tool.clone())));
                }
            }
        }
        return Err(format!(
            "数字员工「{}」为本地 CLI 模式，但当前 tools.yaml 中没有可用的 CLI 工具",
            emp.name
        ));
    }

    Ok(QuickChatTarget::Cloud)
}

#[allow(clippy::too_many_arguments)]
pub fn launch_quick_chat(
    app: AppHandle,
    db_handle: Arc<Mutex<Connection>>,
    cfg_lock: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    cancels: Arc<Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>>,
    employee: Option<DigitalEmployee>,
    req: QuickChatRequest,
) -> Result<QuickChatLaunchResult, String> {
    if req.prompt.trim().is_empty() && req.attachments.is_empty() {
        return Err("请输入提问内容或附加图片/文件".to_string());
    }

    let bundle = cfg_lock
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();

    let target = resolve_quick_chat_target(
        &bundle.tools.tools,
        req.tool_key.as_deref(),
        employee.as_ref(),
    )?;

    let (stage_dir, files) =
        stage_quick_attachments(&bundle.workspace_root, &req.request_id, &req.attachments)?;

    let engine_label = if let Some(emp) = &employee {
        format!("@{}", emp.name)
    } else {
        match &target {
            QuickChatTarget::Cloud => "云端大模型".to_string(),
            QuickChatTarget::Tool(_, t) => t.name.clone(),
        }
    };

    let resolved_tool_key = match &target {
        QuickChatTarget::Cloud => Some(config::CLOUD_LLM_TOOL_KEY.to_string()),
        QuickChatTarget::Tool(k, _) => Some(k.clone()),
    };

    let enable_workspace_mcp = req.enable_workspace_mcp.unwrap_or(true);
    let now = db::now_string();
    let user_message_id = uuid::Uuid::new_v4().to_string();
    let assistant_message_id = uuid::Uuid::new_v4().to_string();

    let attachment_metas: Vec<QuickChatAttachmentMeta> = files
        .iter()
        .map(|f| QuickChatAttachmentMeta {
            name: f.name.clone(),
            kind: if f.is_image { "image" } else { "file" }.to_string(),
            path: Some(f.abs_path.to_string_lossy().to_string()),
        })
        .collect();

    let (session_id, effective_history) = {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        let existing_session = req
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|sid| db::get_quick_chat_session(&conn, sid).ok().flatten());

        let sid = if let Some(sess) = existing_session {
            let need_title = sess.message_count == 0
                || sess.title.trim().is_empty()
                || sess.title.trim() == "新对话";
            let patch = QuickChatSessionPatch {
                title: if need_title {
                    Some(db::make_session_title(&req.prompt, &engine_label))
                } else {
                    None
                },
                target_type: Some(if employee.is_some() {
                    "employee".to_string()
                } else {
                    "tool".to_string()
                }),
                tool_key: if employee.is_some() {
                    None
                } else {
                    resolved_tool_key.clone()
                },
                employee_id: employee.as_ref().map(|e| e.id.clone()),
                engine_label: Some(engine_label.clone()),
                work_dir: req.work_dir.clone(),
                clear_work_dir: None,
                enable_workspace_mcp: Some(enable_workspace_mcp),
            };
            let _ = db::update_quick_chat_session(&conn, &sess.id, &patch);
            sess.id
        } else {
            let new_id = uuid::Uuid::new_v4().to_string();
            let sess = QuickChatSession {
                id: new_id.clone(),
                title: db::make_session_title(&req.prompt, &engine_label),
                target_type: if employee.is_some() {
                    "employee".to_string()
                } else {
                    "tool".to_string()
                },
                tool_key: if employee.is_some() {
                    None
                } else {
                    resolved_tool_key.clone()
                },
                employee_id: employee.as_ref().map(|e| e.id.clone()),
                engine_label: engine_label.clone(),
                work_dir: req
                    .work_dir
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
                enable_workspace_mcp,
                message_count: 0,
                last_preview: String::new(),
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            db::insert_quick_chat_session(&conn, &sess)?;
            new_id
        };

        // 如果前端未传 history，自动从数据库加载该会话历史消息以支持无感续聊
        let hist = if !req.history.is_empty() {
            req.history.clone()
        } else {
            db::list_quick_chat_messages(&conn, &sid, 24)
                .unwrap_or_default()
                .into_iter()
                .filter(|m| m.status == "done" && !m.content.trim().is_empty())
                .map(|m| QuickChatHistoryItem {
                    role: m.role,
                    content: m.content,
                })
                .collect()
        };

        let user_msg = QuickChatMessage {
            id: user_message_id.clone(),
            session_id: sid.clone(),
            role: "user".to_string(),
            content: req.prompt.trim().to_string(),
            engine_label: None,
            status: "done".to_string(),
            attachments: attachment_metas,
            tool_calls_log: Vec::new(),
            linked_task_ids: Vec::new(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        db::insert_quick_chat_message(&conn, &user_msg)?;

        let assistant_placeholder = QuickChatMessage {
            id: assistant_message_id.clone(),
            session_id: sid.clone(),
            role: "assistant".to_string(),
            content: String::new(),
            engine_label: Some(engine_label.clone()),
            status: "streaming".to_string(),
            attachments: Vec::new(),
            tool_calls_log: Vec::new(),
            linked_task_ids: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        };
        db::insert_quick_chat_message(&conn, &assistant_placeholder)?;
        (sid, hist)
    };

    emit_sessions_changed(&app, &session_id);

    let (tx, rx) = tokio::sync::watch::channel(false);
    if let Ok(mut guard) = cancels.lock() {
        guard.insert(req.request_id.clone(), tx);
    }

    let req_id_cleanup = req.request_id.clone();
    let cancels_cleanup = cancels.clone();
    let host = config::sanitize_mcp_host(&bundle.tools.mcp_server.host);
    let mcp_endpoint = format!("http://{}:{}/mcp", host, bundle.tools.mcp_server.port);
    let auto_context_limit = bundle.tools.scheduler.auto_context_limit;

    let launch_result = QuickChatLaunchResult {
        session_id: session_id.clone(),
        user_message_id,
        assistant_message_id: assistant_message_id.clone(),
        engine_label: engine_label.clone(),
    };

    match target {
        QuickChatTarget::Cloud => {
            tauri::async_runtime::spawn(async move {
                run_cloud_quick_chat(
                    app,
                    db_handle,
                    cfg_lock,
                    running,
                    bundle.workspace_root,
                    req,
                    session_id,
                    assistant_message_id,
                    enable_workspace_mcp,
                    effective_history,
                    files,
                    employee,
                    engine_label,
                    rx,
                )
                .await;
                if let Ok(mut guard) = cancels_cleanup.lock() {
                    guard.remove(&req_id_cleanup);
                }
            });
        }
        QuickChatTarget::Tool(tool_key, tool) if tool.mode.eq_ignore_ascii_case("cli") => {
            let all_tools = bundle.tools.tools.clone();
            tauri::async_runtime::spawn(async move {
                run_cli_quick_chat(
                    app,
                    db_handle,
                    bundle.workspace_root,
                    mcp_endpoint,
                    auto_context_limit,
                    stage_dir,
                    tool_key,
                    *tool,
                    all_tools,
                    req,
                    session_id,
                    assistant_message_id,
                    enable_workspace_mcp,
                    effective_history,
                    files,
                    employee,
                    engine_label,
                    rx,
                )
                .await;
                if let Ok(mut guard) = cancels_cleanup.lock() {
                    guard.remove(&req_id_cleanup);
                }
            });
        }
        QuickChatTarget::Tool(_, tool) => {
            run_desktop_quick_handoff(
                &app,
                &db_handle,
                &bundle.workspace_root,
                &mcp_endpoint,
                auto_context_limit,
                &stage_dir,
                &tool,
                &req,
                &session_id,
                &assistant_message_id,
                enable_workspace_mcp,
                &effective_history,
                &files,
                employee.as_ref(),
                &engine_label,
            );
            if let Ok(mut guard) = cancels.lock() {
                guard.remove(&req.request_id);
            }
        }
    }

    Ok(launch_result)
}

pub fn abort_quick_chat(
    cancels: &Arc<Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>>,
    request_id: &str,
) -> bool {
    if let Ok(mut guard) = cancels.lock() {
        if let Some(tx) = guard.remove(request_id) {
            let _ = tx.send(true);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::EmployeeSkill;

    fn sample_tool(name: &str, mode: &str, exe: &str) -> ToolDef {
        ToolDef {
            name: name.to_string(),
            mode: mode.to_string(),
            executable: exe.to_string(),
            args_template: vec![],
            context_file: None,
            quota: None,
            mcp_enabled: false,
            auto_paste: false,
            auto_submit: false,
            auto_paste_delay_ms: None,
            mcp_short_prompt: false,
            usage_format: None,
            usage_aggregate: None,
            fallback_tools: vec![],
            timeout_seconds: None,
        }
    }

    fn sample_employee(runtime_mode: &str, tool_key: Option<&str>) -> DigitalEmployee {
        DigitalEmployee {
            id: "emp-1".to_string(),
            name: "Jase".to_string(),
            handle: "Jase".to_string(),
            role: "AI 开发工程师".to_string(),
            avatar_color: "indigo".to_string(),
            bio: "全栈研发".to_string(),
            persona_prompt: "严谨的 Rust 工程师".to_string(),
            skills: vec![EmployeeSkill {
                name: "代码重构".to_string(),
                description: "最小侵入修改".to_string(),
                instructions: "改完运行 cargo test".to_string(),
            }],
            runtime_mode: runtime_mode.to_string(),
            tool_key: tool_key.map(ToString::to_string),
            default_work_dir: Some("/tmp/default-repo".to_string()),
            default_verify_cmd: None,
            permission_level: "full_local".to_string(),
            allowed_mcp_tools: vec!["*".to_string()],
            profile: Default::default(),
            enabled: true,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn resolve_quick_chat_target_falls_back_to_cli_for_cli_employee_without_tool_key() {
        let mut tools = HashMap::new();
        tools.insert(
            "codex_cli".to_string(),
            sample_tool("Codex CLI", "cli", "codex"),
        );
        tools.insert(
            "cursor_desktop".to_string(),
            sample_tool("Cursor", "desktop", "cursor"),
        );

        let emp_no_tool = sample_employee("cli_agent", None);
        match resolve_quick_chat_target(&tools, None, Some(&emp_no_tool)).unwrap() {
            QuickChatTarget::Tool(_, t) => assert_eq!(t.name, "Codex CLI"),
            QuickChatTarget::Cloud => panic!("cli_agent 员工不应静默回退到云端大模型"),
        }

        let emp_stale = sample_employee("cli_agent", Some("removed_cli"));
        match resolve_quick_chat_target(&tools, None, Some(&emp_stale)).unwrap() {
            QuickChatTarget::Tool(_, t) => assert_eq!(t.name, "Codex CLI"),
            QuickChatTarget::Cloud => panic!("应回退到可用 CLI 工具"),
        }

        let mut desktop_only = HashMap::new();
        desktop_only.insert(
            "cursor_desktop".to_string(),
            sample_tool("Cursor", "desktop", "cursor"),
        );
        assert!(resolve_quick_chat_target(&desktop_only, None, Some(&emp_no_tool)).is_err());

        let emp_cloud = sample_employee("cloud_llm", None);
        assert!(matches!(
            resolve_quick_chat_target(&tools, None, Some(&emp_cloud)).unwrap(),
            QuickChatTarget::Cloud
        ));
    }

    #[test]
    fn build_combined_prompt_includes_employee_skills_and_default_work_dir() {
        let emp = sample_employee("cli_agent", Some("codex_cli"));
        let prompt = build_combined_prompt("帮我看下报错", &[], &[], Some(&emp), None, None);
        assert!(prompt.contains("严谨的 Rust 工程师"));
        assert!(prompt.contains("代码重构"));
        assert!(prompt.contains("改完运行 cargo test"));
        assert!(prompt.contains("/tmp/default-repo"));
    }

    #[test]
    fn build_workspace_context_block_recalls_recent_meetings_and_mcp_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let meetings_dir = dir.path().join("data").join("meetings");
        fs::create_dir_all(&meetings_dir).unwrap();
        let rel = "meetings/2026-12-11-vn.md";
        fs::write(
            dir.path().join("data").join(rel),
            "# 越南提效工具使用说明\n\n讨论了异常处理规则与替票冲减逻辑。",
        )
        .unwrap();

        let conn = db::init(&dir.path().join("ws.db")).unwrap();
        db::upsert_document(
            &conn,
            "meeting",
            rel,
            "越南提效工具使用说明",
            "会议纪要",
            "讨论了异常处理规则",
            "讨论了异常处理规则与替票冲减逻辑。",
            "2026-12-11 14:15:00",
        )
        .unwrap();

        let block = build_workspace_context_block(
            &conn,
            dir.path(),
            "http://127.0.0.1:18765/mcp",
            "帮我查下最近的会议纪要是什么时候，讲了什么内容",
            Some("/tmp/demo-proj"),
            3,
        );
        assert!(block.contains("http://127.0.0.1:18765/mcp"));
        assert!(block.contains("/tmp/demo-proj"));
        assert!(block.contains("越南提效工具使用说明"));
        assert!(block.contains("替票冲减逻辑"));
        assert!(block.contains("update_app_appearance"));
    }

    #[test]
    fn build_cloud_system_prompt_mentions_mcp_tools_when_enabled() {
        let p_on = build_cloud_system_prompt(None, true, Path::new("/tmp/ws"), Some("/tmp/repo"));
        assert!(p_on.contains("list_workspace_docs"));
        assert!(p_on.contains("create_subtask"));
        assert!(p_on.contains("update_app_appearance"));
        assert!(p_on.contains("/tmp/repo"));

        let p_off = build_cloud_system_prompt(None, false, Path::new("/tmp/ws"), None);
        assert!(!p_off.contains("list_workspace_docs"));
    }

    #[test]
    fn augment_quick_chat_mcp_args_mounts_claude_mcp_config_when_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let (args, mounted) = augment_quick_chat_mcp_args(
            "/usr/local/bin/claude",
            vec!["-p".to_string(), "hello".to_string()],
            dir.path(),
            "http://127.0.0.1:18765/mcp",
            true,
        );
        let cfg_path = mounted.expect("should write mcp_config.json for claude");
        assert!(cfg_path.exists());
        assert!(args.iter().any(|a| a == "--mcp-config"));
        assert!(args
            .iter()
            .any(|a| a == cfg_path.to_string_lossy().as_ref()));
        let raw = fs::read_to_string(&cfg_path).unwrap();
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            parsed["mcpServers"]["worksinan"]["url"],
            "http://127.0.0.1:18765/mcp"
        );

        let (args_off, mounted_off) = augment_quick_chat_mcp_args(
            "claude",
            vec!["-p".to_string()],
            dir.path(),
            "http://127.0.0.1:18765/mcp",
            false,
        );
        assert!(mounted_off.is_none());
        assert_eq!(args_off, vec!["-p".to_string()]);

        let (args_codex, mounted_codex) = augment_quick_chat_mcp_args(
            "codex",
            vec!["exec".to_string()],
            dir.path(),
            "http://127.0.0.1:18765/mcp",
            true,
        );
        assert!(mounted_codex.is_none());
        assert_eq!(args_codex, vec!["exec".to_string()]);
    }

    #[test]
    fn format_cli_timeout_message_preserves_partial_reply_and_log_path() {
        let msg = format_cli_timeout_message(
            "Claude Code 执行超过 360 秒未完成，已自动超时中止",
            Some("已找到配置路径，正在准备切换主题。"),
            Some("rate limit warning"),
            Path::new("/tmp/run.log"),
        );
        assert!(msg.contains("超过 360 秒"));
        assert!(msg.contains("超时前已输出的部分内容"));
        assert!(msg.contains("已找到配置路径，正在准备切换主题。"));
        assert!(msg.contains("rate limit warning"));
        assert!(msg.contains("/tmp/run.log"));
    }

    #[test]
    fn resolve_quick_chat_cli_timeout_applies_default_and_upper_bound() {
        assert_eq!(
            resolve_quick_chat_cli_timeout_secs(None),
            QUICK_CHAT_CLI_DEFAULT_TIMEOUT_SECS
        );
        assert_eq!(
            resolve_quick_chat_cli_timeout_secs(Some(0)),
            QUICK_CHAT_CLI_DEFAULT_TIMEOUT_SECS
        );
        assert_eq!(resolve_quick_chat_cli_timeout_secs(Some(90)), 90);
        assert_eq!(
            resolve_quick_chat_cli_timeout_secs(Some(1800)),
            QUICK_CHAT_CLI_MAX_TIMEOUT_SECS
        );
    }

    #[test]
    fn agy_quota_error_reports_actual_model_and_reset_once() {
        let stdout = [r#"{"event":"init","init":{"model":"gemini-pro-orchestrator"}}"#.into()];
        let stderr = [
            "error: Individual quota reached.".into(),
            r#"AGY_ERROR: {"short_error":"RESOURCE_EXHAUSTED (code 429): Individual quota reached. Resets in 16h43m21s."}"#.into(),
        ];
        let detail = build_cli_error_detail(&stdout, &stderr).unwrap();
        assert!(detail.contains("gemini-pro-orchestrator"));
        assert!(detail.contains("16h43m21s"));
        assert!(!detail.contains("AGY_ERROR"));
        assert!(!detail.contains("Individual quota"));
        let no_model = [r#"{"event":"init","init":{"tools":[]}}"#.into()];
        let detail = build_cli_error_detail(&no_model, &stderr).unwrap();
        assert!(detail.contains("CLI 未返回模型名"));
        assert!(detail.contains("16h43m21s"));
        assert!(build_cli_error_detail(&[], &["AGY_ERROR: invalid".into()])
            .unwrap()
            .contains("invalid"));
    }

    #[test]
    fn build_cli_error_detail_prefers_json_error_and_drops_benign_stdin_notice() {
        let stdout = vec![
            r#"{"type":"error","message":"Reconnecting... 1/2 (Selected model is at capacity.)"}"#
                .to_string(),
        ];
        let stderr = vec!["Reading additional input from stdin...".to_string()];
        let detail = build_cli_error_detail(&stdout, &stderr).unwrap();
        assert!(detail.contains("Selected model is at capacity"));
        assert!(!detail.contains("Reading additional input from stdin"));

        assert!(build_cli_error_detail(&[], &stderr).is_none());
    }
}
