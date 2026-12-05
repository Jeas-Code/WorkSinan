use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::db;
use crate::runner::{self, RunningProc};
use crate::workspace;

use super::protocol::{tool_error, tool_text};
use super::McpShared;

fn claim_token_arg(arguments: &Value) -> Option<String> {
    match arguments.get("claim_token") {
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    }
}

/// 校验领取凭证：必须存在进行中的执行记录，且 run_id 与 claimToken 一致
fn verify_claim(conn: &Connection, task_id: &str, token: &str) -> Result<i64, String> {
    let Some(run_id) = db::latest_open_run(conn, task_id)? else {
        return Err("任务没有进行中的执行记录，请先调用 claim_task 领取".to_string());
    };
    if run_id.to_string() != token {
        return Err("claimToken 不匹配，任务可能已被其他客户端重新领取".to_string());
    }
    Ok(run_id)
}

fn require_claim_token(arguments: &Value) -> Result<String, String> {
    claim_token_arg(arguments)
        .ok_or_else(|| "缺少 claim_token 参数（值为 claim_task 返回的 claimToken）".to_string())
}

fn require_task_id(arguments: &Value) -> Result<String, String> {
    let task_id = arguments
        .get("task_id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if task_id.is_empty() {
        return Err("缺少 task_id 参数".to_string());
    }
    Ok(task_id)
}

fn workspace_root(state: &Arc<McpShared>) -> Result<PathBuf, String> {
    state
        .cfg
        .read()
        .map(|bundle| bundle.workspace_root.clone())
        .map_err(|_| "读取配置失败".to_string())
}

fn release_external_slot(state: &Arc<McpShared>, task_id: &str) {
    // 桌面任务也可能由 AI 通过 MCP 主动完成或上报失败，此时 watcher 线程还持有 Desktop 占位，
    // 一并释放；watcher 后续的 release 会因 Arc::ptr_eq 不匹配退化为空操作。
    if let Ok(mut map) = state.running.lock() {
        if matches!(
            map.get(task_id).map(|p| p.kind),
            Some(runner::RunKind::Mcp | runner::RunKind::Desktop)
        ) {
            map.remove(task_id);
        }
    }
}

