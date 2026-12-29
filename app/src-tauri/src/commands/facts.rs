use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::db::{self, CanonicalFact, ConflictTicket};
use crate::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveConflictResultDto {
    pub ticket: ConflictTicket,
    pub canonical_fact: Option<CanonicalFact>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewInboxSummaryDto {
    pub open_conflict_count: i64,
    pub waiting_review_count: i64,
    pub active_fact_count: i64,
}

#[tauri::command]
pub fn list_canonical_facts(
    state: State<'_, AppState>,
    work_dir: Option<String>,
    query: Option<String>,
    status: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<CanonicalFact>, String> {
    let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
    db::list_canonical_facts(
        &conn,
        work_dir.as_deref(),
        query.as_deref(),
        status.as_deref(),
        limit.unwrap_or(100),
    )
}

#[tauri::command]
pub fn list_conflict_tickets(
    state: State<'_, AppState>,
    status: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Vec<ConflictTicket>, String> {
    let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
    match offset {
        None => db::list_conflict_tickets(&conn, status.as_deref(), limit.unwrap_or(100)),
        Some(start) => {
            db::conflict_page(&conn, None, status.as_deref(), limit.unwrap_or(100), start)
        }
    }
}

#[tauri::command]
pub fn resolve_conflict_ticket(
    app: AppHandle,
    state: State<'_, AppState>,
    ticket_id: String,
    decision: String,
    resolution_note: Option<String>,
) -> Result<ResolveConflictResultDto, String> {
    let (ticket, canonical_fact) = {
        let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
        db::resolve_conflict_ticket(
            &conn,
            &ticket_id,
            &decision,
            resolution_note.as_deref(),
            "human",
        )?
    };
    let _ = app.emit(
        "facts-changed",
        json!({
            "reason": "ticket-resolved",
            "ticketId": ticket.id,
            "status": ticket.status
        }),
    );
    Ok(ResolveConflictResultDto {
        ticket,
        canonical_fact,
    })
}

#[tauri::command]
pub fn get_review_inbox_summary(
    state: State<'_, AppState>,
) -> Result<ReviewInboxSummaryDto, String> {
    let conn = state.db.lock().map_err(|_| "数据库锁不可用".to_string())?;
    let open_conflict_count = db::count_open_conflict_tickets(&conn);
    let waiting_review_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tasks WHERE status = 'waiting_review'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let active_fact_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM canonical_facts WHERE status = 'active'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    Ok(ReviewInboxSummaryDto {
        open_conflict_count,
        waiting_review_count,
        active_fact_count,
    })
}
