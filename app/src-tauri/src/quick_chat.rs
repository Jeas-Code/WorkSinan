//! 悬浮助手直连 AI 快捷对话引擎：
//! 不创建任务表待办，直接向选定的 AI CLI、云端大模型、桌面 AI 应用或数字员工发起多轮对话，
//! 并将流式输出或最终结果通过 `quick-chat-event` 实时推送回悬浮窗。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::attachments::{self, AttachmentInput};
use crate::config::{ConfigBundle, ToolDef};
use crate::db::DigitalEmployee;
use crate::runner::{context, process};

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

fn build_combined_prompt(
    prompt: &str,
    history: &[QuickChatHistoryItem],
    files: &[SavedQuickFile],
    employee: Option<&DigitalEmployee>,
    work_dir: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(emp) = employee {
        let persona = emp.persona_prompt.trim();
        if !persona.is_empty() {
            parts.push(format!("【角色设定：{}】\n{}", emp.name, persona));
        }
    }
    if let Some(dir) = work_dir.map(str::trim).filter(|s| !s.is_empty()) {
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
        .map(|e| e.persona_prompt.trim().to_string())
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
    if let Some(dir) = req
        .work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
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
    let ctx_path = stage_dir.join(context::context_file_name(&tool));
    let _ = fs::write(&ctx_path, &prompt_text);

    let effective_work_dir = req
        .work_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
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
    let args = process::normalize_cli_args(&tool.executable, &raw_args);

    let mut cmd = process::build_cli_command(&tool, &args);
    cmd.current_dir(&effective_work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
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
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let stdout_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let stderr_lines = Arc::new(Mutex::new(Vec::<String>::new()));

    let out_buf = stdout_lines.clone();
    let app_out = app.clone();
    let req_id_out = req.request_id.clone();
    let label_out = engine_label.clone();
    let reply_path_out = reply_path.clone();
    let out_task = tokio::spawn(async move {
        if let Some(pipe) = stdout {
            let mut reader = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let preview_opt = {
                    let mut guard = out_buf.lock().unwrap_or_else(|e| e.into_inner());
                    guard.push(line);
                    crate::chat_orchestrator::extract_cli_reply_opt(&reply_path_out, &guard)
                };
                if let Some(preview) = preview_opt {
                    emit_event(&app_out, &req_id_out, "chunk", preview, Some(&label_out));
                }
            }
        }
    });

    let err_buf = stderr_lines.clone();
    let err_task = tokio::spawn(async move {
        if let Some(pipe) = stderr {
            let mut reader = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let mut guard = err_buf.lock().unwrap_or_else(|e| e.into_inner());
                guard.push(line);
            }
        }
    });

    let aborted = tokio::select! {
        _ = cancel_rx.changed() => {
            if pid > 0 {
                let _ = process::stop_child_process(&mut child, pid).await;
            } else {
                let _ = child.kill().await;
            }
            true
        }
        _ = child.wait() => {
            false
        }
    };

    let _ = tokio::time::timeout(Duration::from_secs(2), out_task).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), err_task).await;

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

    if let Some(final_reply) =
        crate::chat_orchestrator::extract_cli_reply_opt(&reply_path, &out_snapshot)
    {
        emit_event(
            &app,
            &req.request_id,
            "done",
            final_reply,
            Some(&engine_label),
        );
    } else if !err_snapshot.is_empty() {
        let tail = err_snapshot
            .iter()
            .rev()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        emit_event(
            &app,
            &req.request_id,
            "error",
            format!("{} 执行结束但未返回正文：\n{tail}", tool.name),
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

fn run_desktop_quick_handoff(
    app: &AppHandle,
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

    // 尝试唤起目标桌面 AI 应用
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if let Some(bundle) = process::find_macos_app(&tool.executable)
            .or_else(|| process::find_macos_app(&tool.name))
        {
            cmd.arg(bundle);
        } else {
            cmd.args(["-a", &tool.executable]);
        }
        if let Some(dir) = req
            .work_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            cmd.arg(dir);
        }
        let _ = cmd.spawn();
    }

    #[cfg(target_os = "windows")]
    {
        let mut cmd = std::process::Command::new("cmd");
        cmd.args(["/C", "start", "", &tool.executable]);
        let _ = cmd.spawn();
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

    emit_event(
        app,
        &req.request_id,
        "done",
        format!(
            "已将完整提问与上下文复制到剪贴板，并正在唤起 **{}**。\n\n直接在 {} 窗口中按 `⌘/Ctrl + V` 粘贴即可开始对话（桌面应用无终端标准输出，因此不产生待办记录）。{file_note}",
            tool.name, tool.name
        ),
        Some(engine_label),
    );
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

    let (stage_dir, files) =
        stage_quick_attachments(&bundle.workspace_root, &req.request_id, &req.attachments)?;

    let (tx, rx) = tokio::sync::watch::channel(false);
    if let Ok(mut guard) = cancels.lock() {
        guard.insert(req.request_id.clone(), tx);
    }

    let effective_tool_key = req
        .tool_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| employee.as_ref().and_then(|e| e.tool_key.clone()));

    let use_cloud = effective_tool_key.as_deref() == Some("cloud_llm")
        || employee
            .as_ref()
            .map(|e| e.runtime_mode == "cloud_llm")
            .unwrap_or(false)
        || effective_tool_key
            .as_deref()
            .and_then(|k| bundle.tools.tools.get(k))
            .map(|t| t.mode.eq_ignore_ascii_case("cloud"))
            .unwrap_or(false);

    let tool_opt = effective_tool_key
        .as_deref()
        .and_then(|k| bundle.tools.tools.get(k).cloned());

    let engine_label = if let Some(emp) = &employee {
        format!("@{}", emp.name)
    } else if use_cloud {
        "云端大模型".to_string()
    } else if let Some(t) = &tool_opt {
        t.name.clone()
    } else {
        "云端大模型".to_string()
    };

    let req_id_cleanup = req.request_id.clone();
    let cancels_cleanup = cancels.clone();

    if use_cloud || tool_opt.is_none() {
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
        return Ok(());
    }

    let tool = tool_opt.unwrap();
    if tool.mode.eq_ignore_ascii_case("cli") {
        tauri::async_runtime::spawn(async move {
            run_cli_quick_chat(
                app,
                bundle.workspace_root,
                stage_dir,
                tool,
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
    } else {
        run_desktop_quick_handoff(&app, &tool, &req, &files, employee.as_ref(), &engine_label);
        if let Ok(mut guard) = cancels.lock() {
            guard.remove(&req.request_id);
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
