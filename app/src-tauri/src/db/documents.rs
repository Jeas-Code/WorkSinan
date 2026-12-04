use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{now_string, Document, DocumentHit};

// ---------------------------------------------------------------- documents
#[allow(clippy::too_many_arguments)]
pub fn upsert_document(
    conn: &Connection,
    doc_type: &str,
    rel_path: &str,
    title: &str,
    tags: &str,
    summary: &str,
    body: &str,
    updated_at: &str,
) -> Result<(), String> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM documents WHERE rel_path = ?1",
            params![rel_path],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    if let Some(id) = existing {
        conn.execute(
            "UPDATE documents SET doc_type=?1, title=?2, tags=?3, summary=?4, body=?5, updated_at=?6 WHERE id=?7",
            params![doc_type, title, tags, summary, body, updated_at, id],
        )
        .map_err(|e| format!("更新文档索引失败: {e}"))?;
    } else {
        conn.execute(
            "INSERT INTO documents (id, doc_type, title, rel_path, tags, summary, body, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                uuid::Uuid::new_v4().to_string(),
                doc_type,
                title,
                rel_path,
                tags,
                summary,
                body,
                updated_at
            ],
        )
        .map_err(|e| format!("写入文档索引失败: {e}"))?;
    }
    Ok(())
}

