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
    if let Some(result) = super::scope::scoped_document(state, None, name, arguments) {
        return result.map_or_else(tool_error, tool_text);
    }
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
        "search_workspace_docs" => match search_workspace_docs_impl(state, arguments).await {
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
            let read = || {
                let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
                let d = db::get_document_by_rel(&conn, rel_path)?.ok_or("文档不可用")?;
                crate::knowledge::scoped(&conn, &root, &d.id, None)
            };
            match read() {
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
        "dispatch_task" => match dispatch_task_impl(state, arguments).await {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "get_task_result" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match get_task_result_impl(state, &root, arguments) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "submit_advisor_insights" => match submit_advisor_insights_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "import_workspace_docs" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match import_workspace_docs_impl(state, &root, arguments) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "list_workspace_docs" => match list_workspace_docs_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "list_tasks" => match list_tasks_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "post_task_review_note" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match post_task_review_note_impl(state, &root, arguments).await {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "reject_and_requeue_task" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match reject_and_requeue_task_impl(state, &root, arguments).await {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "get_app_appearance" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match get_app_appearance_impl(&root) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "update_app_appearance" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match update_app_appearance_impl(state, &root, arguments) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "web_search" => match super::web::web_search_impl(state, arguments).await {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "fetch_webpage" => match super::web::fetch_webpage_impl(state, arguments).await {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "submit_fact_candidate" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match submit_fact_candidate_impl(state, &root, arguments) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "list_canonical_facts" => match list_canonical_facts_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "list_conflict_tickets" => match list_conflict_tickets_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "resolve_conflict_ticket" => match resolve_conflict_ticket_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "submit_goal_evidence" | "record_metric_observation" | "request_goal_decision" => {
            let result = (|| -> Result<Value, String> {
                let root = state
                    .cfg
                    .read()
                    .map_err(|_| "配置不可用")?
                    .workspace_root
                    .clone();
                let c = state.db.lock().map_err(|_| "数据库不可用")?;
                if name == "request_goal_decision" {
                    let key = crate::goal_engine::policy::decision(
                        &c,
                        arguments["goal_id"].as_str().ok_or("缺少目标")?,
                        arguments["reason"].as_str().ok_or("缺少理由")?,
                    )?;
                    Ok(json!({"decisionId":key}))
                } else {
                    crate::goal_engine::evidence::submit(
                        &c,
                        &root,
                        arguments,
                        name == "record_metric_observation",
                    )
                }
            })();
            match result {
                Ok(v) => tool_text(v.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "get_goal_board" => match get_goal_board_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "upsert_goal_milestones" => match upsert_goal_milestones_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        "resolve_milestone_review" => {
            let root = state
                .cfg
                .read()
                .map(|b| b.workspace_root.clone())
                .unwrap_or_else(|_| std::path::PathBuf::from("."));
            match resolve_milestone_review_impl(state, &root, arguments) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "compile_goal_report" => {
            let root = state
                .cfg
                .read()
                .map(|b| b.workspace_root.clone())
                .unwrap_or_else(|_| std::path::PathBuf::from("."));
            match compile_goal_report_impl(state, &root, arguments) {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "distill_sop_draft" => {
            let root = match workspace_root(state) {
                Ok(root) => root,
                Err(e) => return tool_error(e),
            };
            match distill_sop_draft_impl(state, &root, arguments).await {
                Ok(value) => tool_text(value.to_string()),
                Err(e) => tool_error(e),
            }
        }
        "propose_playbook_sop" => match propose_playbook_sop_impl(state, arguments) {
            Ok(value) => tool_text(value.to_string()),
            Err(e) => tool_error(e),
        },
        other if super::client::parse_external_tool_name(other).is_some() => {
            super::client::global_external_registry()
                .call_qualified_tool(other, arguments)
                .await
        }
        _ => tool_error(format!("未知工具: {name}")),
    }
}

async fn search_workspace_docs_impl(
    state: &Arc<McpShared>,
    arguments: &Value,
) -> Result<Value, String> {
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

    let query_embedding: Option<(String, Vec<f32>)> = None;
    let used_hybrid = query_embedding.is_some();

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let opts = db::DocumentSearchOptions {
        doc_type,
        tag,
        updated_after,
        updated_before,
        limit: Some(limit),
    };
    let hits = if let Some((ref model, ref vec)) = query_embedding {
        db::hybrid_search_documents_with_options(&conn, query, Some(vec.as_slice()), model, &opts)?
    } else {
        db::search_documents_with_options(&conn, query, &opts)?
    };
    let items: Vec<Value> = hits
        .into_iter()
        .map(|hit| {
            let safe = crate::knowledge::view(&conn, &hit.id)
                .map(|v| v.context().chars().take(220).collect::<String>())
                .unwrap_or_default();
            json!({
                "relPath": hit.rel_path,
                "docType": hit.doc_type,
                "title": hit.title,
                "tags": hit.tags,
                "summary": safe,
                "updatedAt": hit.updated_at,
                "snippet": safe
            })
        })
        .collect();
    Ok(json!({
        "query": query,
        "searchMode": if used_hybrid { "hybrid" } else { "fts5" },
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

    crate::projects::guard(&conn, &task, None)?;
    crate::goal_engine::policy::admission(&conn, &task)?;
    // 顺序很重要：先用条件更新抢占任务，抢到了才落盘上下文文件。
    // 反过来的话，并发下抢输的客户端会把 AGENTS.md 重写进赢家正在使用的同一产物目录。
    if task.goal_id.is_some()
        && (task.tags.iter().any(|s| s == "milestone-review")
            || task
                .milestone_id
                .as_deref()
                .map(|mid| db::get_goal_milestone(&conn, mid))
                .transpose()?
                .flatten()
                .is_some_and(|m| m.review_task_id.as_ref() == Some(&task.id)))
    {
        return Err("独立审核任务须由指派员工执行，不能由通用客户端代领".into());
    }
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
            RunningProc::new(0, "mcp".to_string(), runner::RunKind::Mcp)
                .with_work_dir(task.work_dir.clone())
                .with_token(slot_token),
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
        let _ = db::add_run_quota_log(
            &conn,
            Some(run_id),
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
    let max_reworks = arguments
        .get("max_reworks")
        .and_then(|v| v.as_i64())
        .unwrap_or(db::DEFAULT_MAX_REWORKS)
        .clamp(0, db::MAX_REWORKS_CAP);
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
    let employee_id = arguments
        .get("employee_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let source_group_id = arguments
        .get("source_group_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let source_message_id = arguments
        .get("source_message_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let goal_id = arguments
        .get("goal_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let milestone_id = arguments
        .get("milestone_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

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
    task.max_reworks = max_reworks;
    task.tags = tags;
    task.employee_id = employee_id;
    task.source_group_id = source_group_id;
    task.source_message_id = source_message_id;
    task.goal_id = goal_id;
    task.milestone_id = milestone_id;

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    if task.goal_id.is_none() && task.source_message_id.is_none() {
        crate::projects::bind_source(&conn, &mut task, None)?;
    }
    // CLI 兜底：若未显式传入 goal_id 但传入了 source_group_id，且该群存在唯一活跃目标，自动继承目标与当前进行中里程碑
    if task.goal_id.is_none() && !db::chat_topics::partitioned(&conn) {
        if let Some(ref grp_id) = task.source_group_id {
            if let Ok(goals) = db::list_goals(&conn, Some(grp_id)) {
                let active: Vec<db::Goal> =
                    goals.into_iter().filter(|g| g.status == "active").collect();
                if active.len() == 1 {
                    task.goal_id = Some(active[0].id.clone());
                }
            }
        }
    }
    if task.milestone_id.is_none() {
        if let Some(ref gid) = task.goal_id {
            if let Ok(milestones) = db::list_goal_milestones(&conn, gid) {
                if let Some(active_ms) = milestones
                    .iter()
                    .find(|m| m.status == "in_progress")
                    .or_else(|| milestones.iter().find(|m| m.status == "pending"))
                {
                    task.milestone_id = Some(active_ms.id.clone());
                }
            }
        }
    }
    if let Some(id) = task.goal_id.as_deref() {
        let g = crate::goal_engine::policy::active(&conn, id)?;
        if task.verify_cmd.is_some() {
            return Err("请通过审批计划设置阶段验收命令".into());
        }
        if task.tags.iter().any(|t| t == "milestone-review") {
            return Err("保留的审核任务标签".into());
        }
        if task.employee_id.is_none() {
            task.employee_id = Some(g.owner_employee_id)
        }
        if task.work_dir.is_none() {
            task.work_dir = g.work_dir
        }
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    if let Some(id) = &task.goal_id {
        use rusqlite::OptionalExtension;
        let payload = json!([
            task.milestone_id,
            task.title,
            task.description,
            task.employee_id,
            task.work_dir,
            task.assigned_tool,
            task.priority,
            task.auto_run,
            task.auto_approve,
            task.depends_on,
            task.max_retries,
            task.max_reworks,
            task.tags,
            task.source_group_id,
            task.source_message_id
        ])
        .to_string();
        let key = arguments["request_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&payload);
        let existing: Option<(String, String)> = conn
            .query_row(
                "SELECT payload,task_id FROM goal_actions WHERE goal_id=?1 AND request_id=?2",
                [id, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((old, tid)) = existing {
            if old != payload {
                return Err("该目标的请求编号已用于不同任务".into());
            }
            let item =
                db::get_task(&conn, &tid)?.ok_or("该请求对应的任务已删除，请核实后使用新编号")?;
            return Ok(
                json!({"taskId":tid,"title":item.title,"status":item.status,"goalId":id,"milestoneId":item.milestone_id,"duplicate":true}),
            );
        }
        conn.execute(
            "INSERT INTO goal_actions VALUES(?1,?2,?3,?4)",
            rusqlite::params![id, key, payload, task.id],
        )
        .map_err(|e| e.to_string())?;
    }
    if task.source_message_id.is_none() && task.goal_id.is_none() {
        crate::projects::bind_source(&conn, &mut task, None)?;
    }
    db::insert_task(&conn, &task)?;
    tx.commit().map_err(|e| e.to_string())?;
    if task.goal_id.is_some() && task.auto_run {
        crate::goal_engine::WAKE.notify_one()
    }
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
        "autoRun": task.auto_run,
        "maxReworks": task.max_reworks,
        "goalId": task.goal_id,
        "milestoneId": task.milestone_id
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

fn submit_advisor_insights_impl(
    state: &Arc<McpShared>,
    arguments: &Value,
) -> Result<Value, String> {
    let insights: Vec<crate::advisor::IncomingInsight> = arguments
        .get("insights")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("insights 参数格式错误: {e}"))?
        .unwrap_or_default();
    let memories: Vec<crate::advisor::IncomingMemoryProposal> = arguments
        .get("memories")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("memories 参数格式错误: {e}"))?
        .unwrap_or_default();
    if insights.is_empty() && memories.is_empty() {
        return Err("请至少提供 insights 或 memories 之一".to_string());
    }
    let (ins_cnt, mem_cnt) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::advisor::submit_advisor_payload(&conn, insights, memories)?
    };
    if ins_cnt > 0 || mem_cnt > 0 {
        state.sink.notify(
            "司南参谋收到新洞察",
            &format!("新增 {ins_cnt} 条优化建议、{mem_cnt} 条待确认记忆"),
        );
    }
    Ok(json!({
        "insightsCreated": ins_cnt,
        "memoriesCreated": mem_cnt
    }))
}

const MCP_TEXT_CHAR_LIMIT: usize = 60_000;

fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    if text.chars().count() <= max_chars {
        (text.to_string(), false)
    } else {
        (text.chars().take(max_chars).collect(), true)
    }
}

async fn dispatch_task_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let task_id = require_task_id(arguments)?;
    let tool_key_arg = arguments
        .get("tool_key")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let bundle = state
        .cfg
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .clone();
    let max_concurrency = bundle.tools.scheduler.max_concurrency.max(1);

    if let Ok(map) = state.running.lock() {
        if map.contains_key(&task_id) {
            return Err("该任务已在执行中".to_string());
        }
        if runner::active_task_count(&map) >= max_concurrency {
            return Err(format!(
                "当前并发已达上限（{}），请等待运行中任务完成后再派发",
                max_concurrency
            ));
        }
    }

    let (task_title, resolved_tool_key) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task =
            db::get_task(&conn, &task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
        if task.status == "running" {
            return Err("该任务正在执行中".to_string());
        }
        if task.status == "done" {
            return Err("该任务已完成，无需重复派发".to_string());
        }

        if !task.depends_on.is_empty() {
            let mut waiting = Vec::new();
            let mut failed_deps = Vec::new();
            for dep_id in &task.depends_on {
                match db::get_task(&conn, dep_id).ok().flatten() {
                    Some(dep) if dep.status == "done" => {}
                    Some(dep) if dep.status == "failed" => failed_deps.push(dep.title),
                    Some(dep) => waiting.push(dep.title),
                    None => waiting.push(dep_id.clone()),
                }
            }
            if !failed_deps.is_empty() {
                return Err(format!(
                    "前置任务已失败，无法派发：{}",
                    failed_deps.join("、")
                ));
            }
            if !waiting.is_empty() {
                return Err(format!(
                    "前置任务尚未完成，无法派发：{}",
                    waiting.join("、")
                ));
            }
        }

        let candidate = tool_key_arg.or_else(|| task.assigned_tool.clone());
        let chosen = match candidate {
            Some(key) => {
                let tool = bundle
                    .tools
                    .tools
                    .get(&key)
                    .ok_or_else(|| format!("工具配置不存在: {key}"))?;
                if tool.mode != "cli" {
                    return Err(format!(
                        "MCP dispatch_task 仅支持 CLI 模式工具；{}（{key}）为 {} 模式",
                        tool.name, tool.mode
                    ));
                }
                key
            }
            None => {
                let ordered_cli_tools: Vec<(String, crate::config::ToolDef)> =
                    crate::config::ordered_tool_keys(&bundle.tools.tools)
                        .into_iter()
                        .filter_map(|key| {
                            bundle
                                .tools
                                .tools
                                .get(&key)
                                .filter(|tool| tool.mode == "cli")
                                .map(|tool| (key, tool.clone()))
                        })
                        .collect();
                crate::advisor::recommend_tool_for_task(
                    &conn,
                    &ordered_cli_tools,
                    task.work_dir.as_deref(),
                    &task.tags,
                )
                .map(|rec| rec.tool_key)
                .ok_or_else(|| "未指定工具，且当前没有额度可用的 CLI 工具".to_string())?
            }
        };
        (task.title, chosen)
    };

    runner::dispatch(
        state.db.clone(),
        state.cfg.clone(),
        state.running.clone(),
        task_id.clone(),
        Some(resolved_tool_key.clone()),
        state.sink.clone(),
    )
    .await?;

    let actual_tool_key = state
        .db
        .lock()
        .ok()
        .and_then(|conn| db::get_task(&conn, &task_id).ok().flatten())
        .and_then(|task| task.assigned_tool)
        .unwrap_or(resolved_tool_key);

    Ok(json!({
        "taskId": task_id,
        "title": task_title,
        "toolKey": actual_tool_key,
        "status": "running",
        "dispatched": true
    }))
}

fn get_task_result_impl(
    state: &Arc<McpShared>,
    root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let task_id = require_task_id(arguments)?;
    let include_log_lines = arguments
        .get("include_log_lines")
        .and_then(|v| v.as_i64())
        .unwrap_or(40)
        .clamp(0, 200) as usize;
    let artifact_path = arguments
        .get("artifact_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (task, runs) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task =
            db::get_task(&conn, &task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
        if crate::knowledge::conditional(&conn, &task_id) {
            return Err("有条件交付仍待补证，请在交付中心核对限制".into());
        }
        let runs = db::list_task_runs(&conn, &task_id)?;
        (task, runs)
    };

    let listing = runner::list_artifacts(root, &task).unwrap_or_default();
    let (result_markdown, result_truncated) = if listing
        .items
        .iter()
        .any(|item| item.rel_path == "RESULT.md")
    {
        match runner::read_artifact(root, &task, "RESULT.md") {
            Ok(text) => {
                let (clipped, truncated) = truncate_chars(&text, MCP_TEXT_CHAR_LIMIT);
                (Some(clipped), truncated)
            }
            Err(_) => (None, false),
        }
    } else {
        (None, false)
    };

    let (artifact_content, artifact_truncated) = match artifact_path {
        Some(rel) => {
            let text = runner::read_artifact(root, &task, rel)?;
            let (clipped, truncated) = truncate_chars(&text, MCP_TEXT_CHAR_LIMIT);
            (Some(clipped), truncated)
        }
        None => (None, false),
    };

    let recent_log = if include_log_lines > 0 {
        let full_log = runner::read_task_log(root, &task);
        let lines: Vec<&str> = full_log.lines().collect();
        let start = lines.len().saturating_sub(include_log_lines);
        lines[start..].join("\n")
    } else {
        String::new()
    };

    let artifacts: Vec<Value> = listing
        .items
        .into_iter()
        .map(|item| {
            json!({
                "relPath": item.rel_path,
                "size": item.size,
                "kind": item.kind,
                "modifiedAt": item.modified_at
            })
        })
        .collect();

    let mut payload = json!({
        "taskId": task.id,
        "title": task.title,
        "status": task.status,
        "progress": task.progress,
        "assignedTool": task.assigned_tool,
        "priority": task.priority,
        "autoRun": task.auto_run,
        "dependsOn": task.depends_on,
        "workDir": task.work_dir,
        "verifyCmd": task.verify_cmd,
        "autoApprove": task.auto_approve,
        "retryCount": task.retry_count,
        "maxRetries": task.max_retries,
        "reworkCount": task.rework_count,
        "maxReworks": task.max_reworks,
        "remainingReworks": (task.max_reworks - task.rework_count).max(0),
        "reviewNote": task.review_note,
        "clarificationQuestion": task.clarification_question,
        "clarificationAnswer": task.clarification_answer,
        "outputDir": task.output_dir,
        "createdAt": task.created_at,
        "updatedAt": task.updated_at,
        "resultMarkdown": result_markdown,
        "resultTruncated": result_truncated,
        "artifacts": artifacts,
        "artifactsTruncated": listing.truncated,
        "recentLog": recent_log,
        "runs": runs
    });
    if let Some(content) = artifact_content {
        payload["artifactPath"] = json!(artifact_path);
        payload["artifactContent"] = json!(content);
        payload["artifactTruncated"] = json!(artifact_truncated);
    }
    Ok(payload)
}

fn import_workspace_docs_impl(
    state: &Arc<McpShared>,
    root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let doc_type = arguments
        .get("doc_type")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if doc_type != "knowledge" && doc_type != "meeting" {
        return Err("doc_type 必须是 knowledge 或 meeting".to_string());
    }

    let mut paths: Vec<String> = arguments
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    if let Some(single) = arguments
        .get("path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !paths.iter().any(|p| p == single) {
            paths.push(single.to_string());
        }
    }
    if paths.is_empty() {
        return Err("缺少 paths（或 path）参数：请提供至少一个本地文件或目录绝对路径".to_string());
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

    let batch = crate::import::run_import_files(root, doc_type, &paths, &tags, "", None, |_| {})?;
    let result = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::import::index_import_batch(&conn, root, batch)?
    };

    if !result.imported.is_empty() {
        let label = if doc_type == "meeting" {
            "会议中心"
        } else {
            "知识库"
        };
        state.sink.notify(
            &format!("MCP 已批量导入{label}"),
            &format!(
                "成功导入 {} 篇，跳过 {} 项",
                result.imported.len(),
                result.skipped.len()
            ),
        );
    }

    let imported_items: Vec<Value> = result
        .imported
        .iter()
        .map(|doc| {
            json!({
                "id": doc.id,
                "title": doc.title,
                "relPath": doc.rel_path,
                "tags": doc.tags
            })
        })
        .collect();
    let skipped_preview: Vec<Value> = result
        .skipped
        .iter()
        .take(20)
        .map(|item| json!({ "path": item.path, "reason": item.reason }))
        .collect();

    Ok(json!({
        "docType": doc_type,
        "scanned": result.scanned,
        "importedCount": result.imported.len(),
        "skippedCount": result.skipped.len(),
        "imported": imported_items,
        "skipped": skipped_preview,
        "targetDir": result.target_dir
    }))
}

fn list_workspace_docs_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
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
    let tag_filter = arguments
        .get("tag")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase());
    let updated_after = arguments
        .get("updated_after")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let limit = arguments
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(50)
        .clamp(1, 200) as usize;

    let docs = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let mut docs = db::list_documents(&conn, doc_type)?;
        for d in &mut docs {
            d.summary = crate::knowledge::view(&conn, &d.id)?
                .context()
                .chars()
                .take(180)
                .collect();
        }
        docs
    };

    let filtered: Vec<_> = docs
        .into_iter()
        .filter(|doc| {
            if let Some(ref tag) = tag_filter {
                let matched = doc
                    .tags
                    .split(',')
                    .map(|t| t.trim().to_lowercase())
                    .any(|t| t == *tag);
                if !matched {
                    return false;
                }
            }
            if let Some(after) = updated_after {
                if doc.updated_at.as_str() < after {
                    return false;
                }
            }
            true
        })
        .collect();

    let total = filtered.len();
    let items: Vec<Value> = filtered
        .into_iter()
        .take(limit)
        .map(|doc| {
            json!({
                "id": doc.id,
                "docType": doc.doc_type,
                "title": doc.title,
                "relPath": doc.rel_path,
                "tags": doc.tags,
                "summary": doc.summary,
                "updatedAt": doc.updated_at
            })
        })
        .collect();

    Ok(json!({
        "total": total,
        "returned": items.len(),
        "docs": items
    }))
}

fn list_tasks_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let status = arguments
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all");
    if let Some(st) = status {
        if !matches!(
            st,
            "todo" | "running" | "waiting_review" | "done" | "failed" | "closed"
        ) {
            return Err(format!("不支持的任务状态筛选: {st}"));
        }
    }
    let keyword = arguments
        .get("keyword")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let work_dir = arguments
        .get("work_dir")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let employee_id_arg = arguments
        .get("employee_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let employee_handle_arg = arguments
        .get("employee_handle")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let limit = arguments
        .get("limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(30)
        .clamp(1, 200);
    let offset = arguments
        .get("offset")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .max(0);

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let resolved_employee_id = match (employee_id_arg, employee_handle_arg) {
        (Some(id), _) => Some(id),
        (None, Some(handle)) => {
            let emp = db::get_employee_by_handle(&conn, &handle)?
                .ok_or_else(|| format!("未找到 @ 标识为「{handle}」的数字员工"))?;
            Some(emp.id)
        }
        (None, None) => None,
    };

    let (total, status_counts, tasks) = if db::chat_topics::partitioned(&conn) {
        let mut total = 0;
        let mut counts = db::StatusCounts::default();
        let mut items = Vec::new();
        let mut start = 0;
        loop {
            let page =
                db::search_tasks(&conn, keyword, status, work_dir, db::TASK_PAGE_MAX, start)?;
            start += page.items.len() as i64;
            if page.items.is_empty() {
                break;
            }
            for task in page.items {
                if task.project_id.is_some()
                    || task.blocked.is_some()
                    || resolved_employee_id
                        .as_ref()
                        .is_some_and(|id| task.employee_id.as_ref() != Some(id))
                {
                    continue;
                }
                counts.all += 1;
                match task.status.as_str() {
                    "todo" => counts.todo += 1,
                    "running" => counts.running += 1,
                    "failed" => counts.failed += 1,
                    "waiting_review" => counts.waiting_review += 1,
                    "done" => counts.closed += 1,
                    _ => {}
                }
                if total >= offset && items.len() < limit as usize {
                    items.push(task)
                }
                total += 1;
            }
            if start >= page.total {
                break;
            }
        }
        (total, counts, items)
    } else if let Some(ref emp_id) = resolved_employee_id {
        let page = db::search_tasks(&conn, keyword, status, work_dir, db::TASK_PAGE_MAX, 0)?;
        let matched: Vec<_> = page
            .items
            .into_iter()
            .filter(|t| t.employee_id.as_deref() == Some(emp_id.as_str()))
            .collect();
        let total = matched.len() as i64;
        let paged: Vec<_> = matched
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        (total, page.status_counts, paged)
    } else {
        let page = db::search_tasks(&conn, keyword, status, work_dir, limit, offset)?;
        (page.total, page.status_counts, page.items)
    };

    Ok(json!({
        "total": total,
        "returned": tasks.len(),
        "statusCounts": status_counts,
        "tasks": tasks
    }))
}

const REVIEWER_ROLE_KEYWORDS: &[&str] = &[
    "审查", "测试", "验收", "质检", "质量", "复核", "qa", "review", "audit", "tester",
];

/// 判断数字员工是否具备审查/验收资格：
/// 1) 在 allowed_mcp_tools 白名单中显式授予 `reject_and_requeue_task`（不能仅靠通配符 `*` 绕过角色隔离）；
/// 2) 或其岗位角色/名称明确属于审查、测试、验收、质检类岗位（不扫描技能正文，避免开发技能中的“编写单元测试/验收命令”误授权）。
pub(crate) fn is_reviewer_employee(emp: &db::DigitalEmployee) -> bool {
    let explicitly_granted = emp
        .allowed_mcp_tools
        .iter()
        .any(|rule| rule.trim().eq_ignore_ascii_case("reject_and_requeue_task"));
    if explicitly_granted {
        return true;
    }
    let hay = format!("{} {}", emp.role, emp.name).to_lowercase();
    REVIEWER_ROLE_KEYWORDS.iter().any(|kw| hay.contains(kw))
}

fn resolve_reviewer_employee(
    conn: &Connection,
    arguments: &Value,
) -> Result<db::DigitalEmployee, String> {
    if let Some(emp_id) = arguments
        .get("reviewer_employee_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return db::get_employee(conn, emp_id)?
            .ok_or_else(|| format!("未找到指定的审查数字员工 ID: {emp_id}"));
    }
    if let Some(raw_reviewer) = arguments
        .get("reviewer")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let cleaned = raw_reviewer.trim_start_matches('@').trim();
        if let Some(emp) = db::get_employee_by_handle(conn, cleaned)? {
            return Ok(emp);
        }
        let lower = cleaned.to_lowercase();
        let all = db::list_employees(conn, false)?;
        if let Some(emp) = all
            .into_iter()
            .find(|e| e.name.to_lowercase() == lower || e.id == cleaned)
        {
            return Ok(emp);
        }
        return Err(format!(
            "未找到名为「{raw_reviewer}」的数字员工，无法校验审查权限"
        ));
    }
    Err(
        "缺少审查员身份信息：执行打回或验收通过必须提供 reviewer_employee_id 或已注册的审查员 reviewer（如 晓诗）"
            .to_string(),
    )
}

/// 校验调用方是否具备执行审查状态变更（打回返工 / 验收通过）的权限
fn authorize_reviewer_action(
    conn: &Connection,
    arguments: &Value,
    tool_name: &str,
) -> Result<db::DigitalEmployee, String> {
    let emp = resolve_reviewer_employee(conn, arguments)?;
    if !emp.enabled {
        return Err(format!(
            "权限拒绝：数字员工「{}」已停用，无权执行 {tool_name}",
            emp.name
        ));
    }
    if emp.permission_level == "readonly" {
        return Err(format!(
            "权限拒绝：数字员工「{}」为只读权限（readonly），禁止执行状态变更工具 {tool_name}",
            emp.name
        ));
    }
    if !super::client::matches_tool_whitelist(tool_name, &emp.allowed_mcp_tools) {
        return Err(format!(
            "权限拒绝：数字员工「{}」的 MCP 白名单未授权工具 {tool_name}",
            emp.name
        ));
    }
    if !is_reviewer_employee(&emp) {
        return Err(format!(
            "权限拒绝：数字员工「{}」（角色：{}）不属于审查/测试类数字员工，也未被显式授予 reject_and_requeue_task 权限，无权执行打回或验收通过",
            emp.name, emp.role
        ));
    }
    Ok(emp)
}

/// 向产物目录的 REVIEW.md 追加一轮审查记录，保留多轮审查与返工历史
fn append_review_md(out_dir: &Path, entry: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("创建产物目录失败: {e}"))?;
    let review_path = out_dir.join("REVIEW.md");
    let existing = std::fs::read_to_string(&review_path).unwrap_or_default();
    let content = if existing.trim().is_empty() {
        format!("# 任务审查报告\n\n{}\n", entry.trim())
    } else {
        format!("{}\n\n---\n\n{}\n", existing.trim_end(), entry.trim())
    };
    std::fs::write(&review_path, content).map_err(|e| format!("写入 REVIEW.md 失败: {e}"))?;
    Ok(review_path)
}

/// 审查员专用打回返工接口：执行身份权限校验 + 最大返工次数护栏（rework_count / max_reworks）
async fn reject_and_requeue_task_impl(
    state: &Arc<McpShared>,
    root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let task_id = require_task_id(arguments)?;
    let reason = arguments
        .get("reason")
        .or_else(|| arguments.get("note"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if reason.is_empty() {
        return Err("缺少 reason 参数（请填写具体的审查打回原因与发现的问题）".to_string());
    }
    let fix_instructions = arguments
        .get("fix_instructions")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let auto_dispatch = arguments
        .get("auto_dispatch")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    enum ReworkOutcome {
        Escalated {
            task: db::Task,
            reviewer: db::DigitalEmployee,
            max_reworks: i64,
            note: String,
        },
        Requeued {
            task: db::Task,
            reviewer: db::DigitalEmployee,
            new_rework_count: i64,
            max_reworks: i64,
            note: String,
        },
    }

    let outcome = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let reviewer = authorize_reviewer_action(&conn, arguments, "reject_and_requeue_task")?;
        let task =
            db::get_task(&conn, &task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
        if task.clarification_question.is_some() {
            return Err("任务仍在等待澄清，请先回复".into());
        }
        if task.status != "waiting_review" {
            return Err(format!(
                "任务状态为 {}，仅 waiting_review 状态可执行打回返工",
                task.status
            ));
        }
        let max_reworks = task.max_reworks.clamp(0, db::MAX_REWORKS_CAP);
        if task.rework_count >= max_reworks {
            let escalation_note = format!(
                "[{}][已达最大返工上限 {}/{}，升级人工介入] {}{}",
                reviewer.name,
                task.rework_count,
                max_reworks,
                reason,
                fix_instructions
                    .map(|f| format!("\n修复建议：{f}"))
                    .unwrap_or_default()
            );
            db::escalate_task_rework_limit(&conn, &task_id, &escalation_note)?;
            ReworkOutcome::Escalated {
                task,
                reviewer,
                max_reworks,
                note: escalation_note,
            }
        } else {
            let next_round = task.rework_count + 1;
            let formatted_note = format!(
                "[{}][第 {}/{} 次审查打回] {}{}",
                reviewer.name,
                next_round,
                max_reworks,
                reason,
                fix_instructions
                    .map(|f| format!("\n修复指引：{f}"))
                    .unwrap_or_default()
            );
            let new_rework_count =
                db::requeue_task_for_rework(&conn, &task_id, &formatted_note, true)?;
            // 微反思沉淀：将审查打回教训记为待确认工作流经验
            let scope_key = task
                .work_dir
                .clone()
                .or_else(|| task.tags.first().cloned())
                .unwrap_or_default();
            let lesson = format!("任务「{}」审查打回教训：{}", task.title, reason);
            let _ = db::upsert_memory_item(
                &conn,
                "workflow",
                &scope_key,
                "审查打回教训",
                &lesson,
                vec![task.id.clone()],
                0.75,
                "pending_confirm",
            );
            ReworkOutcome::Requeued {
                task,
                reviewer,
                new_rework_count,
                max_reworks,
                note: formatted_note,
            }
        }
    };

    match outcome {
        ReworkOutcome::Escalated {
            task,
            reviewer,
            max_reworks,
            note,
        } => {
            let out_dir = runner::artifact_dir(root, &task);
            let mut entry = format!(
                "## 审查升级人工介入（已达返工上限 {}/{}）\n\n- 结论：升级人工处理（保持 waiting_review）\n- 审查人：{}（@{}）\n- 审查时间：{}\n\n### 打回原因\n\n{}",
                task.rework_count,
                max_reworks,
                reviewer.name,
                reviewer.handle,
                db::now_string(),
                reason
            );
            if let Some(fix) = fix_instructions {
                entry.push_str(&format!("\n\n### 修复建议\n\n{fix}"));
            }
            let review_path = append_review_md(&out_dir, &entry)?;
            let log_line = format!("[MCP 审查/升级人工] {note}");
            append_task_run_log(&task, &log_line);
            state.sink.log(&task_id, &log_line);
            state.sink.status(&task_id, "waiting_review", task.progress);
            state.sink.notify(
                "任务达返工上限，已升级人工处理",
                &format!(
                    "「{}」已返工 {}/{} 次，等待人工决策",
                    task.title, task.rework_count, max_reworks
                ),
            );
            Ok(json!({
                "taskId": task_id,
                "title": task.title,
                "status": "waiting_review",
                "decision": "escalated_to_human",
                "requeued": false,
                "dispatched": false,
                "escalatedToHuman": true,
                "reworkCount": task.rework_count,
                "maxReworks": max_reworks,
                "remainingReworks": 0,
                "reviewer": reviewer.name,
                "reviewerEmployeeId": reviewer.id,
                "reviewNote": note,
                "reviewPath": review_path.to_string_lossy(),
                "message": format!(
                    "任务已达到最大自动返工次数上限（{}/{}），已停止自动打回并升级等待人工决策",
                    task.rework_count, max_reworks
                )
            }))
        }
        ReworkOutcome::Requeued {
            task,
            reviewer,
            new_rework_count,
            max_reworks,
            note,
        } => {
            let out_dir = runner::artifact_dir(root, &task);
            let mut entry = format!(
                "## 第 {}/{} 次审查打回返工\n\n- 结论：打回并重新入队（todo，已开启 auto_run）\n- 审查人：{}（@{}）\n- 审查时间：{}\n\n### 打回原因\n\n{}",
                new_rework_count,
                max_reworks,
                reviewer.name,
                reviewer.handle,
                db::now_string(),
                reason
            );
            if let Some(fix) = fix_instructions {
                entry.push_str(&format!("\n\n### 修复与复测指引\n\n{fix}"));
            }
            let review_path = append_review_md(&out_dir, &entry)?;
            let log_line = format!("[MCP 审查/打回返工] {note}");
            append_task_run_log(&task, &log_line);
            state.sink.log(&task_id, &log_line);
            state.sink.status(&task_id, "todo", 0);
            state.sink.notify(
                "审查员已打回返工",
                &format!(
                    "「{}」第 {}/{} 次打回，已重新入队等待修复",
                    task.title, new_rework_count, max_reworks
                ),
            );

            let mut dispatched = false;
            let mut final_status = "todo";
            let mut dispatch_note: Option<String> = None;
            if auto_dispatch {
                match dispatch_task_impl(state, &json!({ "task_id": task_id })).await {
                    Ok(_) => {
                        dispatched = true;
                        final_status = "running";
                    }
                    Err(err) => {
                        dispatch_note = Some(err);
                    }
                }
            }

            let remaining = (max_reworks - new_rework_count).max(0);
            Ok(json!({
                "taskId": task_id,
                "title": task.title,
                "status": final_status,
                "decision": "reject_and_requeue",
                "requeued": true,
                "dispatched": dispatched,
                "dispatchNote": dispatch_note,
                "escalatedToHuman": false,
                "reworkCount": new_rework_count,
                "maxReworks": max_reworks,
                "remainingReworks": remaining,
                "reviewer": reviewer.name,
                "reviewerEmployeeId": reviewer.id,
                "reviewNote": note,
                "reviewPath": review_path.to_string_lossy()
            }))
        }
    }
}

async fn post_task_review_note_impl(
    state: &Arc<McpShared>,
    root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let task_id = require_task_id(arguments)?;
    let raw_note = arguments
        .get("note")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if raw_note.is_empty() {
        return Err("缺少 note 参数（请填写审查与测试结论）".to_string());
    }
    let decision = arguments
        .get("decision")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("comment_only");
    if !matches!(decision, "comment_only" | "approve" | "reject") {
        return Err("decision 仅支持 comment_only / approve / reject".to_string());
    }

    // reject 统一走带权限控制与最大返工护栏的 reject_and_requeue_task_impl，杜绝绕过护栏
    if decision == "reject" {
        return reject_and_requeue_task_impl(state, root, arguments).await;
    }

    let reviewer_arg = arguments
        .get("reviewer")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (task, new_status, new_progress, reviewer_label, formatted_note) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task =
            db::get_task(&conn, &task_id)?.ok_or_else(|| format!("任务不存在: {task_id}"))?;
        match decision {
            "approve" => {
                let emp = authorize_reviewer_action(&conn, arguments, "post_task_review_note")?;
                if task.status != "waiting_review" {
                    return Err(format!(
                        "任务状态为 {}，仅 waiting_review 状态可执行 approve",
                        task.status
                    ));
                }
                let note = format!("[{}] {raw_note}", emp.name);
                if crate::knowledge::needs_review(&conn, &task_id) {
                    return Err("有待核知识，请由桌面用户审核".into());
                }
                db::apply_review(&conn, &task_id, true, &note)?;
                (task, "done".to_string(), 100i64, emp.name, note)
            }
            _ => {
                let label = reviewer_arg.unwrap_or("数字员工").to_string();
                let note = match reviewer_arg {
                    Some(name) => format!("[{name}] {raw_note}"),
                    None => raw_note.to_string(),
                };
                db::set_task_review_note(&conn, &task_id, &note)?;
                let st = task.status.clone();
                let prog = task.progress;
                (task, st, prog, label, note)
            }
        }
    };

    let out_dir = runner::artifact_dir(root, &task);
    let decision_label = match decision {
        "approve" => "验收通过",
        _ => "审查备注（待人工确认）",
    };
    let entry = format!(
        "## {}\n\n- 结论：{}\n- 审查人：{}\n- 审查时间：{}\n\n### 审查意见\n\n{}",
        decision_label,
        decision_label,
        reviewer_label,
        db::now_string(),
        raw_note
    );
    let review_path = append_review_md(&out_dir, &entry)?;

    let log_line = format!("[MCP 审查/{decision_label}] {formatted_note}");
    append_task_run_log(&task, &log_line);
    state.sink.log(&task_id, &log_line);
    if decision != "comment_only" {
        state.sink.status(&task_id, &new_status, new_progress);
    }
    state.sink.notify(
        "收到任务审查报告",
        &format!("「{}」：{decision_label}", task.title),
    );

    Ok(json!({
        "taskId": task_id,
        "status": new_status,
        "decision": decision,
        "reworkCount": task.rework_count,
        "maxReworks": task.max_reworks,
        "reviewNote": formatted_note,
        "reviewPath": review_path.to_string_lossy()
    }))
}

fn get_app_appearance_impl(root: &Path) -> Result<Value, String> {
    let current = crate::appearance::load_appearance(root);
    let skin_meta = crate::appearance::find_skin(&current.skin);
    Ok(json!({
        "appearance": current,
        "skinName": skin_meta.map(|s| s.name).unwrap_or("海洋"),
        "availableSkins": crate::appearance::skin_catalog_json()
    }))
}

fn update_app_appearance_impl(
    state: &Arc<McpShared>,
    root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let patch: crate::appearance::AppearanceUpdatePatch = serde_json::from_value(arguments.clone())
        .map_err(|e| format!("外观更新参数格式错误: {e}"))?;
    let (updated, clear_wallpaper) = crate::appearance::apply_appearance_patch(root, &patch)?;
    let skin_meta = crate::appearance::find_skin(&updated.skin);
    let skin_name = skin_meta.map(|s| s.name).unwrap_or("海洋");
    let payload = json!({
        "appearance": updated,
        "clearWallpaper": clear_wallpaper,
        "skinName": skin_name,
        "source": "mcp"
    });
    state.sink.appearance_updated(&payload);
    Ok(json!({
        "updated": true,
        "clearWallpaper": clear_wallpaper,
        "skinName": skin_name,
        "appearance": updated
    }))
}

fn submit_fact_candidate_impl(
    state: &Arc<McpShared>,
    root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let subject_key = arguments
        .get("subject_key")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if subject_key.is_empty() {
        return Err("缺少 subject_key 参数".to_string());
    }
    let predicate = arguments
        .get("predicate")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    let fact_value = arguments
        .get("fact_value")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if fact_value.is_empty() {
        return Err("缺少 fact_value 参数".to_string());
    }
    let source_rel_path = arguments
        .get("source_rel_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if source_rel_path.is_empty() {
        return Err("缺少 source_rel_path 参数".to_string());
    }
    let source_quote = arguments
        .get("source_quote")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if source_quote.is_empty() {
        return Err("缺少 source_quote 参数".to_string());
    }
    let confidence = arguments
        .get("confidence")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.8);
    let severity = arguments
        .get("severity")
        .and_then(|v| v.as_str())
        .unwrap_or("warn");
    let work_dir = arguments
        .get("work_dir")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let goal_id = arguments
        .get("goal_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let created_by = arguments
        .get("created_by")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("agent");
    let auto_promote_if_new = arguments
        .get("auto_promote_if_new")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let doc_body = workspace::read_document(root, source_rel_path)?;
    let quote_verified = db::verify_source_quote(&doc_body, source_quote);

    let res = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let source_doc_id = db::get_document_by_rel(&conn, source_rel_path)?.map(|doc| doc.id);
        let auto_promote_if_new = auto_promote_if_new
            && !crate::knowledge::critical(&format!(
                "{subject_key} {predicate} {fact_value} {source_quote}"
            ))
            && source_quote.contains(fact_value)
            && source_doc_id.as_ref().is_some_and(|id| {
                crate::knowledge::view(&conn, id)
                    .is_ok_and(|v| db::verify_source_quote(&v.usable(), source_quote))
            });
        db::submit_fact_candidate_for_goal(
            &conn,
            subject_key,
            predicate,
            fact_value,
            source_doc_id.as_deref(),
            source_rel_path,
            source_quote,
            quote_verified,
            confidence,
            created_by,
            work_dir,
            goal_id,
            severity,
            auto_promote_if_new,
        )?
    };

    if res.outcome == "conflict_created" {
        state.sink.notify(
            "发现业务事实冲突工单",
            &format!(
                "主题「{}」出现新候选值「{}」，请人工裁决",
                res.candidate.subject_key, res.candidate.fact_value
            ),
        );
    }
    serde_json::to_value(res).map_err(|e| format!("序列化结果失败: {e}"))
}

fn list_canonical_facts_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let goal_id = arguments
        .get("goal_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let work_dir = arguments
        .get("work_dir")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let query = arguments
        .get("query")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let status = arguments
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let limit = arguments
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(50)
        .clamp(1, 200) as usize;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let facts = db::list_canonical_facts_for_goal(&conn, goal_id, work_dir, query, status, limit)?;
    let open_conflicts = db::count_open_conflict_tickets(&conn);
    Ok(json!({
        "total": facts.len(),
        "openConflictTickets": open_conflicts,
        "facts": facts
    }))
}

fn list_conflict_tickets_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let goal_id = arguments
        .get("goal_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let status = arguments
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let limit = arguments
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(50)
        .clamp(1, 200) as usize;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let tickets = db::list_conflict_tickets_for_goal(&conn, goal_id, status, limit)?;
    let open_count = db::count_open_conflict_tickets(&conn);
    Ok(json!({
        "total": tickets.len(),
        "openCount": open_count,
        "tickets": tickets
    }))
}

fn resolve_conflict_ticket_impl(
    state: &Arc<McpShared>,
    arguments: &Value,
) -> Result<Value, String> {
    let ticket_id = arguments
        .get("ticket_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if ticket_id.is_empty() {
        return Err("缺少 ticket_id 参数".to_string());
    }
    let decision = arguments
        .get("decision")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if decision.is_empty() {
        return Err("缺少 decision 参数".to_string());
    }
    let resolution_note = arguments
        .get("resolution_note")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let resolved_by = "external";
    let (ticket, canonical_fact) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let (old, new, sev,source): (String, String, String,String) = conn
            .query_row(
                "SELECT existing_value,candidate_value,severity,source_quote||subject_key FROM conflict_tickets WHERE id=?",
                [ticket_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?,r.get(3)?)),
            )
            .map_err(|e| e.to_string())?;
        if sev == "high" || crate::knowledge::critical(&format!("{old} {new} {source}")) {
            return Err("关键事实请在桌面审核收件箱由用户确认".into());
        }
        db::resolve_conflict_ticket(&conn, ticket_id, decision, resolution_note, resolved_by)?
    };
    state.sink.notify(
        "事实冲突工单已裁决",
        &format!("主题「{}」已处理（{}）", ticket.subject_key, ticket.status),
    );
    Ok(json!({
        "ticket": ticket,
        "canonicalFact": canonical_fact
    }))
}

fn get_goal_board_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let goal_id_arg = arguments
        .get("goal_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let group_id_arg = arguments
        .get("group_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let task_limit = arguments
        .get("task_limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(50)
        .clamp(1, 200);

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let goal = if let Some(gid) = goal_id_arg {
        db::get_goal(&conn, gid)?.ok_or_else(|| format!("未找到长期目标: {gid}"))?
    } else if let Some(grp) = group_id_arg {
        let active: Vec<db::Goal> = db::list_goals(&conn, Some(grp))?
            .into_iter()
            .filter(|g| g.status == "active")
            .collect();
        if active.len() != 1 {
            return Err("群内没有唯一活跃目标，请明确传入 goal_id".into());
        }
        active.into_iter().next().ok_or("未找到目标")?
    } else {
        let active: Vec<db::Goal> = db::list_goals(&conn, None)?
            .into_iter()
            .filter(|g| g.status == "active")
            .collect();
        if active.len() == 1 {
            active.into_iter().next().unwrap()
        } else {
            return Err("请提供 goal_id 或 group_id 参数以定位目标看板".to_string());
        }
    };

    let milestones = db::list_goal_milestones(&conn, &goal.id)?;
    let tasks = db::list_tasks_by_goal(&conn, &goal.id, task_limit)?;
    let pending_events = db::list_unhandled_goal_events(&conn, Some(&goal.id), 20)?;

    let mut todo_cnt = 0usize;
    let mut running_cnt = 0usize;
    let mut waiting_review_cnt = 0usize;
    let mut done_cnt = 0usize;
    let mut failed_cnt = 0usize;
    for t in &tasks {
        match t.status.as_str() {
            "todo" => todo_cnt += 1,
            "running" => running_cnt += 1,
            "waiting_review" => waiting_review_cnt += 1,
            "done" => done_cnt += 1,
            "failed" => failed_cnt += 1,
            _ => {}
        }
    }
    let completed_milestones = milestones
        .iter()
        .filter(|m| m.status == "completed")
        .count();

    let compact_tasks: Vec<Value> = tasks
        .iter()
        .map(|t| {
            json!({
                "id": t.id,
                "title": t.title,
                "status": t.status,
                "priority": t.priority,
                "milestoneId": t.milestone_id,
                "dependsOn": t.depends_on,
                "verifyCmd": t.verify_cmd,
                "progress": t.progress,
                "reviewNote": t.review_note,
                "updatedAt": t.updated_at
            })
        })
        .collect();

    Ok(json!({
        "goal": goal,
        "milestones": milestones,
        "milestoneSummary": {
            "total": milestones.len(),
            "completed": completed_milestones
        },
        "tasks": compact_tasks,
        "taskSummary": {
            "total": tasks.len(),
            "todo": todo_cnt,
            "running": running_cnt,
            "waitingReview": waiting_review_cnt,
            "done": done_cnt,
            "failed": failed_cnt
        },
        "oversight":crate::goal_engine::board(&conn,&goal.id)?,
        "pendingEvents": pending_events
    }))
}

fn upsert_goal_milestones_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let goal_id = arguments
        .get("goal_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if goal_id.is_empty() {
        return Err("缺少 goal_id 参数".to_string());
    }
    let raw_items = arguments
        .get("milestones")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "缺少 milestones 数组参数".to_string())?;
    if raw_items.is_empty() {
        return Err("milestones 不能为空数组".to_string());
    }

    let mut inputs = Vec::with_capacity(raw_items.len());
    for (idx, item) in raw_items.iter().enumerate() {
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if title.is_empty() {
            return Err(format!("第 {} 个里程碑缺少 title", idx + 1));
        }
        inputs.push(db::GoalMilestoneInput {
            id: item
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            seq: item.get("seq").and_then(|v| v.as_i64()),
            title,
            description: item
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            acceptance_criteria: item
                .get("acceptance_criteria")
                .or_else(|| item.get("acceptanceCriteria"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            verify_cmd: item
                .get("verify_cmd")
                .or_else(|| item.get("verifyCmd"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            status: item
                .get("status")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            blocked_reason: item
                .get("blocked_reason")
                .or_else(|| item.get("blockedReason"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            owner_employee_id: item
                .get("owner_employee_id")
                .or_else(|| item.get("ownerEmployeeId"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            reviewer_employee_id: item
                .get("reviewer_employee_id")
                .or_else(|| item.get("reviewerEmployeeId"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            require_review: item
                .get("require_review")
                .or_else(|| item.get("requireReview"))
                .and_then(|v| v.as_bool()),
            baseline_artifacts: item
                .get("baseline_artifacts")
                .or_else(|| item.get("baselineArtifacts"))
                .and_then(|v| serde_json::from_value(v.clone()).ok()),
        });
    }

    let planning_phase = arguments
        .get("planning_phase")
        .or_else(|| arguments.get("planningPhase"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (goal, milestones) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let current = crate::goal_engine::policy::active(&conn, goal_id)?;
        if planning_phase.is_some_and(|p| !matches!(p, "planning" | "awaiting_approval")) {
            return Err("请由用户批准计划，不能通过工具跳过审批".into());
        }
        if current.planning_phase == "awaiting_approval" {
            return Err("请先退回待审批计划".into());
        }
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let ms = if let Some(reason) = arguments["revision_reason"].as_str() {
            if planning_phase.is_some() {
                return Err("授权内调序不允许变更阶段状态".into());
            }
            crate::goal_engine::planner::adjust_pending(&tx, &current, &inputs, reason)?
        } else {
            if db::get_chat_group(&conn, &current.group_id)?.is_some() {
                crate::goal_engine::planner::staff(&conn, &current, &mut inputs)?;
            }
            let ms = db::upsert_goal_milestones(&conn, goal_id, &inputs)?;
            crate::goal_engine::planner::snapshot(&conn, goal_id, "负责人提交计划")?;
            if matches!(current.planning_phase.as_str(), "executing" | "verifying")
                && planning_phase.is_none()
            {
                db::update_goal_planning_phase(&conn, goal_id, "awaiting_approval")?;
            }
            if let Some(phase) = planning_phase {
                db::update_goal_planning_phase(&conn, goal_id, phase)?;
            }
            ms
        };
        let g = db::get_goal(&conn, goal_id)?.ok_or("目标不存在")?;
        tx.commit().map_err(|e| e.to_string())?;
        (g, ms)
    };

    state.sink.notify(
        "长期目标里程碑已更新",
        &format!("目标「{}」现有 {} 个里程碑", goal.title, milestones.len()),
    );
    Ok(json!({
        "goal": goal,
        "milestones": milestones,
        "total": milestones.len()
    }))
}

fn resolve_milestone_review_impl(
    state: &Arc<McpShared>,
    workspace_root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let milestone_id = arguments
        .get("milestone_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if milestone_id.is_empty() {
        return Err("缺少 milestone_id 参数".to_string());
    }
    let decision = arguments
        .get("decision")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if !matches!(decision, "approve" | "reject") {
        return Err("decision 仅支持 approve 或 reject".to_string());
    }
    let summary = arguments
        .get("summary")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if summary.is_empty() {
        return Err("缺少 summary 验收意见".to_string());
    }
    let blocked_reason_arg = arguments
        .get("blocked_reason")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let explicit_paths: Vec<String> = arguments
        .get("baseline_paths")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();

    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let reviewer = authorize_reviewer_action(&conn, arguments, "resolve_milestone_review")?;
    let ms = db::get_goal_milestone(&conn, milestone_id)?.ok_or("里程碑不存在")?;
    let rid = arguments["review_task_id"]
        .as_str()
        .ok_or("缺少 review_task_id")?;
    let ticket = arguments["review_ticket"]
        .as_str()
        .ok_or("缺少 review_ticket")?;
    if ms.status != "verifying" || ms.review_task_id.as_deref() != Some(rid) {
        return Err("审核任务已过期或已裁决".into());
    }
    let review = db::get_task(&conn, rid)?.ok_or("审核任务不存在")?;
    if review.status != "running"
        || review.employee_id.as_ref() != Some(&reviewer.id)
        || review.milestone_id.as_deref() != Some(milestone_id)
        || !conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM goal_review_sessions WHERE task_id=?1 AND ticket=?2)",
                [rid, ticket],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|e| e.to_string())?
    {
        return Err("审核岗位、运行状态或本次审核凭据不符".into());
    }
    crate::goal_engine::policy::admission(&conn, &review)?;
    let bound: Vec<_> = db::all_goal_tasks(&conn, &ms.goal_id)?
        .into_iter()
        .filter(|t| {
            t.milestone_id.as_deref() == Some(milestone_id)
                && !t.tags.iter().any(|tag| tag == "milestone-review")
        })
        .collect();
    if bound.is_empty()
        || bound
            .iter()
            .any(|t| t.status != "done" || t.employee_id.as_ref() == Some(&reviewer.id))
    {
        return Err("必须由独立审核员验收全部已交付任务".into());
    }
    for path in &explicit_paths {
        let file = Path::new(path).canonicalize().map_err(|e| e.to_string())?;
        if !std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() > 0)
            || !bound.iter().any(|t| {
                crate::runner::output_dir_for(workspace_root, &t.id)
                    .canonicalize()
                    .is_ok_and(|d| file.starts_with(d))
            })
        {
            return Err("基线必须来自当前阶段交付任务的非空文件".into());
        }
    }
    conn.execute("DELETE FROM goal_review_sessions WHERE task_id=?1", [rid])
        .map_err(|e| e.to_string())?;
    let result = if decision == "approve" {
        let mut updated = db::update_goal_milestone_status(&conn, &ms.id, "completed", None)?;
        let baselines = if !explicit_paths.is_empty() {
            explicit_paths
                .iter()
                .map(|p| {
                    let title = Path::new(p)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(p)
                        .to_string();
                    let raw = std::fs::read_to_string(p).unwrap_or_default();
                    let excerpt: String = raw
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(240)
                        .collect();
                    db::MilestoneBaselineArtifact {
                        task_id: None,
                        title,
                        path: p.clone(),
                        summary: if excerpt.is_empty() {
                            summary.chars().take(200).collect()
                        } else {
                            excerpt
                        },
                    }
                })
                .collect()
        } else if updated.baseline_artifacts.is_empty() {
            crate::commands::goals::collect_default_milestone_baselines(
                &conn,
                workspace_root,
                &ms.goal_id,
                &ms.id,
                ms.review_task_id.as_deref(),
            )
        } else {
            updated.baseline_artifacts.clone()
        };
        if baselines.is_empty() {
            return Err("缺少可复核的交付文件".into());
        }
        crate::goal_engine::evidence::seal(&conn, &ms.id, &baselines)?;
        if !baselines.is_empty() {
            updated = db::set_goal_milestone_baselines(&conn, &ms.id, &baselines)?;
        }
        db::record_goal_event(
            &conn,
            &ms.goal_id,
            "milestone_verified",
            ms.review_task_id.as_deref(),
            &json!({
                "milestoneId": ms.id,
                "seq": ms.seq,
                "title": ms.title,
                "reviewer": reviewer.name,
                "detail": summary.chars().take(400).collect::<String>(),
                "baselineCount": updated.baseline_artifacts.len(),
            })
            .to_string(),
        )?;

        // 激活下一待办里程碑；若全部完成则切入 verifying 并自动汇编终版交付报告
        let all_ms = db::list_goal_milestones(&conn, &ms.goal_id).unwrap_or_default();
        let mut next_milestone_id: Option<String> = None;
        if all_ms.iter().all(|x| x.status == "completed") {
            db::update_goal_planning_phase(&conn, &ms.goal_id, "verifying")?;
            let _ = crate::commands::goals::compile_goal_final_report_inner(
                &conn,
                workspace_root,
                &ms.goal_id,
            );
            db::record_goal_event(
                &conn,
                &ms.goal_id,
                "all_milestones_completed",
                None,
                &json!({ "milestoneCount": all_ms.len() }).to_string(),
            )?;
        } else if let Some(next_ms) = all_ms
            .iter()
            .find(|x| x.status != "completed")
            .filter(|x| x.status == "pending")
        {
            let _ = db::update_goal_milestone_status(&conn, &next_ms.id, "in_progress", None);
            next_milestone_id = Some(next_ms.id.clone());
        }

        let goal = db::get_goal(&conn, &ms.goal_id)?;
        json!({
            "decision": "approve",
            "reviewer": reviewer.name,
            "milestone": updated,
            "nextMilestoneId": next_milestone_id,
            "goalPhase": goal.as_ref().map(|g| g.planning_phase.as_str()),
        })
    } else {
        let reason = blocked_reason_arg.unwrap_or(summary);
        let retry = bound
            .iter()
            .all(|t| t.auto_run && t.rework_count < t.max_reworks);
        let updated = if retry {
            for t in &bound {
                db::requeue_task_for_rework(&conn, &t.id, reason, true)?;
            }
            db::set_goal_milestone_baselines(&conn, &ms.id, &[])?;
            db::update_goal_milestone_status(&conn, &ms.id, "in_progress", None)?
        } else {
            crate::goal_engine::policy::decision(
                &conn,
                &ms.goal_id,
                &format!("{} 不能继续自动返工：{reason}", ms.title),
            )?;
            db::update_goal_milestone_status(&conn, &ms.id, "blocked", Some(reason))?
        };
        db::set_goal_milestone_review_task(&conn, &ms.id, None)?;
        db::record_goal_event(
            &conn,
            &ms.goal_id,
            "milestone_verify_failed",
            ms.review_task_id.as_deref(),
            &json!({
                "milestoneId": ms.id,
                "seq": ms.seq,
                "title": ms.title,
                "reviewer": reviewer.name,
                "reason": reason.chars().take(400).collect::<String>(),
            })
            .to_string(),
        )?;
        json!({
            "decision": "reject",
            "reviewer": reviewer.name,
            "milestone": updated,
        })
    };
    tx.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

fn compile_goal_report_impl(
    state: &Arc<McpShared>,
    workspace_root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let goal_id = arguments
        .get("goal_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if goal_id.is_empty() {
        return Err("缺少 goal_id 参数".to_string());
    }
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let dto =
        crate::commands::goals::compile_goal_final_report_inner(&conn, workspace_root, goal_id)?;
    serde_json::to_value(dto).map_err(|e| format!("序列化交付报告失败: {e}"))
}

async fn distill_sop_draft_impl(
    state: &Arc<McpShared>,
    workspace_root: &Path,
    arguments: &Value,
) -> Result<Value, String> {
    let source_kind = arguments
        .get("source_kind")
        .or_else(|| arguments.get("sourceKind"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let source = match source_kind {
        "task" => {
            let task_id = arguments
                .get("task_id")
                .or_else(|| arguments.get("taskId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            if task_id.is_empty() {
                return Err("source_kind=task 时必须提供 task_id".to_string());
            }
            crate::sop_distill::DistillSource::Task { task_id }
        }
        "pipeline_batch" => {
            let task_ids: Vec<String> = arguments
                .get("task_ids")
                .or_else(|| arguments.get("taskIds"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let root_task_id = arguments
                .get("root_task_id")
                .or_else(|| arguments.get("rootTaskId"))
                .or_else(|| arguments.get("batch_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            crate::sop_distill::DistillSource::PipelineBatch {
                task_ids,
                root_task_id,
            }
        }
        "chat_group" => {
            let group_id = arguments
                .get("group_id")
                .or_else(|| arguments.get("groupId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            if group_id.is_empty() {
                return Err("source_kind=chat_group 时必须提供 group_id".to_string());
            }
            let limit_messages = arguments
                .get("limit_messages")
                .or_else(|| arguments.get("limitMessages"))
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            crate::sop_distill::DistillSource::ChatGroup {
                group_id,
                limit_messages,
            }
        }
        _ => return Err("source_kind 仅支持 task / pipeline_batch / chat_group".to_string()),
    };
    let req = crate::sop_distill::SopDistillRequest {
        source,
        hint_name: arguments
            .get("hint_name")
            .or_else(|| arguments.get("hintName"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        include_anti_patterns: arguments
            .get("include_anti_patterns")
            .or_else(|| arguments.get("includeAntiPatterns"))
            .and_then(Value::as_bool)
            .unwrap_or(true),
        include_verify_cmd: arguments
            .get("include_verify_cmd")
            .or_else(|| arguments.get("includeVerifyCmd"))
            .and_then(Value::as_bool)
            .unwrap_or(true),
    };
    let evidence = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::sop_distill::collect_source_evidence(&conn, workspace_root, &req.source)?
    };
    let draft = crate::sop_distill::distill_from_evidence(workspace_root, &req, &evidence).await?;
    serde_json::to_value(draft).map_err(|e| format!("序列化 SOP 草案失败: {e}"))
}

fn propose_playbook_sop_impl(state: &Arc<McpShared>, arguments: &Value) -> Result<Value, String> {
    let req: crate::sop_distill::ProposeSopRequest = serde_json::from_value(arguments.clone())
        .map_err(|e| format!("propose_playbook_sop 参数格式错误: {e}"))?;
    let sop_name = req.draft.name.clone();
    let res = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        crate::sop_distill::propose_playbook_sop(&conn, req)?
    };
    if res.accepted {
        state.sink.notify(
            "收到新的 SOP 沉淀提案",
            &format!("「{sop_name}」已进入参谋收件箱，等待确认采纳"),
        );
    }
    serde_json::to_value(res).map_err(|e| format!("序列化 SOP 提案结果失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{self, ConfigBundle};
    use crate::runner::EventSink;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, RwLock};

    mod l4;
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

    #[tokio::test]
    async fn external_task_lists_apply_scope_before_limits_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(dir.path());
        let available = seed_task(&state, "可领取");
        let private = seed_task(&state, "项目任务");
        let pending = seed_task(&state, "待归类");
        {
            let conn = state.db.lock().unwrap();
            conn.execute("INSERT INTO projects(id,name) VALUES('p','项目')", [])
                .unwrap();
            conn.execute(
                "UPDATE tasks SET project_id='p',priority=2 WHERE id=?1",
                [private],
            )
            .unwrap();
            conn.execute(
                "UPDATE tasks SET blocked='pending_project' WHERE id=?1",
                [pending],
            )
            .unwrap();
        }
        let result = call_tool(&state, "list_pending_tasks", &json!({"limit":1})).await;
        let tasks: Vec<Value> =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0]["id"], available);
        let listed = list_tasks_impl(&state, &json!({})).unwrap();
        assert_eq!(listed["total"], 1);
        assert_eq!(listed["statusCounts"]["all"], 1);
        assert_eq!(listed["tasks"][0]["id"], available);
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
    fn existing_claim_survives_restart_and_is_consumed_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).unwrap();
        let old = test_state(root);
        let id = seed_task(&old, "隔离演练");
        let claimed = claim_task_impl(&old, root, &id).unwrap();
        let token = claimed["claimToken"].as_str().unwrap();
        drop(old);
        let new = test_state(root);
        {
            let c = new.db.lock().unwrap();
            assert_eq!(db::reset_interrupted_tasks(&c).unwrap(), 0);
            assert_eq!(db::list_external_runs(&c).unwrap().len(), 1);
        }
        assert!(claim_task_impl(&new, root, &id).is_err());
        complete_task_impl(&new, root, &id, token, "首次回传").unwrap();
        assert!(complete_task_impl(&new, root, &id, token, "旧回传").is_err());
        let c = new.db.lock().unwrap();
        assert_eq!(db::list_task_runs(&c, &id).unwrap().len(), 1);
        assert!(db::list_external_runs(&c).unwrap().is_empty());
        assert_eq!(
            db::get_task(&c, &id).unwrap().unwrap().status,
            "waiting_review"
        );
        let body =
            std::fs::read_to_string(root.join("outputs").join(id).join("RESULT.md")).unwrap();
        assert!(body.contains("首次回传") && !body.contains("旧回传"));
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

    #[tokio::test]
    async fn search_workspace_docs_supports_filters_and_limit() {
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

        assert!(
            search_workspace_docs_impl(&state, &json!({ "query": "  " }))
                .await
                .is_err()
        );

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
        .await
        .expect("带过滤条件的 MCP 检索应成功");
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["hits"][0]["relPath"], "meetings/2026-12-04.md");

        let limited = search_workspace_docs_impl(&state, &json!({ "query": "对账", "limit": 2 }))
            .await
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

    #[tokio::test]
    async fn dispatch_task_enforces_status_dependencies_mode_and_concurrency() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);

        // 1. 不存在的任务应拒绝
        assert!(dispatch_task_impl(&state, &json!({ "task_id": "missing" }))
            .await
            .is_err());

        // 2. 已完成的任务不能重复派发
        let done_id = seed_task(&state, "已完成任务");
        {
            let conn = state.db.lock().unwrap();
            db::set_task_status(&conn, &done_id, "done", Some(100)).unwrap();
        }
        assert!(dispatch_task_impl(&state, &json!({ "task_id": done_id }))
            .await
            .is_err());

        // 3. 前置依赖未完成时应拒绝派发
        let dep_id = seed_task(&state, "前置任务");
        let child = create_subtask_impl(
            &state,
            &json!({
                "title": "下游任务",
                "depends_on": [dep_id]
            }),
        )
        .unwrap();
        let child_id = child["taskId"].as_str().unwrap().to_string();
        let dep_err = dispatch_task_impl(&state, &json!({ "task_id": child_id }))
            .await
            .unwrap_err();
        assert!(dep_err.contains("前置任务尚未完成"));

        // 4. 桌面工具不可通过 MCP dispatch_task 派发
        let desktop_task = seed_task(&state, "桌面任务");
        let mode_err = dispatch_task_impl(
            &state,
            &json!({ "task_id": desktop_task, "tool_key": "claude_desktop" }),
        )
        .await
        .unwrap_err();
        assert!(mode_err.contains("仅支持 CLI 模式"));

        // 5. 达到并发上限时拒绝派发
        {
            let mut map = state.running.lock().unwrap();
            map.insert(
                "busy-1".to_string(),
                RunningProc::new(0, "codex_cli".to_string(), runner::RunKind::Cli),
            );
            map.insert(
                "busy-2".to_string(),
                RunningProc::new(0, "codex_cli".to_string(), runner::RunKind::Cli),
            );
        }
        let cap_err = dispatch_task_impl(&state, &json!({ "task_id": desktop_task }))
            .await
            .unwrap_err();
        assert!(cap_err.contains("并发已达上限"));
    }

    #[tokio::test]
    async fn dispatch_task_and_get_task_result_close_orchestration_loop() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);

        // 注入一个轻量级测试 CLI 工具，把交付产物直接写入 {output_dir}
        {
            let mut bundle = state.cfg.write().unwrap();
            let (executable, args_template) = if cfg!(target_os = "windows") {
                (
                    "node".to_string(),
                    vec![
                        "-e".to_string(),
                        "const fs=require('fs'),p=require('path'),d=process.argv[1];fs.writeFileSync(p.join(d,'RESULT.md'),'# 交付完成\\n\\n已处理任务');fs.writeFileSync(p.join(d,'report.md'),'详细报告');console.log('done')"
                            .to_string(),
                        "{output_dir}".to_string(),
                    ],
                )
            } else {
                (
                    "/bin/sh".to_string(),
                    vec![
                        "-c".to_string(),
                        "printf '# 交付完成\\n\\n已处理任务' > \"$1/RESULT.md\" && printf '详细报告' > \"$1/report.md\" && echo done"
                            .to_string(),
                        "_".to_string(),
                        "{output_dir}".to_string(),
                    ],
                )
            };
            bundle.tools.tools.insert(
                "mock_cli".to_string(),
                config::ToolDef {
                    name: "Mock CLI".to_string(),
                    mode: "cli".to_string(),
                    executable,
                    args_template,
                    context_file: Some("AGENTS.md".to_string()),
                    quota: Some(config::QuotaRule {
                        quota_type: "daily_limit".to_string(),
                        max_requests_per_5h: None,
                        monthly_budget_usd: None,
                        max_requests_per_day: Some(100),
                        warn_threshold: 0.8,
                    }),
                    mcp_enabled: false,
                    auto_paste: false,
                    auto_submit: false,
                    auto_paste_delay_ms: None,
                    mcp_short_prompt: false,
                    usage_format: None,
                    usage_aggregate: None,
                    fallback_tools: Vec::new(),
                    timeout_seconds: Some(30),
                },
            );
        }

        let created = create_subtask_impl(
            &state,
            &json!({
                "title": "总控编排测试",
                "description": "生成交付报告",
                "assigned_tool": "mock_cli",
                "auto_approve": true
            }),
        )
        .expect("创建子任务");
        let task_id = created["taskId"].as_str().unwrap().to_string();

        let dispatched = dispatch_task_impl(&state, &json!({ "task_id": task_id }))
            .await
            .expect("应成功派发 CLI 任务");
        assert_eq!(dispatched["dispatched"], true);
        assert_eq!(dispatched["toolKey"], "mock_cli");

        // 等待后台 monitor_cli 收尾（最多 20 秒，兼容 CI 高并发冷启动）
        let mut final_res = Value::Null;
        for _ in 0..200 {
            let res = get_task_result_impl(
                &state,
                root,
                &json!({ "task_id": task_id, "include_log_lines": 20 }),
            )
            .expect("查询结果应成功");
            final_res = res.clone();
            if matches!(
                res["status"].as_str(),
                Some("done" | "waiting_review" | "failed")
            ) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }

        assert_eq!(
            final_res["status"], "done",
            "auto_approve 任务应自动流转 done，实际结果: {final_res}"
        );
        assert!(
            final_res["resultMarkdown"]
                .as_str()
                .unwrap_or_default()
                .contains("交付完成"),
            "应返回 RESULT.md 内容"
        );
        assert!(
            final_res["runs"]
                .as_array()
                .is_some_and(|runs| !runs.is_empty()),
            "应包含执行历史"
        );

        // 按 artifact_path 读取指定交付文件，并验证越权路径被拒绝
        let with_artifact = get_task_result_impl(
            &state,
            root,
            &json!({ "task_id": task_id, "artifact_path": "report.md" }),
        )
        .expect("读取指定产物应成功");
        assert!(with_artifact["artifactContent"]
            .as_str()
            .unwrap_or_default()
            .contains("详细报告"));
        assert!(get_task_result_impl(
            &state,
            root,
            &json!({ "task_id": task_id, "artifact_path": "../secret.txt" }),
        )
        .is_err());
    }

    #[test]
    fn import_and_list_workspace_docs_via_mcp() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);

        let src_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            src_dir.path().join("weekly.md"),
            "---\ntitle: 研发周会纪要\ntags: [周会]\n---\n\n讨论了数字员工与群聊排期。",
        )
        .unwrap();
        std::fs::write(
            src_dir.path().join("notes.txt"),
            "临时记录：支持目录批量导入。",
        )
        .unwrap();

        let imported = import_workspace_docs_impl(
            &state,
            root,
            &json!({
                "doc_type": "meeting",
                "path": src_dir.path().to_string_lossy(),
                "tags": ["导入"]
            }),
        )
        .expect("批量导入目录应成功");
        assert_eq!(imported["importedCount"], 2);
        assert_eq!(imported["docType"], "meeting");

        let all_meetings =
            list_workspace_docs_impl(&state, &json!({ "doc_type": "meeting", "limit": 10 }))
                .expect("列出会议纪要应成功");
        assert_eq!(all_meetings["total"], 2);

        let tagged =
            list_workspace_docs_impl(&state, &json!({ "doc_type": "meeting", "tag": "周会" }))
                .expect("按标签过滤应成功");
        assert_eq!(tagged["total"], 1);
        assert_eq!(tagged["docs"][0]["title"], "研发周会纪要");
    }

    #[test]
    fn list_tasks_supports_status_and_employee_handle_filters() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);

        let jase_id = {
            let conn = state.db.lock().unwrap();
            let seeded = db::seed_default_employees(&conn, true).unwrap();
            seeded.into_iter().find(|e| e.handle == "Jase").unwrap().id
        };

        let mut t1 = db::Task::new(
            "实现群聊引擎".into(),
            "核心开发".into(),
            None,
            false,
            vec![],
        );
        t1.employee_id = Some(jase_id.clone());
        t1.status = "waiting_review".to_string();
        let t2 = db::Task::new("普通待办".into(), String::new(), None, false, vec![]);
        {
            let conn = state.db.lock().unwrap();
            db::insert_task(&conn, &t1).unwrap();
            db::insert_task(&conn, &t2).unwrap();
        }

        let by_handle = list_tasks_impl(
            &state,
            &json!({ "employee_handle": "@jase", "status": "waiting_review" }),
        )
        .expect("按员工 handle 查询应成功");
        assert_eq!(by_handle["total"], 1);
        assert_eq!(by_handle["tasks"][0]["id"], t1.id);

        let all = list_tasks_impl(&state, &json!({ "status": "all" })).expect("查询全部任务应成功");
        assert_eq!(all["total"], 2);
    }

    #[tokio::test]
    async fn post_task_review_note_supports_comment_approve_and_reject() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        {
            let conn = state.db.lock().unwrap();
            db::seed_default_employees(&conn, true).unwrap();
        }
        let task_id = seed_task(&state, "验证 Jase 的修改");

        let commented = post_task_review_note_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "note": "初审发现 1 个边界问题，待修复后复测。",
                "reviewer": "晓诗"
            }),
        )
        .await
        .expect("comment_only 应成功");
        assert_eq!(commented["status"], "todo");
        assert!(std::path::Path::new(commented["reviewPath"].as_str().unwrap()).exists());

        assert!(post_task_review_note_impl(
            &state,
            root,
            &json!({ "task_id": task_id, "note": "通过", "decision": "approve", "reviewer": "晓诗" })
        )
        .await
        .is_err());

        {
            let conn = state.db.lock().unwrap();
            db::set_task_status(&conn, &task_id, "waiting_review", Some(100)).unwrap();
        }
        let approved = post_task_review_note_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "note": "全部单测与 clippy 均通过，建议合并。",
                "decision": "approve",
                "reviewer": "晓诗"
            }),
        )
        .await
        .expect("approve 应成功");
        assert_eq!(approved["status"], "done");
        let conn = state.db.lock().unwrap();
        let saved = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(saved.status, "done");
        assert!(saved.review_note.unwrap_or_default().contains("[晓诗]"));
    }

    #[tokio::test]
    async fn reject_and_requeue_task_enforces_reviewer_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let (jase_id, xiaoshi_id) = {
            let conn = state.db.lock().unwrap();
            let seeded = db::seed_default_employees(&conn, true).unwrap();
            let jase = seeded
                .iter()
                .find(|e| e.handle == "Jase")
                .unwrap()
                .id
                .clone();
            let xiaoshi = seeded
                .iter()
                .find(|e| e.handle == "晓诗")
                .unwrap()
                .id
                .clone();
            (jase, xiaoshi)
        };
        let task_id = seed_task(&state, "权限校验测试任务");
        {
            let conn = state.db.lock().unwrap();
            db::set_task_status(&conn, &task_id, "waiting_review", Some(100)).unwrap();
        }

        // 1. 缺少审查员身份应拒绝
        let err_missing = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({ "task_id": task_id, "reason": "缺少单测" }),
        )
        .await
        .unwrap_err();
        assert!(err_missing.contains("缺少审查员身份"));

        // 2. 非审查类开发员工（即便白名单为 "*"）应拒绝
        let err_dev = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "reason": "开发越权打回",
                "reviewer_employee_id": jase_id
            }),
        )
        .await
        .unwrap_err();
        assert!(err_dev.contains("权限拒绝"));

        // 3. 只读权限的审查员应拒绝
        let ro_id = {
            let conn = state.db.lock().unwrap();
            db::insert_employee(
                &conn,
                &db::EmployeeInput {
                    name: "只读质检".to_string(),
                    handle: "只读质检".to_string(),
                    role: Some("代码审查与测试工程师".to_string()),
                    profile: None,
                    avatar_color: None,
                    bio: None,
                    persona_prompt: None,
                    skills: None,
                    runtime_mode: Some("cli_agent".to_string()),
                    tool_key: None,
                    default_work_dir: None,
                    default_verify_cmd: None,
                    permission_level: Some("readonly".to_string()),
                    allowed_mcp_tools: Some(vec!["*".to_string()]),
                    enabled: Some(true),
                },
            )
            .unwrap()
            .id
        };
        let err_ro = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "reason": "只读尝试打回",
                "reviewer_employee_id": ro_id
            }),
        )
        .await
        .unwrap_err();
        assert!(err_ro.contains("readonly"));

        // 4. 停用审查员应拒绝
        let disabled_id = {
            let conn = state.db.lock().unwrap();
            db::insert_employee(
                &conn,
                &db::EmployeeInput {
                    name: "停用质检".to_string(),
                    handle: "停用质检".to_string(),
                    role: Some("代码审查与测试工程师".to_string()),
                    profile: None,
                    avatar_color: None,
                    bio: None,
                    persona_prompt: None,
                    skills: None,
                    runtime_mode: Some("cli_agent".to_string()),
                    tool_key: None,
                    default_work_dir: None,
                    default_verify_cmd: None,
                    permission_level: Some("workspace".to_string()),
                    allowed_mcp_tools: Some(vec!["*".to_string()]),
                    enabled: Some(false),
                },
            )
            .unwrap()
            .id
        };
        let err_disabled = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "reason": "停用尝试打回",
                "reviewer_employee_id": disabled_id
            }),
        )
        .await
        .unwrap_err();
        assert!(err_disabled.contains("已停用"));

        // 5. 白名单未授权该工具的审查员应拒绝
        let narrow_id = {
            let conn = state.db.lock().unwrap();
            db::insert_employee(
                &conn,
                &db::EmployeeInput {
                    name: "受限质检".to_string(),
                    handle: "受限质检".to_string(),
                    role: Some("代码审查与测试工程师".to_string()),
                    profile: None,
                    avatar_color: None,
                    bio: None,
                    persona_prompt: None,
                    skills: None,
                    runtime_mode: Some("cli_agent".to_string()),
                    tool_key: None,
                    default_work_dir: None,
                    default_verify_cmd: None,
                    permission_level: Some("workspace".to_string()),
                    allowed_mcp_tools: Some(vec!["get_task_result".to_string()]),
                    enabled: Some(true),
                },
            )
            .unwrap()
            .id
        };
        let err_wl = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "reason": "未授权白名单打回",
                "reviewer_employee_id": narrow_id
            }),
        )
        .await
        .unwrap_err();
        assert!(err_wl.contains("白名单未授权"));

        // 6. 非审查角色但显式授予 reject_and_requeue_task 的员工允许执行
        let granted_id = {
            let conn = state.db.lock().unwrap();
            db::insert_employee(
                &conn,
                &db::EmployeeInput {
                    name: "技术负责人".to_string(),
                    handle: "techlead".to_string(),
                    role: Some("技术负责人".to_string()),
                    profile: None,
                    avatar_color: None,
                    bio: Some("负责架构拍板".to_string()),
                    persona_prompt: None,
                    skills: Some(Vec::new()),
                    runtime_mode: Some("cli_agent".to_string()),
                    tool_key: None,
                    default_work_dir: None,
                    default_verify_cmd: None,
                    permission_level: Some("workspace".to_string()),
                    allowed_mcp_tools: Some(vec!["reject_and_requeue_task".to_string()]),
                    enabled: Some(true),
                },
            )
            .unwrap()
            .id
        };
        let ok = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "reason": "接口契约不完整，需补充错误码",
                "reviewer_employee_id": granted_id
            }),
        )
        .await
        .expect("显式授权 reject_and_requeue_task 应允许打回");
        assert_eq!(ok["requeued"], true);
        assert_eq!(ok["status"], "todo");
        assert_eq!(ok["reworkCount"], 1);
        let _ = xiaoshi_id;
    }

    #[tokio::test]
    async fn reject_and_requeue_task_requeues_within_guardrail_and_escalates_at_limit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let xiaoshi_id = {
            let conn = state.db.lock().unwrap();
            let seeded = db::seed_default_employees(&conn, true).unwrap();
            seeded.into_iter().find(|e| e.handle == "晓诗").unwrap().id
        };

        let created = create_subtask_impl(
            &state,
            &json!({
                "title": "返工护栏压测任务",
                "description": "验证最大返工次数上限",
                "max_reworks": 2
            }),
        )
        .expect("创建任务");
        let task_id = created["taskId"].as_str().unwrap().to_string();
        assert_eq!(created["maxReworks"], 2);

        // 第 1 轮待审 -> 审查打回（1/2）
        {
            let conn = state.db.lock().unwrap();
            db::set_task_status(&conn, &task_id, "waiting_review", Some(100)).unwrap();
        }
        let r1 = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "reason": "缺少空值保护",
                "fix_instructions": "在 parser.rs 增加 None 分支单测",
                "reviewer_employee_id": xiaoshi_id
            }),
        )
        .await
        .expect("第 1 次打回应成功入队");
        assert_eq!(r1["requeued"], true);
        assert_eq!(r1["escalatedToHuman"], false);
        assert_eq!(r1["status"], "todo");
        assert_eq!(r1["reworkCount"], 1);
        assert_eq!(r1["maxReworks"], 2);
        assert_eq!(r1["remainingReworks"], 1);
        {
            let conn = state.db.lock().unwrap();
            let task = db::get_task(&conn, &task_id).unwrap().unwrap();
            assert_eq!(task.status, "todo");
            assert!(task.auto_run, "打回返工后应开启 auto_run 供巡检接力");
            assert_eq!(task.rework_count, 1);
            assert!(task
                .review_note
                .as_deref()
                .unwrap_or_default()
                .contains("第 1/2 次审查打回"));
        }

        // 第 2 轮待审 -> 通过 post_task_review_note(decision="reject") 打回（2/2），验证共用护栏
        {
            let conn = state.db.lock().unwrap();
            db::set_task_status(&conn, &task_id, "waiting_review", Some(100)).unwrap();
        }
        let r2 = post_task_review_note_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "note": "边界单测仍漏掉 UTF-8 多字节字符",
                "decision": "reject",
                "reviewer": "晓诗"
            }),
        )
        .await
        .expect("第 2 次打回应成功入队");
        assert_eq!(r2["requeued"], true);
        assert_eq!(r2["reworkCount"], 2);
        assert_eq!(r2["remainingReworks"], 0);

        // 第 3 轮待审 -> 已达上限 2/2，必须停止自动打回并升级人工处理
        {
            let conn = state.db.lock().unwrap();
            db::set_task_status(&conn, &task_id, "waiting_review", Some(100)).unwrap();
        }
        let r3 = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "reason": "第三次仍未通过性能基准",
                "reviewer_employee_id": xiaoshi_id
            }),
        )
        .await
        .expect("达到上限应优雅升级人工");
        assert_eq!(r3["decision"], "escalated_to_human");
        assert_eq!(r3["requeued"], false);
        assert_eq!(r3["escalatedToHuman"], true);
        assert_eq!(r3["status"], "waiting_review");
        assert_eq!(r3["reworkCount"], 2);
        assert_eq!(r3["remainingReworks"], 0);

        let conn = state.db.lock().unwrap();
        let escalated = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(escalated.status, "waiting_review");
        assert!(
            !escalated.auto_run,
            "升级人工后必须关闭 auto_run 避免死循环"
        );
        assert_eq!(escalated.rework_count, 2);
        assert!(escalated
            .review_note
            .as_deref()
            .unwrap_or_default()
            .contains("升级人工介入"));
        let review_md =
            std::fs::read_to_string(r3["reviewPath"].as_str().unwrap()).expect("读取 REVIEW.md");
        assert!(review_md.contains("第 1/2 次审查打回返工"));
        assert!(review_md.contains("第 2/2 次审查打回返工"));
        assert!(review_md.contains("审查升级人工介入"));
    }

    #[tokio::test]
    async fn end_to_end_dev_review_rework_reverify_and_final_report_loop() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let xiaoshi_id = {
            let conn = state.db.lock().unwrap();
            let seeded = db::seed_default_employees(&conn, true).unwrap();
            seeded.into_iter().find(|e| e.handle == "晓诗").unwrap().id
        };

        let task_id = seed_task(&state, "全自动开发-审查-返工-再验收闭环");

        // 1. 开发首次领取并提交 v1 交付
        let claim1 = claim_task_impl(&state, root, &task_id).expect("开发首次领取");
        let token1 = claim1["claimToken"].as_str().unwrap().to_string();
        let done1 = complete_task_impl(&state, root, &task_id, &token1, "v1 实现完成，待审查")
            .expect("提交 v1");
        assert_eq!(done1["status"], "waiting_review");

        // 2. 审查员（晓诗）审查发现缺陷并自动打回返工
        let rejected = reject_and_requeue_task_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "reason": "未处理空数组输入导致 panic",
                "fix_instructions": "补充空数组保护分支与对应单元测试",
                "reviewer_employee_id": xiaoshi_id
            }),
        )
        .await
        .expect("审查打回返工");
        assert_eq!(rejected["status"], "todo");
        assert_eq!(rejected["reworkCount"], 1);

        // 3. 开发再次领取，上下文中必须包含返工轮次与打回修复指引
        let claim2 = claim_task_impl(&state, root, &task_id).expect("开发返工领取");
        let token2 = claim2["claimToken"].as_str().unwrap().to_string();
        let context_text =
            std::fs::read_to_string(claim2["contextFile"].as_str().unwrap()).expect("读取上下文");
        assert!(
            context_text.contains("第 1/2 次审查打回返工"),
            "返工上下文应明确标注返工轮次，实际内容:\n{context_text}"
        );
        assert!(
            context_text.contains("补充空数组保护分支与对应单元测试"),
            "返工上下文应包含审查员的修复指引"
        );

        let done2 = complete_task_impl(
            &state,
            root,
            &task_id,
            &token2,
            "v2 已补齐空数组保护与全部单元测试，验证通过",
        )
        .expect("提交 v2 修复");
        assert_eq!(done2["status"], "waiting_review");

        // 4. 审查员再验收通过
        let approved = post_task_review_note_impl(
            &state,
            root,
            &json!({
                "task_id": task_id,
                "note": "复测确认空数组边界已修复，所有检查通过，准予交付。",
                "decision": "approve",
                "reviewer_employee_id": xiaoshi_id
            }),
        )
        .await
        .expect("再验收通过");
        assert_eq!(approved["status"], "done");

        // 5. 产出最终报告：get_task_result 汇总状态、返工计数、RESULT.md 与 REVIEW.md
        let report = get_task_result_impl(
            &state,
            root,
            &json!({ "task_id": task_id, "artifact_path": "REVIEW.md" }),
        )
        .expect("获取最终报告");
        assert_eq!(report["status"], "done");
        assert_eq!(report["reworkCount"], 1);
        assert_eq!(report["maxReworks"], 2);
        assert_eq!(report["remainingReworks"], 1);
        assert!(report["resultMarkdown"]
            .as_str()
            .unwrap_or_default()
            .contains("v2 已补齐空数组保护"));
        let review_artifact = report["artifactContent"].as_str().unwrap_or_default();
        assert!(review_artifact.contains("第 1/2 次审查打回返工"));
        assert!(review_artifact.contains("验收通过"));
    }

    #[test]
    fn app_appearance_mcp_tools_read_update_and_notify() {
        struct RecordingSink(Mutex<Vec<Value>>);
        impl EventSink for RecordingSink {
            fn log(&self, _task_id: &str, _line: &str) {}
            fn status(&self, _task_id: &str, _status: &str, _progress: i64) {}
            fn notify(&self, _title: &str, _body: &str) {}
            fn appearance_updated(&self, payload: &Value) {
                self.0.lock().unwrap().push(payload.clone());
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let db_path = root.join("data").join("work_assistant.db");
        let conn = db::init(&db_path).expect("初始化数据库");
        let sink = Arc::new(RecordingSink(Mutex::new(Vec::new())));
        let state = Arc::new(McpShared {
            db: Arc::new(Mutex::new(conn)),
            cfg: Arc::new(RwLock::new(test_config(root))),
            running: Arc::new(Mutex::new(HashMap::new())),
            sink: sink.clone(),
        });

        let initial = get_app_appearance_impl(root).expect("读取默认外观");
        assert_eq!(initial["appearance"]["skin"], "ocean");
        assert_eq!(initial["availableSkins"].as_array().unwrap().len(), 11);

        let updated = update_app_appearance_impl(
            &state,
            root,
            &json!({
                "skin": "sakura",
                "mode": "light",
                "clear_wallpaper": true
            }),
        )
        .expect("更新外观应成功");
        assert_eq!(updated["updated"], true);
        assert_eq!(updated["clearWallpaper"], true);
        assert_eq!(updated["appearance"]["skin"], "sakura");
        assert_eq!(updated["appearance"]["mode"], "light");

        let persisted = crate::appearance::load_appearance(root);
        assert_eq!(persisted.skin, "sakura");
        assert_eq!(persisted.mode, "light");

        let events = sink.0.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["clearWallpaper"], true);
        assert_eq!(events[0]["appearance"]["skin"], "sakura");
    }

    #[test]
    fn fact_governance_mcp_tools_verify_quotes_open_tickets_and_resolve() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);

        std::fs::write(
            root.join("data/meetings/2026-12-20.md"),
            "---\ntitle: 结算口径会议\n---\n\n本次确认尾差容忍阈值为 0.01 元。",
        )
        .unwrap();
        std::fs::write(
            root.join("data/meetings/2026-12-25.md"),
            "---\ntitle: 结算口径调整会议\n---\n\n拟将尾差容忍阈值放宽至 0.05 元。",
        )
        .unwrap();
        {
            let conn = state.db.lock().unwrap();
            crate::workspace::sync_documents(&conn, root).unwrap();
        }

        // 1. 编造引用 -> unverified_pending，不晋升也不造工单
        let unverified = submit_fact_candidate_impl(
            &state,
            root,
            &json!({
                "subject_key": "erp.settlement.tolerance",
                "predicate": "尾差容忍阈值",
                "fact_value": "1.00 元",
                "source_rel_path": "meetings/2026-12-20.md",
                "source_quote": "源文档中并不存在的引文"
            }),
        )
        .expect("未核验引用应返回 pending 而非报错");
        assert_eq!(unverified["outcome"], "unverified_pending");
        assert_eq!(unverified["quoteVerified"], false);

        // 2. 真实引用但含金额数字关键事实 -> v39 护栏要求人工审批，先落 pending_verified，再经审批晋升 L1 v1
        let pending = submit_fact_candidate_impl(
            &state,
            root,
            &json!({
                "subject_key": "erp.settlement.tolerance",
                "predicate": "尾差容忍阈值",
                "fact_value": "0.01 元",
                "source_rel_path": "meetings/2026-12-20.md",
                "source_quote": "尾差容忍阈值为 0.01 元"
            }),
        )
        .expect("核验通过的关键事实应进入待审批 L2 候选");
        assert_eq!(pending["outcome"], "pending_verified");
        assert_eq!(pending["quoteVerified"], true);
        let candidate_id = pending["candidate"]["id"].as_str().unwrap().to_string();
        {
            let conn = state.db.lock().unwrap();
            let doc = db::get_document_by_rel(&conn, "meetings/2026-12-20.md")
                .unwrap()
                .expect("会议纪要应已入库");
            let version = crate::knowledge::current(&conn, &doc.id).unwrap();
            crate::knowledge::run(
                &conn,
                root,
                "candidate",
                &json!({
                    "doc": doc.id,
                    "version": version,
                    "candidate": candidate_id,
                    "note": "财务确认尾差阈值"
                }),
            )
            .expect("人工审批关键候选事实应晋升为 L1 v1");
        }
        let promoted_facts =
            list_canonical_facts_impl(&state, &json!({ "query": "tolerance" })).unwrap();
        assert_eq!(promoted_facts["total"], 1);
        assert_eq!(promoted_facts["facts"][0]["version"], 1);

        // 3. 新会议出现异值且引用命中 -> 创建冲突工单
        let conflict = submit_fact_candidate_impl(
            &state,
            root,
            &json!({
                "subject_key": "erp.settlement.tolerance",
                "predicate": "尾差容忍阈值",
                "fact_value": "0.05 元",
                "source_rel_path": "meetings/2026-12-25.md",
                "source_quote": "尾差容忍阈值放宽至 0.05 元",
                "severity": "high"
            }),
        )
        .expect("冲突事实应生成工单");
        assert_eq!(conflict["outcome"], "conflict_created");
        let ticket_id = conflict["conflictTicket"]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let listed = list_conflict_tickets_impl(&state, &json!({ "status": "open" })).unwrap();
        assert_eq!(listed["openCount"], 1);

        // 4. 高严重度/金额关键冲突工单禁止 MCP 直接裁决，需桌面用户确认后 L1 升至 v2
        let mcp_blocked = resolve_conflict_ticket_impl(
            &state,
            &json!({ "ticket_id": ticket_id, "decision": "accept_new", "resolution_note": "财务确认" }),
        )
        .expect_err("高严重度/关键事实冲突工单应禁止 MCP 直接裁决");
        assert!(mcp_blocked.contains("桌面审核收件箱"));

        let (ticket, canonical_fact) = {
            let conn = state.db.lock().unwrap();
            db::resolve_conflict_ticket(
                &conn,
                &ticket_id,
                "accept_new",
                Some("财务确认"),
                "desktop_user",
            )
            .unwrap()
        };
        assert_eq!(ticket.status, "accepted_new");
        let canonical = canonical_fact.expect("accept_new 应返回更新后的 L1 事实");
        assert_eq!(canonical.version, 2);
        assert_eq!(canonical.fact_value, "0.05 元");

        let facts = list_canonical_facts_impl(&state, &json!({ "query": "tolerance" })).unwrap();
        assert_eq!(facts["total"], 1);
        assert_eq!(facts["openConflictTickets"], 0);
    }

    #[test]
    fn goal_board_and_milestones_mcp_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);

        let goal = {
            let conn = state.db.lock().unwrap();
            db::insert_goal(
                &conn,
                &db::GoalInput {
                    project_id: None,
                    title: "上线目标驱动闭环".to_string(),
                    description: "端到端验证里程碑与子任务强绑定".to_string(),
                    success_criteria: "全部里程碑完成且测试通过".to_string(),
                    status: Some("active".to_string()),
                    group_id: "grp-goal".to_string(),
                    owner_employee_id: "emp-jase".to_string(),
                    work_dir: None,
                    schedule_kind: Some("daily".to_string()),
                    schedule_value: Some("09:30".to_string()),
                    max_hops: Some(3),
                    daily_turn_budget: Some(8),
                    current_state: None,
                    planning_phase: Some("planning".to_string()),
                    daily_token_budget: Some(100_000),
                    total_token_budget: None,
                    stall_timeout_minutes: None,
                },
            )
            .unwrap()
        };

        assert!(upsert_goal_milestones_impl(&state,&json!({"goal_id":goal.id,"planning_phase":"executing","milestones":[{"title":"不允许越过审批"}]})).is_err());
        let upserted = upsert_goal_milestones_impl(
            &state,
            &json!({
                "goal_id": goal.id,
                "planning_phase": "awaiting_approval",
                "milestones": [
                    {
                        "seq": 1,
                        "title": "完成数据库迁移",
                        "acceptance_criteria": "v25 单测通过",
                        "verify_cmd": "cargo test migrations",
                        "status": "in_progress"
                    },
                    {
                        "seq": 2,
                        "title": "补齐 MCP 看板工具",
                        "acceptance_criteria": "get_goal_board 返回完整状态"
                    }
                ]
            }),
        )
        .expect("批量写入里程碑应成功");
        assert_eq!(upserted["total"], 2);
        assert_eq!(upserted["goal"]["planningPhase"], "awaiting_approval");
        let m1_id = upserted["milestones"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let created_task = create_subtask_impl(
            &state,
            &json!({
                "title": "编写 v25 迁移单测",
                "goal_id": goal.id,
                "milestone_id": m1_id,
                "auto_run": true
            }),
        )
        .expect("创建绑定目标的子任务应成功");
        assert_eq!(created_task["goalId"], goal.id);
        assert_eq!(created_task["milestoneId"], m1_id);

        let board = get_goal_board_impl(&state, &json!({ "goal_id": goal.id }))
            .expect("查询目标看板应成功");
        assert_eq!(board["milestoneSummary"]["total"], 2);
        assert_eq!(board["milestoneSummary"]["completed"], 0);
        assert_eq!(board["taskSummary"]["total"], 1);
        assert_eq!(board["taskSummary"]["todo"], 1);
        assert_eq!(board["tasks"][0]["milestoneId"], m1_id);
    }

    #[tokio::test]
    async fn sop_distill_and_propose_mcp_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config::ensure_layout(root).expect("创建工作区");
        let state = test_state(root);
        let archivist_id = {
            let conn = state.db.lock().unwrap();
            let emps = db::seed_default_employees(&conn, true).unwrap();
            emps.into_iter().find(|e| e.handle == "资料官").unwrap().id
        };
        let task_id = seed_task(&state, "财务月度对账与尾差修复");
        {
            let conn = state.db.lock().unwrap();
            db::set_task_status(&conn, &task_id, "done", Some(100)).unwrap();
            db::set_task_review_note(&conn, &task_id, "首轮漏掉跨月税率边界").unwrap();
        }

        // 1. 通过 MCP distill_sop_draft 提炼草案（离线自动走启发式兜底）
        let draft = distill_sop_draft_impl(
            &state,
            root,
            &json!({
                "source_kind": "task",
                "task_id": task_id,
                "hint_name": "月度对账标准 SOP"
            }),
        )
        .await
        .expect("distill_sop_draft 应成功");
        assert_eq!(draft["name"], "月度对账标准 SOP");
        assert_eq!(draft["sourceKind"], "task");
        assert!(!draft["steps"].as_array().unwrap().is_empty());

        // 2. 通过 MCP propose_playbook_sop 提交受控提案
        let proposed = propose_playbook_sop_impl(
            &state,
            &json!({
                "draft": draft,
                "rationale": "连续三个月重复执行，建议沉淀为可复用 SOP",
                "proposer_employee_id": archivist_id
            }),
        )
        .expect("propose_playbook_sop 应成功");
        assert_eq!(proposed["accepted"], true);
        assert_eq!(proposed["deduplicated"], false);
        assert!(proposed["insightId"].as_str().is_some());

        // 3. 验证提案落入 proactive_insights，而 custom_playbooks 在人工采纳前保持为空
        let conn = state.db.lock().unwrap();
        assert!(db::list_custom_playbooks(&conn).unwrap().is_empty());
        let insights = db::list_insights(&conn, Some("new"), 20).unwrap();
        assert_eq!(insights.len(), 1);
        assert_eq!(insights[0].kind, "playbook_sop_proposal");
        assert_eq!(insights[0].action_type, "create_playbook");
    }
}
