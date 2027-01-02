use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::db::{self, Task};
use crate::{attachments, logging, runner, task_io, workspace, AppSink, AppState};

use super::{resolve_task_output, task_root, NewTaskDto};

// ------------------------------------------------------------------ 命令：任务

/// 任务可选的本地工作目录。落库前做存在性校验并统一成规范路径，
/// 否则同一个目录会因为 `C:\a` / `C:\a\` / 大小写不同而分成多个分类。
fn normalize_work_dir(raw: Option<String>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(trimmed);
    let meta = fs::metadata(&path).map_err(|_| format!("本地工作目录不存在：{trimmed}"))?;
    if !meta.is_dir() {
        return Err(format!("本地工作目录不是文件夹：{trimmed}"));
    }
    let canon = path
        .canonicalize()
        .map_err(|e| format!("读取本地工作目录失败：{e}"))?;
    // Windows 的 canonicalize 会带 \\?\ 前缀，直接展示给用户很别扭
    let text = canon.to_string_lossy().to_string();
    let text = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    };
    Ok(Some(text))
}

fn make_task(state: &AppState, input: NewTaskDto) -> Result<Task, String> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err("任务标题不能为空".to_string());
    }
    let employee_id = input
        .employee_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let assigned_employee = if let Some(ref emp_id) = employee_id {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let emp = db::get_employee(&conn, emp_id)?
            .ok_or_else(|| format!("指派的数字员工不存在: {emp_id}"))?;
        Some(emp)
    } else {
        None
    };

    let assigned_tool = input
        .assigned_tool
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            assigned_employee.as_ref().and_then(|emp| {
                if emp.runtime_mode == "cloud_llm" {
                    Some(crate::config::CLOUD_LLM_TOOL_KEY.to_string())
                } else {
                    emp.tool_key.clone()
                }
            })
        });
    if let Some(key) = &assigned_tool {
        if key != crate::config::CLOUD_LLM_TOOL_KEY {
            let bundle = state
                .config
                .read()
                .map_err(|_| "读取配置失败".to_string())?;
            if !bundle.tools.tools.contains_key(key) {
                return Err(format!("工具配置不存在: {key}"));
            }
        }
    }
    let mut doc_ids = input.context_doc_ids.unwrap_or_default();
    doc_ids.retain(|id| !id.trim().is_empty());
    doc_ids.sort();
    doc_ids.dedup();
    let tags = db::normalize_tags(&input.tags.unwrap_or_default())?;
    let mut task = Task::new(
        title,
        input.description.unwrap_or_default().trim().to_string(),
        assigned_tool,
        input.auto_run.unwrap_or(false),
        doc_ids,
    );
    task.tags = tags;
    task.project_id = input.project_id;
    task.scheduled_at = input.scheduled_at;
    task.autonomy_mode = input.autonomy_mode;
    task.revision = input.revision.unwrap_or(0);
    task.weak_depends_on = input.weak_depends_on.unwrap_or_default();
    let work_dir_input = input.work_dir.or_else(|| {
        assigned_employee
            .as_ref()
            .and_then(|emp| emp.default_work_dir.clone())
    });
    task.work_dir = normalize_work_dir(work_dir_input)?;
    task.priority = input.priority.unwrap_or(0).clamp(0, 2);
    task.depends_on =
        db::normalize_depends_on(&input.depends_on.unwrap_or_default(), Some(&task.id));
    task.weak_depends_on.retain(|d| task.depends_on.contains(d));
    task.verify_cmd = input
        .verify_cmd
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            assigned_employee
                .as_ref()
                .and_then(|emp| emp.default_verify_cmd.clone())
        });
    task.auto_approve = input.auto_approve.unwrap_or(false);
    task.max_retries = input.max_retries.unwrap_or(0).clamp(0, 5);
    task.max_reworks = input
        .max_reworks
        .unwrap_or(db::DEFAULT_MAX_REWORKS)
        .clamp(0, db::MAX_REWORKS_CAP);
    task.employee_id = employee_id;
    Ok(task)
}

#[tauri::command]
pub fn list_tasks(
    state: State<'_, AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
    keyword: Option<String>,
    status: Option<String>,
    work_dir: Option<String>,
) -> Result<db::TaskPage, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let status = status.filter(|s| !s.trim().is_empty() && s != "all");
    db::search_tasks(
        &conn,
        keyword.as_deref(),
        status.as_deref(),
        work_dir.as_deref(),
        limit.unwrap_or(100),
        offset.unwrap_or(0),
    )
}

