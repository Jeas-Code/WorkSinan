//! 悬浮助手直连 AI 快捷对话引擎：
//! 不创建任务表待办，直接向选定的 AI CLI、云端大模型、桌面 AI 应用或数字员工发起多轮对话，
//! 并将流式输出或最终结果通过 `quick-chat-event` 实时推送回悬浮窗。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::attachments::{self, AttachmentInput};
use crate::config::{self, ConfigBundle, ToolDef};
use crate::db::DigitalEmployee;
use crate::runner::{self, context, process};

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
    #[serde(default)]
    pub history: Vec<QuickChatHistoryItem>,
    #[serde(default)]
    pub attachments: Vec<AttachmentInput>,
    pub work_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct QuickChatEvent {
    request_id: String,
    kind: String,
    content: String,
    engine_label: Option<String>,
}

fn emit_event(app: &AppHandle, request_id: &str, kind: &str, content: String, label: Option<&str>) {
    let _ = app.emit(
        "quick-chat-event",
        QuickChatEvent {
            request_id: request_id.to_string(),
            kind: kind.to_string(),
            content,
            engine_label: label.map(ToString::to_string),
        },
    );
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

fn build_combined_prompt(
    prompt: &str,
    history: &[QuickChatHistoryItem],
    files: &[SavedQuickFile],
    employee: Option<&DigitalEmployee>,
    work_dir: Option<&str>,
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

async fn run_cloud_quick_chat(
    app: AppHandle,
    workspace_root: PathBuf,
    req: QuickChatRequest,
    files: Vec<SavedQuickFile>,
    employee: Option<DigitalEmployee>,
    engine_label: String,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
) {
    let cfg = crate::cloud_llm::load_config(&workspace_root);
    if !cfg.is_chat_ready() {
        emit_event(
            &app,
            &req.request_id,
            "error",
            "尚未配置云端大模型（请前往主窗口「系统设置 → 云端大模型」填写服务地址、模型与密钥）"
                .to_string(),
            Some(&engine_label),
        );
        return;
    }

    let system_prompt = employee
        .as_ref()
        .map(build_employee_prompt_block)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            "你是 WorkSinan 桌面快捷 AI 助手。请直接、清晰、有条理地回答用户问题，必要时给出可执行步骤或代码。"
                .to_string()
        });

    let mut messages: Vec<Value> = vec![json!({
        "role": "system",
        "content": system_prompt
    })];
    for item in req
        .history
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
    if let Some(dir) = effective_work_dir_str(req.work_dir.as_deref(), employee.as_ref()) {
        text_body.push_str(&format!("\n\n[关联目录] {dir}"));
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

    let mut multimodal_messages = messages.clone();
    if image_parts.is_empty() {
        multimodal_messages.push(json!({ "role": "user", "content": text_body }));
    } else {
        let mut content_arr = vec![json!({ "type": "text", "text": text_body.clone() })];
        content_arr.extend(image_parts);
        multimodal_messages.push(json!({ "role": "user", "content": content_arr }));
    }

    let base = cfg.base_url.trim_end_matches('/');
    let url = if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };

    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            emit_event(
                &app,
                &req.request_id,
                "error",
                format!("初始化 HTTP 客户端失败: {e}"),
                Some(&engine_label),
            );
            return;
        }
    };

    let send_fut = async {
        let resp = client
            .post(&url)
            .bearer_auth(cfg.api_key.trim())
            .json(&json!({
                "model": cfg.model.trim(),
                "messages": multimodal_messages,
                "temperature": 0.4
            }))
            .send()
            .await
            .map_err(|e| format!("请求云端模型失败: {e}"))?;

        let status = resp.status();
        let body_text = resp.text().await.unwrap_or_default();

        // 若模型不支持多模态图片返回 400/422，自动降级为纯文本重试
        if (status.as_u16() == 400 || status.as_u16() == 422) && !files.is_empty() {
            let mut fallback_msgs = messages;
            fallback_msgs.push(json!({ "role": "user", "content": text_body }));
            let retry = client
                .post(&url)
                .bearer_auth(cfg.api_key.trim())
                .json(&json!({
                    "model": cfg.model.trim(),
                    "messages": fallback_msgs,
                    "temperature": 0.4
                }))
                .send()
                .await
                .map_err(|e| format!("降级请求失败: {e}"))?;
            let retry_status = retry.status();
            let retry_text = retry.text().await.unwrap_or_default();
            if !retry_status.is_success() {
                return Err(format!("云端模型返回 HTTP {retry_status}: {retry_text}"));
            }
            let parsed: Value =
                serde_json::from_str(&retry_text).map_err(|e| format!("解析模型响应失败: {e}"))?;
            return parsed
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .ok_or_else(|| "模型未返回有效回复内容".to_string());
        }

        if !status.is_success() {
            return Err(format!("云端模型返回 HTTP {status}: {body_text}"));
        }
        let parsed: Value =
            serde_json::from_str(&body_text).map_err(|e| format!("解析模型响应失败: {e}"))?;
        parsed
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .ok_or_else(|| "模型未返回有效回复内容".to_string())
    };

    tokio::select! {
        _ = cancel_rx.changed() => {
            emit_event(&app, &req.request_id, "aborted", "已停止生成".to_string(), Some(&engine_label));
        }
        res = send_fut => {
            match res {
                Ok(reply) => emit_event(&app, &req.request_id, "done", reply, Some(&engine_label)),
                Err(err) => emit_event(&app, &req.request_id, "error", err, Some(&engine_label)),
            }
        }
    }
}

