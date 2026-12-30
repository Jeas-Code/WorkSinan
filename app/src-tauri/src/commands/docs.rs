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
        // 保留文档 ID，使项目归属、版本授权及会议来源不会因文件改名而失联。
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        let new_rel = workspace::rename_document(&root, &rel_path, &title)?;
        if new_rel != rel_path {
            conn.execute(
                "UPDATE documents SET rel_path=?1 WHERE rel_path=?2",
                rusqlite::params![new_rel, rel_path],
            )
            .map_err(|e| e.to_string())?;
            conn.execute(
                "UPDATE archive_receipts SET rel_path=?1 WHERE rel_path=?2",
                rusqlite::params![new_rel, rel_path],
            )
            .map_err(|e| e.to_string())?;
        }
        workspace::sync_specific_documents(&conn, &root, std::slice::from_ref(&new_rel))?;
        let doc = db::get_document_by_rel(&conn, &new_rel)
            .or_else(|_| db::get_document_by_rel(&conn, &rel_path))?
            .ok_or_else(|| "重命名后文档索引更新失败".to_string())?;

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
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::search_documents(&conn, &trimmed, doc_type.as_deref())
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

fn extract_first_asset_rel(markdown: &str) -> Option<String> {
    let marker = "worksinan-asset://";
    let start = markdown.find(marker)? + marker.len();
    let rest = &markdown[start..];
    let end = rest
        .find(['>', ')', '"', '\'', '\n', '\r'])
        .unwrap_or(rest.len());
    let candidate = rest[..end].trim();
    if candidate.is_empty() {
        None
    } else {
        Some(candidate.to_string())
    }
}

fn upsert_ocr_section(markdown: &str, ocr_text: &str) -> String {
    let heading = "## OCR 识别正文";
    let section = format!("{heading}\n\n{}\n", ocr_text.trim());
    for marker in [heading, "## 图片文字识别（OCR）", "## 扫描件 OCR 识别正文"] {
        if let Some(pos) = markdown.find(marker) {
            let prefix = markdown[..pos].trim_end();
            return format!("{prefix}\n\n{section}");
        }
    }
    format!("{}\n\n{section}", markdown.trim_end())
}

/// 对知识库 / 会议文档内挂载的图片或扫描件 PDF 执行 OCR 文字识别并回写进 Markdown 与 FTS5 索引
#[tauri::command]
pub async fn ocr_workspace_doc(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    first_page: Option<usize>,
    last_page: Option<usize>,
) -> Result<Document, String> {
    let root = task_root(&state)?;
    let (raw_md, title) = {
        let root_read = root.clone();
        let rel_read = rel_path.clone();
        let db = state.db.clone();
        tokio::task::spawn_blocking(move || {
            let md = workspace::read_document(&root_read, &rel_read)?;
            let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
            let title = db::get_document_by_rel(&conn, &rel_read)?
                .map(|d| d.title)
                .unwrap_or_else(|| rel_read.clone());
            Ok::<(String, String), String>((md, title))
        })
        .await
        .map_err(|e| format!("读取文档失败: {e}"))??
    };

    let asset_rel = extract_first_asset_rel(&raw_md)
        .ok_or_else(|| "当前文档未关联图片或扫描件 PDF 资源（worksinan-asset://）".to_string())?;
    let (_, abs) = resolve_safe_asset_path(&root, &asset_rel)?;
    let ext = abs
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let (kind, mime) = classify_asset(&ext);

    let ocr_text = if kind == "image" {
        let abs_clone = abs.clone();
        let local = tokio::task::spawn_blocking(move || import::ocr::ocr_image_local(&abs_clone))
            .await
            .ok()
            .flatten();
        if let Some(text) = local {
            text
        } else {
            let bytes = fs::read(&abs).map_err(|e| format!("读取图片失败: {e}"))?;
            if bytes.len() > attachments::MAX_IMAGE_PREVIEW_BYTES as usize {
                return Err("图片超过 12 MB，暂不支持直接发送至云端视觉模型".to_string());
            }
            let data_url = format!("data:{mime};base64,{}", attachments::base64_encode(&bytes));
            let cloud_cfg = crate::cloud_llm::load_config(&root);
            import::ocr::ocr_image_with_cloud(&cloud_cfg, &data_url, &title).await?
        }
    } else if kind == "pdf" {
        let abs_clone = abs.clone();
        let start = first_page.unwrap_or(1);
        let end = last_page.unwrap_or(start.saturating_add(31));
        if start == 0 || end < start || end - start >= 32 {
            return Err("请一次选择 1 至 32 页".into());
        }
        let local =
            tokio::task::spawn_blocking(move || import::ocr::ocr_range(&abs_clone, start, end))
                .await
                .ok()
                .flatten();
        local.ok_or_else(|| {
            "未检测到本地 pdftoppm / tesseract，无法直接对 PDF 离线 OCR；可将关键页截图后粘贴到文档再用云端视觉识字".to_string()
        })?
    } else {
        return Err(format!("暂不支持对 .{ext} 类型资源执行 OCR"));
    };

    let updated_md = if kind == "pdf" {
        format!(
            "{}\n\n## 本地补读（待核实）\n\n{}\n",
            raw_md.trim_end(),
            ocr_text
        )
    } else {
        upsert_ocr_section(&raw_md, &ocr_text)
    };
    let db = state.db.clone();
    let root_save = root.clone();
    let doc = tokio::task::spawn_blocking(move || {
        let previous = workspace::read_document(&root_save, &rel_path)?;
        if previous != raw_md {
            return Err("原文已变化，请重试".into());
        }
        {
            if previous != updated_md {
                let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
                if let Some(existing) = db::get_document_by_rel(&conn, &rel_path)? {
                    let _ = db::record_document_version(&conn, &existing.id, &rel_path, &previous);
                }
            }
        }
        workspace::save_document(&root_save, &rel_path, &updated_md)?;
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        workspace::sync_specific_documents(&conn, &root_save, std::slice::from_ref(&rel_path))?;
        db::get_document_by_rel(&conn, &rel_path)?.ok_or_else(|| "文档索引更新失败".to_string())
    })
    .await
    .map_err(|e| format!("保存 OCR 结果失败: {e}"))??;

    let _ = app.emit(
        "documents-changed",
        json!({ "reason": "ocr", "docType": doc.doc_type, "relPath": doc.rel_path }),
    );
    Ok(doc)
}