#[tauri::command]
pub fn create_task(
    app: AppHandle,
    state: State<'_, AppState>,
    input: NewTaskDto,
) -> Result<Task, String> {
    let task = make_task(&state, input)?;
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        if db::detect_dependency_cycle(&conn, &task.id, &task.depends_on)?.is_some() {
            return Err(
                "检测到循环依赖：所选前置任务直接或间接依赖当前任务，请调整依赖链".to_string(),
            );
        }
        db::insert_task(&conn, &task)?;
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "created", "taskId": task.id }),
    );
    if task.auto_run {
        crate::scheduler::wake_tasks();
    }
    Ok(task)
}

#[tauri::command]
pub fn create_tasks_from_todos(
    app: AppHandle,
    state: State<'_, AppState>,
    inputs: Vec<NewTaskDto>,
) -> Result<Vec<Task>, String> {
    if inputs.is_empty() {
        return Err("没有可创建的任务".to_string());
    }
    let mut staged = Vec::new();
    for input in inputs {
        let line = input.todo_line.unwrap_or_default();
        staged.push((line, make_task(&state, input)?));
    }
    let mut tasks = Vec::new();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用")?;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        for (line, mut task) in staged {
            if let Some(id) = task.context_doc_ids.first() {
                let key = format!("{}:{}", line, task.title.trim());
                let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM meeting_task_links WHERE document_id=?1 AND todo_key=?2)",rusqlite::params![id,key],|r|r.get(0)).map_err(|e|e.to_string())?;
                if exists {
                    continue;
                }
                task.project_id = tx
                    .query_row("SELECT project_id FROM documents WHERE id=?1", [id], |r| {
                        r.get(0)
                    })
                    .map_err(|e| e.to_string())?;
                db::insert_task(&tx, &task)?;
                tx.execute(
                    "INSERT INTO meeting_task_links VALUES(?1,?2,?3)",
                    rusqlite::params![id, key, task.id],
                )
                .map_err(|e| e.to_string())?;
            } else {
                db::insert_task(&tx, &task)?;
            }
            tasks.push(task);
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "created-from-meeting", "count": tasks.len() }),
    );
    if tasks.iter().any(|t| t.auto_run) {
        crate::scheduler::wake_tasks();
    }
    Ok(tasks)
}

#[tauri::command]
pub fn delete_task(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?
            .ok_or_else(|| "任务不存在".to_string())
            .map(resolve_task_output)?;
        if state
            .running
            .lock()
            .map(|m| m.contains_key(&id))
            .unwrap_or(false)
        {
            return Err("任务正在执行，请先中止再删除".to_string());
        }
        let dir = runner::artifact_dir(&root, &task);
        if dir.exists() {
            let label = format!("task-{}", &task.id[..task.id.len().min(8)]);
            if let Err(e) = workspace::move_to_trash(&root, &dir, &label) {
                logging::append_app_log(
                    &root,
                    &format!("任务 {} 产物移入回收站失败: {e}", task.id),
                );
            }
        }
        db::delete_task(&conn, &id)?;
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "deleted", "taskId": id }),
    );
    Ok(())
}

#[tauri::command]
pub fn update_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    input: NewTaskDto,
) -> Result<Task, String> {
    let existing = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?
    };
    if existing.status == "running" {
        return Err("任务正在执行，无法编辑".to_string());
    }
    if input.revision.is_some_and(|n| n != existing.revision) {
        return Err("任务已更新，请重新打开".into());
    }
    let mut updated = make_task(&state, input)?;
    if updated.project_id != existing.project_id
        && (existing.goal_id.is_some() || existing.topic_id.is_some() || existing.blocked.is_some())
    {
        return Err("请从来源项目处理关联任务".into());
    }
    updated.goal_id = existing.goal_id.clone();
    updated.milestone_id = existing.milestone_id.clone();
    updated.source_group_id = existing.source_group_id.clone();
    updated.source_message_id = existing.source_message_id.clone();
    updated.id = existing.id.clone();
    updated.status = existing.status.clone();
    updated.output_dir = existing.output_dir.clone();
    updated.progress = existing.progress;
    // 附件通过独立命令增删，编辑表单不会带上它们，这里必须原样保留，否则一改标题就丢附件
    updated.attachments = existing.attachments.clone();
    // 审核结论只对「当时那一版任务内容」有效：被驳回的任务（review_note 记录驳回原因）
    // 一旦被用户改写，旧原因已经过时，必须清空，否则列表会一直挂着上一轮的驳回提示。
    updated.review_note = None;
    updated.reviewed_at = None;
    updated.created_at = existing.created_at.clone();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        if !db::get_task(&conn, &id)?.is_some_and(|t| t.revision == existing.revision) {
            return Err("任务已更新，请重新打开".into());
        }
        if db::detect_dependency_cycle(&conn, &updated.id, &updated.depends_on)?.is_some() {
            return Err(
                "检测到循环依赖：所选前置任务直接或间接依赖当前任务，请调整依赖链".to_string(),
            );
        }
        db::update_task(&conn, &updated)?;
        // 目标内容变更可能触发重新审批，返回触发器写回的实际状态。
        updated = db::get_task(&conn, &id)?.ok_or("任务不存在")?;
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "updated", "taskId": updated.id }),
    );
    if updated.auto_run && updated.status == "todo" {
        crate::scheduler::wake_tasks();
    }
    Ok(updated)
}

