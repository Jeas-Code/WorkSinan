use chrono::{Duration, Local};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::now_string;

/// 记忆条目的作用域
pub const VALID_MEMORY_SCOPES: &[&str] = &["user_profile", "project", "workflow", "tool_routing"];
pub const VALID_MEMORY_STATUSES: &[&str] = &["active", "pending_confirm", "archived"];
pub const VALID_INSIGHT_SEVERITIES: &[&str] = &["info", "warn", "high"];
pub const VALID_INSIGHT_STATUSES: &[&str] = &["new", "accepted", "dismissed", "snoozed"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryItem {
    pub id: String,
    pub scope: String,
    pub scope_key: String,
    pub category: String,
    pub content: String,
    pub evidence_refs: Vec<String>,
    pub confidence: f64,
    pub hit_count: i64,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub last_hit_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsightEvidence {
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub target_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProactiveInsight {
    pub id: String,
    pub kind: String,
    pub severity: String,
    pub title: String,
    pub rationale: String,
    pub evidence: Vec<InsightEvidence>,
    pub action_type: String,
    pub action_payload: Value,
    pub fingerprint: String,
    pub status: String,
    pub user_feedback: Option<String>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReflectionRun {
    pub id: i64,
    pub kind: String,
    pub cursor_at: String,
    pub tokens_used: i64,
    pub insights_created: i64,
    pub memories_updated: i64,
    pub status: String,
    pub summary: String,
    pub created_at: String,
}

fn sanitize_scope(scope: &str) -> String {
    let trimmed = scope.trim();
    if VALID_MEMORY_SCOPES.contains(&trimmed) {
        trimmed.to_string()
    } else {
        "workflow".to_string()
    }
}

fn sanitize_memory_status(status: &str) -> String {
    let trimmed = status.trim();
    if VALID_MEMORY_STATUSES.contains(&trimmed) {
        trimmed.to_string()
    } else {
        "active".to_string()
    }
}

fn sanitize_severity(severity: &str) -> String {
    let trimmed = severity.trim();
    if VALID_INSIGHT_SEVERITIES.contains(&trimmed) {
        trimmed.to_string()
    } else {
        "info".to_string()
    }
}

fn row_to_memory(row: &rusqlite::Row) -> rusqlite::Result<MemoryItem> {
    let evidence_raw: String = row.get(5)?;
    let evidence_refs = serde_json::from_str::<Vec<String>>(&evidence_raw).unwrap_or_default();
    Ok(MemoryItem {
        id: row.get(0)?,
        scope: row.get(1)?,
        scope_key: row.get(2)?,
        category: row.get(3)?,
        content: row.get(4)?,
        evidence_refs,
        confidence: row.get(6)?,
        hit_count: row.get(7)?,
        status: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        last_hit_at: row.get(11)?,
    })
}

fn row_to_insight(row: &rusqlite::Row) -> rusqlite::Result<ProactiveInsight> {
    let evidence_raw: String = row.get(5)?;
    let evidence = serde_json::from_str::<Vec<InsightEvidence>>(&evidence_raw).unwrap_or_default();
    let payload_raw: String = row.get(7)?;
    let action_payload = serde_json::from_str::<Value>(&payload_raw).unwrap_or(Value::Null);
    Ok(ProactiveInsight {
        id: row.get(0)?,
        kind: row.get(1)?,
        severity: row.get(2)?,
        title: row.get(3)?,
        rationale: row.get(4)?,
        evidence,
        action_type: row.get(6)?,
        action_payload,
        fingerprint: row.get(8)?,
        status: row.get(9)?,
        user_feedback: row.get(10)?,
        created_at: row.get(11)?,
        resolved_at: row.get(12)?,
    })
}

// ------------------------------------------------------------------ Memory Items

pub fn insert_memory_item(conn: &Connection, item: &MemoryItem) -> Result<(), String> {
    let evidence_json = serde_json::to_string(&item.evidence_refs).unwrap_or_else(|_| "[]".into());
    let scope = sanitize_scope(&item.scope);
    let status = sanitize_memory_status(&item.status);
    conn.execute(
        "INSERT INTO memory_items
         (id, scope, scope_key, category, content, evidence_refs, confidence, hit_count, status, created_at, updated_at, last_hit_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            item.id,
            scope,
            item.scope_key.trim(),
            item.category.trim(),
            item.content.trim(),
            evidence_json,
            item.confidence.clamp(0.0, 1.0),
            item.hit_count.max(0),
            status,
            item.created_at,
            item.updated_at,
            item.last_hit_at,
        ],
    )
    .map_err(|e| format!("写入记忆条目失败: {e}"))?;
    Ok(())
}

/// 若已存在相同作用域与正文前缀的记忆条目则更新置信度，否则插入新条目（避免重复膨胀）
#[allow(clippy::too_many_arguments)]
pub fn upsert_memory_item(
    conn: &Connection,
    scope: &str,
    scope_key: &str,
    category: &str,
    content: &str,
    evidence_refs: Vec<String>,
    confidence: f64,
    status: &str,
) -> Result<(MemoryItem, bool), String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("记忆内容不能为空".to_string());
    }
    let scope_clean = sanitize_scope(scope);
    let key_clean = scope_key.trim().to_string();
    let existing_id: Option<String> = conn
        .query_row(
            "SELECT id FROM memory_items
             WHERE scope=?1 AND scope_key=?2 AND content=?3 AND status != 'archived'
             LIMIT 1",
            params![scope_clean, key_clean, trimmed],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("查询重复记忆失败: {e}"))?;

    let now = now_string();
    if let Some(id) = existing_id {
        conn.execute(
            "UPDATE memory_items
             SET confidence = MAX(confidence, ?1), updated_at = ?2
             WHERE id = ?3",
            params![confidence.clamp(0.0, 1.0), now, id],
        )
        .map_err(|e| format!("更新记忆条目失败: {e}"))?;
        let item =
            get_memory_item(conn, &id)?.ok_or_else(|| "更新后读取记忆条目失败".to_string())?;
        return Ok((item, false));
    }

    let item = MemoryItem {
        id: uuid::Uuid::new_v4().to_string(),
        scope: scope_clean,
        scope_key: key_clean,
        category: if category.trim().is_empty() {
            "经验".to_string()
        } else {
            category.trim().to_string()
        },
        content: trimmed.to_string(),
        evidence_refs,
        confidence: confidence.clamp(0.0, 1.0),
        hit_count: 0,
        status: sanitize_memory_status(status),
        created_at: now.clone(),
        updated_at: now,
        last_hit_at: None,
    };
    insert_memory_item(conn, &item)?;
    Ok((item, true))
}

pub fn get_memory_item(conn: &Connection, id: &str) -> Result<Option<MemoryItem>, String> {
    conn.query_row(
        "SELECT id, scope, scope_key, category, content, evidence_refs, confidence, hit_count, status, created_at, updated_at, last_hit_at
         FROM memory_items WHERE id = ?1",
        params![id],
        row_to_memory,
    )
    .optional()
    .map_err(|e| format!("读取记忆条目失败: {e}"))
}

pub fn list_memory_items(
    conn: &Connection,
    scope: Option<&str>,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<MemoryItem>, String> {
    let limit = limit.clamp(1, 200) as i64;
    let mut sql = String::from(
        "SELECT id, scope, scope_key, category, content, evidence_refs, confidence, hit_count, status, created_at, updated_at, last_hit_at
         FROM memory_items WHERE 1=1",
    );
    let mut values: Vec<String> = Vec::new();
    if let Some(s) = scope.filter(|s| !s.trim().is_empty()) {
        values.push(s.trim().to_string());
        sql.push_str(&format!(" AND scope = ?{}", values.len()));
    }
    if let Some(st) = status.filter(|s| !s.trim().is_empty()) {
        values.push(st.trim().to_string());
        sql.push_str(&format!(" AND status = ?{}", values.len()));
    }
    sql.push_str(&format!(
        " ORDER BY CASE status WHEN 'pending_confirm' THEN 0 WHEN 'active' THEN 1 ELSE 2 END,
                   confidence DESC, updated_at DESC
          LIMIT {limit}"
    ));

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("准备记忆查询失败: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values.iter()), row_to_memory)
        .map_err(|e| format!("查询记忆列表失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取记忆列表失败: {e}"))
}

pub fn update_memory_item(
    conn: &Connection,
    id: &str,
    scope: &str,
    scope_key: &str,
    category: &str,
    content: &str,
    status: &str,
) -> Result<MemoryItem, String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("记忆内容不能为空".to_string());
    }
    let now = now_string();
    let changed = conn
        .execute(
            "UPDATE memory_items
             SET scope=?1, scope_key=?2, category=?3, content=?4, status=?5, updated_at=?6
             WHERE id=?7",
            params![
                sanitize_scope(scope),
                scope_key.trim(),
                if category.trim().is_empty() {
                    "经验"
                } else {
                    category.trim()
                },
                trimmed,
                sanitize_memory_status(status),
                now,
                id
            ],
        )
        .map_err(|e| format!("更新记忆失败: {e}"))?;
    if changed == 0 {
        return Err("记忆条目不存在".to_string());
    }
    get_memory_item(conn, id)?.ok_or_else(|| "记忆条目不存在".to_string())
}

pub fn confirm_memory_item(conn: &Connection, id: &str) -> Result<MemoryItem, String> {
    let now = now_string();
    let changed = conn
        .execute(
            "UPDATE memory_items
             SET status='active', confidence=MAX(confidence, 0.85), updated_at=?1
             WHERE id=?2",
            params![now, id],
        )
        .map_err(|e| format!("确认记忆失败: {e}"))?;
    if changed == 0 {
        return Err("记忆条目不存在".to_string());
    }
    get_memory_item(conn, id)?.ok_or_else(|| "记忆条目不存在".to_string())
}

pub fn delete_memory_item(conn: &Connection, id: &str) -> Result<(), String> {
    let _ = conn.execute(
        "DELETE FROM memory_embeddings WHERE memory_id = ?1",
        params![id],
    );
    conn.execute("DELETE FROM memory_items WHERE id = ?1", params![id])
        .map_err(|e| format!("删除记忆条目失败: {e}"))?;
    Ok(())
}

pub fn upsert_memory_embedding(
    conn: &Connection,
    memory_id: &str,
    model: &str,
    content_hash: &str,
    vector: &[f32],
) -> Result<(), String> {
    let blob = encode_f32_vec(vector);
    let now = now_string();
    conn.execute(
        "INSERT INTO memory_embeddings (memory_id, model, content_hash, vector_blob, dims, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(memory_id) DO UPDATE SET
           model=excluded.model,
           content_hash=excluded.content_hash,
           vector_blob=excluded.vector_blob,
           dims=excluded.dims,
           updated_at=excluded.updated_at",
        params![memory_id, model, content_hash, blob, vector.len() as i64, now],
    )
    .map_err(|e| format!("写入记忆向量失败: {e}"))?;
    Ok(())
}

pub fn get_memory_embedding_hash(
    conn: &Connection,
    memory_id: &str,
    model: &str,
) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT content_hash FROM memory_embeddings WHERE memory_id = ?1 AND model = ?2",
        params![memory_id, model],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| format!("查询记忆向量哈希失败: {e}"))
}

