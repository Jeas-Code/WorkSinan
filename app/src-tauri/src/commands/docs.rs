use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::attachments::{self, AttachmentInput};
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

fn doc_type_from_rel(rel_path: &str) -> &'static str {
    if rel_path.trim().replace('\\', "/").starts_with("meetings/") {
        "meeting"
    } else {
        "knowledge"
    }
}

#[tauri::command]
pub async fn list_documents(
    state: State<'_, AppState>,
    doc_type: Option<String>,
) -> Result<Vec<Document>, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::list_documents(&conn, doc_type.as_deref())
    })
    .await
    .map_err(|e| format!("读取文档列表失败: {e}"))?
}

#[tauri::command]
pub async fn read_document_content(
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<String, String> {
    let root = task_root(&state)?;
    tokio::task::spawn_blocking(move || workspace::read_document(&root, &rel_path))
        .await
        .map_err(|e| format!("读取文档内容失败: {e}"))?
}

#[tauri::command]
pub async fn create_document(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_type: String,
    title: String,
    tags: Option<Vec<String>>,
) -> Result<Document, String> {
    let root = task_root(&state)?;
    let db = state.db.clone();
    let root_for_task = root.clone();
    let tags_vec = tags.unwrap_or_default();
    let doc = tokio::task::spawn_blocking(move || {
        let rel_path = workspace::create_document(&root_for_task, &doc_type, &title, &tags_vec)?;
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        workspace::sync_specific_documents(&conn, &root_for_task, std::slice::from_ref(&rel_path))?;
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引创建失败".to_string())
    })
    .await
    .map_err(|e| format!("创建文档失败: {e}"))??;
    crate::advisor::spawn_background_embedding_sync(state.db.clone(), root);
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "created", "docType": doc.doc_type, "relPath": doc.rel_path }),
    );
    Ok(doc)
}

#[tauri::command]
pub async fn save_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    content: String,
) -> Result<Document, String> {
    let root = task_root(&state)?;
    let db = state.db.clone();
    let root_for_task = root.clone();
    let doc = tokio::task::spawn_blocking(move || {
        // 覆盖前把旧内容存成历史版本，列表页才能回滚到上一版
        if let Ok(previous) = workspace::read_document(&root_for_task, &rel_path) {
            if previous != content {
                let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
                if let Some(existing) = db::get_document_by_rel(&conn, &rel_path)? {
                    let _ = db::record_document_version(&conn, &existing.id, &rel_path, &previous);
                }
            }
        }
        workspace::save_document(&root_for_task, &rel_path, &content)?;
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        workspace::sync_specific_documents(&conn, &root_for_task, std::slice::from_ref(&rel_path))?;
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())
    })
    .await
    .map_err(|e| format!("保存文档失败: {e}"))??;
    crate::advisor::spawn_background_embedding_sync(state.db.clone(), root);
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "saved", "docType": doc.doc_type, "relPath": doc.rel_path }),
    );
    Ok(doc)
}

#[tauri::command]
pub async fn rename_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    title: String,
) -> Result<Document, String> {
    let root = task_root(&state)?;
    let db = state.db.clone();
    let doc = tokio::task::spawn_blocking(move || {
        // 重命名会走「新建文件 + 重新索引」，文档 ID 会变化；先记下旧 ID，
        // 索引完成后把任务里的引用替换成新 ID，避免知识库 / 会议纪要上下文丢失。
        let old_id = {
            let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
            db::get_document_by_rel(&conn, &rel_path)?.map(|doc| doc.id)
        };
        let new_rel = workspace::rename_document(&root, &rel_path, &title)?;
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        if new_rel != rel_path {
            db::delete_document_by_rel(&conn, &rel_path)?;
        }
        workspace::sync_specific_documents(&conn, &root, std::slice::from_ref(&new_rel))?;
        let doc = db::get_document_by_rel(&conn, &new_rel)
            .or_else(|_| db::get_document_by_rel(&conn, &rel_path))?
            .ok_or_else(|| "重命名后文档索引更新失败".to_string())?;
        if let Some(old_id) = old_id {
            db::replace_context_doc_id(&conn, &old_id, &doc.id)?;
        }
        Ok::<Document, String>(doc)
    })
    .await
    .map_err(|e| format!("重命名文档失败: {e}"))??;
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "renamed", "docType": doc.doc_type, "relPath": doc.rel_path }),
    );
    Ok(doc)
}