/// 追加附件：图片 / 文件会复制到 `data/attachments/<任务ID>/`，清单写回任务
#[tauri::command]
pub async fn save_task_attachments(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    files: Vec<attachments::AttachmentInput>,
) -> Result<db::Task, String> {
    if files.is_empty() {
        return Err("没有需要保存的附件".to_string());
    }
    let root = task_root(&state)?;
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        if task.status == "running" {
            return Err("任务正在执行，请先中止再修改附件".to_string());
        }
        let (list, _saved) = attachments::add_attachments(&root, &id, &task.attachments, files)?;
        db::set_task_attachments(&conn, &id, &list)?;
        db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "attachments", "taskId": id }),
    );
    Ok(task)
}

#[tauri::command]
pub fn delete_task_attachment(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    attachment_id: String,
) -> Result<db::Task, String> {
    let root = task_root(&state)?;
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        if task.status == "running" {
            return Err("任务正在执行，请先中止再修改附件".to_string());
        }
        let mut kept = Vec::new();
        for item in &task.attachments {
            if item.id == attachment_id {
                attachments::remove_attachment(&root, item);
            } else {
                kept.push(item.clone());
            }
        }
        if kept.len() == task.attachments.len() {
            return Err("附件不存在（可能已被删除）".to_string());
        }
        db::set_task_attachments(&conn, &id, &kept)?;
        db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?
    };
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "attachments", "taskId": id }),
    );
    Ok(task)
}

/// 读取附件用于预览：图片返回 data URL，文本返回原文
#[tauri::command]
pub async fn read_task_attachment(
    state: State<'_, AppState>,
    id: String,
    attachment_id: String,
) -> Result<String, String> {
    let root = task_root(&state)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
    let attachment = task
        .attachments
        .iter()
        .find(|item| item.id == attachment_id)
        .ok_or_else(|| "附件不存在".to_string())?;
    attachments::read_attachment(&root, attachment)
}

/// 把附件文件写进系统剪贴板，直接粘进 CLI / AI 客户端即可
#[tauri::command]
pub async fn copy_task_attachments(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<usize, String> {
    let root = task_root(&state)?;
    let task = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?
    };
    if task.attachments.is_empty() {
        return Err("该任务没有附件".to_string());
    }
    let paths: Vec<PathBuf> = task
        .attachments
        .iter()
        .map(|item| attachments::absolute_path(&root, item))
        .filter(|path| path.exists())
        .collect();
    if paths.is_empty() {
        return Err("附件文件已丢失，请重新上传".to_string());
    }
    // 非 Windows 系统不支持剪贴板文件对象，退化为路径文本，保证按钮在各平台都可用
    if let Err(err) = attachments::copy_files_to_clipboard(&paths, None) {
        let text = paths
            .iter()
            .map(|path| path.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        use tauri_plugin_clipboard_manager::ClipboardExt;
        app.clipboard()
            .write_text(text)
            .map_err(|e| format!("{err}；写入文本也失败: {e}"))?;
    }
    Ok(paths.len())
}

#[tauri::command]
pub fn list_tags(state: State<'_, AppState>) -> Result<Vec<db::TagInfo>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_tags(&conn)
}

#[tauri::command]
pub fn create_tag(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<db::TagInfo, String> {
    let tag = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::create_tag(&conn, &name)?
    };
    let _ = app.emit("tags-changed", json!({ "reason": "created" }));
    Ok(tag)
}

/// 删除标签会同时把它从所有任务上摘掉，返回受影响的任务数
#[tauri::command]
pub fn delete_tag(app: AppHandle, state: State<'_, AppState>, name: String) -> Result<i64, String> {
    let touched = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_tag(&conn, &name)?
    };
    let _ = app.emit("tags-changed", json!({ "reason": "deleted" }));
    if touched > 0 {
        let _ = app.emit("tasks-changed", json!({ "reason": "tags-deleted" }));
    }
    Ok(touched)
}

