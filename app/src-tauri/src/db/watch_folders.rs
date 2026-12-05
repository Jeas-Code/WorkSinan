use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::now_string;

pub const DEFAULT_WATCH_EXTENSIONS: [&str; 7] =
    ["md", "markdown", "txt", "csv", "docx", "xlsx", "pdf"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchFolder {
    pub id: String,
    pub name: String,
    pub path: String,
    pub enabled: bool,
    pub recursive: bool,
    /// knowledge / meeting / auto（auto 按文件名关键词自动分流）
    pub target_doc_type: String,
    /// 写入目标目录下的子目录名，例如 inbox/wechat
    pub target_subdir: String,
    pub auto_tags: Vec<String>,
    pub extensions: Vec<String>,
    pub import_existing: bool,
    pub last_sync_at: Option<String>,
    pub last_error: Option<String>,
    pub imported_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchFolderInput {
    pub name: String,
    pub path: String,
    pub enabled: Option<bool>,
    pub recursive: Option<bool>,
    pub target_doc_type: Option<String>,
    pub target_subdir: Option<String>,
    pub auto_tags: Option<Vec<String>>,
    pub extensions: Option<Vec<String>>,
    pub import_existing: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchFolderRecord {
    pub id: i64,
    pub folder_id: String,
    pub source_path: String,
    pub file_size: i64,
    pub mtime_secs: i64,
    pub content_hash: String,
    pub target_rel_path: Option<String>,
    pub status: String,
    pub note: String,
    pub synced_at: String,
}

fn parse_string_vec(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

pub fn normalize_target_doc_type(raw: Option<&str>) -> Result<String, String> {
    let value = raw.unwrap_or("knowledge").trim().to_ascii_lowercase();
    match value.as_str() {
        "knowledge" | "meeting" | "auto" => Ok(value),
        _ => Err("目标分类必须是 knowledge、meeting 或 auto".to_string()),
    }
}

pub fn normalize_target_subdir(raw: Option<&str>) -> String {
    let cleaned = raw
        .unwrap_or("inbox")
        .trim()
        .replace('\\', "/")
        .split('/')
        .map(str::trim)
        .filter(|seg| !seg.is_empty() && *seg != "." && *seg != "..")
        .collect::<Vec<_>>()
        .join("/");
    if cleaned.is_empty() {
        "inbox".to_string()
    } else {
        cleaned
    }
}

pub fn normalize_extensions(raw: Option<Vec<String>>) -> Vec<String> {
    let mut list: Vec<String> = raw
        .unwrap_or_else(|| {
            DEFAULT_WATCH_EXTENSIONS
                .iter()
                .map(|s| s.to_string())
                .collect()
        })
        .into_iter()
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| {
            matches!(
                s.as_str(),
                "md" | "markdown" | "txt" | "csv" | "docx" | "xlsx" | "pdf"
            )
        })
        .collect();
    list.sort();
    list.dedup();
    if list.is_empty() {
        DEFAULT_WATCH_EXTENSIONS
            .iter()
            .map(|s| s.to_string())
            .collect()
    } else {
        list
    }
}

pub fn normalize_auto_tags(raw: Option<Vec<String>>) -> Vec<String> {
    let mut tags: Vec<String> = raw
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    tags.sort();
    tags.dedup();
    tags.truncate(8);
    tags
}

fn map_folder(row: &rusqlite::Row<'_>) -> rusqlite::Result<WatchFolder> {
    let tags_raw: String = row.get(7)?;
    let exts_raw: String = row.get(8)?;
    Ok(WatchFolder {
        id: row.get(0)?,
        name: row.get(1)?,
        path: row.get(2)?,
        enabled: row.get::<_, i64>(3)? != 0,
        recursive: row.get::<_, i64>(4)? != 0,
        target_doc_type: row.get(5)?,
        target_subdir: row.get(6)?,
        auto_tags: parse_string_vec(&tags_raw),
        extensions: parse_string_vec(&exts_raw),
        import_existing: row.get::<_, i64>(9)? != 0,
        last_sync_at: row.get(10)?,
        last_error: row.get(11)?,
        imported_count: row.get(12)?,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
    })
}

fn map_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<WatchFolderRecord> {
    Ok(WatchFolderRecord {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        source_path: row.get(2)?,
        file_size: row.get(3)?,
        mtime_secs: row.get(4)?,
        content_hash: row.get(5)?,
        target_rel_path: row.get(6)?,
        status: row.get(7)?,
        note: row.get(8)?,
        synced_at: row.get(9)?,
    })
}

pub fn list_watch_folders(conn: &Connection) -> Result<Vec<WatchFolder>, String> {
    let mut stmt = conn
        .prepare(
            r#"SELECT id, name, path, enabled, recursive, target_doc_type, target_subdir,
                      auto_tags, extensions, import_existing, last_sync_at, last_error,
                      imported_count, created_at, updated_at
               FROM watch_folders
               ORDER BY created_at ASC"#,
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], map_folder).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_watch_folder(conn: &Connection, id: &str) -> Result<Option<WatchFolder>, String> {
    conn.query_row(
        r#"SELECT id, name, path, enabled, recursive, target_doc_type, target_subdir,
                  auto_tags, extensions, import_existing, last_sync_at, last_error,
                  imported_count, created_at, updated_at
           FROM watch_folders
           WHERE id = ?1"#,
        params![id],
        map_folder,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn insert_watch_folder(
    conn: &Connection,
    input: &WatchFolderInput,
) -> Result<WatchFolder, String> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err("监控目录名称不能为空".to_string());
    }
    let path = input.path.trim();
    if path.is_empty() {
        return Err("监控目录路径不能为空".to_string());
    }
    let doc_type = normalize_target_doc_type(input.target_doc_type.as_deref())?;
    let subdir = normalize_target_subdir(input.target_subdir.as_deref());
    let tags = normalize_auto_tags(input.auto_tags.clone());
    let exts = normalize_extensions(input.extensions.clone());
    let enabled = input.enabled.unwrap_or(true);
    let recursive = input.recursive.unwrap_or(true);
    let import_existing = input.import_existing.unwrap_or(false);

    let id = uuid::Uuid::new_v4().to_string();
    let now = now_string();
    let tags_json = serde_json::to_string(&tags).unwrap_or_else(|_| "[]".to_string());
    let exts_json = serde_json::to_string(&exts).unwrap_or_else(|_| "[]".to_string());

    conn.execute(
        r#"INSERT INTO watch_folders (
               id, name, path, enabled, recursive, target_doc_type, target_subdir,
               auto_tags, extensions, import_existing, created_at, updated_at
           ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"#,
        params![
            id,
            name,
            path,
            i64::from(enabled),
            i64::from(recursive),
            doc_type,
            subdir,
            tags_json,
            exts_json,
            i64::from(import_existing),
            now,
            now
        ],
    )
    .map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            "该目录已在监控列表中，请勿重复添加".to_string()
        } else {
            format!("新增监控目录失败: {e}")
        }
    })?;

    get_watch_folder(conn, &id)?.ok_or_else(|| "新增监控目录后未能读取记录".to_string())
}