pub fn delete_memory_embedding(conn: &Connection, memory_id: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM memory_embeddings WHERE memory_id = ?1",
        params![memory_id],
    )
    .map_err(|e| format!("删除记忆向量失败: {e}"))?;
    Ok(())
}

fn parse_memory_age_days(raw: &str) -> f64 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return 0.0;
    }
    let now = Local::now().naive_local();
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return (now.signed_duration_since(dt).num_seconds().max(0) as f64) / 86_400.0;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        let secs = chrono::Utc::now()
            .signed_duration_since(dt.with_timezone(&chrono::Utc))
            .num_seconds()
            .max(0);
        return secs as f64 / 86_400.0;
    }
    0.0
}

/// 检索与任务最相关的 active 记忆（支持关键词 + 语义向量混合打分 + 艾宾浩斯时间衰减与命中强化）
pub fn recall_relevant_memories_with_embedding(
    conn: &Connection,
    work_dir: Option<&str>,
    terms: &[String],
    query_embedding: Option<(&str, &[f32])>,
    limit: usize,
) -> Vec<MemoryItem> {
    let Ok(all) = list_memory_items(conn, None, Some("active"), 100) else {
        return Vec::new();
    };
    let work_dir_norm = work_dir.map(|w| w.trim().replace('\\', "/"));
    let lower_terms: Vec<String> = terms
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| t.chars().count() >= 2)
        .collect();

    let mut semantic_sims: std::collections::HashMap<String, f64> =
        std::collections::HashMap::new();
    if let Some((model, qvec)) = query_embedding {
        let model_trimmed = model.trim();
        if !model_trimmed.is_empty() && !qvec.is_empty() {
            if let Ok(mut stmt) = conn
                .prepare("SELECT memory_id, vector_blob FROM memory_embeddings WHERE model = ?1")
            {
                if let Ok(rows) = stmt.query_map(params![model_trimmed], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
                }) {
                    for (mid, blob) in rows.flatten() {
                        let vec = decode_f32_vec(&blob);
                        let sim = cosine_similarity(qvec, &vec);
                        if sim >= 0.30 {
                            semantic_sims.insert(mid, sim);
                        }
                    }
                }
            }
        }
    }

    let mut scored: Vec<(f64, MemoryItem)> = Vec::new();
    for item in all {
        if item.scope == "project" {
            // project 记忆由 memory.rs 的 Markdown 文件主承载，这里只补充 workflow/user_profile/tool_routing
            // 若 scope_key 与当前 work_dir 匹配也纳入加权
            if let Some(ref wd) = work_dir_norm {
                if item.scope_key.replace('\\', "/") != *wd {
                    continue;
                }
            } else {
                continue;
            }
        }
        let mut raw_score: f64 = item.confidence * 10.0;
        if item.scope == "user_profile" {
            raw_score += 5.0;
        }
        if let Some(ref wd) = work_dir_norm {
            if !item.scope_key.is_empty() && item.scope_key.replace('\\', "/") == *wd {
                raw_score += 20.0;
            }
        }
        let haystack = format!(
            "{} {} {}",
            item.category.to_lowercase(),
            item.scope_key.to_lowercase(),
            item.content.to_lowercase()
        );
        for term in &lower_terms {
            if haystack.contains(term) {
                raw_score += 12.0;
            }
        }
        if let Some(&sim) = semantic_sims.get(&item.id) {
            raw_score += sim * 30.0;
        }
        if raw_score >= 8.0 {
            let anchor = item.last_hit_at.as_deref().unwrap_or(&item.updated_at);
            let age_days = parse_memory_age_days(anchor);
            let recency_decay = 0.5_f64.powf(age_days / 45.0).max(0.35);
            let hit_boost = (1.0 + 0.08 * ((item.hit_count.max(0) as f64) + 1.0).ln()).min(1.4);
            let final_score = raw_score * recency_decay * hit_boost;
            scored.push((final_score, item));
        }
    }
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.updated_at.cmp(&a.1.updated_at))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, item)| item)
        .collect()
}