#[tauri::command]
pub fn list_task_runs(state: State<'_, AppState>, id: String) -> Result<Vec<db::TaskRun>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_task_runs(&conn, &id)
}

#[tauri::command]
pub fn list_task_artifacts(
    state: State<'_, AppState>,
    id: String,
) -> Result<runner::ArtifactListing, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
    runner::list_artifacts(&root, &resolve_task_output(task))
}

#[tauri::command]
pub fn read_task_artifact(
    state: State<'_, AppState>,
    id: String,
    rel_path: String,
) -> Result<String, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
    runner::read_artifact(&root, &resolve_task_output(task), &rel_path)
}

fn archive_task_result_to_knowledge(
    conn: &rusqlite::Connection,
    root: &std::path::Path,
    task: &Task,
    review_note: Option<&str>,
) -> Result<db::Document, String> {
    if crate::knowledge::conditional(conn, &task.id) {
        return Err("有条件交付尚未完成补证，不能归档为正式知识".into());
    }
    let resolved = resolve_task_output(task.clone());
    let dir = runner::artifact_dir(root, &resolved);
    let result_body = fs::read_to_string(dir.join("RESULT.md"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let review_md = fs::read_to_string(dir.join("REVIEW.md"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if result_body.is_none() && review_md.is_none() && task.description.trim().is_empty() {
        return Err("该任务尚未生成 RESULT.md 交付摘要，暂无法沉淀至知识库".to_string());
    }

    let mut tags: Vec<String> = task.tags.clone();
    if !tags.iter().any(|t| t == "任务交付") {
        tags.push("任务交付".to_string());
    }
    if task.clarification_question.is_some() {
        return Err("请先回复澄清问题".into());
    }
    let previous: Option<(String, String)> = conn
        .query_row(
            "SELECT rel_path,phase FROM archive_receipts WHERE task_id=?1 AND revision=?2",
            params![task.id, task.revision],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let rel_path = if let Some((path, phase)) = previous {
        if phase == "indexed" {
            return db::get_document_by_rel(conn, &path)?
                .ok_or_else(|| "归档文档已移除，请核实后重试".to_string());
        }
        path
    } else {
        let path = workspace::create_document(root, "knowledge", &task.title, &tags)?;
        conn.execute(
            "INSERT INTO archive_receipts VALUES(?1,?2,?3,'created')",
            params![task.id, task.revision, path],
        )
        .map_err(|e| e.to_string())?;
        path
    };
    let existing_header = workspace::read_document(root, &rel_path)?;

    let mut body = String::new();
    body.push_str(&format!("- 来源任务 ID：`{}`\n", task.id));
    if let Some(ref wd) = task.work_dir {
        body.push_str(&format!("- 工作目录：`{wd}`\n"));
    }
    if let Some(ref tool) = task.assigned_tool {
        body.push_str(&format!("- 执行工具：`{tool}`\n"));
    }
    body.push_str(&format!("- 沉淀时间：{}\n", db::now_string()));

    if !task.description.trim().is_empty() {
        body.push_str("\n## 任务背景与目标\n\n");
        body.push_str(task.description.trim());
        body.push('\n');
    }
    if let Some(res) = result_body {
        body.push_str("\n## 交付结论（RESULT.md）\n\n");
        body.push_str(&res);
        body.push('\n');
    }
    if let Some(note) = review_note.map(str::trim).filter(|s| !s.is_empty()) {
        body.push_str("\n## 审核备注\n\n");
        body.push_str(note);
        body.push('\n');
    } else if let Some(rev) = review_md {
        body.push_str("\n## 审核记录（REVIEW.md）\n\n");
        body.push_str(&rev);
        body.push('\n');
    }

    let full_content = format!("{existing_header}{body}\n");
    if !existing_header.contains(&format!("- 来源任务 ID：`{}`", task.id)) {
        workspace::save_document(root, &rel_path, &full_content)?;
    }
    let _ = workspace::sync_specific_documents(conn, root, std::slice::from_ref(&rel_path))?;
    let doc = db::get_document_by_rel(conn, &rel_path)?.ok_or("沉淀知识库文档后读取索引失败")?;
    conn.execute(
        "UPDATE documents SET project_id=?1 WHERE id=?2",
        params![task.project_id, doc.id],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE archive_receipts SET phase='indexed' WHERE task_id=?1 AND revision=?2",
        params![task.id, task.revision],
    )
    .map_err(|e| e.to_string())?;
    Ok(doc)
}

#[tauri::command]
pub async fn archive_task_to_knowledge(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<db::Document, String> {
    let root = task_root(&state)?;
    let db_handle = state.db.clone();
    let root_for_task = root.clone();
    let task_id = id.clone();
    let doc = tauri::async_runtime::spawn_blocking(move || {
        let conn = db_handle.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &task_id)?.ok_or_else(|| "任务不存在".to_string())?;
        archive_task_result_to_knowledge(&conn, &root_for_task, &task, task.review_note.as_deref())
    })
    .await
    .map_err(|e| format!("沉淀任务知识库失败: {e}"))??;
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "task-archived", "taskId": id, "relPath": doc.rel_path }),
    );
    Ok(doc)
}

#[tauri::command]
pub fn review_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    approved: bool,
    note: Option<String>,
    archive_to_knowledge: Option<bool>,
    revision: Option<i64>,
) -> Result<Option<String>, String> {
    let mut warnings = Vec::new();
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let note = note.unwrap_or_default().trim().to_string();
    let mut archived_rel: Option<String> = None;
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        if revision.is_some_and(|r| r != task.revision) {
            return Err("任务已发生变化，请重新核对".into());
        }
        if task.status != "waiting_review" {
            return Err(format!("任务状态为 {}，当前不可审核", task.status));
        }
        if approved && crate::knowledge::conditional(&conn, &id) {
            return Err("请先在任务产物的有条件交付窗口完成补证，或选择创建补证待办".into());
        }
        db::apply_review(&conn, &id, approved, &note)?;
        // 微反思钩子：任务被审核打回且写有具体原因时，自动沉淀一条待确认的避坑经验
        if !approved && !note.is_empty() {
            let scope_key = task
                .work_dir
                .clone()
                .or_else(|| task.tags.first().cloned())
                .unwrap_or_default();
            let entry = format!("任务「{}」审核打回教训：{}", task.title, note);
            let _ = db::upsert_memory_item(
                &conn,
                "workflow",
                &scope_key,
                "审核打回教训",
                &entry,
                vec![task.id.clone()],
                0.75,
                "pending_confirm",
            );
        }
        let task_resolved = resolve_task_output(task.clone());
        let dir = runner::artifact_dir(&root, &task_resolved);
        let _ = fs::create_dir_all(&dir);
        let content = format!(
            "# 任务审核\n\n- 结论：{}\n- 审核时间：{}\n- 备注：{}\n",
            if approved { "通过" } else { "打回" },
            db::now_string(),
            if note.is_empty() {
                "（无）"
            } else {
                note.as_str()
            }
        );
        if let Err(e) = fs::write(dir.join("REVIEW.md"), content) {
            warnings.push(format!("审核记录文件写入失败：{e}"));
        }
        if approved && archive_to_knowledge.unwrap_or(false) {
            let refreshed = db::get_task(&conn, &id)?.ok_or("任务不存在")?;
            match archive_task_result_to_knowledge(&conn, &root, &refreshed, Some(&note)) {
                Ok(doc) => archived_rel = Some(doc.rel_path),
                Err(e) => warnings.push(format!("知识库归档失败，可在任务详情重试：{e}")),
            }
        }
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": if approved { "approved" } else { "rejected" }, "taskId": id }),
    );
    crate::scheduler::wake_tasks();
    if let Some(rel_path) = archived_rel {
        let _ = app.emit(
            "documents-changed",
            json!({ "reason": "task-archived", "taskId": id, "relPath": rel_path }),
        );
    }
    Ok((!warnings.is_empty()).then(|| warnings.join(" · ")))
}