const QUICK_CHAT_CLI_DEFAULT_TIMEOUT_SECS: u64 = 180;
const QUICK_CHAT_CLI_MAX_TIMEOUT_SECS: u64 = 600;
const QUICK_CHAT_CLI_IDLE_TIMEOUT_SECS: u64 = 120;
const QUICK_CHAT_CLI_TERMINAL_GRACE_SECS: u64 = 5;

fn resolve_quick_chat_cli_timeout_secs(tool_timeout: Option<u64>) -> u64 {
    match tool_timeout {
        Some(secs) if secs > 0 => secs.min(QUICK_CHAT_CLI_MAX_TIMEOUT_SECS),
        _ => QUICK_CHAT_CLI_DEFAULT_TIMEOUT_SECS,
    }
}

fn build_cli_error_detail(stdout_lines: &[String], stderr_lines: &[String]) -> Option<String> {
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

#[allow(clippy::too_many_arguments)]
async fn run_cli_quick_chat(
    app: AppHandle,
    workspace_root: PathBuf,
    stage_dir: PathBuf,
    tool: ToolDef,
    req: QuickChatRequest,
    files: Vec<SavedQuickFile>,
    employee: Option<DigitalEmployee>,
    engine_label: String,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
) {
    let prompt_text = build_combined_prompt(
        &req.prompt,
        &req.history,
        &files,
        employee.as_ref(),
        req.work_dir.as_deref(),
    );
    let reply_path = stage_dir.join("reply.md");
    let log_path = stage_dir.join("run.log");
    let ctx_path = stage_dir.join(context::context_file_name(&tool));
    let _ = fs::write(&ctx_path, &prompt_text);

    let effective_work_dir = effective_work_dir_str(req.work_dir.as_deref(), employee.as_ref())
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .unwrap_or_else(|| stage_dir.clone());

    let vars = context::TemplateVars {
        prompt: prompt_text,
        context_file: ctx_path.to_string_lossy().to_string(),
        output_dir: stage_dir.to_string_lossy().to_string(),
        workspace_root: workspace_root.to_string_lossy().to_string(),
        task_id: req.request_id.clone(),
        title: "快捷对话".to_string(),
        work_dir: effective_work_dir.to_string_lossy().to_string(),
    };

    let raw_args: Vec<String> = tool
        .args_template
        .iter()
        .map(|arg| context::substitute(arg, &vars))
        .collect();
    let image_paths: Vec<PathBuf> = files
        .iter()
        .filter(|f| f.is_image)
        .map(|f| f.abs_path.clone())
        .collect();
    let args = runner::augment_cli_args_with_image_paths(
        &tool.executable,
        raw_args,
        &workspace_root,
        &image_paths,
    );

    let total_timeout_secs = resolve_quick_chat_cli_timeout_secs(tool.timeout_seconds);
    let idle_timeout_secs = QUICK_CHAT_CLI_IDLE_TIMEOUT_SECS.min(total_timeout_secs);
    runner::append_log(
        &log_path,
        &format!(
            "========== {} | 快捷对话 | 工具: {} ({}) | 工作目录: {} | 超时: {}s (静默 {}s) ==========",
            crate::db::now_string(),
            tool.name,
            tool.executable,
            effective_work_dir.display(),
            total_timeout_secs,
            idle_timeout_secs
        ),
    );

    emit_event(
        &app,
        &req.request_id,
        "status",
        format!("已启动 {}，正在初始化会话…", tool.name),
        Some(&engine_label),
    );

    let mut cmd = process::build_cli_command(&tool, &args);
    cmd.current_dir(&effective_work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            runner::append_log(&log_path, &format!("[WorkSinan] 启动失败: {e}"));
            emit_event(
                &app,
                &req.request_id,
                "error",
                format!("启动 {} 失败: {e}", tool.name),
                Some(&engine_label),
            );
            return;
        }
    };

    let pid = child.id().unwrap_or(0);
    runner::append_log(&log_path, &format!("[WorkSinan] 子进程 PID: {pid}"));
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let stdout_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let stderr_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let last_activity = Arc::new(Mutex::new(Instant::now()));
    let (terminal_tx, mut terminal_rx) = tokio::sync::watch::channel(false);

    let out_buf = stdout_lines.clone();
    let app_out = app.clone();
    let req_id_out = req.request_id.clone();
    let label_out = engine_label.clone();
    let reply_path_out = reply_path.clone();
    let log_path_out = log_path.clone();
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
                        emit_event(&app_out, &req_id_out, "chunk", preview, Some(&label_out));
                        continue;
                    }
                }
                if let Some(chunk) = crate::chat_orchestrator::format_cli_stream_chunk(&line, false)
                {
                    emit_event(
                        &app_out,
                        &req_id_out,
                        "status",
                        chunk.line,
                        Some(&label_out),
                    );
                }
            }
        }
    });

    let err_buf = stderr_lines.clone();
    let app_err = app.clone();
    let req_id_err = req.request_id.clone();
    let label_err = engine_label.clone();
    let log_path_err = log_path.clone();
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
                            "status",
                            chunk.line,
                            Some(&label_err),
                        );
                    }
                }
            }
        }
    });

    let started = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_secs(2));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut aborted = false;
    let mut timeout_reason: Option<String> = None;
    let mut exit_code: i32 = -1;
    let mut terminal_open = true;

    loop {
        tokio::select! {
            _ = cancel_rx.changed() => {
                aborted = true;
                runner::append_log(&log_path, "[WorkSinan] 收到停止生成指令，正在回收子进程组…");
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
                        &log_path,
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
                                &log_path,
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
                    runner::append_log(&log_path, &format!("[WorkSinan] {reason}"));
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
                    runner::append_log(&log_path, &format!("[WorkSinan] {reason}"));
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

    let _ = tokio::time::timeout(Duration::from_secs(2), out_task).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), err_task).await;

    runner::append_log(
        &log_path,
        &format!(
            "[WorkSinan] 快捷对话结束：exit_code={exit_code}, aborted={aborted}, timed_out={}, elapsed={}s",
            timeout_reason.is_some(),
            started.elapsed().as_secs()
        ),
    );

    if aborted {
        emit_event(
            &app,
            &req.request_id,
            "aborted",
            "已停止当前回复".to_string(),
            Some(&engine_label),
        );
        return;
    }

    let out_snapshot = stdout_lines.lock().map(|g| g.clone()).unwrap_or_default();
    let err_snapshot = stderr_lines.lock().map(|g| g.clone()).unwrap_or_default();
    let err_detail = build_cli_error_detail(&out_snapshot, &err_snapshot);

    if let Some(reason) = timeout_reason {
        let mut msg = reason;
        if let Some(detail) = err_detail {
            msg.push_str(&format!(
                "\n\n最近错误 / 状态输出：\n```text\n{detail}\n```"
            ));
        }
        msg.push_str(&format!("\n\n> 完整运行日志：`{}`", log_path.display()));
        emit_event(&app, &req.request_id, "error", msg, Some(&engine_label));
        return;
    }

    if let Some(final_reply) =
        crate::chat_orchestrator::extract_cli_reply_opt(&reply_path, &out_snapshot)
    {
        if exit_code == 0 {
            emit_event(
                &app,
                &req.request_id,
                "done",
                final_reply,
                Some(&engine_label),
            );
        } else {
            let suffix = match err_detail {
                Some(detail) => format!(
                    "\n\n> {} 退出码异常（{exit_code}）：\n{detail}\n> 运行日志：`{}`",
                    tool.name,
                    log_path.display()
                ),
                None => format!(
                    "\n\n> {} 退出码异常（{exit_code}），运行日志：`{}`",
                    tool.name,
                    log_path.display()
                ),
            };
            emit_event(
                &app,
                &req.request_id,
                "error",
                format!("{final_reply}{suffix}"),
                Some(&engine_label),
            );
        }
    } else if let Some(detail) = err_detail {
        emit_event(
            &app,
            &req.request_id,
            "error",
            format!(
                "{} 执行结束但未返回正文：\n\n```text\n{detail}\n```\n\n> 完整运行日志：`{}`",
                tool.name,
                log_path.display()
            ),
            Some(&engine_label),
        );
    } else if exit_code != 0 {
        emit_event(
            &app,
            &req.request_id,
            "error",
            format!(
                "{} 执行失败（退出码 {exit_code}），未输出内容\n\n> 完整运行日志：`{}`",
                tool.name,
                log_path.display()
            ),
            Some(&engine_label),
        );
    } else {
        emit_event(
            &app,
            &req.request_id,
            "done",
            "（执行完成，未输出正文内容）".to_string(),
            Some(&engine_label),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn run_desktop_quick_handoff(
    app: &AppHandle,
    workspace_root: &Path,
    stage_dir: &Path,
    tool: &ToolDef,
    req: &QuickChatRequest,
    files: &[SavedQuickFile],
    employee: Option<&DigitalEmployee>,
    engine_label: &str,
) {
    use tauri_plugin_clipboard_manager::ClipboardExt;

    let prompt_text = build_combined_prompt(
        &req.prompt,
        &req.history,
        files,
        employee,
        req.work_dir.as_deref(),
    );
    let _ = app.clipboard().write_text(&prompt_text);

    let ctx_path = stage_dir.join(context::context_file_name(tool));
    let _ = fs::write(&ctx_path, &prompt_text);

    let effective_work_dir = effective_work_dir_str(req.work_dir.as_deref(), employee)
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
            emit_event(
                app,
                &req.request_id,
                "error",
                format!(
                    "唤起 {} 失败（{}）: {e}；完整提问已复制到剪贴板，请检查 tools.yaml 中 executable 配置或改用完整路径",
                    tool.name, tool.executable
                ),
                Some(engine_label),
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

    emit_event(
        app,
        &req.request_id,
        "done",
        format!(
            "已将完整提问与上下文复制到剪贴板，并正在唤起 **{}**。\n\n{paste_hint}（桌面应用无终端标准输出，因此不产生待办记录）。{file_note}",
            tool.name
        ),
        Some(engine_label),
    );
}

#[derive(Debug, Clone)]
enum QuickChatTarget {
    Cloud,
    Tool(Box<ToolDef>),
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
        return Ok(QuickChatTarget::Tool(Box::new(tool.clone())));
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
                return Ok(QuickChatTarget::Tool(Box::new(tool.clone())));
            }
        }
        for key in config::ordered_tool_keys(tools) {
            if let Some(tool) = tools.get(&key) {
                if tool.mode.eq_ignore_ascii_case("cli") {
                    return Ok(QuickChatTarget::Tool(Box::new(tool.clone())));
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

pub fn launch_quick_chat(
    app: AppHandle,
    bundle: ConfigBundle,
    cancels: Arc<Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>>,
    employee: Option<DigitalEmployee>,
    req: QuickChatRequest,
) -> Result<(), String> {
    if req.prompt.trim().is_empty() && req.attachments.is_empty() {
        return Err("请输入提问内容或附加图片/文件".to_string());
    }

    let target = resolve_quick_chat_target(
        &bundle.tools.tools,
        req.tool_key.as_deref(),
        employee.as_ref(),
    )?;

    let (stage_dir, files) =
        stage_quick_attachments(&bundle.workspace_root, &req.request_id, &req.attachments)?;

    let (tx, rx) = tokio::sync::watch::channel(false);
    if let Ok(mut guard) = cancels.lock() {
        guard.insert(req.request_id.clone(), tx);
    }

    let engine_label = if let Some(emp) = &employee {
        format!("@{}", emp.name)
    } else {
        match &target {
            QuickChatTarget::Cloud => "云端大模型".to_string(),
            QuickChatTarget::Tool(t) => t.name.clone(),
        }
    };

    let req_id_cleanup = req.request_id.clone();
    let cancels_cleanup = cancels.clone();

    match target {
        QuickChatTarget::Cloud => {
            tauri::async_runtime::spawn(async move {
                run_cloud_quick_chat(
                    app,
                    bundle.workspace_root,
                    req,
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
        QuickChatTarget::Tool(tool) if tool.mode.eq_ignore_ascii_case("cli") => {
            tauri::async_runtime::spawn(async move {
                run_cli_quick_chat(
                    app,
                    bundle.workspace_root,
                    stage_dir,
                    *tool,
                    req,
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
        QuickChatTarget::Tool(tool) => {
            run_desktop_quick_handoff(
                &app,
                &bundle.workspace_root,
                &stage_dir,
                &tool,
                &req,
                &files,
                employee.as_ref(),
                &engine_label,
            );
            if let Ok(mut guard) = cancels.lock() {
                guard.remove(&req.request_id);
            }
        }
    }

    Ok(())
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

        // cli_agent 员工未显式绑定 tool_key 时应回退到可用 CLI 工具，而非误走云端大模型
        let emp_no_tool = sample_employee("cli_agent", None);
        match resolve_quick_chat_target(&tools, None, Some(&emp_no_tool)).unwrap() {
            QuickChatTarget::Tool(t) => assert_eq!(t.name, "Codex CLI"),
            QuickChatTarget::Cloud => panic!("cli_agent 员工不应静默回退到云端大模型"),
        }

        // cli_agent 员工绑定的工具不存在但仍有其他 CLI 时应回退到可用 CLI
        let emp_stale = sample_employee("cli_agent", Some("removed_cli"));
        match resolve_quick_chat_target(&tools, None, Some(&emp_stale)).unwrap() {
            QuickChatTarget::Tool(t) => assert_eq!(t.name, "Codex CLI"),
            QuickChatTarget::Cloud => panic!("应回退到可用 CLI 工具"),
        }

        // 没有任何 CLI 工具时应明确报错，而不是悄悄走云端大模型
        let mut desktop_only = HashMap::new();
        desktop_only.insert(
            "cursor_desktop".to_string(),
            sample_tool("Cursor", "desktop", "cursor"),
        );
        assert!(resolve_quick_chat_target(&desktop_only, None, Some(&emp_no_tool)).is_err());

        // cloud_llm 模式员工应路由到云端大模型
        let emp_cloud = sample_employee("cloud_llm", None);
        assert!(matches!(
            resolve_quick_chat_target(&tools, None, Some(&emp_cloud)).unwrap(),
            QuickChatTarget::Cloud
        ));
    }

    #[test]
    fn build_combined_prompt_includes_employee_skills_and_default_work_dir() {
        let emp = sample_employee("cli_agent", Some("codex_cli"));
        let prompt = build_combined_prompt("帮我看下报错", &[], &[], Some(&emp), None);
        assert!(prompt.contains("严谨的 Rust 工程师"));
        assert!(prompt.contains("代码重构"));
        assert!(prompt.contains("改完运行 cargo test"));
        assert!(prompt.contains("/tmp/default-repo"));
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
