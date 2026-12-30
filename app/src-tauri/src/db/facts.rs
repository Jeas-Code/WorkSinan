use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::now_string;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactCandidate {
    pub id: String,
    pub subject_key: String,
    pub predicate: String,
    pub fact_value: String,
    pub source_doc_id: Option<String>,
    pub source_rel_path: String,
    pub source_quote: String,
    pub quote_verified: bool,
    pub confidence: f64,
    pub status: String,
    pub created_by: String,
    pub work_dir: Option<String>,
    #[serde(default)]
    pub goal_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanonicalFact {
    pub id: String,
    pub subject_key: String,
    pub predicate: String,
    pub fact_value: String,
    pub source_doc_id: Option<String>,
    pub source_rel_path: String,
    pub source_quote: String,
    pub version: i64,
    pub status: String,
    pub approved_by: String,
    pub work_dir: Option<String>,
    #[serde(default)]
    pub goal_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictTicket {
    pub id: String,
    pub subject_key: String,
    pub existing_fact_id: Option<String>,
    pub existing_value: String,
    pub candidate_id: String,
    pub candidate_value: String,
    pub source_rel_path: String,
    pub source_quote: String,
    pub severity: String,
    pub status: String,
    pub resolution_note: Option<String>,
    pub resolved_by: Option<String>,
    #[serde(default)]
    pub goal_id: Option<String>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateSubmissionResult {
    pub outcome: String,
    pub quote_verified: bool,
    pub candidate: FactCandidate,
    pub canonical_fact: Option<CanonicalFact>,
    pub conflict_ticket: Option<ConflictTicket>,
    pub message: String,
}

/// 规范化用于比对的文本：折叠连续空白、移除零宽字符并 trim。
pub fn normalize_for_quote_match(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_ws = false;
    for ch in raw.chars() {
        if matches!(ch, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}') {
            continue;
        }
        if ch.is_whitespace() || ch == '\u{3000}' {
            if !prev_ws && !out.is_empty() {
                out.push(' ');
            }
            prev_ws = true;
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim_end().to_string()
}

/// 确定性 Rust 原文引用核验器：
/// 校验 `source_quote` 是否在规范化空白后真实存在于源文档正文中，防止模型编造出处污染 L1 事实层。
pub fn verify_source_quote(doc_content: &str, source_quote: &str) -> bool {
    let norm_quote = normalize_for_quote_match(source_quote);
    if norm_quote.chars().count() < 4 {
        return false;
    }
    let norm_doc = normalize_for_quote_match(doc_content);
    if norm_doc.is_empty() {
        return false;
    }
    norm_doc.contains(&norm_quote)
}

/// 规范化事实主题键（去首尾空白、折叠内部空白并转为小写）。
pub fn normalize_subject_key(raw: &str) -> String {
    normalize_for_quote_match(raw).to_lowercase()
}

fn normalize_fact_value(raw: &str) -> String {
    normalize_for_quote_match(raw)
}

fn map_candidate(row: &rusqlite::Row<'_>) -> rusqlite::Result<FactCandidate> {
    Ok(FactCandidate {
        id: row.get(0)?,
        subject_key: row.get(1)?,
        predicate: row.get(2)?,
        fact_value: row.get(3)?,
        source_doc_id: row.get(4)?,
        source_rel_path: row.get(5)?,
        source_quote: row.get(6)?,
        quote_verified: row.get::<_, i64>(7)? != 0,
        confidence: row.get(8)?,
        status: row.get(9)?,
        created_by: row.get(10)?,
        work_dir: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
        goal_id: row.get(14)?,
    })
}

fn map_canonical_fact(row: &rusqlite::Row<'_>) -> rusqlite::Result<CanonicalFact> {
    Ok(CanonicalFact {
        id: row.get(0)?,
        subject_key: row.get(1)?,
        predicate: row.get(2)?,
        fact_value: row.get(3)?,
        source_doc_id: row.get(4)?,
        source_rel_path: row.get(5)?,
        source_quote: row.get(6)?,
        version: row.get(7)?,
        status: row.get(8)?,
        approved_by: row.get(9)?,
        work_dir: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        goal_id: row.get(13)?,
    })
}

fn map_conflict_ticket(row: &rusqlite::Row<'_>) -> rusqlite::Result<ConflictTicket> {
    Ok(ConflictTicket {
        id: row.get(0)?,
        subject_key: row.get(1)?,
        existing_fact_id: row.get(2)?,
        existing_value: row.get(3)?,
        candidate_id: row.get(4)?,
        candidate_value: row.get(5)?,
        source_rel_path: row.get(6)?,
        source_quote: row.get(7)?,
        severity: row.get(8)?,
        status: row.get(9)?,
        resolution_note: row.get(10)?,
        resolved_by: row.get(11)?,
        created_at: row.get(12)?,
        resolved_at: row.get(13)?,
        goal_id: row.get(14)?,
    })
}

pub fn get_active_canonical_fact(
    conn: &Connection,
    subject_key: &str,
) -> Result<Option<CanonicalFact>, String> {
    scoped_fact(conn, subject_key, None)
}
fn scoped_fact(
    conn: &Connection,
    subject_key: &str,
    gid: Option<&str>,
) -> Result<Option<CanonicalFact>, String> {
    let key = normalize_subject_key(subject_key);
    conn.query_row(
        "SELECT id, subject_key, predicate, fact_value, source_doc_id, source_rel_path,
                source_quote, version, status, approved_by, work_dir, created_at, updated_at, goal_id
         FROM canonical_facts
         WHERE subject_key = ?1 AND status = 'active' AND goal_id IS ?2",
        params![key,gid],
        map_canonical_fact,
    )
    .optional()
    .map_err(|e| format!("查询 L1 规范事实失败: {e}"))
}

pub fn list_canonical_facts(
    conn: &Connection,
    work_dir: Option<&str>,
    query: Option<&str>,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<CanonicalFact>, String> {
    list_canonical_facts_for_goal(conn, None, work_dir, query, status, limit)
}

pub fn list_canonical_facts_for_goal(
    conn: &Connection,
    goal_id: Option<&str>,
    work_dir: Option<&str>,
    query: Option<&str>,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<CanonicalFact>, String> {
    let safe_limit = limit.clamp(1, 200) as i64;
    let status_filter = status.unwrap_or("active").trim();
    let gid_filter = goal_id.map(str::trim).filter(|s| !s.is_empty());
    let wd_filter = work_dir.map(str::trim).filter(|s| !s.is_empty());
    let q_filter = query
        .map(|s| format!("%{}%", s.trim().to_lowercase()))
        .filter(|s| s != "%%");

    let mut stmt = conn
        .prepare(
            "SELECT id, subject_key, predicate, fact_value, source_doc_id, source_rel_path,
                    source_quote, version, status, approved_by, work_dir, created_at, updated_at, goal_id
             FROM canonical_facts
             WHERE (?1 = 'all' OR status = ?1)
               AND (
                 (?5 IS NOT NULL AND goal_id = ?5)
                 OR (?5 IS NULL AND (?2 IS NULL OR work_dir IS NULL OR work_dir = '' OR LOWER(work_dir) = LOWER(?2)))
                 OR (?5 IS NOT NULL AND goal_id IS NULL AND (?2 IS NULL OR work_dir IS NULL OR work_dir = '' OR LOWER(work_dir) = LOWER(?2)))
               )
               AND (?3 IS NULL OR LOWER(subject_key) LIKE ?3 OR LOWER(predicate) LIKE ?3 OR LOWER(fact_value) LIKE ?3)
             ORDER BY CASE WHEN ?5 IS NOT NULL AND goal_id = ?5 THEN 0 ELSE 1 END ASC, updated_at DESC, id DESC
             LIMIT ?4",
        )
        .map_err(|e| format!("准备规范事实查询失败: {e}"))?;

    let rows = stmt
        .query_map(
            params![status_filter, wd_filter, q_filter, safe_limit, gid_filter],
            map_canonical_fact,
        )
        .map_err(|e| format!("查询规范事实列表失败: {e}"))?;
    let mut facts = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取规范事实失败: {e}"))?;
    facts.retain(|f| crate::knowledge::available_fact(conn, f).unwrap_or(false));
    Ok(facts)
}

pub fn list_conflict_tickets(
    conn: &Connection,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<ConflictTicket>, String> {
    list_conflict_tickets_for_goal(conn, None, status, limit)
}

pub fn list_conflict_tickets_for_goal(
    conn: &Connection,
    goal_id: Option<&str>,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<ConflictTicket>, String> {
    conflict_page(conn, goal_id, status, limit, 0)
}

pub fn conflict_page(
    conn: &Connection,
    goal_id: Option<&str>,
    status: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<Vec<ConflictTicket>, String> {
    let safe_limit = limit.clamp(1, 200) as i64;
    let status_filter = status.unwrap_or("open").trim();
    let gid_filter = goal_id.map(str::trim).filter(|s| !s.is_empty());
    let mut stmt = conn
        .prepare(
            "SELECT id, subject_key, existing_fact_id, existing_value, candidate_id,
                    candidate_value, source_rel_path, source_quote, severity, status,
                    resolution_note, resolved_by, created_at, resolved_at, goal_id
             FROM conflict_tickets
             WHERE (?1 = 'all' OR status = ?1)
               AND (?3 IS NULL OR goal_id = ?3)
             ORDER BY
               CASE severity WHEN 'high' THEN 0 WHEN 'warn' THEN 1 ELSE 2 END ASC,
               created_at DESC,id
             LIMIT ?2 OFFSET ?4",
        )
        .map_err(|e| format!("准备冲突工单查询失败: {e}"))?;

    let rows = stmt
        .query_map(
            params![status_filter, safe_limit, gid_filter, offset],
            map_conflict_ticket,
        )
        .map_err(|e| format!("查询冲突工单列表失败: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("读取冲突工单失败: {e}"))
}

pub fn count_open_conflict_tickets(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM conflict_tickets WHERE status = 'open'",
        [],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
pub fn submit_fact_candidate(
    conn: &Connection,
    subject_key: &str,
    predicate: &str,
    fact_value: &str,
    source_doc_id: Option<&str>,
    source_rel_path: &str,
    source_quote: &str,
    quote_verified: bool,
    confidence: f64,
    created_by: &str,
    work_dir: Option<&str>,
    severity: &str,
    auto_promote_if_new: bool,
) -> Result<CandidateSubmissionResult, String> {
    submit_fact_candidate_for_goal(
        conn,
        subject_key,
        predicate,
        fact_value,
        source_doc_id,
        source_rel_path,
        source_quote,
        quote_verified,
        confidence,
        created_by,
        work_dir,
        None,
        severity,
        auto_promote_if_new,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn submit_fact_candidate_for_goal(
    conn: &Connection,
    subject_key: &str,
    predicate: &str,
    fact_value: &str,
    source_doc_id: Option<&str>,
    source_rel_path: &str,
    source_quote: &str,
    quote_verified: bool,
    confidence: f64,
    created_by: &str,
    work_dir: Option<&str>,
    goal_id: Option<&str>,
    severity: &str,
    auto_promote_if_new: bool,
) -> Result<CandidateSubmissionResult, String> {
    let norm_key = normalize_subject_key(subject_key);
    if norm_key.is_empty() {
        return Err("subject_key 不能为空".to_string());
    }
    let clean_value = normalize_fact_value(fact_value);
    if clean_value.is_empty() {
        return Err("fact_value 不能为空".to_string());
    }
    let clean_pred = predicate.trim().to_string();
    let clean_rel = source_rel_path.trim().to_string();
    let clean_quote = source_quote.trim().to_string();
    let clean_conf = confidence.clamp(0.0, 1.0);
    let clean_sev = match severity.trim() {
        "info" | "warn" | "high" => severity.trim(),
        _ => "warn",
    };
    let clean_by = if created_by.trim().is_empty() {
        "agent".to_string()
    } else {
        created_by.trim().to_string()
    };
    let clean_wd = work_dir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let clean_gid = goal_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let now = now_string();

    let mut candidate = FactCandidate {
        id: Uuid::new_v4().to_string(),
        subject_key: norm_key.clone(),
        predicate: clean_pred.clone(),
        fact_value: clean_value.clone(),
        source_doc_id: source_doc_id.map(ToString::to_string),
        source_rel_path: clean_rel.clone(),
        source_quote: clean_quote.clone(),
        quote_verified,
        confidence: clean_conf,
        status: "pending".to_string(),
        created_by: clean_by.clone(),
        work_dir: clean_wd.clone(),
        goal_id: clean_gid.clone(),
        created_at: now.clone(),
        updated_at: now.clone(),
    };

    let existing = scoped_fact(conn, &norm_key, clean_gid.as_deref())?;

    // 未通过原文引用校验的候选事实：仅留存为 pending 待核验记录，严禁自动晋升或产生误报冲突工单
    if !quote_verified {
        insert_candidate_row(conn, &candidate)?;
        return Ok(CandidateSubmissionResult {
            outcome: "unverified_pending".to_string(),
            quote_verified: false,
            candidate,
            canonical_fact: existing,
            conflict_ticket: None,
            message: "原文引用核验未通过（source_quote 未在源文档中原文命中），已存为待核验候选，未晋升至 L1 也未创建冲突工单。".to_string(),
        });
    }

    match existing {
        None if auto_promote_if_new => {
            candidate.status = "promoted".to_string();
            insert_candidate_row(conn, &candidate)?;
            let fact = CanonicalFact {
                id: Uuid::new_v4().to_string(),
                subject_key: norm_key,
                predicate: clean_pred,
                fact_value: clean_value,
                source_doc_id: source_doc_id.map(ToString::to_string),
                source_rel_path: clean_rel,
                source_quote: clean_quote,
                version: 1,
                status: "active".to_string(),
                approved_by: format!("auto_verified:{clean_by}"),
                work_dir: clean_wd,
                goal_id: clean_gid,
                created_at: now.clone(),
                updated_at: now,
            };
            conn.execute(
                "INSERT INTO canonical_facts (
                    id, subject_key, predicate, fact_value, source_doc_id, source_rel_path,
                    source_quote, version, status, approved_by, work_dir, created_at, updated_at, goal_id
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                params![
                    fact.id,
                    fact.subject_key,
                    fact.predicate,
                    fact.fact_value,
                    fact.source_doc_id,
                    fact.source_rel_path,
                    fact.source_quote,
                    fact.version,
                    fact.status,
                    fact.approved_by,
                    fact.work_dir,
                    fact.created_at,
                    fact.updated_at,
                    fact.goal_id,
                ],
            )
            .map_err(|e| format!("写入 L1 规范事实失败: {e}"))?;
            Ok(CandidateSubmissionResult {
                outcome: "promoted_new".to_string(),
                quote_verified: true,
                candidate,
                canonical_fact: Some(fact),
                conflict_ticket: None,
                message: "原文引用核验通过且无现有冲突，已自动晋升为 L1 规范事实。".to_string(),
            })
        }
        None => {
            insert_candidate_row(conn, &candidate)?;
            Ok(CandidateSubmissionResult {
                outcome: "pending_verified".to_string(),
                quote_verified: true,
                candidate,
                canonical_fact: None,
                conflict_ticket: None,
                message: "原文引用核验通过，已记录为待晋升 L2 候选事实。".to_string(),
            })
        }
        Some(existing_fact) => {
            if normalize_fact_value(&existing_fact.fact_value) == clean_value {
                candidate.status = "promoted".to_string();
                insert_candidate_row(conn, &candidate)?;
                return Ok(CandidateSubmissionResult {
                    outcome: "unchanged".to_string(),
                    quote_verified: true,
                    candidate,
                    canonical_fact: Some(existing_fact),
                    conflict_ticket: None,
                    message: "与现有 L1 规范事实一致，无需创建冲突工单。".to_string(),
                });
            }

            candidate.status = "conflicted".to_string();
            insert_candidate_row(conn, &candidate)?;

            // 对同一 subject_key + 相同冲突候选值的未关闭工单做幂等去重
            let dup_ticket: Option<ConflictTicket> = conn
                .query_row(
                    "SELECT id, subject_key, existing_fact_id, existing_value, candidate_id,
                            candidate_value, source_rel_path, source_quote, severity, status,
                            resolution_note, resolved_by, created_at, resolved_at, goal_id
                     FROM conflict_tickets
                     WHERE status = 'open' AND subject_key = ?1 AND candidate_value = ?2 AND goal_id IS ?3
                     LIMIT 1",
                    params![norm_key, clean_value,clean_gid],
                    map_conflict_ticket,
                )
                .optional()
                .map_err(|e| format!("检查重复冲突工单失败: {e}"))?;
            if let Some(ticket) = dup_ticket {
                return Ok(CandidateSubmissionResult {
                    outcome: "conflict_deduplicated".to_string(),
                    quote_verified: true,
                    candidate,
                    canonical_fact: Some(existing_fact),
                    conflict_ticket: Some(ticket),
                    message: "检测到同内容冲突工单已处于待裁决状态，已去重关联。".to_string(),
                });
            }

            let ticket = ConflictTicket {
                id: Uuid::new_v4().to_string(),
                subject_key: norm_key,
                existing_fact_id: Some(existing_fact.id.clone()),
                existing_value: existing_fact.fact_value.clone(),
                candidate_id: candidate.id.clone(),
                candidate_value: clean_value,
                source_rel_path: clean_rel,
                source_quote: clean_quote,
                severity: clean_sev.to_string(),
                status: "open".to_string(),
                resolution_note: None,
                resolved_by: None,
                goal_id: clean_gid.or_else(|| existing_fact.goal_id.clone()),
                created_at: now,
                resolved_at: None,
            };
            conn.execute(
                "INSERT INTO conflict_tickets (
                    id, subject_key, existing_fact_id, existing_value, candidate_id,
                    candidate_value, source_rel_path, source_quote, severity, status,
                    resolution_note, resolved_by, created_at, resolved_at, goal_id
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
                params![
                    ticket.id,
                    ticket.subject_key,
                    ticket.existing_fact_id,
                    ticket.existing_value,
                    ticket.candidate_id,
                    ticket.candidate_value,
                    ticket.source_rel_path,
                    ticket.source_quote,
                    ticket.severity,
                    ticket.status,
                    ticket.resolution_note,
                    ticket.resolved_by,
                    ticket.created_at,
                    ticket.resolved_at,
                    ticket.goal_id,
                ],
            )
            .map_err(|e| format!("创建冲突工单失败: {e}"))?;

            Ok(CandidateSubmissionResult {
                outcome: "conflict_created".to_string(),
                quote_verified: true,
                candidate,
                canonical_fact: Some(existing_fact),
                conflict_ticket: Some(ticket),
                message: "原文引用核验通过，但与现有 L1 规范事实存在冲突，已生成待裁决冲突工单。"
                    .to_string(),
            })
        }
    }
}

fn insert_candidate_row(conn: &Connection, c: &FactCandidate) -> Result<(), String> {
    conn.execute(
        "INSERT INTO fact_candidates (
            id, subject_key, predicate, fact_value, source_doc_id, source_rel_path,
            source_quote, quote_verified, confidence, status, created_by, work_dir,
            created_at, updated_at, goal_id
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
        params![
            c.id,
            c.subject_key,
            c.predicate,
            c.fact_value,
            c.source_doc_id,
            c.source_rel_path,
            c.source_quote,
            if c.quote_verified { 1 } else { 0 },
            c.confidence,
            c.status,
            c.created_by,
            c.work_dir,
            c.created_at,
            c.updated_at,
            c.goal_id,
        ],
    )
    .map_err(|e| format!("写入 L2 候选事实失败: {e}"))?;
    Ok(())
}

/// 裁决冲突工单：`accept_new`（采纳新值并递增 L1 版本号）、`keep_old`（保留旧值）或 `dismiss`（忽略）。
pub fn resolve_conflict_ticket(
    conn: &Connection,
    ticket_id: &str,
    decision: &str,
    resolution_note: Option<&str>,
    resolved_by: &str,
) -> Result<(ConflictTicket, Option<CanonicalFact>), String> {
    let target_status = match decision.trim() {
        "accept_new" | "accepted_new" => "accepted_new",
        "keep_old" | "kept_old" => "kept_old",
        "dismiss" | "dismissed" => "dismissed",
        other => {
            return Err(format!(
                "不支持的裁决类型: {other}（可选 accept_new / keep_old / dismiss）"
            ))
        }
    };

    let ticket: ConflictTicket = conn
        .query_row(
            "SELECT id, subject_key, existing_fact_id, existing_value, candidate_id,
                    candidate_value, source_rel_path, source_quote, severity, status,
                    resolution_note, resolved_by, created_at, resolved_at, goal_id
             FROM conflict_tickets
             WHERE id = ?1",
            params![ticket_id],
            map_conflict_ticket,
        )
        .optional()
        .map_err(|e| format!("读取冲突工单失败: {e}"))?
        .ok_or_else(|| format!("未找到冲突工单: {ticket_id}"))?;

    if ticket.status != "open" {
        return Err(format!("冲突工单已裁决（当前状态：{}）", ticket.status));
    }

    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    if target_status == "accepted_new" {
        let stale:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM fact_candidates a LEFT JOIN kb_fact_version k ON a.id=k.candidate LEFT JOIN documents d ON d.id=a.source_doc_id WHERE a.id=? AND a.source_doc_id IS NOT NULL AND (d.id IS NULL OR k.version IS NULL OR k.version<>(SELECT max(id) FROM kb_versions WHERE doc=a.source_doc_id)))",[&ticket.candidate_id],|r|r.get(0)).map_err(|e|e.to_string())?;
        if stale {
            return Err("候选事实的依据已更改，请重新查证".into());
        }
    }
    let now = now_string();
    let note = resolution_note
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let resolver = if resolved_by.trim().is_empty() {
        "human".to_string()
    } else {
        resolved_by.trim().to_string()
    };

    let updated_fact = if target_status == "accepted_new" {
        let cand: Option<FactCandidate> = conn
            .query_row(
                "SELECT id, subject_key, predicate, fact_value, source_doc_id, source_rel_path,
                        source_quote, quote_verified, confidence, status, created_by, work_dir,
                        created_at, updated_at, goal_id
                 FROM fact_candidates WHERE id = ?1",
                params![ticket.candidate_id],
                map_candidate,
            )
            .optional()
            .map_err(|e| format!("读取关联候选事实失败: {e}"))?;

        let existing = scoped_fact(conn, &ticket.subject_key, ticket.goal_id.as_deref())?;
        let (doc_id, pred, wd, gid) = match cand.as_ref() {
            Some(c) => (
                c.source_doc_id.clone(),
                c.predicate.clone(),
                c.work_dir.clone(),
                c.goal_id.clone().or_else(|| ticket.goal_id.clone()),
            ),
            None => (None, String::new(), None, ticket.goal_id.clone()),
        };
        let fact = if let Some(mut cur) = existing {
            cur.fact_value = ticket.candidate_value.clone();
            cur.source_doc_id = doc_id.or(cur.source_doc_id);
            cur.source_rel_path = ticket.source_rel_path.clone();
            cur.source_quote = ticket.source_quote.clone();
            if !pred.is_empty() {
                cur.predicate = pred;
            }
            if wd.is_some() {
                cur.work_dir = wd;
            }
            if gid.is_some() {
                cur.goal_id = gid;
            }
            cur.version += 1;
            cur.approved_by = resolver.clone();
            cur.updated_at = now.clone();
            conn.execute(
                "UPDATE canonical_facts
                 SET predicate = ?1, fact_value = ?2, source_doc_id = ?3, source_rel_path = ?4,
                     source_quote = ?5, version = ?6, approved_by = ?7, work_dir = ?8, updated_at = ?9, goal_id = ?10
                 WHERE id = ?11",
                params![
                    cur.predicate,
                    cur.fact_value,
                    cur.source_doc_id,
                    cur.source_rel_path,
                    cur.source_quote,
                    cur.version,
                    cur.approved_by,
                    cur.work_dir,
                    cur.updated_at,
                    cur.goal_id,
                    cur.id,
                ],
            )
            .map_err(|e| format!("更新 L1 规范事实失败: {e}"))?;
            cur
        } else {
            let created = CanonicalFact {
                id: Uuid::new_v4().to_string(),
                subject_key: ticket.subject_key.clone(),
                predicate: pred,
                fact_value: ticket.candidate_value.clone(),
                source_doc_id: doc_id,
                source_rel_path: ticket.source_rel_path.clone(),
                source_quote: ticket.source_quote.clone(),
                version: 1,
                status: "active".to_string(),
                approved_by: resolver.clone(),
                work_dir: wd,
                goal_id: gid,
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            conn.execute(
                "INSERT INTO canonical_facts (
                    id, subject_key, predicate, fact_value, source_doc_id, source_rel_path,
                    source_quote, version, status, approved_by, work_dir, created_at, updated_at, goal_id
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                params![
                    created.id,
                    created.subject_key,
                    created.predicate,
                    created.fact_value,
                    created.source_doc_id,
                    created.source_rel_path,
                    created.source_quote,
                    created.version,
                    created.status,
                    created.approved_by,
                    created.work_dir,
                    created.created_at,
                    created.updated_at,
                    created.goal_id,
                ],
            )
            .map_err(|e| format!("写入 L1 规范事实失败: {e}"))?;
            created
        };
        let _ = conn.execute(
            "UPDATE fact_candidates SET status = 'promoted', updated_at = ?1 WHERE id = ?2",
            params![now, ticket.candidate_id],
        );
        Some(fact)
    } else {
        let _ = conn.execute(
            "UPDATE fact_candidates SET status = 'rejected', updated_at = ?1 WHERE id = ?2",
            params![now, ticket.candidate_id],
        );
        scoped_fact(conn, &ticket.subject_key, ticket.goal_id.as_deref())?
    };

    conn.execute(
        "UPDATE conflict_tickets
         SET status = ?1, resolution_note = ?2, resolved_by = ?3, resolved_at = ?4
         WHERE id = ?5",
        params![target_status, note, resolver, now, ticket.id],
    )
    .map_err(|e| format!("更新冲突工单状态失败: {e}"))?;

    let mut updated_ticket = ticket;
    updated_ticket.status = target_status.to_string();
    updated_ticket.resolution_note = note;
    updated_ticket.resolved_by = Some(resolver);
    updated_ticket.resolved_at = Some(now);
    if target_status == "accepted_new" && matches!(resolved_by, "human" | "desktop_user") {
        if let Some(f) = &updated_fact {
            crate::knowledge::confirm_quote(conn, f)?
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok((updated_ticket, updated_fact))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn verify_source_quote_normalizes_whitespace_and_rejects_fabricated_quotes() {
        let doc = "# 会议纪要\n\n本次确认：应收应付差额容忍阈值为\n  0.01 元，超额必须人工复核。";
        assert!(verify_source_quote(doc, "应收应付差额容忍阈值为 0.01 元"));
        assert!(!verify_source_quote(doc, "差额容忍阈值为 0.50 元"));
        assert!(!verify_source_quote(doc, "短"));
        assert!(!verify_source_quote("", "任意原文引用"));
    }

    #[test]
    fn candidate_promotion_conflict_ticket_and_resolution_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("facts.db")).unwrap();

        // 1. 未通过原文核验的候选不会晋升也不会造工单
        let unverified = submit_fact_candidate(
            &conn,
            "erp.settlement.tolerance",
            "尾差容忍阈值",
            "0.50 元",
            None,
            "meetings/sync.md",
            "不存在的伪造引用",
            false,
            0.9,
            "资料官",
            Some("/tmp/erp"),
            "high",
            true,
        )
        .unwrap();
        assert_eq!(unverified.outcome, "unverified_pending");
        assert!(unverified.canonical_fact.is_none());
        assert!(unverified.conflict_ticket.is_none());

        // 2. 通过原文核验的新事实自动晋升为 L1 v1
        let promoted = submit_fact_candidate(
            &conn,
            "ERP.Settlement.Tolerance",
            "尾差容忍阈值",
            "0.01 元",
            None,
            "meetings/sync-1.md",
            "尾差容忍阈值为 0.01 元",
            true,
            0.95,
            "资料官",
            Some("/tmp/erp"),
            "warn",
            true,
        )
        .unwrap();
        assert_eq!(promoted.outcome, "promoted_new");
        let fact_v1 = promoted.canonical_fact.unwrap();
        assert_eq!(fact_v1.subject_key, "erp.settlement.tolerance");
        assert_eq!(fact_v1.version, 1);

        // 3. 同值重复提交返回 unchanged
        let unchanged = submit_fact_candidate(
            &conn,
            "erp.settlement.tolerance",
            "尾差容忍阈值",
            "0.01 元",
            None,
            "meetings/sync-2.md",
            "尾差容忍阈值为 0.01 元",
            true,
            0.9,
            "资料官",
            Some("/tmp/erp"),
            "warn",
            true,
        )
        .unwrap();
        assert_eq!(unchanged.outcome, "unchanged");

        // 4. 异值且原文核验通过 -> 创建待裁决冲突工单，重复提交幂等去重
        let conflict = submit_fact_candidate(
            &conn,
            "erp.settlement.tolerance",
            "尾差容忍阈值",
            "0.05 元",
            None,
            "meetings/sync-3.md",
            "自 2027 年起尾差容忍阈值放宽至 0.05 元",
            true,
            0.92,
            "资料官",
            Some("/tmp/erp"),
            "high",
            true,
        )
        .unwrap();
        assert_eq!(conflict.outcome, "conflict_created");
        let ticket = conflict.conflict_ticket.unwrap();
        assert_eq!(ticket.status, "open");
        assert_eq!(ticket.existing_value, "0.01 元");
        assert_eq!(ticket.candidate_value, "0.05 元");
        assert_eq!(count_open_conflict_tickets(&conn), 1);

        let dedup = submit_fact_candidate(
            &conn,
            "erp.settlement.tolerance",
            "尾差容忍阈值",
            "0.05 元",
            None,
            "meetings/sync-4.md",
            "再次确认尾差容忍阈值 0.05 元",
            true,
            0.88,
            "资料官",
            Some("/tmp/erp"),
            "high",
            true,
        )
        .unwrap();
        assert_eq!(dedup.outcome, "conflict_deduplicated");
        assert_eq!(count_open_conflict_tickets(&conn), 1);

        // 5. 人类裁决 accept_new 后，L1 版本升至 2 且工单关闭
        let (resolved, updated_fact) = resolve_conflict_ticket(
            &conn,
            &ticket.id,
            "accept_new",
            Some("经财务总监确认按新口径执行"),
            "human",
        )
        .unwrap();
        assert_eq!(resolved.status, "accepted_new");
        let fact_v2 = updated_fact.unwrap();
        assert_eq!(fact_v2.version, 2);
        assert_eq!(fact_v2.fact_value, "0.05 元");
        assert_eq!(count_open_conflict_tickets(&conn), 0);
    }
}