#[tauri::command]
pub async fn dispatch_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    tool_key: Option<String>,
) -> Result<(), String> {
    let db_handle = state.db.clone();
    let cfg_handle = state.config.clone();
    let running = state.running.clone();
    runner::dispatch(
        db_handle,
        cfg_handle,
        running,
        id,
        tool_key,
        Arc::new(AppSink { app: app.clone() }),
    )
    .await
}

#[tauri::command]
pub async fn rerun_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    tool_key: Option<String>,
) -> Result<(), String> {
    let db_handle = state.db.clone();
    let cfg_handle = state.config.clone();
    let running = state.running.clone();
    runner::rerun(
        db_handle,
        cfg_handle,
        running,
        id,
        tool_key,
        Arc::new(AppSink { app: app.clone() }),
    )
    .await
}

#[tauri::command]
pub fn abort_task(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    runner::abort_task(&state.db, &state.running, &id)?;
    let _ = app.emit("tasks-changed", json!({ "reason": "abort", "taskId": id }));
    Ok(())
}

#[tauri::command]
pub fn complete_desktop_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    summary: Option<String>,
) -> Result<(), String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    runner::complete_desktop_task(
        &state.db,
        &state.running,
        &root,
        &id,
        &summary.unwrap_or_default(),
    )?;
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "desktop-complete", "taskId": id }),
    );
    Ok(())
}