pub(super) async fn call_tool(state: &Arc<McpShared>, name: &str, arguments: &Value) -> Value {
    match name {
        "list_pending_tasks" => {
            let limit = arguments
                .get("limit")
                .and_then(|v| v.as_i64())
                .unwrap_or(20)
                .clamp(1, 100);
            let result = match state.db.lock() {
                Ok(conn) => db::pending_tasks(&conn, limit).and_then(|tasks| {
                    serde_json::to_string_pretty(&tasks).map_err(|e| e.to_string())
                }),
                Err(_) => Err("数据库不可用".to_string()),
            };
            match result {
                Ok(text) => tool_text(text),
                Err(e) => tool_error(e),
            }
        }
        "search_workspace_docs" => match search_workspace_docs_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "read_workspace_doc" => {
            let rel_path = arguments
                .get("rel_path")
                .or_else(|| arguments.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match workspace::read_document(&root, rel_path) {
                Ok(content) => tool_text(content),
                Err(e) => tool_error(e),
            }
        }
        "claim_task" => {
            let task_id = match require_task_id(arguments) {
                Ok(id) => id,
                Err(e) => return tool_error(e),
            };
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match claim_task_impl(state, &root, &task_id) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "complete_task" => {
            let task_id = match require_task_id(arguments) {
                Ok(id) => id,
                Err(e) => return tool_error(e),
            };
            let token = match require_claim_token(arguments) {
                Ok(token) => token,
                Err(e) => return tool_error(e),
            };
            let summary = arguments
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match complete_task_impl(state, &root, &task_id, &token, summary) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "report_progress" => {
            let task_id = match require_task_id(arguments) {
                Ok(id) => id,
                Err(e) => return tool_error(e),
            };
            let token = match require_claim_token(arguments) {
                Ok(token) => token,
                Err(e) => return tool_error(e),
            };
            let progress = arguments
                .get("progress")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let message = arguments
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            match report_progress_impl(state, &task_id, &token, progress, message) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "fail_task" => {
            let task_id = match require_task_id(arguments) {
                Ok(id) => id,
                Err(e) => return tool_error(e),
            };
            let token = match require_claim_token(arguments) {
                Ok(token) => token,
                Err(e) => return tool_error(e),
            };
            let reason = arguments
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("客户端报告任务失败");
            match fail_task_impl(state, &task_id, &token, reason) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "create_subtask" => match create_subtask_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "write_workspace_doc" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match write_workspace_doc_impl(state, &root, arguments) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "request_clarification" => {
            let task_id = match require_task_id(arguments) {
                Ok(id) => id,
                Err(e) => return tool_error(e),
            };
            let token = match require_claim_token(arguments) {
                Ok(token) => token,
                Err(e) => return tool_error(e),
            };
            let question = arguments
                .get("question")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            match request_clarification_impl(state, &task_id, &token, question) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "update_project_memory" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match update_project_memory_impl(state, &root, arguments) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        _ => tool_error(format!("未知工具: {name}")),
    }
}

fn search_workspace_docs_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let query = arguments
        .get("query")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if query.is_empty() {
        return Err("缺少 query 参数（请输入检索关键词）".to_string());
    }
    let doc_type = arguments
        .get("doc_type")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(kind) = doc_type {
        if kind != "knowledge" && kind != "meeting" {
            return Err("doc_type 仅支持 knowledge 或 meeting".to_string());
        }
    }
    let tag = arguments
        .get("tag")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let updated_after = arguments
        .get("updated_after")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let updated_before = arguments
        .get("updated_before")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let limit = arguments
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(10)
        .clamp(1, 30) as usize;

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let hits = db::search_documents_with_options(
        &conn,
        query,
        &db::DocumentSearchOptions {
            doc_type,
            tag,
            updated_after,
            updated_before,
            limit: Some(limit),
        },
    )?;
    let items: Vec<Value> = hits
        .into_iter()
        .map(|hit| {
            json!({
                "relPath": hit.rel_path,
                "docType": hit.doc_type,
                "title": hit.title,
                "tags": hit.tags,
                "summary": hit.summary,
                "updatedAt": hit.updated_at,
                "snippet": hit.snippet
            })
        })
        .collect();
    Ok(json!({
        "query": query,
        "total": items.len(),
        "hits": items
    }))
}

fn claim_task_impl(state: &Arc<McpShared>, root: &Path, task_id: &str) -> Result<Value, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
    if task.status == "running" {
        return Err("该任务已被领取或正在运行".to_string());
    }
    if task.status != "todo" {
        return Err(format!("任务状态为 {}，无法领取", task.status));
    }

    // 顺序很重要：先用条件更新抢占任务，抢到了才落盘上下文文件。
    // 反过来的话，并发下抢输的客户端会把 AGENTS.md 重写进赢家正在使用的同一产物目录。
    let expected_dir = runner::output_dir_for(root, &task.id);
    let changed = db::claim_task_for_mcp(&conn, &task.id, &expected_dir.to_string_lossy())?;
    if changed == 0 {
        return Err("任务状态已变化，领取失败（可能已被其他客户端领取）".to_string());
    }
    let (out_dir, context_path) = match runner::prepare_context(root, &conn, &task, "AGENTS.md") {
        Ok(pair) => pair,
        Err(e) => {
            // 上下文没写成功就不该占着 running，否则任务会永久卡在运行中
            let _ = db::set_task_status(&conn, &task.id, "todo", Some(0));
            return Err(e);
        }
    };
    let log_path = out_dir.join("run.log");
    let run_id = match db::insert_run(&conn, &task.id, "mcp", "mcp", &log_path.to_string_lossy()) {
        Ok(id) => id,
        Err(e) => {
            // 没有 run 记录就无法校验 claimToken，任务会卡死，同样回滚
            let _ = db::set_task_status(&conn, &task.id, "todo", Some(0));
            return Err(e);
        }
    };
    let _ = db::set_run_pid(&conn, run_id, 0);
    drop(conn);

    // MCP 领取同样要占住 running 位：否则删除守卫和并发上限都会把它当成空闲任务。
    // 与桌面工具一样是外部执行：pid = 0、kind = Mcp，收尾走 complete/fail 回调。
    let slot_token = Arc::new(());
    if let Ok(mut map) = state.running.lock() {
        map.insert(
            task.id.clone(),
            RunningProc {
                pid: 0,
                tool_key: "mcp".to_string(),
                aborted: false,
                kind: runner::RunKind::Mcp,
                token: slot_token,
            },
        );
    }

    state.sink.status(&task.id, "running", 5);
    state
        .sink
        .log(&task.id, "[MCP] 任务已被 MCP 客户端领取，正在执行");

    Ok(json!({
        "taskId": task.id,
        "title": task.title,
        "description": task.description,
        "workDir": task.work_dir,
        "claimToken": run_id.to_string(),
        "outputDir": out_dir.to_string_lossy(),
        "contextFile": context_path.to_string_lossy(),
        "logPath": log_path.to_string_lossy(),
        "instruction": "请先阅读 contextFile，执行任务并把所有产物写入 outputDir。若 workDir 非空，本次任务以该目录为工作目录，可按任务需要检索并修改其中的项目文件（只改动与任务相关的内容）。完成后携带 claimToken 调用 complete_task 提交摘要。"
    }))
}

fn complete_task_impl(
    state: &Arc<McpShared>,
    root: &Path,
    task_id: &str,
    token: &str,
    summary: &str,
) -> Result<Value, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
    if task.status != "running" {
        return Err(format!(
            "任务状态为 {}，只有 running 状态才能提交完成",
            task.status
        ));
    }
    let run_id = verify_claim(&conn, &task.id, token)?;

    let summary_text = summary.trim();
    // 完成校验只看业务交付物，历史 RESULT.md / REVIEW.md 不作为本次交付依据
    let artifacts: Vec<_> = runner::list_artifacts(root, &task)
        .map(|listing| listing.items)
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.rel_path != "RESULT.md" && item.rel_path != "REVIEW.md")
        .collect();
    if summary_text.is_empty() && artifacts.is_empty() {
        return Err(
            "完成摘要为空，且产物目录没有交付文件；请提供 summary 或先写入产物".to_string(),
        );
    }

    let out_dir: PathBuf = task
        .output_dir
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| runner::output_dir_for(root, &task.id));
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("创建产物目录失败: {e}"))?;
    let result_path = out_dir.join("RESULT.md");
    let summary_body = if summary_text.is_empty() {
        format!(
            "（未提供文字摘要，产物目录中共有 {} 个交付文件）",
            artifacts.len()
        )
    } else {
        summary_text.to_string()
    };
    let content = format!(
        "# 任务完成摘要\n\n- 任务 ID: {}\n- 任务标题: {}\n- 完成时间: {}\n- 提交来源: MCP\n- 交付文件: {} 个\n\n## 摘要\n\n{}\n",
        task.id,
        task.title,
        db::now_string(),
        artifacts.len(),
        summary_body
    );
    std::fs::write(&result_path, content).map_err(|e| format!("写入 RESULT.md 失败: {e}"))?;

    let _ = db::finish_run(&conn, run_id, 0);
    // MCP 客户端不产生本地用量采集，标记为“不适用”，避免污染“未取到用量”统计。
    // 桌面任务在派发时已经写过一条流水，这里只在没有记录时补写，
    // 且优先记到任务实际使用的工具上，避免出现重复的 “mcp” 计数。
    if !db::has_quota_log_for_task(&conn, &task.id).unwrap_or(false) {
        let tool_key = task
            .assigned_tool
            .clone()
            .filter(|key| !key.trim().is_empty())
            .unwrap_or_else(|| "mcp".to_string());
        let _ = db::add_quota_log(
            &conn,
            &tool_key,
            Some(&task.id),
            0,
            0,
            0.0,
            1,
            "not_applicable",
        );
    }
    db::set_task_status(&conn, &task.id, "waiting_review", Some(100))?;
    drop(conn);

    release_external_slot(state, &task.id);

    state.sink.log(
        &task.id,
        &format!("[MCP] 客户端提交完成摘要：{}", summary_body),
    );
    state.sink.status(&task.id, "waiting_review", 100);
    state.sink.notify(
        "MCP 任务已提交",
        &format!("「{}」已完成，等待审核", task.title),
    );

    Ok(json!({
        "taskId": task.id,
        "status": "waiting_review",
        "artifactCount": artifacts.len(),
        "resultPath": result_path.to_string_lossy()
    }))
}