#[tauri::command]
pub async fn update_document_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    tags: Vec<String>,
) -> Result<Document, String> {
    let root = task_root(&state)?;
    let db = state.db.clone();
    let doc = tokio::task::spawn_blocking(move || {
        workspace::update_document_tags(&root, &rel_path, &tags)?;
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        workspace::sync_specific_documents(&conn, &root, std::slice::from_ref(&rel_path))?;
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())
    })
    .await
    .map_err(|e| format!("更新标签失败: {e}"))??;
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "tags-updated", "docType": doc.doc_type, "relPath": doc.rel_path }),
    );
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
pub async fn restore_document_version(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    version_id: i64,
) -> Result<Document, String> {
    let root = task_root(&state)?;
    let db = state.db.clone();
    let doc = tokio::task::spawn_blocking(move || {
        let content = {
            let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
            db::read_document_version(&conn, version_id)?
                .ok_or_else(|| "历史版本不存在（可能已被清理）".to_string())?
        };
        // 回滚前同样把当前内容存为历史，误点是可撤销的
        if let Ok(current) = workspace::read_document(&root, &rel_path) {
            let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
            if let Some(existing) = db::get_document_by_rel(&conn, &rel_path)? {
                let _ = db::record_document_version(&conn, &existing.id, &rel_path, &current);
            }
        }
        workspace::save_document(&root, &rel_path, &content)?;
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        workspace::sync_specific_documents(&conn, &root, std::slice::from_ref(&rel_path))?;
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())
    })
    .await
    .map_err(|e| format!("恢复历史版本失败: {e}"))??;
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "restored", "docType": doc.doc_type, "relPath": doc.rel_path }),
    );
    Ok(doc)
}

#[tauri::command]
pub async fn delete_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<(), String> {
    let root = task_root(&state)?;
    let db = state.db.clone();
    let doc_type = doc_type_from_rel(&rel_path);
    let rel_for_event = rel_path.clone();
    tokio::task::spawn_blocking(move || {
        workspace::delete_document(&root, &rel_path)?;
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_document_by_rel(&conn, &rel_path)
    })
    .await
    .map_err(|e| format!("删除文档失败: {e}"))??;
    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "deleted", "docType": doc_type, "relPath": rel_for_event }),
    );
    Ok(())
}