#[tauri::command]
pub fn get_task_log(state: State<'_, AppState>, id: String) -> Result<String, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
    Ok(runner::read_task_log(&root, &resolve_task_output(task)))
}

fn edit_field(
    conn: &rusqlite::Connection,
    id: &str,
    revision: i64,
    field: &str,
    value: &str,
    tools: &HashSet<String>,
) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let task = db::get_task(&tx, id)?.ok_or("任务不存在")?;
    if task.revision != revision {
        return Err("任务已变化，请刷新后重新选择".into());
    }
    if task.blocked.is_some() || task.status == "running" {
        return Err("请先解除任务阻塞或等待执行结束".into());
    }
    if let Some(project) = &task.project_id {
        crate::projects::active(&tx, project)?;
    }

    let now = db::now_string();
    // 批量操作只改指定字段，保留既有的重试计数、验收结论、附件及目录。
    let changed = match field {
        "employee" => {
            if !matches!(task.status.as_str(), "todo" | "failed")
                || task.goal_id.is_some()
                || task.source_group_id.is_some()
            {
                return Err("仅支持调整独立待办或失败任务的执行人".into());
            }
            let employee = db::get_employee(&tx, value)?
                .filter(|e| e.enabled)
                .ok_or("员工不存在或已停用")?;
            let tool = if employee.runtime_mode == "cloud_llm" {
                crate::config::CLOUD_LLM_TOOL_KEY
            } else {
                employee.tool_key.as_deref().filter(|key| tools.contains(*key))
                    .ok_or("员工绑定的工具不可用")?
            };
            tx.execute(
                "UPDATE tasks SET employee_id=?1, assigned_tool=?2, updated_at=?3, revision=revision+1
                 WHERE id=?4 AND revision=?5 AND status IN ('todo','failed') AND blocked IS NULL",
                params![value, tool, now, id, revision],
            )
        }
        "addTag" | "removeTag" => {
            let tag = db::normalize_tag(value)?;
            let mut tags = task.tags;
            if field == "addTag" {
                if tags.contains(&tag) { return Err("已包含此标签".into()); }
                tags.push(tag);
                tags = db::normalize_tags(&tags)?;
            } else {
                if !tags.contains(&tag) { return Err("未包含此标签".into()); }
                tags.retain(|name| name != &tag);
            }
            let serialized = serde_json::to_string(&tags).map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE tasks SET tags=?1, updated_at=?2, revision=revision+1
                 WHERE id=?3 AND revision=?4 AND status<>'running' AND blocked IS NULL",
                params![serialized, now, id, revision],
            )
        }
        _ => return Err("未知的任务字段".into()),
    }.map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("任务已变化，请刷新后重新选择".into());
    }
    // 只改元数据不会重新产出交付，归档回执沿用原文档。
    tx.execute(
        "UPDATE archive_receipts SET revision=revision+1 WHERE task_id=?1 AND revision=?2",
        params![id, revision],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO task_events(task_id,action,revision,detail,created_at) VALUES(?1,?2,?3,?4,?5)",
        params![id, field, revision + 1, value.trim(), now],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn edit_task_field(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    revision: i64,
    field: String,
    value: String,
) -> Result<(), String> {
    let tools = state
        .config
        .read()
        .map_err(|_| "读取配置失败")?
        .tools
        .tools
        .keys()
        .cloned()
        .collect();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用")?;
        edit_field(&conn, &id, revision, &field, &value, &tools)?;
    }
    let _ = app.emit("tasks-changed", json!({ "reason": field, "taskId": id }));
    Ok(())
}