/// 扫描知识库或会议中心中的重复文档（只读预览，按原文件/附件哈希与正文哈希分组）
#[tauri::command]
pub async fn scan_duplicate_documents(
    state: State<'_, AppState>,
    doc_type: String,
) -> Result<import::DuplicateScanResult, String> {
    let root = task_root(&state)?;
    tokio::task::spawn_blocking(move || import::scan_duplicate_documents(&root, &doc_type))
        .await
        .map_err(|e| format!("扫描重复文档失败: {e}"))?
}

/// 批量清理选中的重复文档（安全移入 Trash 并同步删除索引）
#[tauri::command]
pub async fn deduplicate_documents(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_type: String,
    rel_paths: Vec<String>,
) -> Result<import::DeduplicateResult, String> {
    let root = task_root(&state)?;
    let db = state.db.clone();
    let doc_type_for_task = doc_type.clone();
    let result = tokio::task::spawn_blocking(move || {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        import::deduplicate_documents(&conn, &root, &doc_type_for_task, &rel_paths)
    })
    .await
    .map_err(|e| format!("清理重复文档失败: {e}"))??;

    if result.removed_count > 0 {
        let _ = app.emit(
            "documents-changed",
            json!({
                "reason": "deduplicated",
                "docType": doc_type,
                "count": result.removed_count
            }),
        );
    }
    Ok(result)
}