pub fn update_watch_folder(
    conn: &Connection,
    id: &str,
    input: &WatchFolderInput,
) -> Result<WatchFolder, String> {
    let existing = get_watch_folder(conn, id)?.ok_or_else(|| format!("监控目录不存在: {id}"))?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err("监控目录名称不能为空".to_string());
    }
    let path = input.path.trim();
    if path.is_empty() {
        return Err("监控目录路径不能为空".to_string());
    }
    let doc_type = normalize_target_doc_type(
        input
            .target_doc_type
            .as_deref()
            .or(Some(existing.target_doc_type.as_str())),
    )?;
    let subdir = normalize_target_subdir(
        input
            .target_subdir
            .as_deref()
            .or(Some(existing.target_subdir.as_str())),
    );
    let tags = match &input.auto_tags {
        Some(list) => normalize_auto_tags(Some(list.clone())),
        None => existing.auto_tags,
    };
    let exts = match &input.extensions {
        Some(list) => normalize_extensions(Some(list.clone())),
        None => existing.extensions,
    };
    let enabled = input.enabled.unwrap_or(existing.enabled);
    let recursive = input.recursive.unwrap_or(existing.recursive);
    let import_existing = input.import_existing.unwrap_or(existing.import_existing);

    let tags_json = serde_json::to_string(&tags).unwrap_or_else(|_| "[]".to_string());
    let exts_json = serde_json::to_string(&exts).unwrap_or_else(|_| "[]".to_string());
    let now = now_string();

    conn.execute(
        r#"UPDATE watch_folders
           SET name=?1, path=?2, enabled=?3, recursive=?4, target_doc_type=?5,
               target_subdir=?6, auto_tags=?7, extensions=?8, import_existing=?9,
               updated_at=?10
           WHERE id=?11"#,
        params![
            name,
            path,
            i64::from(enabled),
            i64::from(recursive),
            doc_type,
            subdir,
            tags_json,
            exts_json,
            i64::from(import_existing),
            now,
            id
        ],
    )
    .map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            "该目录已在监控列表中，请勿重复配置".to_string()
        } else {
            format!("更新监控目录失败: {e}")
        }
    })?;

    get_watch_folder(conn, id)?.ok_or_else(|| "更新监控目录后未能读取记录".to_string())
}