fn selected_tasks(
    conn: &rusqlite::Connection,
    selection: &[(String, i64)],
) -> Result<Vec<Task>, String> {
    if selection.is_empty() {
        return Err("未选择导出任务".into());
    }
    let mut ids = HashSet::new();
    selection
        .iter()
        .map(|(id, revision)| {
            if !ids.insert(id) {
                return Err("选择中有重复任务".into());
            }
            db::get_task(conn, id)?
                .filter(|t| t.revision == *revision)
                .ok_or_else(|| "任务已删除或已变化，请重新预览导出范围".to_string())
        })
        .collect()
}

/// 导出待办任务到本地文件（支持 JSON / CSV / Markdown）
#[tauri::command]
pub fn export_tasks(
    state: State<'_, AppState>,
    path: String,
    format: Option<String>,
    keyword: Option<String>,
    status: Option<String>,
    work_dir: Option<String>,
    selected: Option<Vec<(String, i64)>>,
) -> Result<task_io::TaskExportResult, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("请先选择导出文件路径".to_string());
    }
    let target = PathBuf::from(trimmed);
    let fmt = task_io::TaskExportFormat::from_hint(format.as_deref(), &target)?;
    let tasks = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        if let Some(selection) = selected {
            selected_tasks(&conn, &selection)?
        } else {
            db::list_tasks_for_export(
                &conn,
                keyword.as_deref(),
                status.as_deref(),
                work_dir.as_deref(),
            )?
        }
    };
    task_io::export_tasks_to_file(&tasks, &target, fmt)
}

/// 从本地文件批量导入待办任务（支持 JSON / CSV / Markdown）
#[tauri::command]
pub fn import_tasks(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    options: Option<task_io::TaskImportOptions>,
) -> Result<task_io::TaskImportResult, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("请先选择要导入的文件".to_string());
    }
    let available_tools: HashSet<String> = {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        bundle.tools.tools.keys().cloned().collect()
    };
    let opts = options.unwrap_or_default();
    let (result, has_tags) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        task_io::import_tasks_from_file(&conn, &PathBuf::from(trimmed), &available_tools, &opts)?
    };
    if result.imported > 0 {
        let _ = app.emit(
            "tasks-changed",
            json!({ "reason": "imported", "count": result.imported }),
        );
        if has_tags {
            let _ = app.emit("tags-changed", json!({ "reason": "imported" }));
        }
    }
    Ok(result)
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskGitDiff {
    pub is_git_repo: bool,
    pub work_dir: String,
    pub branch: String,
    pub status_short: String,
    pub stat: String,
    pub diff: String,
    pub truncated: bool,
    pub changed_files: usize,
    pub message: Option<String>,
}

const MAX_GIT_DIFF_CHARS: usize = 120_000;