fn append_task_run_log(task: &db::Task, line: &str) {
    use std::io::Write;
    let Some(output_dir) = task.output_dir.clone() else {
        return;
    };
    let dir = PathBuf::from(output_dir);
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("run.log"))
    {
        let _ = writeln!(file, "{line}");
    }
}

fn report_progress_impl(
    state: &Arc<McpShared>,
    task_id: &str,
    token: &str,
    progress: i64,
    message: &str,
) -> Result<Value, String> {
    let (task, value) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
        if task.status != "running" {
            return Err(format!("任务状态为 {}，无法上报进度", task.status));
        }
        verify_claim(&conn, task_id, token)?;
        let value = progress.clamp(5, 95);
        db::set_task_progress(&conn, task_id, value)?;
        (task, value)
    };
    let line = if message.trim().is_empty() {
        format!("[MCP] 进度 {value}%")
    } else {
        format!("[MCP] 进度 {value}%：{}", message.trim())
    };
    append_task_run_log(&task, &line);
    state.sink.log(task_id, &line);
    state.sink.status(task_id, "running", value);
    Ok(json!({ "taskId": task_id, "progress": value }))
}

fn fail_task_impl(
    state: &Arc<McpShared>,
    task_id: &str,
    token: &str,
    reason: &str,
) -> Result<Value, String> {
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
        if task.status != "running" {
            return Err(format!(
                "任务状态为 {}，只有 running 状态才能标记失败",
                task.status
            ));
        }
        let run_id = verify_claim(&conn, task_id, token)?;
        let _ = db::finish_run(&conn, run_id, -1);
        db::set_task_status(&conn, task_id, "failed", Some(task.progress))?;
        task
    };
    let line = format!("[MCP] 任务失败：{}", reason.trim());
    append_task_run_log(&task, &line);
    release_external_slot(state, task_id);
    state.sink.log(task_id, &line);
    state.sink.status(task_id, "failed", task.progress);
    state.sink.notify(
        "MCP 任务失败",
        &format!("「{}」{}", task.title, reason.trim()),
    );
    Ok(json!({ "taskId": task_id, "status": "failed" }))
}