/// 检索与任务最相关的 active 记忆（纯关键词 + 衰减打分快捷入口）
pub fn recall_relevant_memories(
    conn: &Connection,
    work_dir: Option<&str>,
    terms: &[String],
    limit: usize,
) -> Vec<MemoryItem> {
    recall_relevant_memories_with_embedding(conn, work_dir, terms, None, limit)
}

pub fn bump_memory_hits(conn: &Connection, ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    let now = now_string();
    for id in ids {
        let _ = conn.execute(
            "UPDATE memory_items SET hit_count = hit_count + 1, last_hit_at = ?1 WHERE id = ?2",
            params![now, id],
        );
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryConsolidateResult {
    pub merged_count: usize,
    pub archived_stale_count: usize,
    pub active_remaining: usize,
}

fn normalize_memory_fingerprint(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(c, '，' | '。' | '、' | '：' | ':' | ',' | '.' | '；' | ';')
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// 记忆治理：合并同作用域重复/包含关系的冗余条目，并归档 90 天未命中且低置信度的陈旧记忆
pub fn consolidate_memories(conn: &Connection) -> Result<MemoryConsolidateResult, String> {
    let items = list_memory_items(conn, None, None, 200)?;
    let now = now_string();
    let stale_cutoff = (Local::now() - Duration::days(90))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();

    let mut merged_count = 0usize;
    let mut archived_stale_count = 0usize;
    let mut kept: Vec<(String, String, String, String)> = Vec::new();

    for item in items {
        if item.status == "archived" {
            continue;
        }
        let activity_at = item.last_hit_at.as_deref().unwrap_or(&item.updated_at);
        if activity_at < stale_cutoff.as_str() && item.hit_count == 0 && item.confidence < 0.5 {
            let _ = conn.execute(
                "UPDATE memory_items SET status='archived', updated_at=?1 WHERE id=?2",
                params![now, item.id],
            );
            archived_stale_count += 1;
            continue;
        }
        let norm = normalize_memory_fingerprint(&item.content);
        if norm.chars().count() < 4 {
            continue;
        }
        let is_redundant = kept.iter().any(|(_, s, sk, existing_norm)| {
            s == &item.scope
                && sk == &item.scope_key
                && (existing_norm == &norm
                    || existing_norm.contains(&norm)
                    || norm.contains(existing_norm.as_str()))
        });
        if is_redundant {
            let _ = conn.execute(
                "UPDATE memory_items SET status='archived', updated_at=?1 WHERE id=?2",
                params![now, item.id],
            );
            merged_count += 1;
        } else {
            kept.push((item.id, item.scope, item.scope_key, norm));
        }
    }

    let active_remaining = list_memory_items(conn, None, Some("active"), 200)?.len();
    Ok(MemoryConsolidateResult {
        merged_count,
        archived_stale_count,
        active_remaining,
    })
}

// ------------------------------------------------------------------ Proactive Insights

/// 带 14 天指纹去重冷却期写入一条主动建议，返回是否真正新增
pub fn upsert_insight_with_cooldown(
    conn: &Connection,
    insight: &ProactiveInsight,
    cooldown_days: i64,
) -> Result<bool, String> {
    if !insight.fingerprint.trim().is_empty() {
        let cutoff = (Local::now() - Duration::days(cooldown_days.max(1)))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM proactive_insights
                 WHERE fingerprint = ?1
                   AND (status = 'new' OR created_at >= ?2)",
                params![insight.fingerprint, cutoff],
                |row| row.get(0),
            )
            .map_err(|e| format!("检查建议指纹失败: {e}"))?;
        if exists > 0 {
            return Ok(false);
        }
    }

    let evidence_json = serde_json::to_string(&insight.evidence).unwrap_or_else(|_| "[]".into());
    let payload_json =
        serde_json::to_string(&insight.action_payload).unwrap_or_else(|_| "{}".into());
    conn.execute(
        "INSERT INTO proactive_insights
         (id, kind, severity, title, rationale, evidence_json, action_type, action_payload, fingerprint, status, user_feedback, created_at, resolved_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            insight.id,
            insight.kind.trim(),
            sanitize_severity(&insight.severity),
            insight.title.trim(),
            insight.rationale.trim(),
            evidence_json,
            insight.action_type.trim(),
            payload_json,
            insight.fingerprint.trim(),
            "new",
            insight.user_feedback,
            insight.created_at,
            insight.resolved_at,
        ],
    )
    .map_err(|e| format!("写入主动建议失败: {e}"))?;
    Ok(true)
}

pub fn get_insight(conn: &Connection, id: &str) -> Result<Option<ProactiveInsight>, String> {
    conn.query_row(
        "SELECT id, kind, severity, title, rationale, evidence_json, action_type, action_payload, fingerprint, status, user_feedback, created_at, resolved_at
         FROM proactive_insights WHERE id = ?1",
        params![id],
        row_to_insight,
    )
    .optional()
    .map_err(|e| format!("读取主动建议失败: {e}"))
}

pub fn list_insights(
    conn: &Connection,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<ProactiveInsight>, String> {
    let limit = limit.clamp(1, 100) as i64;
    let mut sql = String::from(
        "SELECT id, kind, severity, title, rationale, evidence_json, action_type, action_payload, fingerprint, status, user_feedback, created_at, resolved_at
         FROM proactive_insights WHERE 1=1",
    );
    let mut values: Vec<String> = Vec::new();
    if let Some(st) = status.filter(|s| !s.trim().is_empty()) {
        values.push(st.trim().to_string());
        sql.push_str(&format!(" AND status = ?{}", values.len()));
    }
    sql.push_str(&format!(
        " ORDER BY CASE severity WHEN 'high' THEN 0 WHEN 'warn' THEN 1 ELSE 2 END,
                   created_at DESC
          LIMIT {limit}"
    ));
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("准备建议查询失败: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values.iter()), row_to_insight)
        .map_err(|e| format!("查询建议列表失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取建议列表失败: {e}"))
}

pub fn resolve_insight(
    conn: &Connection,
    id: &str,
    status: &str,
    user_feedback: Option<&str>,
) -> Result<ProactiveInsight, String> {
    let status = status.trim();
    if !VALID_INSIGHT_STATUSES.contains(&status) {
        return Err(format!("无效建议状态: {status}"));
    }
    let now = now_string();
    let feedback = user_feedback
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let changed = conn
        .execute(
            "UPDATE proactive_insights
             SET status=?1, user_feedback=COALESCE(?2, user_feedback), resolved_at=?3
             WHERE id=?4",
            params![status, feedback, now, id],
        )
        .map_err(|e| format!("更新建议状态失败: {e}"))?;
    if changed == 0 {
        return Err("建议不存在".to_string());
    }
    get_insight(conn, id)?.ok_or_else(|| "建议不存在".to_string())
}

/// 获取近期用户忽略或纠正的建议反馈，作为 AI 复盘的负反馈约束
pub fn list_recent_dismissed_feedback(
    conn: &Connection,
    limit: usize,
) -> Result<Vec<(String, String)>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT title, COALESCE(user_feedback, '')
             FROM proactive_insights
             WHERE status = 'dismissed'
             ORDER BY COALESCE(resolved_at, created_at) DESC
             LIMIT ?1",
        )
        .map_err(|e| format!("准备负反馈查询失败: {e}"))?;
    let rows = stmt
        .query_map(params![limit.clamp(1, 30) as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| format!("查询负反馈失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取负反馈失败: {e}"))
}

// ------------------------------------------------------------------ Reflection Runs

pub fn latest_reflection_cursor(conn: &Connection, kind: &str) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT cursor_at FROM reflection_runs
         WHERE kind = ?1 AND status = 'done'
         ORDER BY id DESC LIMIT 1",
        params![kind],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| format!("读取复盘游标失败: {e}"))
}

#[allow(clippy::too_many_arguments)]
pub fn record_reflection_run(
    conn: &Connection,
    kind: &str,
    cursor_at: &str,
    tokens_used: i64,
    insights_created: i64,
    memories_updated: i64,
    status: &str,
    summary: &str,
) -> Result<ReflectionRun, String> {
    let now = now_string();
    conn.execute(
        "INSERT INTO reflection_runs
         (kind, cursor_at, tokens_used, insights_created, memories_updated, status, summary, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            kind,
            cursor_at,
            tokens_used.max(0),
            insights_created.max(0),
            memories_updated.max(0),
            status,
            summary.trim(),
            now,
        ],
    )
    .map_err(|e| format!("记录复盘日志失败: {e}"))?;
    let id = conn.last_insert_rowid();
    Ok(ReflectionRun {
        id,
        kind: kind.to_string(),
        cursor_at: cursor_at.to_string(),
        tokens_used: tokens_used.max(0),
        insights_created: insights_created.max(0),
        memories_updated: memories_updated.max(0),
        status: status.to_string(),
        summary: summary.trim().to_string(),
        created_at: now,
    })
}

pub fn list_reflection_runs(conn: &Connection, limit: usize) -> Result<Vec<ReflectionRun>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, kind, cursor_at, tokens_used, insights_created, memories_updated, status, summary, created_at
             FROM reflection_runs
             ORDER BY id DESC LIMIT ?1",
        )
        .map_err(|e| format!("准备复盘记录查询失败: {e}"))?;
    let rows = stmt
        .query_map(params![limit.clamp(1, 100) as i64], |row| {
            Ok(ReflectionRun {
                id: row.get(0)?,
                kind: row.get(1)?,
                cursor_at: row.get(2)?,
                tokens_used: row.get(3)?,
                insights_created: row.get(4)?,
                memories_updated: row.get(5)?,
                status: row.get(6)?,
                summary: row.get(7)?,
                created_at: row.get(8)?,
            })
        })
        .map_err(|e| format!("查询复盘记录失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取复盘记录失败: {e}"))
}