fn run_git_cmd(dir: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = std::process::Command::new("git");
    cmd.args(args).current_dir(dir);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output().map_err(|e| format!("执行 git 失败: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git 命令返回非零状态: {}", output.status)
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// 读取任务关联本地工作目录的 Git 变更摘要与 Diff，供详情抽屉「代码变更」页签审查
#[tauri::command]
pub async fn get_task_git_diff(
    state: State<'_, AppState>,
    id: String,
) -> Result<TaskGitDiff, String> {
    let work_dir = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        task.work_dir
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let Some(dir_str) = work_dir else {
        return Ok(TaskGitDiff {
            is_git_repo: false,
            work_dir: String::new(),
            branch: String::new(),
            status_short: String::new(),
            stat: String::new(),
            diff: String::new(),
            truncated: false,
            changed_files: 0,
            message: Some("该任务未指定本地工作目录，无代码仓库变更可预览".to_string()),
        });
    };

    let dir_path = PathBuf::from(&dir_str);
    if !dir_path.is_dir() {
        return Ok(TaskGitDiff {
            is_git_repo: false,
            work_dir: dir_str,
            branch: String::new(),
            status_short: String::new(),
            stat: String::new(),
            diff: String::new(),
            truncated: false,
            changed_files: 0,
            message: Some("关联的本地工作目录已不存在".to_string()),
        });
    }

    let is_repo = run_git_cmd(&dir_path, &["rev-parse", "--is-inside-work-tree"])
        .map(|s| s.trim() == "true")
        .unwrap_or(false);
    if !is_repo {
        return Ok(TaskGitDiff {
            is_git_repo: false,
            work_dir: dir_str,
            branch: String::new(),
            status_short: String::new(),
            stat: String::new(),
            diff: String::new(),
            truncated: false,
            changed_files: 0,
            message: Some("该工作目录不是 Git 仓库（未检测到 .git）".to_string()),
        });
    }

    let branch = run_git_cmd(&dir_path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "HEAD".to_string());
    let status_short = run_git_cmd(&dir_path, &["status", "--short"]).unwrap_or_default();
    let changed_files = status_short
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count();
    let stat = run_git_cmd(&dir_path, &["diff", "--stat", "HEAD"])
        .or_else(|_| run_git_cmd(&dir_path, &["diff", "--stat"]))
        .unwrap_or_default();
    let raw_diff = run_git_cmd(&dir_path, &["diff", "HEAD"])
        .or_else(|_| run_git_cmd(&dir_path, &["diff"]))
        .unwrap_or_default();

    let (diff, truncated) = if raw_diff.chars().count() > MAX_GIT_DIFF_CHARS {
        (
            raw_diff
                .chars()
                .take(MAX_GIT_DIFF_CHARS)
                .collect::<String>(),
            true,
        )
    } else {
        (raw_diff, false)
    };

    let message = if changed_files == 0 && diff.trim().is_empty() {
        Some("工作区当前干净，暂无未提交的代码变更".to_string())
    } else {
        None
    };

    Ok(TaskGitDiff {
        is_git_repo: true,
        work_dir: dir_str,
        branch,
        status_short,
        stat,
        diff,
        truncated,
        changed_files,
        message,
    })
}

#[cfg(test)]
mod batch_field_tests {
    use super::*;

    #[test]
    fn metadata_changes_preserve_state_and_check_revision() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("sample.db")).unwrap();
        let task = Task::new("任务".into(), "正文".into(), None, false, vec![]);
        db::insert_task(&conn, &task).unwrap();
        let employee = db::seed_default_employees(&conn, true)
            .unwrap()
            .into_iter()
            .find(|e| e.tool_key.is_some())
            .unwrap();
        let tools = HashSet::from([employee.tool_key.clone().unwrap()]);
        let id = &task.id;
        edit_field(&conn, id, 0, "employee", &employee.id, &tools).unwrap();
        assert!(edit_field(&conn, id, 0, "addTag", "复核", &tools).is_err());
        edit_field(&conn, id, 1, "addTag", "#复核", &tools).unwrap();
        let changed = db::get_task(&conn, id).unwrap().unwrap();
        assert_eq!(changed.tags, vec!["复核"]);
        assert_eq!(changed.status, "todo");
        assert_eq!(changed.description, "正文");
        assert_eq!(changed.employee_id.as_deref(), Some(employee.id.as_str()));
        assert_eq!(changed.assigned_tool, employee.tool_key);
        assert_eq!(changed.revision, 2);
        edit_field(&conn, id, 2, "removeTag", "复核", &tools).unwrap();
        assert!(db::get_task(&conn, id).unwrap().unwrap().tags.is_empty());
        db::set_task_status(&conn, id, "running", Some(1)).unwrap();
        let running = db::get_task(&conn, id).unwrap().unwrap();
        assert!(edit_field(&conn, id, running.revision, "addTag", "复核", &tools).is_err());
    }

    #[test]
    fn export_only_the_confirmed_selection() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("sample.db")).unwrap();
        let a = Task::new("A".into(), String::new(), None, false, vec![]);
        let b = Task::new("B".into(), String::new(), None, false, vec![]);
        db::insert_task(&conn, &a).unwrap();
        db::insert_task(&conn, &b).unwrap();
        let selected = selected_tasks(&conn, &[(b.id.clone(), 0)]).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].title, "B");
        assert!(selected_tasks(&conn, &[]).is_err());
        assert!(selected_tasks(&conn, &[(b.id, 1)]).is_err());
        assert!(selected_tasks(&conn, &[(a.id.clone(), 0), (a.id, 0)]).is_err());
    }
}