#[tauri::command]
pub async fn rescan_documents(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<Document>, String> {
    let root = task_root(&state)?;
    let db = state.db.clone();
    let docs = tokio::task::spawn_blocking(move || {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        workspace::sync_documents_force(&conn, &root)?;
        db::list_documents(&conn, None)
    })
    .await
    .map_err(|e| format!("后台扫描失败: {e}"))??;
    let _ = app.emit("documents-changed", json!({ "reason": "rescan" }));
    Ok(docs)
}

#[tauri::command]
pub async fn extract_todos(
    state: State<'_, AppState>,
    rel_path: String,
    selected_text: Option<String>,
) -> Result<Vec<workspace::TodoItem>, String> {
    if let Some(text) = selected_text {
        if !text.trim().is_empty() {
            return Ok(workspace::extract_todos(&text));
        }
    }
    let root = task_root(&state)?;
    tokio::task::spawn_blocking(move || {
        let text = workspace::read_document(&root, &rel_path)?;
        Ok(workspace::extract_todos(&text))
    })
    .await
    .map_err(|e| format!("提取待办失败: {e}"))?
}

// ------------------------------------------------------------------ 命令：批量导入

struct ImportGuard {
    active_imports: Arc<AtomicUsize>,
    flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    job_id: String,
}

impl Drop for ImportGuard {
    fn drop(&mut self) {
        self.active_imports.fetch_sub(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.flags.lock() {
            guard.remove(&self.job_id);
        }
    }
}

/// 批量导入本地文件 / 目录到知识库或会议中心（在独立阻塞线程池运行，不持锁阻塞 UI）
#[tauri::command]
pub async fn import_documents(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_type: String,
    paths: Vec<String>,
    tags: Option<Vec<String>>,
    job_id: Option<String>,
) -> Result<import::ImportResult, String> {
    let root = task_root(&state)?;
    let resolved_job_id = job_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    let cancel_flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = state.import_cancel_flags.lock() {
        guard.insert(resolved_job_id.clone(), cancel_flag.clone());
    }
    state.active_imports.fetch_add(1, Ordering::SeqCst);
    let _guard = ImportGuard {
        active_imports: state.active_imports.clone(),
        flags: state.import_cancel_flags.clone(),
        job_id: resolved_job_id.clone(),
    };

    let db = state.db.clone();
    let root_for_task = root.clone();
    let tags_vec = tags.unwrap_or_default();
    let app_for_task = app.clone();
    let job_for_task = resolved_job_id.clone();
    let doc_type_for_task = doc_type.clone();

    let result = tokio::task::spawn_blocking(move || {
        let batch = import::run_import_files(
            &root_for_task,
            &doc_type_for_task,
            &paths,
            &tags_vec,
            &job_for_task,
            Some(&cancel_flag),
            |progress| {
                let _ = app_for_task.emit("import-progress", &progress);
            },
        )?;

        let total = batch.scanned;
        let written_count = batch.written.len();
        let skipped_count = batch.skipped.len();
        let cancelled = batch.cancelled;

        if written_count > 0 {
            let index_label = if doc_type_for_task == "meeting" {
                "正在写入会议纪要索引…"
            } else {
                "正在写入知识库索引…"
            };
            let _ = app_for_task.emit(
                "import-progress",
                import::ImportProgress {
                    job_id: job_for_task.clone(),
                    stage: "indexing".to_string(),
                    scanned_entries: 0,
                    total,
                    processed: total,
                    imported: written_count,
                    skipped: skipped_count,
                    current_file: index_label.to_string(),
                    cancelled,
                },
            );
        }

        let res = {
            let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
            import::index_import_batch(&conn, &root_for_task, batch)?
        };

        let _ = app_for_task.emit(
            "import-progress",
            import::ImportProgress {
                job_id: job_for_task,
                stage: if res.cancelled {
                    "cancelled".to_string()
                } else {
                    "done".to_string()
                },
                scanned_entries: 0,
                total: res.scanned,
                processed: res.scanned,
                imported: res.imported.len(),
                skipped: res.skipped.len(),
                current_file: String::new(),
                cancelled: res.cancelled,
            },
        );
        Ok::<import::ImportResult, String>(res)
    })
    .await
    .map_err(|e| format!("导入任务执行失败: {e}"))??;

    if !result.imported.is_empty() {
        crate::advisor::spawn_background_embedding_sync(state.db.clone(), root);
        let _ = app.emit(
            "documents-changed",
            json!({ "reason": "imported", "docType": doc_type, "count": result.imported.len() }),
        );
    }
    Ok(result)
}

#[tauri::command]
pub fn cancel_import(state: State<'_, AppState>, job_id: String) -> Result<bool, String> {
    let target = job_id.trim();
    let guard = state
        .import_cancel_flags
        .lock()
        .map_err(|_| "无法访问导入任务状态".to_string())?;
    if target == "*" {
        let mut hit = false;
        for flag in guard.values() {
            flag.store(true, Ordering::SeqCst);
            hit = true;
        }
        return Ok(hit);
    }
    if let Some(flag) = guard.get(target) {
        flag.store(true, Ordering::SeqCst);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
pub async fn search_documents(
    state: State<'_, AppState>,
    keyword: String,
    doc_type: Option<String>,
) -> Result<Vec<db::DocumentHit>, String> {
    let trimmed = keyword.trim().to_string();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let root = task_root(&state)?;
    let query_embedding = crate::advisor::try_embed_query(&root, &trimmed).await;
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        if let Some((ref model, ref vec)) = query_embedding {
            let opts = db::DocumentSearchOptions {
                doc_type: doc_type.as_deref(),
                tag: None,
                updated_after: None,
                updated_before: None,
                limit: Some(50),
            };
            db::hybrid_search_documents_with_options(
                &conn,
                &trimmed,
                Some(vec.as_slice()),
                model,
                &opts,
            )
        } else {
            db::search_documents(&conn, &trimmed, doc_type.as_deref())
        }
    })
    .await
    .map_err(|e| format!("搜索文档失败: {e}"))?
}

#[tauri::command]
pub async fn distill_meeting_document(
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<crate::advisor::MeetingDistillResult, String> {
    let root = task_root(&state)?;
    let doc = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::get_document_by_rel(&conn, &rel_path)?
            .ok_or_else(|| format!("文档不存在: {rel_path}"))?
    };
    crate::advisor::distill_meeting_document(&root, &doc).await
}

// ------------------------------------------------------------------ 命令：多模态工作区资源

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceAssetInfo {
    pub rel_path: String,
    pub abs_path: String,
    pub name: String,
    pub kind: String,
    pub mime: String,
    pub size: u64,
    pub data_url: Option<String>,
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                out.push(((a << 4) | b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

fn resolve_safe_asset_path(root: &Path, rel_path: &str) -> Result<(String, PathBuf), String> {
    let raw = rel_path
        .trim()
        .trim_start_matches("worksinan-asset://")
        .trim_start_matches('/')
        .replace('\\', "/");

    let candidates = if raw.contains('%') {
        let decoded = percent_decode_utf8(&raw).replace('\\', "/");
        vec![raw, decoded]
    } else {
        vec![raw]
    };

    for normalized in candidates {
        if normalized.is_empty() || normalized.contains("..") || !normalized.starts_with("assets/")
        {
            continue;
        }
        let abs = root.join("data").join(&normalized);
        if abs.is_file() {
            return Ok((normalized, abs));
        }
    }

    Err(format!("资源文件不存在或路径非法: {rel_path}"))
}

fn classify_asset(ext: &str) -> (&'static str, &'static str) {
    match ext {
        "png" => ("image", "image/png"),
        "jpg" | "jpeg" => ("image", "image/jpeg"),
        "gif" => ("image", "image/gif"),
        "webp" => ("image", "image/webp"),
        "bmp" => ("image", "image/bmp"),
        "svg" => ("image", "image/svg+xml"),
        "avif" => ("image", "image/avif"),
        "ico" => ("image", "image/x-icon"),
        "html" | "htm" => ("html", "text/html"),
        "pdf" => ("pdf", "application/pdf"),
        "mp4" | "m4v" => ("video", "video/mp4"),
        "mov" => ("video", "video/quicktime"),
        "webm" => ("video", "video/webm"),
        "mkv" => ("video", "video/x-matroska"),
        "avi" => ("video", "video/x-msvideo"),
        "mp3" => ("audio", "audio/mpeg"),
        "wav" => ("audio", "audio/wav"),
        "m4a" => ("audio", "audio/mp4"),
        "aac" => ("audio", "audio/aac"),
        "flac" => ("audio", "audio/flac"),
        "ogg" => ("audio", "audio/ogg"),
        "zip" => ("archive", "application/zip"),
        "pptx" => (
            "file",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        _ => ("file", "application/octet-stream"),
    }
}

/// 读取工作区多模态资源元信息（图片 ≤ 12MB 自动返回 dataUrl，音视频返回绝对路径供播放器加载）
#[tauri::command]
pub async fn read_workspace_asset(
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<WorkspaceAssetInfo, String> {
    let root = task_root(&state)?;
    tokio::task::spawn_blocking(move || {
        let (normalized, abs) = resolve_safe_asset_path(&root, &rel_path)?;
        let meta = fs::metadata(&abs).map_err(|e| format!("读取资源属性失败: {e}"))?;
        let name = abs
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "asset".to_string());
        let ext = abs
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let (kind, mime) = classify_asset(&ext);
        let data_url = if kind == "image" && meta.len() <= attachments::MAX_IMAGE_PREVIEW_BYTES {
            fs::read(&abs)
                .ok()
                .map(|bytes| format!("data:{mime};base64,{}", attachments::base64_encode(&bytes)))
        } else {
            None
        };
        Ok(WorkspaceAssetInfo {
            rel_path: normalized,
            abs_path: abs.to_string_lossy().to_string(),
            name,
            kind: kind.to_string(),
            mime: mime.to_string(),
            size: meta.len(),
            data_url,
        })
    })
    .await
    .map_err(|e| format!("读取资源失败: {e}"))?
}

/// 使用系统默认应用打开工作区多模态资源（视频播放器、解压工具、图片查看器、浏览器等）
#[tauri::command]
pub fn open_workspace_asset(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let root = task_root(&state)?;
    let (_, abs) = resolve_safe_asset_path(&root, &rel_path)?;
    app.opener()
        .open_path(abs.to_string_lossy().to_string(), None::<String>)
        .map_err(|e| format!("打开资源失败: {e}"))
}

/// 在知识库 / 会议纪要编辑器中直接粘贴截图或拖入文件，落盘到 `data/assets/<doc_type>/` 并返回可插入的 Markdown 片段
#[tauri::command]
pub fn save_doc_pasted_asset(
    state: State<'_, AppState>,
    doc_type: String,
    input: AttachmentInput,
) -> Result<String, String> {
    let root = task_root(&state)?;
    let sub = if doc_type == "meeting" {
        "meetings"
    } else {
        "knowledge"
    };
    let target_dir = root.join("data").join("assets").join(sub);
    fs::create_dir_all(&target_dir).map_err(|e| format!("创建资源目录失败: {e}"))?;

    let (raw_name, bytes) = if let Some(path) = input.path.as_deref().map(str::trim) {
        if path.is_empty() {
            return Err("资源路径为空".to_string());
        }
        let src = PathBuf::from(path);
        let meta = fs::metadata(&src).map_err(|_| format!("文件不存在：{path}"))?;
        if !meta.is_file() {
            return Err(format!("只支持文件，不能是文件夹：{path}"));
        }
        if meta.len() > 200 * 1024 * 1024 {
            return Err("文件超过 200 MB 上限".to_string());
        }
        let name = input
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| {
                src.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "asset".to_string())
            });
        let bytes = fs::read(&src).map_err(|e| format!("读取文件失败: {e}"))?;
        (name, bytes)
    } else if let Some(data) = input.data_base64.as_deref() {
        let bytes = attachments::base64_decode(data)?;
        if bytes.is_empty() {
            return Err("粘贴的内容为空".to_string());
        }
        let name = input
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "粘贴的图片.png".to_string());
        (name, bytes)
    } else {
        return Err("缺少资源内容".to_string());
    };

    let clean = attachments::sanitize_file_name(&raw_name);
    let mut save_name = clean.clone();
    if target_dir.join(&save_name).exists() {
        let path = Path::new(&clean);
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "asset".to_string());
        let ext = path
            .extension()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        for idx in 2..10_000 {
            let cand = if ext.is_empty() {
                format!("{stem}-{idx}")
            } else {
                format!("{stem}-{idx}.{ext}")
            };
            if !target_dir.join(&cand).exists() {
                save_name = cand;
                break;
            }
        }
    }
    fs::write(target_dir.join(&save_name), &bytes).map_err(|e| format!("保存资源失败: {e}"))?;

    let rel_path = format!("assets/{sub}/{save_name}");
    let ext = Path::new(&save_name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let (kind, _) = classify_asset(&ext);
    let snippet = if kind == "image" {
        format!("![{save_name}](<worksinan-asset://{rel_path}>)")
    } else {
        format!("[{save_name}](<worksinan-asset://{rel_path}>)")
    };
    Ok(snippet)
}
