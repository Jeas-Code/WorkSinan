//! 外部监控目录（Watch Folders）核心引擎：
//! 只读监听微信 / 飞书等本地文件下载目录，经防抖、写入稳定性校验与 SHA-256 去重后，
//! 复用 `import::import_single_file` 转换为 Markdown 落盘至工作区知识库或会议目录。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use notify::{RecursiveMode, Watcher};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::config::ConfigBundle;
use crate::db::{self, WatchFolder};
use crate::import;
use crate::logging;
use crate::workspace;

const MAX_SCAN_DEPTH: usize = 8;
const MAX_SCAN_FILES: usize = 500;
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(1500);
const STABILITY_CHECK_INTERVAL: Duration = Duration::from_millis(300);

const MEETING_KEYWORDS: [&str; 13] = [
    "会议", "纪要", "周会", "例会", "复盘", "评审", "站会", "晨会", "meeting", "minutes",
    "standup", "retro", "sync",
];

const IGNORED_EXTS: [&str; 8] = [
    "tmp",
    "crdownload",
    "part",
    "downloading",
    "download",
    "bak",
    "swp",
    "lock",
];

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WatchScanResult {
    pub folder_id: String,
    pub scanned: usize,
    pub imported: usize,
    pub updated: usize,
    pub dedup_skipped: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedWatchDir {
    pub kind: String,
    pub name: String,
    pub path: String,
    pub suggested_subdir: String,
    pub suggested_tags: Vec<String>,
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessOutcome {
    Ignored,
    Unchanged,
    Imported(String),
    Updated(String),
    DedupSkipped(String),
    Failed(String),
}

/// 校验外部监听路径：必须存在、是目录，且不得与当前工作区重叠（避免死循环）
pub fn validate_watch_path(workspace_root: &Path, raw_path: &str) -> Result<PathBuf, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("监控目录路径不能为空".to_string());
    }
    let path = PathBuf::from(trimmed);
    if !path.exists() {
        return Err(format!("监控目录不存在: {}", path.display()));
    }
    if !path.is_dir() {
        return Err(format!("监控路径不是有效目录: {}", path.display()));
    }
    let canon_watch = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let canon_ws =
        fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    if canon_watch.starts_with(&canon_ws) || canon_ws.starts_with(&canon_watch) {
        return Err("监控目录不能与 WorkSinan 工作区重叠，请改选独立的外部目录".to_string());
    }
    Ok(canon_watch)
}

/// 判断是否应忽略临时文件、隐藏文件或系统垃圾文件
pub fn should_ignore_path(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
        return true;
    };
    let lower = name.to_ascii_lowercase();
    if lower.starts_with('.')
        || lower.starts_with("~$")
        || lower == "thumbs.db"
        || lower == "desktop.ini"
    {
        return true;
    }
    if let Some(ext) = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
    {
        if IGNORED_EXTS.contains(&ext.as_str()) {
            return true;
        }
    }
    false
}