pub fn delete_watch_folder(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM watch_folder_records WHERE folder_id = ?1",
        params![id],
    )
    .map_err(|e| format!("清理监控流水失败: {e}"))?;
    conn.execute("DELETE FROM watch_folders WHERE id = ?1", params![id])
        .map_err(|e| format!("删除监控目录失败: {e}"))?;
    Ok(())
}

pub fn update_watch_folder_sync_status(
    conn: &Connection,
    id: &str,
    last_error: Option<&str>,
    imported_delta: i64,
) -> Result<(), String> {
    let now = now_string();
    conn.execute(
        r#"UPDATE watch_folders
           SET last_sync_at = ?1,
               last_error = ?2,
               imported_count = imported_count + ?3,
               updated_at = ?1
           WHERE id = ?4"#,
        params![now, last_error, imported_delta.max(0), id],
    )
    .map_err(|e| format!("更新监控目录同步状态失败: {e}"))?;
    Ok(())
}

pub fn get_watch_record_by_source(
    conn: &Connection,
    folder_id: &str,
    source_path: &str,
) -> Result<Option<WatchFolderRecord>, String> {
    conn.query_row(
        r#"SELECT id, folder_id, source_path, file_size, mtime_secs, content_hash,
                  target_rel_path, status, note, synced_at
           FROM watch_folder_records
           WHERE folder_id = ?1 AND source_path = ?2"#,
        params![folder_id, source_path],
        map_record,
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn find_imported_record_by_hash(
    conn: &Connection,
    content_hash: &str,
) -> Result<Option<WatchFolderRecord>, String> {
    if content_hash.is_empty() {
        return Ok(None);
    }
    conn.query_row(
        r#"SELECT id, folder_id, source_path, file_size, mtime_secs, content_hash,
                  target_rel_path, status, note, synced_at
           FROM watch_folder_records
           WHERE content_hash = ?1 AND status IN ('imported', 'updated')
           ORDER BY id ASC
           LIMIT 1"#,
        params![content_hash],
        map_record,
    )
    .optional()
    .map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_watch_record(
    conn: &Connection,
    folder_id: &str,
    source_path: &str,
    file_size: i64,
    mtime_secs: i64,
    content_hash: &str,
    target_rel_path: Option<&str>,
    status: &str,
    note: &str,
) -> Result<(), String> {
    let now = now_string();
    conn.execute(
        r#"INSERT INTO watch_folder_records (
               folder_id, source_path, file_size, mtime_secs, content_hash,
               target_rel_path, status, note, synced_at
           ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
           ON CONFLICT(folder_id, source_path) DO UPDATE SET
               file_size = excluded.file_size,
               mtime_secs = excluded.mtime_secs,
               content_hash = excluded.content_hash,
               target_rel_path = COALESCE(excluded.target_rel_path, watch_folder_records.target_rel_path),
               status = excluded.status,
               note = excluded.note,
               synced_at = excluded.synced_at"#,
        params![
            folder_id,
            source_path,
            file_size,
            mtime_secs,
            content_hash,
            target_rel_path,
            status,
            note,
            now
        ],
    )
    .map_err(|e| format!("写入监控同步流水失败: {e}"))?;
    Ok(())
}

pub fn list_watch_records(
    conn: &Connection,
    folder_id: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<WatchFolderRecord>, String> {
    let limit = limit.unwrap_or(50).clamp(1, 200) as i64;
    let mut stmt = conn
        .prepare(
            r#"SELECT id, folder_id, source_path, file_size, mtime_secs, content_hash,
                      target_rel_path, status, note, synced_at
               FROM watch_folder_records
               WHERE (?1 IS NULL OR folder_id = ?1)
               ORDER BY synced_at DESC, id DESC
               LIMIT ?2"#,
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![folder_id, limit], map_record)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}
