use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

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
            assigned_employee
                .as_ref()
                .and_then(|emp| emp.tool_key.clone())
        });
    if let Some(key) = &assigned_tool {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        if !bundle.tools.tools.contains_key(key) {
            return Err(format!("工具配置不存在: {key}"));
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
    let work_dir_input = input.work_dir.or_else(|| {
        assigned_employee
            .as_ref()
            .and_then(|emp| emp.default_work_dir.clone())
    });
    task.work_dir = normalize_work_dir(work_dir_input)?;
    task.priority = input.priority.unwrap_or(0).clamp(0, 2);
    task.depends_on =
        db::normalize_depends_on(&input.depends_on.unwrap_or_default(), Some(&task.id));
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
        db::insert_task(&conn, &task)?;
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "created", "taskId": task.id }),
    );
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
    let mut tasks = Vec::new();
    for input in inputs {
        tasks.push(make_task(&state, input)?);
    }
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        for task in &tasks {
            db::insert_task(&conn, task)?;
        }
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "created-from-meeting", "count": tasks.len() }),
    );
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
    let mut updated = make_task(&state, input)?;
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
        db::update_task(&conn, &updated)?;
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "updated", "taskId": updated.id }),
    );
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

#[tauri::command]
pub fn review_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    approved: bool,
    note: Option<String>,
) -> Result<(), String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let note = note.unwrap_or_default().trim().to_string();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
        if task.status != "waiting_review" {
            return Err(format!("任务状态为 {}，当前不可审核", task.status));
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
        let task = resolve_task_output(task);
        let dir = runner::artifact_dir(&root, &task);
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
        let _ = fs::write(dir.join("REVIEW.md"), content);
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": if approved { "approved" } else { "rejected" }, "taskId": id }),
    );
    Ok(())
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

/// 导出待办任务到本地文件（支持 JSON / CSV / Markdown）
#[tauri::command]
pub fn export_tasks(
    state: State<'_, AppState>,
    path: String,
    format: Option<String>,
    keyword: Option<String>,
    status: Option<String>,
    work_dir: Option<String>,
) -> Result<task_io::TaskExportResult, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("请先选择导出文件路径".to_string());
    }
    let target = PathBuf::from(trimmed);
    let fmt = task_io::TaskExportFormat::from_hint(format.as_deref(), &target)?;
    let tasks = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::list_tasks_for_export(
            &conn,
            keyword.as_deref(),
            status.as_deref(),
            work_dir.as_deref(),
        )?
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