// ------------------------------------------------------------------ Phase 3: 语义向量缓存 & 混合检索

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingIndexStatus {
    pub indexed_docs: usize,
    pub total_docs: usize,
    pub model: String,
}

fn encode_f32_vec(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for v in vec {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

fn decode_f32_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    let mut norm_a = 0.0_f64;
    let mut norm_b = 0.0_f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let xf = f64::from(*x);
        let yf = f64::from(*y);
        dot += xf * yf;
        norm_a += xf * xf;
        norm_b += yf * yf;
    }
    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        dot / denom
    }
}

#[derive(Debug, Clone)]
pub struct DocChunkRecord {
    pub heading: String,
    pub excerpt: String,
    pub vector: Vec<f32>,
}

pub fn upsert_doc_embedding(
    conn: &Connection,
    doc_id: &str,
    model: &str,
    content_hash: &str,
    vector: &[f32],
) -> Result<(), String> {
    let blob = encode_f32_vec(vector);
    let now = now_string();
    conn.execute(
        "INSERT INTO doc_embeddings (doc_id, model, content_hash, vector_blob, dims, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(doc_id) DO UPDATE SET
           model=excluded.model,
           content_hash=excluded.content_hash,
           vector_blob=excluded.vector_blob,
           dims=excluded.dims,
           updated_at=excluded.updated_at",
        params![doc_id, model, content_hash, blob, vector.len() as i64, now],
    )
    .map_err(|e| format!("写入文档向量失败: {e}"))?;
    Ok(())
}

/// 覆写单篇文档在指定模型下的全部分段切片向量
pub fn replace_doc_embedding_chunks(
    conn: &Connection,
    doc_id: &str,
    model: &str,
    chunks: &[DocChunkRecord],
) -> Result<(), String> {
    let now = now_string();
    conn.execute(
        "DELETE FROM doc_embedding_chunks WHERE doc_id = ?1 AND model = ?2",
        params![doc_id, model],
    )
    .map_err(|e| format!("清理旧文档切片向量失败: {e}"))?;
    for (idx, chunk) in chunks.iter().enumerate() {
        let blob = encode_f32_vec(&chunk.vector);
        conn.execute(
            "INSERT INTO doc_embedding_chunks
             (doc_id, chunk_index, model, heading, excerpt, vector_blob, dims, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                doc_id,
                idx as i64,
                model,
                chunk.heading.trim(),
                chunk.excerpt.trim(),
                blob,
                chunk.vector.len() as i64,
                now
            ],
        )
        .map_err(|e| format!("写入文档切片向量失败: {e}"))?;
    }
    Ok(())
}

pub fn get_doc_embedding_hash(
    conn: &Connection,
    doc_id: &str,
    model: &str,
) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT content_hash FROM doc_embeddings WHERE doc_id = ?1 AND model = ?2",
        params![doc_id, model],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| format!("查询向量哈希失败: {e}"))
}

pub fn embedding_index_status(
    conn: &Connection,
    model: &str,
) -> Result<EmbeddingIndexStatus, String> {
    let total_docs: i64 = conn
        .query_row("SELECT COUNT(1) FROM documents", [], |row| row.get(0))
        .map_err(|e| format!("统计文档数失败: {e}"))?;
    let indexed_docs: i64 = if model.trim().is_empty() {
        conn.query_row("SELECT COUNT(1) FROM doc_embeddings", [], |row| row.get(0))
            .map_err(|e| format!("统计向量索引数失败: {e}"))?
    } else {
        conn.query_row(
            "SELECT COUNT(1) FROM doc_embeddings WHERE model = ?1",
            params![model.trim()],
            |row| row.get(0),
        )
        .map_err(|e| format!("统计向量索引数失败: {e}"))?
    };
    Ok(EmbeddingIndexStatus {
        indexed_docs: indexed_docs.max(0) as usize,
        total_docs: total_docs.max(0) as usize,
        model: model.trim().to_string(),
    })
}