pub fn list_documents(conn: &Connection, doc_type: Option<&str>) -> Result<Vec<Document>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, doc_type, title, rel_path, tags, summary, COALESCE(updated_at,'')
             FROM documents
             WHERE (?1 IS NULL OR doc_type = ?1)
             ORDER BY updated_at DESC, title ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![doc_type], |row| {
            Ok(Document {
                id: row.get(0)?,
                doc_type: row.get(1)?,
                title: row.get(2)?,
                rel_path: row.get(3)?,
                tags: row.get(4)?,
                summary: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_document_by_rel(conn: &Connection, rel_path: &str) -> Result<Option<Document>, String> {
    conn.query_row(
        "SELECT id, doc_type, title, rel_path, tags, summary, COALESCE(updated_at,'')
         FROM documents WHERE rel_path = ?1",
        params![rel_path],
        |row| {
            Ok(Document {
                id: row.get(0)?,
                doc_type: row.get(1)?,
                title: row.get(2)?,
                rel_path: row.get(3)?,
                tags: row.get(4)?,
                summary: row.get(5)?,
                updated_at: row.get(6)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn get_document_by_id(conn: &Connection, id: &str) -> Result<Option<Document>, String> {
    conn.query_row(
        "SELECT id, doc_type, title, rel_path, tags, summary, COALESCE(updated_at,'')
         FROM documents WHERE id = ?1",
        params![id],
        |row| {
            Ok(Document {
                id: row.get(0)?,
                doc_type: row.get(1)?,
                title: row.get(2)?,
                rel_path: row.get(3)?,
                tags: row.get(4)?,
                summary: row.get(5)?,
                updated_at: row.get(6)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn delete_document_by_rel(conn: &Connection, rel_path: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM documents WHERE rel_path = ?1",
        params![rel_path],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn all_document_rel_paths(conn: &Connection) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare("SELECT rel_path FROM documents")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 文档重命名后重新索引会生成新 ID，把任务里的旧引用替换成新 ID。
///
/// 否则任务仍指向已删除的旧文档，派发时上下文里只剩「未找到关联文档」，
/// 知识库 / 会议纪要的正文就实际丢失了。
pub fn replace_context_doc_id(
    conn: &Connection,
    old_id: &str,
    new_id: &str,
) -> Result<usize, String> {
    if old_id.is_empty() || old_id == new_id {
        return Ok(0);
    }
    let rows: Vec<(String, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, COALESCE(context_doc_ids,'[]') FROM tasks
                 WHERE instr(context_doc_ids, ?1) > 0",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![old_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };

    let mut changed = 0;
    for (task_id, raw) in rows {
        let mut ids: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
        let mut hit = false;
        for id in &mut ids {
            if id == old_id {
                *id = new_id.to_string();
                hit = true;
            }
        }
        if !hit {
            continue;
        }
        ids.sort();
        ids.dedup();
        let json = serde_json::to_string(&ids).unwrap_or_else(|_| "[]".to_string());
        conn.execute(
            "UPDATE tasks SET context_doc_ids=?1, updated_at=?2 WHERE id=?3",
            params![json, now_string(), task_id],
        )
        .map_err(|e| e.to_string())?;
        changed += 1;
    }
    Ok(changed)
}

// ------------------------------------------------------------------ 搜索

fn build_snippet(text: &str, keyword: &str, radius: usize) -> String {
    let lower_text = text.to_lowercase();
    let lower_keyword = keyword.to_lowercase();
    let Some(byte_pos) = lower_text.find(&lower_keyword) else {
        return String::new();
    };
    let char_start = lower_text[..byte_pos].chars().count();
    let total = text.chars().count();
    let start = char_start.saturating_sub(radius);
    let end = (char_start + lower_keyword.chars().count() + radius).min(total);
    let mut snippet: String = text.chars().skip(start).take(end - start).collect();
    snippet = snippet.replace(['\n', '\r'], " ");
    if start > 0 {
        snippet.insert(0, '…');
    }
    if end < total {
        snippet.push('…');
    }
    snippet.trim().to_string()
}

/// 正文 + 标题 + 摘要 + 标签的全文搜索，返回命中的上下文片段
pub fn search_documents(
    conn: &Connection,
    keyword: &str,
    doc_type: Option<&str>,
) -> Result<Vec<DocumentHit>, String> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Ok(Vec::new());
    }
    let escaped = kw
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let pattern = format!("%{escaped}%");
    let mut stmt = conn
        .prepare(
            r#"SELECT id, doc_type, title, rel_path, tags, COALESCE(summary,''),
                      COALESCE(updated_at,''), COALESCE(body,'')
               FROM documents
               WHERE (?1 IS NULL OR doc_type = ?1)
                 AND (title LIKE ?2 ESCAPE '\'
                      OR COALESCE(summary,'') LIKE ?2 ESCAPE '\'
                      OR COALESCE(tags,'') LIKE ?2 ESCAPE '\'
                      OR COALESCE(body,'') LIKE ?2 ESCAPE '\')
               ORDER BY updated_at DESC, title ASC
               LIMIT 100"#,
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![doc_type, pattern], |row| {
            let title: String = row.get(2)?;
            let summary: String = row.get(5)?;
            let body: String = row.get(7)?;
            let snippet = if title.to_lowercase().contains(&kw.to_lowercase()) {
                String::new()
            } else if let Some(found) = {
                let s = build_snippet(&body, kw, 40);
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            } {
                found
            } else {
                build_snippet(&summary, kw, 40)
            };
            Ok(DocumentHit {
                id: row.get(0)?,
                doc_type: row.get(1)?,
                title,
                rel_path: row.get(3)?,
                tags: row.get(4)?,
                summary,
                updated_at: row.get(6)?,
                snippet,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

// ------------------------------------------------------------ 文档版本历史

/// 每个文档保留的历史版本数上限
pub const DOC_VERSION_KEEP: i64 = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentVersion {
    pub id: i64,
    pub rel_path: String,
    pub created_at: String,
    pub size: i64,
    /// 仅列表用：正文前几行摘要，便于用户辨认是哪一版
    pub preview: String,
}

/// 在覆盖写入前记录当前内容，随后只保留最近 DOC_VERSION_KEEP 份
pub fn record_document_version(
    conn: &Connection,
    doc_id: &str,
    rel_path: &str,
    content: &str,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO document_versions (doc_id, rel_path, content, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![doc_id, rel_path, content, now_string()],
    )
    .map_err(|e| format!("记录文档版本失败: {e}"))?;
    // 超出上限的旧版本直接丢弃，避免无限膨胀
    conn.execute(
        "DELETE FROM document_versions
         WHERE doc_id = ?1
           AND id NOT IN (
               SELECT id FROM document_versions WHERE doc_id = ?1 ORDER BY id DESC LIMIT ?2
           )",
        params![doc_id, DOC_VERSION_KEEP],
    )
    .map_err(|e| format!("清理文档版本失败: {e}"))?;
    Ok(())
}

pub fn list_document_versions(
    conn: &Connection,
    rel_path: &str,
) -> Result<Vec<DocumentVersion>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, rel_path, COALESCE(created_at,''), LENGTH(content), SUBSTR(content, 1, 400)
             FROM document_versions WHERE rel_path = ?1 ORDER BY id DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![rel_path], |row| {
            let raw: String = row.get(4)?;
            let preview: String = raw
                .lines()
                .filter(|line| !line.starts_with("---") && !line.trim().is_empty())
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(120)
                .collect();
            Ok(DocumentVersion {
                id: row.get(0)?,
                rel_path: row.get(1)?,
                created_at: row.get(2)?,
                size: row.get(3)?,
                preview,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn read_document_version(conn: &Connection, version_id: i64) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT content FROM document_versions WHERE id = ?1",
        params![version_id],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}