/// 当规则设置为 `auto` 时，根据文件名关键词自动分流到 `meeting` 或 `knowledge`
pub fn resolve_doc_type(configured: &str, source_path: &Path) -> &'static str {
    match configured {
        "meeting" => "meeting",
        "auto" => {
            let stem = source_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if MEETING_KEYWORDS.iter().any(|kw| stem.contains(kw)) {
                "meeting"
            } else {
                "knowledge"
            }
        }
        _ => "knowledge",
    }
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = fs::File::open(path).map_err(|e| format!("读取文件计算哈希失败: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

fn file_meta_pair(path: &Path) -> Result<(u64, i64), String> {
    let meta = fs::metadata(path).map_err(|e| format!("读取文件信息失败: {e}"))?;
    if !meta.is_file() {
        return Err("路径不是普通文件".to_string());
    }
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Ok((size, mtime))
}

/// 检查实时监听到的文件是否已落盘稳定（避免微信/飞书分片下载未完成就读取）
fn is_file_stable(path: &Path) -> bool {
    let Ok((size1, _)) = file_meta_pair(path) else {
        return false;
    };
    if size1 == 0 {
        return false;
    }
    std::thread::sleep(STABILITY_CHECK_INTERVAL);
    match file_meta_pair(path) {
        Ok((size2, _)) => size2 == size1 && size2 > 0,
        Err(_) => false,
    }
}

fn ext_allowed(folder: &WatchFolder, path: &Path) -> bool {
    let Some(ext) = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
    else {
        return false;
    };
    import::is_supported_ext(&ext) && folder.extensions.iter().any(|allowed| allowed == &ext)
}

/// 处理外部监控目录中的单个文件：
/// 1. 过滤隐藏/临时/不支持后缀/空文件/超限文件；
/// 2. `(source_path, size, mtime)` 快路径跳过未变更文件；
/// 3. 计算 SHA-256：同路径变更则覆写原目标文档并留存历史版本；新路径同哈希则全局去重跳过。
pub fn process_file_for_folder(
    conn: &Connection,
    workspace_root: &Path,
    folder: &WatchFolder,
    source_path: &Path,
) -> Result<ProcessOutcome, String> {
    if should_ignore_path(source_path) || !ext_allowed(folder, source_path) {
        return Ok(ProcessOutcome::Ignored);
    }

    let (size_u64, mtime_secs) = match file_meta_pair(source_path) {
        Ok(pair) => pair,
        Err(_) => return Ok(ProcessOutcome::Ignored),
    };
    if size_u64 == 0 {
        return Ok(ProcessOutcome::Ignored);
    }
    let source_str = source_path.to_string_lossy().to_string();
    let file_size = size_u64 as i64;

    if size_u64 > import::MAX_IMPORT_FILE_BYTES {
        let note = format!(
            "文件超过 {} MB，已跳过",
            import::MAX_IMPORT_FILE_BYTES / 1024 / 1024
        );
        let _ = db::upsert_watch_record(
            conn,
            &folder.id,
            &source_str,
            file_size,
            mtime_secs,
            "",
            None,
            "failed",
            &note,
        );
        return Ok(ProcessOutcome::Failed(note));
    }

    let existing_by_source = db::get_watch_record_by_source(conn, &folder.id, &source_str)?;
    let content_hash = match sha256_file(source_path) {
        Ok(h) => h,
        Err(e) => {
            let _ = db::upsert_watch_record(
                conn,
                &folder.id,
                &source_str,
                file_size,
                mtime_secs,
                "",
                None,
                "failed",
                &e,
            );
            return Ok(ProcessOutcome::Failed(e));
        }
    };

    if let Some(ref rec) = existing_by_source {
        if rec.status != "failed"
            && !rec.content_hash.is_empty()
            && rec.content_hash == content_hash
        {
            conn.execute(
                "UPDATE kb_sources SET fault='' WHERE folder=? AND path=? AND fault='原件失联'",
                rusqlite::params![folder.id, source_str],
            )
            .map_err(|e| e.to_string())?;
            // 文件 mtime 变了但内容没变：仅刷新元数据时间戳
            db::upsert_watch_record(
                conn,
                &folder.id,
                &source_str,
                file_size,
                mtime_secs,
                &content_hash,
                rec.target_rel_path.as_deref(),
                &rec.status,
                &rec.note,
            )?;
            return Ok(ProcessOutcome::Unchanged);
        }

        conn.execute("UPDATE kb_sources SET fault='关联原件已更新，请核对补录' WHERE folder=? AND path=? AND manual=1",rusqlite::params![folder.id,source_str]).map_err(|e|e.to_string())?;
        // 同路径内容发生实质更新：覆写原目标文档并保留一份 document_versions 历史快照
        if let Some(ref old_rel) = rec.target_rel_path {
            if matches!(rec.status.as_str(), "imported" | "updated" | "failed") {
                if let Err(reason) = crate::knowledge::protect_edits(conn, workspace_root, old_rel)
                {
                    return Ok(ProcessOutcome::Failed(reason));
                }
                let doc_type = if old_rel.starts_with("meetings/") {
                    "meeting"
                } else {
                    "knowledge"
                };
                match import::import_single_file(
                    workspace_root,
                    doc_type,
                    Some(&folder.target_subdir),
                    source_path,
                    &folder.auto_tags,
                    Some(old_rel),
                ) {
                    Ok(output) => {
                        workspace::sync_specific_documents(
                            conn,
                            workspace_root,
                            std::slice::from_ref(&output.rel_path),
                        )?;
                        db::upsert_watch_record(
                            conn,
                            &folder.id,
                            &source_str,
                            file_size,
                            mtime_secs,
                            &content_hash,
                            Some(&output.rel_path),
                            "updated",
                            "源文件已更新并覆写，旧版已留存历史快照",
                        )?;
                        crate::knowledge::bind_import(
                            conn,
                            workspace_root,
                            &output.rel_path,
                            &folder.id,
                            &source_str,
                        )?;
                        return Ok(ProcessOutcome::Updated(output.rel_path));
                    }
                    Err(e) => {
                        db::upsert_watch_record(
                            conn,
                            &folder.id,
                            &source_str,
                            file_size,
                            mtime_secs,
                            &content_hash,
                            Some(old_rel),
                            "failed",
                            &e,
                        )?;
                        return Ok(ProcessOutcome::Failed(e));
                    }
                }
            }
        }
    }

    // 新路径全局内容哈希去重（解决微信多群转发生成 方案(1).docx 的重复问题）
    if let Some(dup) = db::find_imported_record_by_hash(conn, &content_hash)? {
        let note = format!("内容与已入库文件重复（{}）", dup.source_path);
        db::upsert_watch_record(
            conn,
            &folder.id,
            &source_str,
            file_size,
            mtime_secs,
            &content_hash,
            dup.target_rel_path.as_deref(),
            "dedup_skipped",
            &note,
        )?;
        return Ok(ProcessOutcome::DedupSkipped(note));
    }

    let doc_type = resolve_doc_type(&folder.target_doc_type, source_path);
    match import::import_single_file(
        workspace_root,
        doc_type,
        Some(&folder.target_subdir),
        source_path,
        &folder.auto_tags,
        None,
    ) {
        Ok(output) => {
            workspace::sync_specific_documents(
                conn,
                workspace_root,
                std::slice::from_ref(&output.rel_path),
            )?;
            db::upsert_watch_record(
                conn,
                &folder.id,
                &source_str,
                file_size,
                mtime_secs,
                &content_hash,
                Some(&output.rel_path),
                "imported",
                "",
            )?;
            crate::knowledge::bind_import(
                conn,
                workspace_root,
                &output.rel_path,
                &folder.id,
                &source_str,
            )?;
            Ok(ProcessOutcome::Imported(output.rel_path))
        }
        Err(e) => {
            db::upsert_watch_record(
                conn,
                &folder.id,
                &source_str,
                file_size,
                mtime_secs,
                &content_hash,
                None,
                "failed",
                &e,
            )?;
            Ok(ProcessOutcome::Failed(e))
        }
    }
}

fn collect_watch_files(dir: &Path, recursive: bool, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    items.sort();
    for path in items {
        if out.len() >= MAX_SCAN_FILES {
            return;
        }
        if path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            if !recursive {
                continue;
            }
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if import::skip_dir_name(&name) || import::is_env_or_cache_dir(&path) {
                continue;
            }
            collect_watch_files(&path, recursive, depth + 1, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// 立即扫描指定监控目录并执行增量去重导入
pub fn scan_watch_folder(
    conn: &Connection,
    workspace_root: &Path,
    folder_id: &str,
) -> Result<WatchScanResult, String> {
    let folder = db::get_watch_folder(conn, folder_id)?
        .ok_or_else(|| format!("监控目录不存在: {folder_id}"))?;
    let dir = PathBuf::from(&folder.path);
    if !dir.exists() || !dir.is_dir() {
        let msg = format!("监控目录不可访问或不存在: {}", dir.display());
        let _ = db::update_watch_folder_sync_status(conn, &folder.id, Some(&msg), 0);
        return Err(msg);
    }

    let mut files = Vec::new();
    collect_watch_files(&dir, folder.recursive, 0, &mut files);

    let mut result = WatchScanResult {
        folder_id: folder.id.clone(),
        ..Default::default()
    };

    for file in files {
        match process_file_for_folder(conn, workspace_root, &folder, &file)? {
            ProcessOutcome::Ignored => {}
            ProcessOutcome::Unchanged => {
                result.scanned += 1;
            }
            ProcessOutcome::Imported(_) => {
                result.scanned += 1;
                result.imported += 1;
            }
            ProcessOutcome::Updated(_) => {
                result.scanned += 1;
                result.updated += 1;
            }
            ProcessOutcome::DedupSkipped(_) => {
                result.scanned += 1;
                result.dedup_skipped += 1;
            }
            ProcessOutcome::Failed(_) => {
                result.scanned += 1;
                result.failed += 1;
            }
        }
    }

    db::update_watch_folder_sync_status(conn, &folder.id, None, result.imported as i64)?;
    Ok(result)
}

/// 热重载所有外部监控目录的 `notify` 监听器（独立于工作区主监听器，单个目录异常不拖垮全局）
pub fn reload_external_watchers(
    app: AppHandle,
    db: Arc<Mutex<Connection>>,
    cfg: Arc<RwLock<ConfigBundle>>,
    slot: Arc<Mutex<Option<notify::RecommendedWatcher>>>,
) -> Result<(), String> {
    if let Ok(mut guard) = slot.lock() {
        guard.take();
    }

    let root = cfg
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();

    let folders = {
        let conn = db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::list_watch_folders(&conn)?
    };
    let active: Vec<WatchFolder> = folders.into_iter().filter(|f| f.enabled).collect();
    if active.is_empty() {
        return Ok(());
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(|e| format!("创建外部目录监听器失败: {e}"))?;

    let mut watched_roots: Vec<(PathBuf, String)> = Vec::new();
    for folder in &active {
        let path = PathBuf::from(&folder.path);
        if !path.exists() || !path.is_dir() {
            let msg = format!("目录不存在或无权访问: {}", path.display());
            if let Ok(conn) = db.lock() {
                let _ = db::update_watch_folder_sync_status(&conn, &folder.id, Some(&msg), 0);
            }
            logging::append_app_log(&root, &format!("[watch-folders] {}: {msg}", folder.name));
            continue;
        }
        let mode = if folder.recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        match watcher.watch(&path, mode) {
            Ok(()) => {
                let canon = fs::canonicalize(&path).unwrap_or(path);
                watched_roots.push((canon, folder.id.clone()));
                if let Ok(conn) = db.lock() {
                    let _ = db::update_watch_folder_sync_status(&conn, &folder.id, None, 0);
                }
            }
            Err(e) => {
                let msg = format!("监听失败（请检查系统文件夹访问权限）: {e}");
                if let Ok(conn) = db.lock() {
                    let _ = db::update_watch_folder_sync_status(&conn, &folder.id, Some(&msg), 0);
                }
                logging::append_app_log(&root, &format!("[watch-folders] {}: {msg}", folder.name));
            }
        }
    }

    if watched_roots.is_empty() {
        return Ok(());
    }
    // 按路径长度降序排列，嵌套目录场景下优先匹配最深层规则
    watched_roots.sort_by_key(|a| std::cmp::Reverse(a.0.as_os_str().len()));

    if let Ok(mut guard) = slot.lock() {
        *guard = Some(watcher);
    }

    // 独立后台线程做按路径去抖动，避免大文件分片写入时反复触发
    std::thread::spawn(move || {
        let mut pending: HashMap<PathBuf, (String, Instant)> = HashMap::new();
        loop {
            match rx.recv_timeout(Duration::from_millis(400)) {
                Ok(Ok(event)) => {
                    if matches!(event.kind, notify::EventKind::Access(_)) {
                        continue;
                    }
                    let now = Instant::now();
                    for raw_path in event.paths {
                        if !raw_path.exists() {
                            if let Ok(conn) = db.lock() {
                                let _ = conn.execute(
                                    "UPDATE kb_sources SET fault='原件失联' WHERE path=?",
                                    [raw_path.to_string_lossy().as_ref()],
                                );
                            }
                            continue;
                        }
                        if !raw_path.is_file() || should_ignore_path(&raw_path) {
                            continue;
                        }
                        let canon = fs::canonicalize(&raw_path).unwrap_or(raw_path);
                        if let Some((_, folder_id)) = watched_roots
                            .iter()
                            .find(|(watch_root, _)| canon.starts_with(watch_root))
                        {
                            pending.insert(canon, (folder_id.clone(), now));
                        }
                    }
                }
                Ok(Err(e)) => {
                    logging::append_app_log(&root, &format!("[watch-folders] 监听事件异常: {e}"));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }

            if pending.is_empty() {
                continue;
            }
            let ready: Vec<(PathBuf, String)> = pending
                .iter()
                .filter(|(_, (_, ts))| ts.elapsed() >= DEBOUNCE_WINDOW)
                .map(|(p, (fid, _))| (p.clone(), fid.clone()))
                .collect();
            if ready.is_empty() {
                continue;
            }
            for (path, _) in &ready {
                pending.remove(path);
            }

            let mut total_imported = 0usize;
            let mut total_updated = 0usize;
            for (path, folder_id) in ready {
                if !is_file_stable(&path) {
                    continue;
                }
                let Ok(conn) = db.lock() else { continue };
                let Ok(Some(folder)) = db::get_watch_folder(&conn, &folder_id) else {
                    continue;
                };
                if !folder.enabled {
                    continue;
                }
                match process_file_for_folder(&conn, &root, &folder, &path) {
                    Ok(ProcessOutcome::Imported(rel)) => {
                        total_imported += 1;
                        let _ = db::update_watch_folder_sync_status(&conn, &folder.id, None, 1);
                        logging::append_app_log(
                            &root,
                            &format!("[watch-folders] 已自动导入 {} -> {rel}", path.display()),
                        );
                    }
                    Ok(ProcessOutcome::Updated(rel)) => {
                        total_updated += 1;
                        let _ = db::update_watch_folder_sync_status(&conn, &folder.id, None, 0);
                        logging::append_app_log(
                            &root,
                            &format!("[watch-folders] 已更新文档 {} -> {rel}", path.display()),
                        );
                    }
                    Ok(ProcessOutcome::DedupSkipped(_))
                    | Ok(ProcessOutcome::Unchanged)
                    | Ok(ProcessOutcome::Ignored) => {}
                    Ok(ProcessOutcome::Failed(reason)) => {
                        logging::append_app_log(
                            &root,
                            &format!("[watch-folders] 导入失败 {}: {reason}", path.display()),
                        );
                    }
                    Err(e) => {
                        logging::append_app_log(
                            &root,
                            &format!("[watch-folders] 处理文件异常 {}: {e}", path.display()),
                        );
                    }
                }
            }

            if total_imported > 0 || total_updated > 0 {
                let _ = app.emit("documents-changed", json!({ "reason": "watch-folder" }));
                let _ = app.emit(
                    "watch-folders-changed",
                    json!({ "imported": total_imported, "updated": total_updated }),
                );
                use tauri_plugin_notification::NotificationExt;
                let summary = match (total_imported, total_updated) {
                    (i, 0) => format!("已自动导入 {i} 份外部文档至工作区"),
                    (0, u) => format!("已自动更新 {u} 份外部文档"),
                    (i, u) => format!("已自动导入 {i} 份、更新 {u} 份外部文档"),
                };
                let _ = app
                    .notification()
                    .builder()
                    .title("外部目录同步完成")
                    .body(summary)
                    .show();
            }
        }
    });

    Ok(())
}

/// 探测本机常见的微信 / 飞书文件下载目录（仅作候选建议，不会自动开启监听）
pub fn detect_common_watch_dirs() -> Vec<DetectedWatchDir> {
    let mut found = Vec::new();
    let Some(home) = dirs::home_dir() else {
        return found;
    };

    #[cfg(target_os = "macos")]
    {
        // 微信 macOS 4.x：~/Library/Containers/com.tencent.xinWeChat/Data/Documents/xwechat_files/<id>/msg/file
        let xwechat_root = home
            .join("Library")
            .join("Containers")
            .join("com.tencent.xinWeChat")
            .join("Data")
            .join("Documents")
            .join("xwechat_files");
        if let Ok(entries) = fs::read_dir(&xwechat_root) {
            for entry in entries.flatten() {
                let candidate = entry.path().join("msg").join("file");
                if candidate.is_dir() {
                    found.push(DetectedWatchDir {
                        kind: "wechat".to_string(),
                        name: "微信接收文件 (macOS 4.x)".to_string(),
                        path: candidate.to_string_lossy().to_string(),
                        suggested_subdir: "inbox/wechat".to_string(),
                        suggested_tags: vec!["微信同步".to_string()],
                        hint: "仅读取明文下载附件（docx/xlsx/md/txt/csv），不接触加密聊天库"
                            .to_string(),
                    });
                }
            }
        }

        // 微信 macOS 3.x：~/Library/Containers/com.tencent.xinWeChat/Data/Library/Application Support/com.tencent.xinWeChat/*/*/Message/MessageTemp
        let legacy_root = home
            .join("Library")
            .join("Containers")
            .join("com.tencent.xinWeChat")
            .join("Data")
            .join("Library")
            .join("Application Support")
            .join("com.tencent.xinWeChat");
        if let Ok(versions) = fs::read_dir(&legacy_root) {
            for ver in versions.flatten() {
                if !ver.path().is_dir() {
                    continue;
                }
                if let Ok(accounts) = fs::read_dir(ver.path()) {
                    for acc in accounts.flatten() {
                        let candidate = acc.path().join("Message").join("MessageTemp");
                        if candidate.is_dir() {
                            found.push(DetectedWatchDir {
                                kind: "wechat".to_string(),
                                name: "微信接收文件 (macOS 3.x)".to_string(),
                                path: candidate.to_string_lossy().to_string(),
                                suggested_subdir: "inbox/wechat".to_string(),
                                suggested_tags: vec!["微信同步".to_string()],
                                hint:
                                    "包含微信已下载的文档附件，建议首次添加时关闭「导入历史文件」"
                                        .to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(docs) = dirs::document_dir() {
            // 微信 Windows 4.x
            let xwechat_root = docs.join("xwechat_files");
            if let Ok(entries) = fs::read_dir(&xwechat_root) {
                for entry in entries.flatten() {
                    let candidate = entry.path().join("msg").join("file");
                    if candidate.is_dir() {
                        found.push(DetectedWatchDir {
                            kind: "wechat".to_string(),
                            name: "微信接收文件 (Windows 4.x)".to_string(),
                            path: candidate.to_string_lossy().to_string(),
                            suggested_subdir: "inbox/wechat".to_string(),
                            suggested_tags: vec!["微信同步".to_string()],
                            hint: "仅读取微信已下载的文档附件，不接触加密聊天数据库".to_string(),
                        });
                    }
                }
            }
            // 微信 Windows 3.x
            let legacy_root = docs.join("WeChat Files");
            if let Ok(entries) = fs::read_dir(&legacy_root) {
                for entry in entries.flatten() {
                    let candidate = entry.path().join("FileStorage").join("File");
                    if candidate.is_dir() {
                        found.push(DetectedWatchDir {
                            kind: "wechat".to_string(),
                            name: "微信接收文件 (Windows 3.x)".to_string(),
                            path: candidate.to_string_lossy().to_string(),
                            suggested_subdir: "inbox/wechat".to_string(),
                            suggested_tags: vec!["微信同步".to_string()],
                            hint: "按月份子目录存放的微信文档附件，建议保持开启递归监听"
                                .to_string(),
                        });
                    }
                }
            }
        }
    }

    // 飞书常见专用下载目录（不建议监听整个 Downloads，仅探测 Feishu / Lark 子目录）
    for rel in [
        "Downloads/Feishu",
        "Downloads/Lark",
        "Documents/Feishu",
        "Documents/Lark",
    ] {
        let candidate = home.join(rel);
        if candidate.is_dir() {
            found.push(DetectedWatchDir {
                kind: "feishu".to_string(),
                name: format!("飞书下载目录 ({rel})"),
                path: candidate.to_string_lossy().to_string(),
                suggested_subdir: "inbox/feishu".to_string(),
                suggested_tags: vec!["飞书同步".to_string()],
                hint: "建议在飞书「设置 → 文件管理」中将下载目录指向该独立子目录".to_string(),
            });
        }
    }

    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::db::{self, WatchFolderInput};

    fn setup_workspace() -> (tempfile::TempDir, PathBuf, Connection) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("ws");
        config::ensure_layout(&root).unwrap();
        let conn = db::init(&root.join("data").join("work_assistant.db")).unwrap();
        (tmp, root, conn)
    }

    #[test]
    fn rejects_watch_path_overlapping_workspace() {
        let (tmp, root, _conn) = setup_workspace();
        assert!(validate_watch_path(&root, &root.to_string_lossy()).is_err());
        assert!(validate_watch_path(&root, &root.join("data").to_string_lossy()).is_err());
        assert!(validate_watch_path(&root, &tmp.path().to_string_lossy()).is_err());

        let ext = tmp.path().join("wechat_files");
        fs::create_dir_all(&ext).unwrap();
        assert!(validate_watch_path(&root, &ext.to_string_lossy()).is_ok());
    }

    #[test]
    fn ignores_temp_lock_and_hidden_files() {
        assert!(should_ignore_path(Path::new("/tmp/.DS_Store")));
        assert!(should_ignore_path(Path::new("/tmp/~$方案.docx")));
        assert!(should_ignore_path(Path::new("/tmp/report.crdownload")));
        assert!(should_ignore_path(Path::new("/tmp/draft.tmp")));
        assert!(!should_ignore_path(Path::new("/tmp/产品周会纪要.md")));
    }

    #[test]
    fn deduplicates_identical_content_and_versions_updates() {
        let (tmp, root, conn) = setup_workspace();
        let ext = tmp.path().join("wechat_downloads");
        fs::create_dir_all(&ext).unwrap();

        let folder = db::insert_watch_folder(
            &conn,
            &WatchFolderInput {
                name: "微信文件".to_string(),
                path: ext.to_string_lossy().to_string(),
                enabled: Some(true),
                recursive: Some(true),
                target_doc_type: Some("auto".to_string()),
                target_subdir: Some("inbox/wechat".to_string()),
                auto_tags: Some(vec!["微信同步".to_string()]),
                extensions: None,
                import_existing: Some(true),
            },
        )
        .unwrap();

        // 1. 首次扫描：一个会议纪要、一个普通知识文档、一个内容完全相同的转发副本、一个 Office 锁文件
        let meeting_file = ext.join("Q4架构评审会议纪要.txt");
        let spec_file = ext.join("接口规范.txt");
        // '_' (0x5F) > '.' (0x2E)，确保原文件先于副本被扫描入库
        let dup_spec_file = ext.join("接口规范_副本.txt");
        let lock_file = ext.join("~$接口规范.docx");

        fs::write(
            &meeting_file,
            "讨论了 Watch Folders 架构。\n- [ ] 完成 v15 迁移\n",
        )
        .unwrap();
        fs::write(&spec_file, "统一使用 SHA-256 做内容去重。").unwrap();
        fs::write(&dup_spec_file, "统一使用 SHA-256 做内容去重。").unwrap();
        fs::write(&lock_file, "office lock").unwrap();

        let scan1 = scan_watch_folder(&conn, &root, &folder.id).unwrap();
        assert_eq!(scan1.imported, 2, "会议纪要和接口规范应各入库 1 篇");
        assert_eq!(scan1.dedup_skipped, 1, "同内容副本应被 SHA-256 去重跳过");
        assert_eq!(scan1.failed, 0);

        // 验证 auto 分流：会议纪要进了 meetings/inbox/wechat/，接口规范进了 knowledge/inbox/wechat/
        let meetings = db::list_documents(&conn, Some("meeting")).unwrap();
        let knowledge = db::list_documents(&conn, Some("knowledge")).unwrap();
        assert_eq!(meetings.len(), 1);
        assert!(meetings[0].rel_path.starts_with("meetings/inbox/wechat/"));
        assert_eq!(knowledge.len(), 1);
        assert!(knowledge[0].rel_path.starts_with("knowledge/inbox/wechat/"));
        assert!(knowledge[0].tags.contains("微信同步"));

        // 2. 再次扫描未修改的目录：全部走快路径 Unchanged
        let scan2 = scan_watch_folder(&conn, &root, &folder.id).unwrap();
        assert_eq!(scan2.imported, 0);
        assert_eq!(scan2.updated, 0);
        assert_eq!(scan2.dedup_skipped, 0);

        // 3. 修改原接口规范内容后重新扫描：覆写原文档并在 document_versions 留存旧版
        fs::write(
            &spec_file,
            "统一使用 SHA-256 做内容去重，且支持覆写保留历史版本。",
        )
        .unwrap();
        let scan3 = scan_watch_folder(&conn, &root, &folder.id).unwrap();
        assert_eq!(scan3.updated, 1, "同路径内容变更应触发覆写更新");
        assert_eq!(scan3.imported, 0);

        let versions = db::list_document_versions(&conn, &knowledge[0].rel_path).unwrap();
        assert_eq!(versions.len(), 1, "覆写前应自动保存 1 份历史版本快照");

        let hits = db::search_documents(&conn, "历史版本", Some("knowledge")).unwrap();
        assert_eq!(hits.len(), 1, "更新后的正文应同步进入 FTS5 全文索引");

        // Changes to user-maintained documents must never be overwritten by the watcher.
        let path = &knowledge[0].rel_path;
        let edited = "人工补录，保留批注";
        workspace::save_document(&root, path, edited).unwrap();
        fs::write(&spec_file, "来自上游的又一次改版").unwrap();
        let scan4 = scan_watch_folder(&conn, &root, &folder.id).unwrap();
        assert_eq!(scan4.failed, 1);
        assert_eq!(workspace::read_document(&root, path).unwrap(), edited);
        assert!(crate::knowledge::view(&conn, &knowledge[0].id)
            .unwrap()
            .fault
            .contains("人工修订"));
        fs::remove_file(&meeting_file).unwrap();
        assert!(crate::knowledge::view(&conn, &meetings[0].id)
            .unwrap()
            .fault
            .contains("失联"));
    }
}
