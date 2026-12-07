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

    let doc_id = if let Some(id) = existing {
        conn.execute(
            "UPDATE documents SET doc_type=?1, title=?2, tags=?3, summary=?4, body=?5, updated_at=?6 WHERE id=?7",
            params![doc_type, title, tags, summary, body, updated_at, id],
        )
        .map_err(|e| format!("更新文档索引失败: {e}"))?;
        id
    } else {
        let id = uuid::Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO documents (id, doc_type, title, rel_path, tags, summary, body, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, doc_type, title, rel_path, tags, summary, body, updated_at],
        )
        .map_err(|e| format!("写入文档索引失败: {e}"))?;
        id
    };
    sync_document_fts(conn, &doc_id, title, tags, summary, body)?;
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
    let existing_id: Option<String> = conn
        .query_row(
            "SELECT id FROM documents WHERE rel_path = ?1",
            params![rel_path],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(doc_id) = existing_id {
        let _ = conn.execute(
            "DELETE FROM documents_fts WHERE doc_id = ?1",
            params![doc_id],
        );
    }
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

pub fn all_document_mtimes(
    conn: &Connection,
) -> Result<std::collections::HashMap<String, String>, String> {
    let mut stmt = conn
        .prepare("SELECT rel_path, COALESCE(updated_at,'') FROM documents")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut map = std::collections::HashMap::new();
    for item in rows {
        let (rel, updated_at) = item.map_err(|e| e.to_string())?;
        map.insert(rel, updated_at);
    }
    Ok(map)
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

#[derive(Debug, Clone, Default)]
pub struct DocumentSearchOptions<'a> {
    pub doc_type: Option<&'a str>,
    pub tag: Option<&'a str>,
    pub updated_after: Option<&'a str>,
    pub updated_before: Option<&'a str>,
    pub limit: Option<usize>,
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

/// 纯 Rust CJK 预处理：英文与数字保持整词，每个中日韩字符独立成词，
/// 配合查询侧 FTS5 短语匹配实现零词典依赖的 1/2/多字中文精确检索。
pub fn tokenize_for_fts(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 2);
    let mut prev_space = true;
    for ch in text.chars() {
        if is_cjk(ch) {
            if !prev_space {
                out.push(' ');
            }
            out.push(ch);
            out.push(' ');
            prev_space = true;
        } else if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn build_fts_query(raw: &str) -> Option<String> {
    let mut phrases = Vec::new();
    for term in raw.split_whitespace() {
        let tokenized = tokenize_for_fts(term);
        if tokenized.is_empty() {
            continue;
        }
        let escaped = tokenized.replace('"', " ");
        let cleaned = escaped.trim();
        if !cleaned.is_empty() {
            phrases.push(format!("\"{cleaned}\""));
        }
    }
    if phrases.is_empty() {
        None
    } else {
        Some(phrases.join(" AND "))
    }
}

pub(crate) fn sync_document_fts(
    conn: &Connection,
    doc_id: &str,
    title: &str,
    tags: &str,
    summary: &str,
    body: &str,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM documents_fts WHERE doc_id = ?1",
        params![doc_id],
    )
    .map_err(|e| format!("清理文档全文索引失败: {e}"))?;
    conn.execute(
        "INSERT INTO documents_fts (doc_id, title, tags, summary, body) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            doc_id,
            tokenize_for_fts(title),
            tokenize_for_fts(tags),
            tokenize_for_fts(summary),
            tokenize_for_fts(body),
        ],
    )
    .map_err(|e| format!("写入文档全文索引失败: {e}"))?;
    Ok(())
}

fn normalize_updated_before(value: Option<&str>) -> Option<String> {
    let trimmed = value.map(str::trim).filter(|s| !s.is_empty())?;
    if trimmed.len() == 10 && trimmed.chars().filter(|c| *c == '-').count() == 2 {
        Some(format!("{trimmed} 23:59:59"))
    } else {
        Some(trimmed.to_string())
    }
}

fn build_snippet(text: &str, keyword: &str, radius: usize) -> String {
    let lower_text = text.to_lowercase();
    let lower_keyword = keyword.trim().to_lowercase();
    if lower_keyword.is_empty() {
        return String::new();
    }
    let matched = if let Some(byte_pos) = lower_text.find(&lower_keyword) {
        Some((byte_pos, lower_keyword.chars().count()))
    } else {
        lower_keyword
            .split_whitespace()
            .filter_map(|term| lower_text.find(term).map(|pos| (pos, term.chars().count())))
            .min_by_key(|(pos, _)| *pos)
    };
    let Some((byte_pos, match_chars)) = matched else {
        return String::new();
    };
    let char_start = lower_text[..byte_pos].chars().count();
    let total = text.chars().count();
    let start = char_start.saturating_sub(radius);
    let end = (char_start + match_chars + radius).min(total);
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

fn map_document_hit(row: &rusqlite::Row<'_>, kw: &str) -> rusqlite::Result<DocumentHit> {
    let title: String = row.get(2)?;
    let summary: String = row.get(5)?;
    let body: String = row.get(7)?;
    let lower_title = title.to_lowercase();
    let lower_kw = kw.to_lowercase();
    let title_matched = lower_title.contains(&lower_kw)
        || lower_kw
            .split_whitespace()
            .all(|term| lower_title.contains(term));
    let snippet = if title_matched {
        String::new()
    } else {
        let body_snippet = build_snippet(&body, kw, 40);
        if !body_snippet.is_empty() {
            body_snippet
        } else {
            build_snippet(&summary, kw, 40)
        }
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
}

fn search_documents_like(
    conn: &Connection,
    kw: &str,
    doc_type: Option<&str>,
    tag: Option<&str>,
    updated_after: Option<&str>,
    updated_before: Option<&str>,
    limit: i64,
) -> Result<Vec<DocumentHit>, String> {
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
                 AND (?2 IS NULL OR instr(',' || LOWER(COALESCE(tags,'')) || ',', ',' || LOWER(?2) || ',') > 0)
                 AND (?3 IS NULL OR COALESCE(updated_at,'') >= ?3)
                 AND (?4 IS NULL OR COALESCE(updated_at,'') <= ?4)
                 AND (title LIKE ?5 ESCAPE '\'
                      OR COALESCE(summary,'') LIKE ?5 ESCAPE '\'
                      OR COALESCE(tags,'') LIKE ?5 ESCAPE '\'
                      OR COALESCE(body,'') LIKE ?5 ESCAPE '\')
               ORDER BY updated_at DESC, title ASC
               LIMIT ?6"#,
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(
            params![doc_type, tag, updated_after, updated_before, pattern, limit],
            |row| map_document_hit(row, kw),
        )
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 支持 FTS5 BM25 排序、标签与时间区间过滤的文档全文检索
pub fn search_documents_with_options(
    conn: &Connection,
    keyword: &str,
    opts: &DocumentSearchOptions<'_>,
) -> Result<Vec<DocumentHit>, String> {
    let kw = keyword.trim();
    if kw.is_empty() {
        return Ok(Vec::new());
    }
    let doc_type = opts.doc_type.map(str::trim).filter(|s| !s.is_empty());
    let tag = opts.tag.map(str::trim).filter(|s| !s.is_empty());
    let updated_after = opts.updated_after.map(str::trim).filter(|s| !s.is_empty());
    let updated_before = normalize_updated_before(opts.updated_before);
    let limit = opts.limit.unwrap_or(100).clamp(1, 100) as i64;

    if let Some(fts_query) = build_fts_query(kw) {
        let fts_result: Result<Vec<DocumentHit>, String> = (|| {
            let mut stmt = conn
                .prepare(
                    r#"SELECT d.id, d.doc_type, d.title, d.rel_path, d.tags,
                              COALESCE(d.summary,''), COALESCE(d.updated_at,''), COALESCE(d.body,'')
                       FROM documents_fts f
                       JOIN documents d ON d.id = f.doc_id
                       WHERE documents_fts MATCH ?1
                         AND (?2 IS NULL OR d.doc_type = ?2)
                         AND (?3 IS NULL OR instr(',' || LOWER(COALESCE(d.tags,'')) || ',', ',' || LOWER(?3) || ',') > 0)
                         AND (?4 IS NULL OR COALESCE(d.updated_at,'') >= ?4)
                         AND (?5 IS NULL OR COALESCE(d.updated_at,'') <= ?5)
                       ORDER BY bm25(documents_fts, 0.0, 10.0, 6.0, 4.0, 1.0) ASC,
                                d.updated_at DESC, d.title ASC
                       LIMIT ?6"#,
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(
                    params![
                        fts_query,
                        doc_type,
                        tag,
                        updated_after,
                        updated_before.as_deref(),
                        limit
                    ],
                    |row| map_document_hit(row, kw),
                )
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())
        })();
        if let Ok(hits) = fts_result {
            if !hits.is_empty() {
                return Ok(hits);
            }
        }
    }

    search_documents_like(
        conn,
        kw,
        doc_type,
        tag,
        updated_after,
        updated_before.as_deref(),
        limit,
    )
}

/// 正文 + 标题 + 摘要 + 标签的全文搜索，返回命中的上下文片段
pub fn search_documents(
    conn: &Connection,
    keyword: &str,
    doc_type: Option<&str>,
) -> Result<Vec<DocumentHit>, String> {
    search_documents_with_options(
        conn,
        keyword,
        &DocumentSearchOptions {
            doc_type,
            ..Default::default()
        },
    )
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

#[cfg(test)]
mod fts_tests {
    use super::*;
    use crate::db;

    #[test]
    fn fts_supports_cjk_two_char_mixed_terms_and_bm25_ranking() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("fts.db")).unwrap();

        upsert_document(
            &conn,
            "meeting",
            "meetings/body-hit.md",
            "每周例会记录",
            "周会",
            "项目进度对齐",
            "本次会议简单提到了 ERP 对账逻辑需要优化",
            "2026-12-05 10:00:00",
        )
        .unwrap();
        upsert_document(
            &conn,
            "knowledge",
            "knowledge/title-hit.md",
            "ERP 财务对账规范",
            "ERP,财务",
            "自动对账接口说明",
            "详细字段映射规则与异常处理",
            "2026-12-01 10:00:00",
        )
        .unwrap();

        let hits = search_documents(&conn, "ERP 对账", None).unwrap();
        assert_eq!(hits.len(), 2, "中英混排多词 AND 检索应命中两篇文档");
        assert_eq!(
            hits[0].rel_path, "knowledge/title-hit.md",
            "标题命中权重高于正文，即便时间较早也应排在前面"
        );
        assert!(
            !hits[1].snippet.is_empty(),
            "正文命中的文档应返回可读上下文片段"
        );

        let two_char = search_documents(&conn, "对账", Some("meeting")).unwrap();
        assert_eq!(two_char.len(), 1);
        assert_eq!(two_char[0].rel_path, "meetings/body-hit.md");
    }

    #[test]
    fn fts_stays_synced_on_update_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("sync.db")).unwrap();

        upsert_document(
            &conn,
            "knowledge",
            "knowledge/spec.md",
            "旧架构说明",
            "架构",
            "旧摘要",
            "包含旧关键词司南一期",
            "2026-12-01 09:00:00",
        )
        .unwrap();
        assert_eq!(search_documents(&conn, "司南一期", None).unwrap().len(), 1);

        upsert_document(
            &conn,
            "knowledge",
            "knowledge/spec.md",
            "新架构说明",
            "架构",
            "新摘要",
            "已切换为司南二期方案",
            "2026-12-02 09:00:00",
        )
        .unwrap();
        assert!(
            search_documents(&conn, "司南一期", None)
                .unwrap()
                .is_empty(),
            "更新后旧词不应残留于 FTS5 索引"
        );
        assert_eq!(search_documents(&conn, "司南二期", None).unwrap().len(), 1);

        delete_document_by_rel(&conn, "knowledge/spec.md").unwrap();
        assert!(
            search_documents(&conn, "司南二期", None)
                .unwrap()
                .is_empty(),
            "删除文档后不应再命中 FTS5 索引"
        );
    }
}