/// FTS5 + 云端语义向量混合检索（RRF 倒数排名融合），支持完整过滤条件（类型 / 标签 / 时间范围）
pub fn hybrid_search_documents_with_options(
    conn: &Connection,
    query: &str,
    query_vec: Option<&[f32]>,
    model: &str,
    opts: &super::DocumentSearchOptions<'_>,
) -> Result<Vec<super::DocumentHit>, String> {
    let limit = opts.limit.unwrap_or(10).clamp(1, 30);
    let fts_hits = super::search_documents_with_options(
        conn,
        query,
        &super::DocumentSearchOptions {
            doc_type: opts.doc_type,
            tag: opts.tag,
            updated_after: opts.updated_after,
            updated_before: opts.updated_before,
            limit: Some(limit * 2),
        },
    )?;

    let Some(qvec) = query_vec.filter(|v| !v.is_empty()) else {
        return Ok(fts_hits.into_iter().take(limit).collect());
    };
    let model_trimmed = model.trim();
    if model_trimmed.is_empty() {
        return Ok(fts_hits.into_iter().take(limit).collect());
    }

    let tag_filter = opts
        .tag
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase());
    let updated_after = opts.updated_after.map(str::trim).filter(|s| !s.is_empty());
    let updated_before = opts.updated_before.map(str::trim).filter(|s| !s.is_empty());

    let matches_meta = |dt: &str, tags: &str, updated_at: &str| -> bool {
        if let Some(expected_type) = opts.doc_type {
            if dt != expected_type {
                return false;
            }
        }
        if let Some(ref target_tag) = tag_filter {
            let matched = tags
                .split(',')
                .map(|t| t.trim().to_lowercase())
                .any(|t| t == *target_tag);
            if !matched {
                return false;
            }
        }
        if let Some(after) = updated_after {
            if updated_at < after {
                return false;
            }
        }
        if let Some(before) = updated_before {
            let bound = if before.len() == 10 {
                format!("{before} 23:59:59")
            } else {
                before.to_string()
            };
            if updated_at > bound.as_str() {
                return false;
            }
        }
        true
    };

    // 每篇文档保留最高分的切片命中（doc_id -> (sim, heading, excerpt)）
    let mut best_by_doc: std::collections::HashMap<String, (f64, String, String)> =
        std::collections::HashMap::new();
    let mut docs_with_chunks: std::collections::HashSet<String> = std::collections::HashSet::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT c.doc_id, c.heading, c.excerpt, c.vector_blob, d.doc_type, COALESCE(d.tags, ''), COALESCE(d.updated_at, '')
         FROM doc_embedding_chunks c
         JOIN documents d ON d.id = c.doc_id
         WHERE c.model = ?1",
    ) {
        if let Ok(rows) = stmt.query_map(params![model_trimmed], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        }) {
            for row in rows.flatten() {
                let (doc_id, heading, excerpt, blob, dt, tags, updated_at) = row;
                docs_with_chunks.insert(doc_id.clone());
                if !matches_meta(&dt, &tags, &updated_at) {
                    continue;
                }
                let vec = decode_f32_vec(&blob);
                let sim = cosine_similarity(qvec, &vec);
                if sim >= 0.25 {
                    let replace = best_by_doc
                        .get(&doc_id)
                        .map(|(old_sim, _, _)| sim > *old_sim)
                        .unwrap_or(true);
                    if replace {
                        best_by_doc.insert(doc_id, (sim, heading, excerpt));
                    }
                }
            }
        }
    }

    // 兼容尚未切片的旧版整篇向量记录
    {
        let mut stmt = conn
            .prepare(
                "SELECT e.doc_id, e.vector_blob, d.doc_type, COALESCE(d.tags, ''), COALESCE(d.updated_at, '')
                 FROM doc_embeddings e
                 JOIN documents d ON d.id = e.doc_id
                 WHERE e.model = ?1",
            )
            .map_err(|e| format!("查询向量表失败: {e}"))?;
        let rows = stmt
            .query_map(params![model_trimmed], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(|e| format!("遍历向量失败: {e}"))?;
        for row in rows.flatten() {
            let (doc_id, blob, dt, tags, updated_at) = row;
            if docs_with_chunks.contains(&doc_id) || !matches_meta(&dt, &tags, &updated_at) {
                continue;
            }
            let vec = decode_f32_vec(&blob);
            let sim = cosine_similarity(qvec, &vec);
            if sim >= 0.25 {
                best_by_doc.insert(doc_id, (sim, String::new(), String::new()));
            }
        }
    }

    let mut vec_scored: Vec<(String, f64, String, String)> = best_by_doc
        .into_iter()
        .map(|(id, (sim, heading, excerpt))| (id, sim, heading, excerpt))
        .collect();
    vec_scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    vec_scored.truncate(limit * 2);

    let mut rrf_scores: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    let mut hit_map: std::collections::HashMap<String, super::DocumentHit> =
        std::collections::HashMap::new();

    for (rank, hit) in fts_hits.into_iter().enumerate() {
        *rrf_scores.entry(hit.id.clone()).or_insert(0.0) += 1.0 / (60.0 + (rank + 1) as f64);
        hit_map.insert(hit.id.clone(), hit);
    }
    for (rank, (doc_id, sim, heading, excerpt)) in vec_scored.into_iter().enumerate() {
        *rrf_scores.entry(doc_id.clone()).or_insert(0.0) += 1.0 / (60.0 + (rank + 1) as f64);
        if let std::collections::hash_map::Entry::Vacant(entry) = hit_map.entry(doc_id) {
            if let Ok(Some(doc)) = super::get_document_by_id(conn, entry.key()) {
                let preview = if !excerpt.trim().is_empty() {
                    excerpt.chars().take(140).collect::<String>()
                } else {
                    doc.summary.chars().take(120).collect::<String>()
                };
                let snippet = if !heading.trim().is_empty() {
                    format!(
                        "[语义相关 {:.0}% · {}] {}",
                        sim * 100.0,
                        heading.trim(),
                        preview
                    )
                } else {
                    format!("[语义相关 {:.0}%] {}", sim * 100.0, preview)
                };
                entry.insert(super::DocumentHit {
                    id: doc.id,
                    doc_type: doc.doc_type,
                    title: doc.title,
                    rel_path: doc.rel_path,
                    tags: doc.tags,
                    summary: doc.summary,
                    updated_at: doc.updated_at,
                    snippet,
                });
            }
        }
    }

    let mut ranked: Vec<(String, f64)> = rrf_scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    Ok(ranked
        .into_iter()
        .take(limit)
        .filter_map(|(id, _)| hit_map.remove(&id))
        .collect())
}

/// FTS5 + 云端语义向量混合检索（RRF 倒数排名融合）
pub fn hybrid_search_documents(
    conn: &Connection,
    query: &str,
    query_vec: Option<&[f32]>,
    model: &str,
    doc_type: Option<&str>,
    limit: usize,
) -> Result<Vec<super::DocumentHit>, String> {
    hybrid_search_documents_with_options(
        conn,
        query,
        query_vec,
        model,
        &super::DocumentSearchOptions {
            doc_type,
            limit: Some(limit),
            ..Default::default()
        },
    )
}

// ------------------------------------------------------------------ Phase 3: 自定义 Playbook 沉淀

pub const VALID_PLAYBOOK_SOURCE_KINDS: &[&str] = &[
    "task",
    "pipeline_batch",
    "chat_group",
    "manual",
    "mcp_proposal",
];

fn default_true() -> bool {
    true
}