fn create_subtask_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let title = arguments
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if title.is_empty() {
        return Err("缺少 title 参数".to_string());
    }
    let description = arguments
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let assigned_tool = arguments
        .get("assigned_tool")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let auto_run = arguments
        .get("auto_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let priority = arguments
        .get("priority")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .clamp(0, 2);
    let depends_on: Vec<String> = arguments
        .get("depends_on")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let work_dir = arguments
        .get("work_dir")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let verify_cmd = arguments
        .get("verify_cmd")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let auto_approve = arguments
        .get("auto_approve")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let max_retries = arguments
        .get("max_retries")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .clamp(0, 5);
    let raw_tags: Vec<String> = arguments
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();
    let tags = db::normalize_tags(&raw_tags)?;

    let mut task = db::Task::new(
        title.clone(),
        description,
        assigned_tool,
        auto_run,
        Vec::new(),
    );
    task.priority = priority;
    task.depends_on = db::normalize_depends_on(&depends_on, Some(&task.id));
    task.work_dir = work_dir;
    task.verify_cmd = verify_cmd;
    task.auto_approve = auto_approve;
    task.max_retries = max_retries;
    task.tags = tags;

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::insert_task(&conn, &task)?;
    drop(conn);

    state
        .sink
        .notify("MCP 已创建子任务", &format!("已新增待办「{}」", title));
    Ok(json!({
        "taskId": task.id,
        "title": task.title,
        "status": task.status,
        "priority": task.priority,
        "dependsOn": task.depends_on,
        "autoRun": task.auto_run
    }))
}

fn write_workspace_doc_impl(
    state: &Arc<McpShared>,
    root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let title = arguments
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if title.is_empty() {
        return Err("缺少 title 参数".to_string());
    }
    let body = arguments
        .get("content")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if body.is_empty() {
        return Err("缺少 content 参数".to_string());
    }
    let tags: Vec<String> = arguments
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();

    let rel_path = workspace::create_document(root, "knowledge", title, &tags)?;
    let existing = workspace::read_document(root, &rel_path)?;
    let full_content = format!("{}{}\n", existing, body);
    workspace::save_document(root, &rel_path, &full_content)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let _ = workspace::sync_documents(&conn, root)?;
    drop(conn);

    state
        .sink
        .notify("知识库已沉淀新文档", &format!("「{title}」已写入知识库"));
    Ok(json!({
        "relPath": rel_path,
        "title": title,
        "tags": tags
    }))
}

