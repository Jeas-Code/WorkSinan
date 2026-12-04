use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::db::{self, Document};
use crate::{import, workspace, AppState};

use super::task_root;

#[tauri::command]
pub fn open_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let path = workspace::resolve_doc_path(&root, &rel_path)?;
    app.opener()
        .open_path(path.to_string_lossy().to_string(), None::<String>)
        .map_err(|e| format!("打开文档失败: {e}"))
}

// ------------------------------------------------------------------ 命令：知识库 / 会议

#[tauri::command]
pub fn list_documents(
    state: State<'_, AppState>,
    doc_type: Option<String>,
) -> Result<Vec<Document>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_documents(&conn, doc_type.as_deref())
}

#[tauri::command]
pub fn read_document_content(
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<String, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::read_document(&root, &rel_path)
}

#[tauri::command]
pub fn create_document(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_type: String,
    title: String,
    tags: Option<Vec<String>>,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let rel_path = workspace::create_document(&root, &doc_type, &title, &tags.unwrap_or_default())?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc =
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引创建失败".to_string())?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
pub fn save_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    content: String,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        // 覆盖前把旧内容存成历史版本，列表页才能回滚到上一版
        if let Some(doc) = db::get_document_by_rel(&conn, &rel_path)? {
            if let Ok(previous) = workspace::read_document(&root, &rel_path) {
                if previous != content {
                    let _ = db::record_document_version(&conn, &doc.id, &rel_path, &previous);
                }
            }
        }
    }
    workspace::save_document(&root, &rel_path, &content)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc =
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
pub fn rename_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    title: String,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    // 重命名会走「新建文件 + 重新索引」，文档 ID 会变化；先记下旧 ID，
    // 索引完成后把任务里的引用替换成新 ID，避免知识库 / 会议纪要上下文丢失。
    let old_id = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_document_by_rel(&conn, &rel_path)?.map(|doc| doc.id)
    };
    let new_rel = workspace::rename_document(&root, &rel_path, &title)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc = db::get_document_by_rel(&conn, &new_rel)
        .or_else(|_| db::get_document_by_rel(&conn, &rel_path))?
        .ok_or_else(|| "重命名后文档索引更新失败".to_string())?;
    if let Some(old_id) = old_id {
        db::replace_context_doc_id(&conn, &old_id, &doc.id)?;
    }
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
pub fn update_document_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    tags: Vec<String>,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::update_document_tags(&root, &rel_path, &tags)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc =
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
pub fn list_document_versions(
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<Vec<db::DocumentVersion>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_document_versions(&conn, &rel_path)
}

#[tauri::command]
pub fn read_document_version(
    state: State<'_, AppState>,
    version_id: i64,
) -> Result<String, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::read_document_version(&conn, version_id)?
        .ok_or_else(|| "历史版本不存在（可能已被清理）".to_string())
}

#[tauri::command]
pub fn restore_document_version(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    version_id: i64,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let content = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::read_document_version(&conn, version_id)?
            .ok_or_else(|| "历史版本不存在（可能已被清理）".to_string())?
    };
    // 回滚前同样把当前内容存为历史，误点是可撤销的
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        if let Some(doc) = db::get_document_by_rel(&conn, &rel_path)? {
            if let Ok(current) = workspace::read_document(&root, &rel_path) {
                let _ = db::record_document_version(&conn, &doc.id, &rel_path, &current);
            }
        }
    }
    workspace::save_document(&root, &rel_path, &content)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc =
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
pub fn delete_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<(), String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::delete_document(&root, &rel_path)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(())
}

#[tauri::command]
pub fn rescan_documents(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<Document>, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let docs = db::list_documents(&conn, None)?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(docs)
}

#[tauri::command]
pub fn extract_todos(
    state: State<'_, AppState>,
    rel_path: String,
    selected_text: Option<String>,
) -> Result<Vec<workspace::TodoItem>, String> {
    let text = match selected_text {
        Some(text) if !text.trim().is_empty() => text,
        _ => {
            let root = state
                .config
                .read()
                .map_err(|_| "读取配置失败".to_string())?
                .workspace_root
                .clone();
            workspace::read_document(&root, &rel_path)?
        }
    };
    Ok(workspace::extract_todos(&text))
}

// ------------------------------------------------------------------ 命令：批量导入

/// 批量导入本地文件 / 目录到知识库或会议中心
#[tauri::command]
pub async fn import_documents(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_type: String,
    paths: Vec<String>,
    tags: Option<Vec<String>>,
) -> Result<import::ImportResult, String> {
    let root = task_root(&state)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let result =
        import::import_documents(&conn, &root, &doc_type, &paths, &tags.unwrap_or_default())?;
    drop(conn);
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "imported", "count": result.imported.len() }),
    );
    Ok(result)
}

#[tauri::command]
pub fn search_documents(
    state: State<'_, AppState>,
    keyword: String,
    doc_type: Option<String>,
) -> Result<Vec<db::DocumentHit>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::search_documents(&conn, &keyword, doc_type.as_deref())
}