fn sanitize_playbook_source_kind(kind: Option<&str>) -> Option<String> {
    kind.map(str::trim)
        .filter(|s| !s.is_empty() && VALID_PLAYBOOK_SOURCE_KINDS.contains(s))
        .map(str::to_string)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookInputVar {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default = "default_true")]
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomPlaybookStep {
    pub title: String,
    pub role: String,
    #[serde(default)]
    pub prompt_template: String,
    #[serde(default)]
    pub auto_approve: bool,
    #[serde(default)]
    pub verify_cmd: Option<String>,
    #[serde(default)]
    pub assigned_tool: Option<String>,
    #[serde(default)]
    pub employee_id: Option<String>,
    #[serde(default)]
    pub checklist: Vec<String>,
    #[serde(default)]
    pub anti_patterns: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomPlaybook {
    pub id: String,
    pub name: String,
    pub description: String,
    pub steps: Vec<CustomPlaybookStep>,
    pub tags: Vec<String>,
    #[serde(default)]
    pub input_vars: Vec<PlaybookInputVar>,
    #[serde(default)]
    pub checklist: Vec<String>,
    #[serde(default)]
    pub anti_patterns: Vec<String>,
    #[serde(default)]
    pub source_kind: Option<String>,
    #[serde(default)]
    pub source_refs: Vec<String>,
    #[serde(default)]
    pub run_count: i64,
    #[serde(default)]
    pub pass_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

fn row_to_custom_playbook(row: &rusqlite::Row) -> rusqlite::Result<CustomPlaybook> {
    let steps_raw: String = row.get(3)?;
    let tags_raw: String = row.get(4)?;
    let input_vars_raw: String = row.get(5)?;
    let checklist_raw: String = row.get(6)?;
    let anti_patterns_raw: String = row.get(7)?;
    let source_kind: Option<String> = row.get(8)?;
    let source_refs_raw: String = row.get(9)?;
    Ok(CustomPlaybook {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        steps: serde_json::from_str(&steps_raw).unwrap_or_default(),
        tags: serde_json::from_str(&tags_raw).unwrap_or_default(),
        input_vars: serde_json::from_str(&input_vars_raw).unwrap_or_default(),
        checklist: serde_json::from_str(&checklist_raw).unwrap_or_default(),
        anti_patterns: serde_json::from_str(&anti_patterns_raw).unwrap_or_default(),
        source_kind,
        source_refs: serde_json::from_str(&source_refs_raw).unwrap_or_default(),
        run_count: row.get(10)?,
        pass_count: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

pub fn insert_custom_playbook(conn: &Connection, pb: &CustomPlaybook) -> Result<(), String> {
    let steps_json = serde_json::to_string(&pb.steps).unwrap_or_else(|_| "[]".into());
    let tags_json = serde_json::to_string(&pb.tags).unwrap_or_else(|_| "[]".into());
    let input_vars_json = serde_json::to_string(&pb.input_vars).unwrap_or_else(|_| "[]".into());
    let checklist_json = serde_json::to_string(&pb.checklist).unwrap_or_else(|_| "[]".into());
    let anti_patterns_json =
        serde_json::to_string(&pb.anti_patterns).unwrap_or_else(|_| "[]".into());
    let source_kind = sanitize_playbook_source_kind(pb.source_kind.as_deref());
    let source_refs_json = serde_json::to_string(&pb.source_refs).unwrap_or_else(|_| "[]".into());
    conn.execute(
        "INSERT INTO custom_playbooks (
             id, name, description, steps_json, tags,
             input_vars_json, checklist_json, anti_patterns_json,
             source_kind, source_refs_json, run_count, pass_count,
             created_at, updated_at
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            pb.id,
            pb.name.trim(),
            pb.description.trim(),
            steps_json,
            tags_json,
            input_vars_json,
            checklist_json,
            anti_patterns_json,
            source_kind,
            source_refs_json,
            pb.run_count.max(0),
            pb.pass_count.max(0),
            pb.created_at,
            pb.updated_at,
        ],
    )
    .map_err(|e| format!("保存自定义 Playbook 失败: {e}"))?;
    Ok(())
}

pub fn update_custom_playbook(conn: &Connection, pb: &CustomPlaybook) -> Result<(), String> {
    let steps_json = serde_json::to_string(&pb.steps).unwrap_or_else(|_| "[]".into());
    let tags_json = serde_json::to_string(&pb.tags).unwrap_or_else(|_| "[]".into());
    let input_vars_json = serde_json::to_string(&pb.input_vars).unwrap_or_else(|_| "[]".into());
    let checklist_json = serde_json::to_string(&pb.checklist).unwrap_or_else(|_| "[]".into());
    let anti_patterns_json =
        serde_json::to_string(&pb.anti_patterns).unwrap_or_else(|_| "[]".into());
    let source_kind = sanitize_playbook_source_kind(pb.source_kind.as_deref());
    let source_refs_json = serde_json::to_string(&pb.source_refs).unwrap_or_else(|_| "[]".into());
    let changed = conn
        .execute(
            "UPDATE custom_playbooks
             SET name = ?1, description = ?2, steps_json = ?3, tags = ?4,
                 input_vars_json = ?5, checklist_json = ?6, anti_patterns_json = ?7,
                 source_kind = ?8, source_refs_json = ?9, updated_at = ?10
             WHERE id = ?11",
            params![
                pb.name.trim(),
                pb.description.trim(),
                steps_json,
                tags_json,
                input_vars_json,
                checklist_json,
                anti_patterns_json,
                source_kind,
                source_refs_json,
                pb.updated_at,
                pb.id,
            ],
        )
        .map_err(|e| format!("更新自定义 Playbook 失败: {e}"))?;
    if changed == 0 {
        return Err("自定义 Playbook 不存在".to_string());
    }
    Ok(())
}

pub fn list_custom_playbooks(conn: &Connection) -> Result<Vec<CustomPlaybook>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, name, description, steps_json, tags,
                    input_vars_json, checklist_json, anti_patterns_json,
                    source_kind, source_refs_json, run_count, pass_count,
                    created_at, updated_at
             FROM custom_playbooks ORDER BY updated_at DESC",
        )
        .map_err(|e| format!("查询自定义 Playbook 失败: {e}"))?;
    let rows = stmt
        .query_map([], row_to_custom_playbook)
        .map_err(|e| format!("读取自定义 Playbook 失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析自定义 Playbook 失败: {e}"))
}

pub fn get_custom_playbook(conn: &Connection, id: &str) -> Result<Option<CustomPlaybook>, String> {
    conn.query_row(
        "SELECT id, name, description, steps_json, tags,
                input_vars_json, checklist_json, anti_patterns_json,
                source_kind, source_refs_json, run_count, pass_count,
                created_at, updated_at
         FROM custom_playbooks WHERE id = ?1",
        params![id],
        row_to_custom_playbook,
    )
    .optional()
    .map_err(|e| format!("读取自定义 Playbook 失败: {e}"))
}

pub fn record_custom_playbook_run(conn: &Connection, id: &str) -> Result<(), String> {
    let now = now_string();
    conn.execute(
        "UPDATE custom_playbooks SET run_count = run_count + 1, updated_at = ?1 WHERE id = ?2",
        params![now, id],
    )
    .map_err(|e| format!("记录 Playbook 复用次数失败: {e}"))?;
    Ok(())
}

pub fn record_custom_playbook_pass(conn: &Connection, id: &str) -> Result<(), String> {
    let now = now_string();
    conn.execute(
        "UPDATE custom_playbooks SET pass_count = pass_count + 1, updated_at = ?1 WHERE id = ?2",
        params![now, id],
    )
    .map_err(|e| format!("记录 Playbook 验收通过次数失败: {e}"))?;
    Ok(())
}

pub fn delete_custom_playbook(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM custom_playbooks WHERE id = ?1", params![id])
        .map_err(|e| format!("删除自定义 Playbook 失败: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_and_insight_cooldown_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::init(&dir.path().join("evo.db")).unwrap();

        let (m1, created1) = upsert_memory_item(
            &conn,
            "workflow",
            "ERP",
            "避坑",
            "财务金额统一使用 Decimal 保留两位小数",
            vec!["task-1".to_string()],
            0.75,
            "pending_confirm",
        )
        .unwrap();
        assert!(created1);
        assert_eq!(m1.status, "pending_confirm");

        // 相同内容不重复插入
        let (m2, created2) = upsert_memory_item(
            &conn,
            "workflow",
            "ERP",
            "避坑",
            "财务金额统一使用 Decimal 保留两位小数",
            vec![],
            0.9,
            "pending_confirm",
        )
        .unwrap();
        assert!(!created2);
        assert_eq!(m1.id, m2.id);

        let confirmed = confirm_memory_item(&conn, &m1.id).unwrap();
        assert_eq!(confirmed.status, "active");

        let recalled = recall_relevant_memories(&conn, None, &["ERP".to_string()], 3);
        assert_eq!(recalled.len(), 1);
        assert!(recalled[0].content.contains("Decimal"));

        // 建议去重与冷却期
        let insight = ProactiveInsight {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "missing_todo".to_string(),
            severity: "warn".to_string(),
            title: "会议遗漏待办".to_string(),
            rationale: "会议纪要中存在未转待办项".to_string(),
            evidence: vec![InsightEvidence {
                kind: "meeting".to_string(),
                label: "周会".to_string(),
                target_id: "meetings/weekly.md".to_string(),
            }],
            action_type: "create_task".to_string(),
            action_payload: serde_json::json!({ "title": "核对发票" }),
            fingerprint: "missing_todo:meetings/weekly.md:核对发票".to_string(),
            status: "new".to_string(),
            user_feedback: None,
            created_at: now_string(),
            resolved_at: None,
        };
        assert!(upsert_insight_with_cooldown(&conn, &insight, 14).unwrap());
        // 同指纹再次写入被去重拦截
        let mut dup = insight.clone();
        dup.id = uuid::Uuid::new_v4().to_string();
        assert!(!upsert_insight_with_cooldown(&conn, &dup, 14).unwrap());

        resolve_insight(&conn, &insight.id, "dismissed", Some("已线下处理")).unwrap();
        let feedbacks = list_recent_dismissed_feedback(&conn, 5).unwrap();
        assert_eq!(feedbacks.len(), 1);
        assert_eq!(feedbacks[0].1, "已线下处理");
    }

    #[test]
    fn custom_playbook_crud_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::init(&dir.path().join("pb.db")).unwrap();
        let now = now_string();
        let pb = CustomPlaybook {
            id: "custom_demo01".to_string(),
            name: "需求拆解到单测".to_string(),
            description: "自定义两步流水线".to_string(),
            steps: vec![
                CustomPlaybookStep {
                    title: "梳理方案".to_string(),
                    role: "架构分析".to_string(),
                    prompt_template: "围绕「{topic}」输出技术方案".to_string(),
                    auto_approve: true,
                    verify_cmd: None,
                    assigned_tool: Some("claude_cli".to_string()),
                    employee_id: Some("emp-jase".to_string()),
                    checklist: vec!["输出接口契约与数据模型".to_string()],
                    anti_patterns: vec!["不要跳过边界条件分析".to_string()],
                },
                CustomPlaybookStep {
                    title: "编码与自测".to_string(),
                    role: "实现交付".to_string(),
                    prompt_template: "根据前置方案实现「{topic}」".to_string(),
                    auto_approve: false,
                    verify_cmd: Some("cargo test".to_string()),
                    assigned_tool: None,
                    employee_id: None,
                    checklist: vec![],
                    anti_patterns: vec![],
                },
            ],
            tags: vec!["研发".to_string()],
            input_vars: vec![PlaybookInputVar {
                key: "topic".to_string(),
                label: "需求主题".to_string(),
                default_value: None,
                required: true,
            }],
            checklist: vec!["所有单元测试通过".to_string()],
            anti_patterns: vec!["禁止硬编码测试路径".to_string()],
            source_kind: Some("task".to_string()),
            source_refs: vec!["task-101".to_string()],
            run_count: 0,
            pass_count: 0,
            created_at: now.clone(),
            updated_at: now,
        };
        insert_custom_playbook(&conn, &pb).unwrap();
        let loaded = get_custom_playbook(&conn, &pb.id).unwrap().unwrap();
        assert_eq!(loaded.steps.len(), 2);
        assert_eq!(loaded.steps[0].assigned_tool.as_deref(), Some("claude_cli"));
        assert_eq!(loaded.steps[0].checklist, vec!["输出接口契约与数据模型"]);
        assert_eq!(loaded.steps[0].anti_patterns, vec!["不要跳过边界条件分析"]);
        assert_eq!(loaded.steps[1].verify_cmd.as_deref(), Some("cargo test"));
        assert_eq!(loaded.input_vars.len(), 1);
        assert_eq!(loaded.input_vars[0].key, "topic");
        assert_eq!(loaded.checklist, vec!["所有单元测试通过"]);
        assert_eq!(loaded.anti_patterns, vec!["禁止硬编码测试路径"]);
        assert_eq!(loaded.source_kind.as_deref(), Some("task"));
        assert_eq!(loaded.source_refs, vec!["task-101"]);
        assert_eq!(loaded.run_count, 0);
        assert_eq!(loaded.pass_count, 0);

        record_custom_playbook_run(&conn, &pb.id).unwrap();
        record_custom_playbook_run(&conn, &pb.id).unwrap();
        record_custom_playbook_pass(&conn, &pb.id).unwrap();
        let with_stats = get_custom_playbook(&conn, &pb.id).unwrap().unwrap();
        assert_eq!(with_stats.run_count, 2);
        assert_eq!(with_stats.pass_count, 1);

        let mut updated = with_stats.clone();
        updated.name = "需求拆解到单测（新版）".to_string();
        updated.steps.pop();
        updated.source_kind = Some("mcp_proposal".to_string());
        updated.updated_at = now_string();
        update_custom_playbook(&conn, &updated).unwrap();

        let reloaded = get_custom_playbook(&conn, &pb.id).unwrap().unwrap();
        assert_eq!(reloaded.name, "需求拆解到单测（新版）");
        assert_eq!(reloaded.steps.len(), 1);
        assert_eq!(reloaded.source_kind.as_deref(), Some("mcp_proposal"));
        // 更新元数据时保留既有复用统计
        assert_eq!(reloaded.run_count, 2);
        assert_eq!(reloaded.pass_count, 1);

        let listed = list_custom_playbooks(&conn).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].input_vars.len(), 1);
        assert_eq!(listed[0].run_count, 2);

        delete_custom_playbook(&conn, &pb.id).unwrap();
        assert!(get_custom_playbook(&conn, &pb.id).unwrap().is_none());
    }

    #[test]
    fn custom_playbook_legacy_json_and_source_kind_sanitization() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::init(&dir.path().join("pb_legacy.db")).unwrap();

        // 兼容旧版未包含 checklist / antiPatterns 的 step JSON 与非法 source_kind 清洗
        let legacy_step: CustomPlaybookStep = serde_json::from_str(
            r#"{"title":"旧步骤","role":"执行","promptTemplate":"运行 {topic}"}"#,
        )
        .unwrap();
        assert!(legacy_step.checklist.is_empty());
        assert!(legacy_step.anti_patterns.is_empty());

        let now = now_string();
        let pb = CustomPlaybook {
            id: "custom_legacy01".to_string(),
            name: "旧版兼容测试".to_string(),
            description: "验证非法 source_kind 自动清洗为 None".to_string(),
            steps: vec![legacy_step],
            tags: vec![],
            input_vars: vec![],
            checklist: vec![],
            anti_patterns: vec![],
            source_kind: Some("unknown_origin".to_string()),
            source_refs: vec![],
            run_count: 0,
            pass_count: 0,
            created_at: now.clone(),
            updated_at: now,
        };
        insert_custom_playbook(&conn, &pb).unwrap();
        let loaded = get_custom_playbook(&conn, &pb.id).unwrap().unwrap();
        assert_eq!(loaded.source_kind, None);
    }

    #[test]
    fn hybrid_search_with_options_recalls_semantic_match_and_respects_filters() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::init(&dir.path().join("hybrid.db")).unwrap();

        crate::db::upsert_document(
            &conn,
            "knowledge",
            "knowledge/reconcile.md",
            "应收应付对账差额处理规范",
            "财务,ERP",
            "差额容忍度说明",
            "差额在 0.01 元以内自动抹平。",
            "2026-12-03 10:00:00",
        )
        .unwrap();
        crate::db::upsert_document(
            &conn,
            "meeting",
            "meetings/old.md",
            "旧版对账讨论",
            "行政",
            "历史记录",
            "旧版会议纪要",
            "2026-10-01 10:00:00",
        )
        .unwrap();

        let docs = crate::db::list_documents(&conn, None).unwrap();
        let k_doc = docs
            .iter()
            .find(|d| d.rel_path == "knowledge/reconcile.md")
            .unwrap();
        let m_doc = docs
            .iter()
            .find(|d| d.rel_path == "meetings/old.md")
            .unwrap();

        upsert_doc_embedding(&conn, &k_doc.id, "text-embed", "h1", &[1.0, 0.0, 0.0]).unwrap();
        upsert_doc_embedding(&conn, &m_doc.id, "text-embed", "h2", &[0.99, 0.1, 0.0]).unwrap();

        // 查询词与文档标题/正文完全无字面重合，仅靠语义向量召回，同时验证 tag 与时间过滤
        let hits = hybrid_search_documents_with_options(
            &conn,
            "发票核销尾差精度",
            Some(&[1.0, 0.0, 0.0]),
            "text-embed",
            &crate::db::DocumentSearchOptions {
                doc_type: Some("knowledge"),
                tag: Some("财务"),
                updated_after: Some("2026-12-01"),
                updated_before: Some("2026-12-06"),
                limit: Some(5),
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel_path, "knowledge/reconcile.md");
        assert!(hits[0].snippet.contains("语义相关"));
    }

    #[test]
    fn hybrid_search_recalls_long_doc_tail_chunk_and_surfaces_chunk_excerpt() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::init(&dir.path().join("chunk.db")).unwrap();

        crate::db::upsert_document(
            &conn,
            "knowledge",
            "knowledge/erp-spec.md",
            "ERP 系统总体设计文档",
            "ERP,架构",
            "系统总览",
            "第一章概述了系统背景。",
            "2026-12-06 10:00:00",
        )
        .unwrap();
        let docs = crate::db::list_documents(&conn, None).unwrap();
        let doc = &docs[0];

        replace_doc_embedding_chunks(
            &conn,
            &doc.id,
            "text-embed",
            &[
                DocChunkRecord {
                    heading: "第一章 背景".to_string(),
                    excerpt: "系统背景与目标说明".to_string(),
                    vector: vec![0.0, 1.0, 0.0],
                },
                DocChunkRecord {
                    heading: "第八章 发票冲销回滚机制".to_string(),
                    excerpt: "冲销失败时按幂等键自动重试并记录尾差审计日志".to_string(),
                    vector: vec![1.0, 0.0, 0.0],
                },
            ],
        )
        .unwrap();

        let hits = hybrid_search_documents_with_options(
            &conn,
            "红字冲正异常恢复",
            Some(&[0.98, 0.05, 0.0]),
            "text-embed",
            &crate::db::DocumentSearchOptions {
                limit: Some(5),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("第八章 发票冲销回滚机制"));
        assert!(hits[0].snippet.contains("幂等键"));
    }

    #[test]
    fn semantic_memory_recall_and_ebbinghaus_decay() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::init(&dir.path().join("mem_sem.db")).unwrap();

        // 1. 无关键词重合，仅靠语义向量召回
        let (sem_mem, _) = upsert_memory_item(
            &conn,
            "workflow",
            "",
            "财务规范",
            "发票金额必须采用高精度定点数处理",
            vec![],
            0.6,
            "active",
        )
        .unwrap();
        upsert_memory_embedding(&conn, &sem_mem.id, "embed-v1", "h-sem", &[1.0, 0.0, 0.0]).unwrap();

        let (other_mem, _) = upsert_memory_item(
            &conn,
            "workflow",
            "",
            "前端规范",
            "按钮统一使用 Tailwind 圆角样式",
            vec![],
            0.6,
            "active",
        )
        .unwrap();
        upsert_memory_embedding(&conn, &other_mem.id, "embed-v1", "h-oth", &[0.0, 1.0, 0.0])
            .unwrap();

        let recalled = recall_relevant_memories_with_embedding(
            &conn,
            None,
            &["红字冲销精度".to_string()],
            Some(("embed-v1", &[0.99, 0.05, 0.0])),
            1,
        );
        assert_eq!(recalled.len(), 1);
        assert_eq!(recalled[0].id, sem_mem.id);

        // 2. 艾宾浩斯时间衰减 + hit_count 强化：近期高频命中的记忆应压过 120 天未命中的同分记忆
        let old_ts = (Local::now() - Duration::days(120))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let (old_mem, _) = upsert_memory_item(
            &conn,
            "workflow",
            "ERP",
            "规范",
            "旧记忆：ERP 接口需要鉴权头",
            vec![],
            0.85,
            "active",
        )
        .unwrap();
        conn.execute(
            "UPDATE memory_items SET updated_at = ?1, last_hit_at = NULL, hit_count = 0 WHERE id = ?2",
            params![old_ts, old_mem.id],
        )
        .unwrap();

        let (fresh_mem, _) = upsert_memory_item(
            &conn,
            "workflow",
            "ERP",
            "规范",
            "新记忆：ERP 接口必须带幂等键",
            vec![],
            0.85,
            "active",
        )
        .unwrap();
        bump_memory_hits(&conn, std::slice::from_ref(&fresh_mem.id));
        bump_memory_hits(&conn, std::slice::from_ref(&fresh_mem.id));

        let fresh_loaded = get_memory_item(&conn, &fresh_mem.id).unwrap().unwrap();
        assert_eq!(fresh_loaded.hit_count, 2);
        assert!(fresh_loaded.last_hit_at.is_some());

        let ranked = recall_relevant_memories(&conn, None, &["ERP".to_string()], 2);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].id, fresh_mem.id, "近期且高命中记忆应排在首位");
    }
}