fn request_clarification_impl(
    state: &Arc<McpShared>,
    task_id: &str,
    token: &str,
    question: &str,
) -> Result<Value, String> {
    let question = question.trim();
    if question.is_empty() {
        return Err("缺少 question 参数".to_string());
    }
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
        if task.status != "running" {
            return Err(format!(
                "任务状态为 {}，只有 running 状态才能发起澄清",
                task.status
            ));
        }
        let run_id = verify_claim(&conn, task_id, token)?;
        let _ = db::finish_run(&conn, run_id, 0);
        db::set_task_clarification_question(&conn, task_id, question)?;
        task
    };
    let line = format!("[MCP] 请求人工澄清：{question}");
    append_task_run_log(&task, &line);
    release_external_slot(state, task_id);
    state.sink.log(task_id, &line);
    state.sink.status(task_id, "waiting_review", task.progress);
    state.sink.notify(
        "AI 请求人工澄清",
        &format!("「{}」：{question}", task.title),
    );
    Ok(json!({
        "taskId": task_id,
        "status": "waiting_review",
        "clarificationQuestion": question
    }))
}

fn update_project_memory_impl(
    state: &Arc<McpShared>,
    root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let work_dir = arguments
        .get("work_dir")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let entry = arguments
        .get("entry")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let section = arguments.get("section").and_then(|v| v.as_str());
    let path = crate::memory::append_project_memory(root, work_dir, entry, section)?;
    state.sink.notify(
        "项目记忆卡已更新",
        &format!("已记录新经验：{}", entry.trim()),
    );
    Ok(json!({
        "workDir": work_dir.trim(),
        "memoryPath": path.to_string_lossy(),
        "saved": true
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{self, ConfigBundle};
    use crate::runner::EventSink;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, RwLock};

    struct NullSink;

    impl EventSink for NullSink {
        fn log(&self, _task_id: &str, _line: &str) {}
        fn status(&self, _task_id: &str, _status: &str, _progress: i64) {}
        fn notify(&self, _title: &str, _body: &str) {}
    }

    fn test_config(root: &Path) -> ConfigBundle {
        config::load_config(root).expect("加载测试配置")
    }

    fn test_state(root: &Path) -> Arc<McpShared> {
        let db_path = root.join("data").join("work_assistant.db");
        let conn = db::init(&db_path).expect("初始化数据库");
        Arc::new(McpShared {
            db: Arc::new(Mutex::new(conn)),
            cfg: Arc::new(RwLock::new(test_config(root))),
            running: Arc::new(Mutex::new(HashMap::new())),
            sink: Arc::new(NullSink),
        })
    }

    fn seed_task(state: &Arc<McpShared>, title: &str) -> String {
        let task = db::Task::new(title.to_string(), String::new(), None, false, Vec::new());
        let id = task.id.clone();
        state
            .db
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO tasks (id, title, description, status, auto_run, context_doc_ids, progress, created_at, updated_at)
                 VALUES (?1, ?2, '', 'todo', 0, '[]', 0, ?3, ?3)",
                rusqlite::params![id, title, db::now_string()],
            )
            .unwrap();
        id
    }

    #[test]
    fn claim_then_complete_closes_the_loop() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let task_id = seed_task(&state, "MCP 闭环");

        let claimed = claim_task_impl(&state, root, &task_id).expect("领取任务");
        let token = claimed["claimToken"].as_str().unwrap().to_string();

        // 摘要为空且没有产物时不允许完成
        assert!(complete_task_impl(&state, root, &task_id, &token, "  ").is_err());

        let done =
            complete_task_impl(&state, root, &task_id, &token, "已完成交付").expect("提交完成");
        assert_eq!(done["status"], "waiting_review");

        let conn = state.db.lock().unwrap();
        let status: String = conn
            .query_row("SELECT status FROM tasks WHERE id=?1", [&task_id], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(status, "waiting_review");
        let result = root.join("outputs").join(&task_id).join("RESULT.md");
        assert!(result.exists(), "应写入 RESULT.md");
    }

    #[test]
    fn stale_claim_token_is_rejected_after_reclaim() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let task_id = seed_task(&state, "重复领取");

        let first = claim_task_impl(&state, root, &task_id).expect("首次领取");
        let stale_token = first["claimToken"].as_str().unwrap().to_string();

        // 领取中的任务不能再被领取
        assert!(claim_task_impl(&state, root, &task_id).is_err());

        // 模拟客户端放弃后任务回到待办，再次领取会产生新 token
        {
            let conn = state.db.lock().unwrap();
            db::set_task_status(&conn, &task_id, "todo", Some(0)).unwrap();
            if let Ok(Some(run_id)) = db::latest_open_run(&conn, &task_id) {
                db::finish_run(&conn, run_id, -1).unwrap();
            }
        }
        let second = claim_task_impl(&state, root, &task_id).expect("再次领取");
        let fresh_token = second["claimToken"].as_str().unwrap().to_string();
        assert_ne!(stale_token, fresh_token);

        // 旧 token 不再有效
        assert!(complete_task_impl(&state, root, &task_id, &stale_token, "旧客户端摘要").is_err());
        assert!(complete_task_impl(&state, root, &task_id, &fresh_token, "新客户端摘要").is_ok());
    }

    #[test]
    fn report_progress_clamps_to_5_95() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let task_id = seed_task(&state, "进度上报");
        let claimed = claim_task_impl(&state, root, &task_id).expect("领取任务");
        let token = claimed["claimToken"].as_str().unwrap().to_string();

        let low = report_progress_impl(&state, &task_id, &token, 0, "").unwrap();
        assert_eq!(low["progress"], 5);
        let high = report_progress_impl(&state, &task_id, &token, 100, "快好了").unwrap();
        assert_eq!(high["progress"], 95);

        // 错误 token 必须被拒绝
        assert!(report_progress_impl(&state, &task_id, "999999", 50, "").is_err());
    }

    #[test]
    fn claim_registers_slot_and_complete_releases_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let task_id = seed_task(&state, "占位登记");

        let claimed = claim_task_impl(&state, root, &task_id).expect("领取任务");
        let token = claimed["claimToken"].as_str().unwrap().to_string();
        {
            let map = state.running.lock().unwrap();
            let slot = map.get(&task_id).expect("领取后必须登记占位");
            assert_eq!(slot.pid, 0);
            assert_eq!(slot.kind, runner::RunKind::Mcp);
        }

        complete_task_impl(&state, root, &task_id, &token, "完成").expect("提交完成");
        assert!(
            state.running.lock().unwrap().get(&task_id).is_none(),
            "完成后必须释放占位"
        );
    }

    #[test]
    fn fail_task_releases_slot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let task_id = seed_task(&state, "失败释放");
        let claimed = claim_task_impl(&state, root, &task_id).expect("领取任务");
        let token = claimed["claimToken"].as_str().unwrap().to_string();

        fail_task_impl(&state, &task_id, &token, "工具不可用").expect("上报失败");
        assert!(state.running.lock().unwrap().get(&task_id).is_none());
    }

    #[test]
    fn fail_task_marks_status_failed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let task_id = seed_task(&state, "失败上报");
        let claimed = claim_task_impl(&state, root, &task_id).expect("领取任务");
        let token = claimed["claimToken"].as_str().unwrap().to_string();

        let value = fail_task_impl(&state, &task_id, &token, "工具不可用").expect("上报失败");
        assert_eq!(value["status"], "failed");
    }

    #[test]
    fn search_workspace_docs_supports_filters_and_limit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        {
            let conn = state.db.lock().unwrap();
            db::upsert_document(
                &conn,
                "meeting",
                "meetings/2026-11-20.md",
                "十一月供应链会议",
                "供应链,ERP",
                "账期讨论",
                "讨论了供应商账期与对账周期",
                "2026-11-20 15:00:00",
            )
            .unwrap();
            db::upsert_document(
                &conn,
                "meeting",
                "meetings/2026-12-04.md",
                "十二月财务对账会",
                "财务,ERP",
                "对账确认",
                "确认了 ERP 自动对账上线排期",
                "2026-12-04 16:00:00",
            )
            .unwrap();
            db::upsert_document(
                &conn,
                "knowledge",
                "knowledge/erp-guide.md",
                "ERP 对账操作手册",
                "财务,ERP",
                "操作步骤",
                "财务人员日常对账手册",
                "2026-12-03 11:00:00",
            )
            .unwrap();
        }

        assert!(search_workspace_docs_impl(&state, &json!({ "query": "  " })).is_err());

        let filtered = search_workspace_docs_impl(
            &state,
            &json!({
                "query": "ERP 对账",
                "doc_type": "meeting",
                "tag": "财务",
                "updated_after": "2026-12-01",
                "updated_before": "2026-12-05",
                "limit": 5
            }),
        )
        .expect("带过滤条件的 MCP 检索应成功");
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["hits"][0]["relPath"], "meetings/2026-12-04.md");

        let limited = search_workspace_docs_impl(&state, &json!({ "query": "对账", "limit": 2 }))
            .expect("limit 裁剪应生效");
        assert_eq!(limited["total"], 2);
    }

    #[test]
    fn create_subtask_persists_autonomy_fields() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);

        assert!(
            create_subtask_impl(&state, &json!({ "title": "  " })).is_err(),
            "空标题应被拒绝"
        );

        let res = create_subtask_impl(
            &state,
            &json!({
                "title": "编写接口单测",
                "description": "覆盖异常边界",
                "assigned_tool": "codex_cli",
                "auto_run": true,
                "priority": 2,
                "depends_on": ["dep-task-1"],
                "verify_cmd": "cargo test",
                "auto_approve": true,
                "max_retries": 3,
                "tags": ["测试", "后端"]
            }),
        )
        .expect("create_subtask 应成功");
        let task_id = res["taskId"].as_str().unwrap();

        let conn = state.db.lock().unwrap();
        let saved = db::get_task(&conn, task_id).unwrap().expect("子任务应落库");
        assert_eq!(saved.title, "编写接口单测");
        assert_eq!(saved.priority, 2);
        assert_eq!(saved.depends_on, vec!["dep-task-1".to_string()]);
        assert_eq!(saved.verify_cmd.as_deref(), Some("cargo test"));
        assert!(saved.auto_run);
        assert!(saved.auto_approve);
        assert_eq!(saved.max_retries, 3);
        assert_eq!(saved.tags, vec!["测试".to_string(), "后端".to_string()]);
    }

    #[test]
    fn write_workspace_doc_creates_indexed_knowledge_without_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);

        assert!(write_workspace_doc_impl(
            &state,
            root,
            &json!({ "title": "空内容", "content": "  " })
        )
        .is_err());

        let first = write_workspace_doc_impl(
            &state,
            root,
            &json!({
                "title": "财务对账踩坑记录",
                "content": "汇总了发票冲销与尾差处理的关键结论。",
                "tags": ["ERP", "复盘"]
            }),
        )
        .expect("首次写入知识库应成功");
        let second = write_workspace_doc_impl(
            &state,
            root,
            &json!({
                "title": "财务对账踩坑记录",
                "content": "第二份同名文档不应覆盖第一份。",
                "tags": ["ERP"]
            }),
        )
        .expect("同名文档应自动追加后缀");

        let rel1 = first["relPath"].as_str().unwrap();
        let rel2 = second["relPath"].as_str().unwrap();
        assert_ne!(rel1, rel2, "同名知识文档绝不能覆盖旧文件");

        // 写入后应已同步至 SQLite FTS5，立即可被检索命中
        let conn = state.db.lock().unwrap();
        let hits = db::search_documents(&conn, "发票冲销", Some("knowledge")).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel_path, rel1);
    }

    #[test]
    fn request_clarification_pauses_task_and_releases_slot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let task_id = seed_task(&state, "需要人工拍板的任务");

        let claimed = claim_task_impl(&state, root, &task_id).expect("领取任务");
        let token = claimed["claimToken"].as_str().unwrap().to_string();

        // 空问题或错误 token 应拒绝
        assert!(request_clarification_impl(&state, &task_id, &token, "   ").is_err());
        assert!(
            request_clarification_impl(&state, &task_id, "wrong-token", "方案 A 还是 B？").is_err()
        );

        let paused =
            request_clarification_impl(&state, &task_id, &token, "采用方案 A 还是方案 B？")
                .expect("发起澄清应成功");
        assert_eq!(paused["status"], "waiting_review");
        assert!(
            state.running.lock().unwrap().get(&task_id).is_none(),
            "挂起澄清后必须释放并发占位"
        );

        let conn = state.db.lock().unwrap();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "waiting_review");
        assert_eq!(
            task.clarification_question.as_deref(),
            Some("采用方案 A 还是方案 B？")
        );
    }
}