/// 将已归档为单篇「压缩包」文档的 ZIP 原文件一键解压展开为独立文档并去重入库
#[tauri::command]
pub async fn extract_archive_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    remove_archive_doc: Option<bool>,
) -> Result<import::ImportResult, String> {
    let root = task_root(&state)?;
    let doc_type = doc_type_from_rel(&rel_path).to_string();
    let db = state.db.clone();
    let root_for_task = root.clone();
    let doc_type_for_task = doc_type.clone();
    let rel_for_task = rel_path.clone();
    let should_remove = remove_archive_doc.unwrap_or(false);

    let result = tokio::task::spawn_blocking(move || {
        let raw_md = workspace::read_document(&root_for_task, &rel_for_task)?;
        let asset_rel = extract_first_asset_rel(&raw_md)
            .ok_or_else(|| "当前文档未关联可解压的压缩包资源".to_string())?;
        let (_, abs) = resolve_safe_asset_path(&root_for_task, &asset_rel)?;
        let is_zip = abs
            .extension()
            .map(|e| e.to_string_lossy().eq_ignore_ascii_case("zip"))
            .unwrap_or(false);
        if !is_zip {
            return Err("当前文档关联的资源不是 .zip 压缩包".to_string());
        }

        let paths = vec![abs.to_string_lossy().to_string()];
        let batch = import::run_import_files(
            &root_for_task,
            &doc_type_for_task,
            &paths,
            &[],
            "",
            None,
            |_| {},
        )?;
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        let res = import::index_import_batch(&conn, &root_for_task, batch)?;

        if should_remove && (!res.imported.is_empty() || res.deduplicated > 0) {
            let _ = workspace::delete_document(&root_for_task, &rel_for_task);
            let _ = db::delete_document_by_rel(&conn, &rel_for_task);
        }
        Ok::<import::ImportResult, String>(res)
    })
    .await
    .map_err(|e| format!("解压压缩包文档失败: {e}"))??;

    if !result.imported.is_empty() || should_remove {
        let _ = app.emit(
            "documents-changed",
            json!({
                "reason": "extracted",
                "docType": doc_type,
                "count": result.imported.len()
            }),
        );
    }
    Ok(result)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeCitationDto {
    pub index: usize,
    pub doc_id: String,
    pub doc_type: String,
    pub title: String,
    pub rel_path: String,
    pub tags: String,
    pub excerpt: String,
    pub version: i64,
    pub location: String,
    pub line: usize,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeQaResultDto {
    pub answer: String,
    pub mode: String,
    pub model: Option<String>,
    pub citations: Vec<KnowledgeCitationDto>,
    pub searched_count: usize,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// 知识库跨文档问答：按当前筛选文档 / 标签 / 文档类型进行混合检索，
/// 已配置云端大模型时生成带 `[1]`/`[2]` 原文引用的综合回答，未配置时降级返回相关原文摘录。
#[tauri::command]
pub async fn ask_knowledge_base(
    state: State<'_, AppState>,
    question: String,
    doc_type: Option<String>,
    tag: Option<String>,
    doc_ids: Option<Vec<String>>,
    limit: Option<usize>,
) -> Result<KnowledgeQaResultDto, String> {
    let q = question.trim().to_string();
    if q.is_empty() {
        return Err("请输入要提问的问题".to_string());
    }

    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    if doc_ids
        .as_ref()
        .is_some_and(|ids| ids.iter().all(|id| id.trim().is_empty()))
    {
        return Err("当前筛选范围没有文档".into());
    }
    let cfg = crate::cloud_llm::load_config(&root);
    crate::knowledge::on_demand(&state.db, &state.config, &q).await;
    let top_k = limit.unwrap_or(6).clamp(1, 12);

    let query_vec = if cfg.is_embedding_ready() {
        crate::cloud_llm::embed_texts(&cfg, std::slice::from_ref(&q))
            .await
            .ok()
            .and_then(|mut v| v.pop())
    } else {
        None
    };

    let tag_filter = tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let id_set: Option<std::collections::HashSet<String>> = doc_ids.and_then(|ids| {
        let filtered: std::collections::HashSet<String> = ids
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if filtered.is_empty() {
            None
        } else {
            Some(filtered)
        }
    });

    let effective_type = doc_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all");

    let candidates: Vec<db::DocumentHit> = {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let hits = db::hybrid_search_documents(
            &conn,
            q.trim_end_matches(['?', '？', '。'])
                .trim_end_matches("是多少")
                .trim_end_matches("是什么"),
            query_vec.as_deref(),
            &cfg.embedding_model,
            effective_type,
            top_k * 4,
        )?;

        let mut selected: Vec<db::DocumentHit> = Vec::new();
        for hit in hits {
            if let Some(set) = &id_set {
                if !set.contains(&hit.id) {
                    continue;
                }
            }
            if let Some(t) = &tag_filter {
                let has_tag = hit
                    .tags
                    .split([',', '，', ';', '；'])
                    .any(|item| item.trim().to_lowercase() == *t);
                if !has_tag {
                    continue;
                }
            }
            selected.push(hit);
            if selected.len() >= top_k {
                break;
            }
        }

        selected
    };

    if candidates.is_empty() {
        return Ok(KnowledgeQaResultDto {
            answer: "当前筛选范围内没有找到可参考的文档，请放宽标签/文档范围或先导入相关资料。"
                .to_string(),
            mode: "local_extract".to_string(),
            model: None,
            citations: Vec::new(),
            searched_count: 0,
        });
    }

    let mut citations = Vec::with_capacity(candidates.len());
    let mut context_blocks = Vec::with_capacity(candidates.len());

    for doc in &candidates {
        let conn = state.db.lock().map_err(|_| "数据库不可用")?;
        if crate::knowledge::context(&conn, &root, &doc.id).is_err() {
            continue;
        }
        let v = crate::knowledge::view(&conn, &doc.id)?;
        let terms = q.to_lowercase();
        let query = terms
            .trim_end_matches(['?', '？', '。'])
            .trim_end_matches("是多少")
            .trim_end_matches("是什么")
            .trim_end_matches("如何");
        let terms = if query.is_empty() {
            terms.as_str()
        } else {
            query
        };
        let Some((line, matched, _)) = v
            .lines
            .iter()
            .filter(|(_, s, status)| *status == "confirmed" && !s.starts_with('#'))
            .filter(|(_, s, _)| {
                terms
                    .split_whitespace()
                    .any(|w| s.to_lowercase().contains(w))
            })
            .max_by_key(|(_, s, _)| {
                terms
                    .split_whitespace()
                    .filter(|w| s.to_lowercase().contains(w))
                    .count()
            })
        else {
            continue;
        };
        let num = citations.len() + 1;
        let location = crate::knowledge::location(&v.lines, *line);
        let prompt_body = truncate_chars(matched, 1800);
        let excerpt_src = prompt_body.clone();
        citations.push(KnowledgeCitationDto {
            index: num,
            doc_id: doc.id.clone(),
            doc_type: doc.doc_type.clone(),
            title: doc.title.clone(),
            rel_path: doc.rel_path.clone(),
            tags: doc.tags.clone(),
            excerpt: excerpt_src,
            version: v.version,
            line: *line,
            location: location.clone(),
        });

        context_blocks.push(format!(
            "[{num}] 版本 {} {location}\n{prompt_body}",
            v.version
        ));
    }
    let searched_count = citations.len();
    if searched_count == 0 {
        return Ok(KnowledgeQaResultDto {
            answer: "未找到可正式引用的匹配原文，请在健康检查中核实资料或调整关键词。".into(),
            mode: "local_extract".into(),
            model: None,
            citations,
            searched_count,
        });
    }
    if cfg.is_chat_ready() {
        let system_prompt = "你是 WorkSinan 知识库问答助手。请严格基于下方提供的参考文档片段回答用户问题，并在每个关键结论后使用方括号标注原文引用编号（例如 [1]、[2]）。如果参考资料中找不到足够依据，请明确说明缺失部分，不要编造未出现的事实。请使用清晰简洁的中文 Markdown 输出。";
        let user_prompt = format!(
            "用户问题：{q}\n\n参考文档片段（共 {searched_count} 篇）：\n\n{}",
            context_blocks.join("\n---\n")
        );
        let answer_result = crate::cloud_llm::chat_text(&cfg, system_prompt, &user_prompt).await;
        {
            let c = state.db.lock().map_err(|_| "数据库不可用")?;
            for cit in &citations {
                let v = crate::knowledge::view(&c, &cit.doc_id)?;
                if v.version != cit.version
                    || !v
                        .lines
                        .iter()
                        .any(|l| l.0 == cit.line && l.2 == "confirmed")
                {
                    return Err("原文或权限已变化，请重新提问".into());
                }
            }
        }
        match answer_result {
            Ok((answer, _tokens)) => {
                return Ok(KnowledgeQaResultDto {
                    answer,
                    mode: "cloud_llm".to_string(),
                    model: Some(cfg.model.clone()),
                    citations,
                    searched_count,
                });
            }
            Err(err) => {
                let mut fallback =
                    format!("云端大模型调用失败（{err}），以下为本地检索到的相关原文摘录：\n\n");
                for c in &citations {
                    fallback.push_str(&format!("- **[{}] {}**：{}\n", c.index, c.title, c.excerpt));
                }
                return Ok(KnowledgeQaResultDto {
                    answer: fallback,
                    mode: "local_extract".to_string(),
                    model: None,
                    citations,
                    searched_count,
                });
            }
        }
    }

    let mut local_answer = String::from(
        "当前未配置云端大模型，已为你通过本地混合检索定位到以下最相关文档（在「系统设置 → 云端大模型」配置后可自动综合归纳）：\n\n",
    );
    for c in &citations {
        local_answer.push_str(&format!("- **[{}] {}**：{}\n", c.index, c.title, c.excerpt));
    }

    Ok(KnowledgeQaResultDto {
        answer: local_answer,
        mode: "local_extract".to_string(),
        model: None,
        citations,
        searched_count,
    })
}
