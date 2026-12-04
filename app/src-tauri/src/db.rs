use std::fs;
use std::path::Path;

use chrono::{Duration, Local};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::config::ToolDef;

pub fn now_string() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: String,
    pub doc_type: String,
    pub title: String,
    pub rel_path: String,
    pub tags: String,
    pub summary: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub assigned_tool: Option<String>,
    pub auto_run: bool,
    pub context_doc_ids: Vec<String>,
    pub output_dir: Option<String>,
    pub progress: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl Task {
    pub fn new(
        title: String,
        description: String,
        assigned_tool: Option<String>,
        auto_run: bool,
        context_doc_ids: Vec<String>,
    ) -> Self {
        let now = now_string();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title,
            description,
            status: "todo".to_string(),
            assigned_tool,
            auto_run,
            context_doc_ids,
            output_dir: None,
            progress: 0,
            created_at: now.clone(),
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSummary {
    pub calls_5h: i64,
    pub calls_today: i64,
    pub calls_month: i64,
    pub input_tokens_month: i64,
    pub output_tokens_month: i64,
    pub cost_month: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaLog {
    pub id: i64,
    pub tool_key: String,
    pub task_id: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub estimated_cost_usd: f64,
    pub request_count: i64,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaCheck {
    pub level: String,
    pub ratio: f64,
    pub message: String,
}

pub fn init(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建数据库目录失败: {e}"))?;
    }
    let conn = Connection::open(path).map_err(|e| format!("打开数据库失败: {e}"))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA foreign_keys=ON;",
    )
    .map_err(|e| format!("初始化数据库连接失败: {e}"))?;
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS documents (
            id TEXT PRIMARY KEY,
            doc_type TEXT NOT NULL CHECK(doc_type IN ('knowledge','meeting')),
            title TEXT NOT NULL,
            rel_path TEXT NOT NULL UNIQUE,
            tags TEXT DEFAULT '',
            summary TEXT DEFAULT '',
            updated_at DATETIME
        );
        CREATE TABLE IF NOT EXISTS tasks (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            description TEXT DEFAULT '',
            status TEXT NOT NULL DEFAULT 'todo'
                CHECK(status IN ('todo','queued','running','waiting_review','done','failed')),
            assigned_tool TEXT,
            auto_run INTEGER DEFAULT 0,
            context_doc_ids TEXT DEFAULT '[]',
            output_dir TEXT,
            progress INTEGER DEFAULT 0,
            created_at DATETIME,
            updated_at DATETIME
        );
        CREATE TABLE IF NOT EXISTS task_runs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            task_id TEXT NOT NULL,
            tool_key TEXT,
            mode TEXT,
            pid INTEGER,
            exit_code INTEGER,
            log_path TEXT,
            started_at DATETIME,
            finished_at DATETIME
        );
        CREATE TABLE IF NOT EXISTS quota_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tool_key TEXT NOT NULL,
            task_id TEXT,
            input_tokens INTEGER DEFAULT 0,
            output_tokens INTEGER DEFAULT 0,
            estimated_cost_usd REAL DEFAULT 0.0,
            request_count INTEGER DEFAULT 1,
            recorded_at DATETIME
        );
        CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
        CREATE INDEX IF NOT EXISTS idx_runs_task ON task_runs(task_id);
        CREATE INDEX IF NOT EXISTS idx_quota_tool_time ON quota_logs(tool_key, recorded_at);
        "#,
    )
    .map_err(|e| format!("建表失败: {e}"))?;
    Ok(conn)
}

// ---------------------------------------------------------------- documents

pub fn upsert_document(
    conn: &Connection,
    doc_type: &str,
    rel_path: &str,
    title: &str,
    tags: &str,
    summary: &str,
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
            "UPDATE documents SET doc_type=?1, title=?2, tags=?3, summary=?4, updated_at=?5 WHERE id=?6",
            params![doc_type, title, tags, summary, updated_at, id],
        )
        .map_err(|e| format!("更新文档索引失败: {e}"))?;
    } else {
        conn.execute(
            "INSERT INTO documents (id, doc_type, title, rel_path, tags, summary, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                uuid::Uuid::new_v4().to_string(),
                doc_type,
                title,
                rel_path,
                tags,
                summary,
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
    conn.execute("DELETE FROM documents WHERE rel_path = ?1", params![rel_path])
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

// -------------------------------------------------------------------- tasks

const TASK_COLUMNS: &str = "id, title, COALESCE(description,''), status, assigned_tool, auto_run, COALESCE(context_doc_ids,'[]'), output_dir, progress, COALESCE(created_at,''), COALESCE(updated_at,'')";

fn task_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    let ctx: String = row.get(6)?;
    Ok(Task {
        id: row.get(0)?,
        title: row.get(1)?,
        description: row.get(2)?,
        status: row.get(3)?,
        assigned_tool: row.get(4)?,
        auto_run: row.get::<_, i64>(5)? != 0,
        context_doc_ids: serde_json::from_str(&ctx).unwrap_or_default(),
        output_dir: row.get(7)?,
        progress: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

pub fn insert_task(conn: &Connection, task: &Task) -> Result<(), String> {
    conn.execute(
        "INSERT INTO tasks (id, title, description, status, assigned_tool, auto_run, context_doc_ids, output_dir, progress, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            task.id,
            task.title,
            task.description,
            task.status,
            task.assigned_tool,
            if task.auto_run { 1 } else { 0 },
            serde_json::to_string(&task.context_doc_ids).unwrap_or_else(|_| "[]".to_string()),
            task.output_dir,
            task.progress,
            task.created_at,
            task.updated_at
        ],
    )
    .map_err(|e| format!("创建任务失败: {e}"))?;
    Ok(())
}

pub fn list_tasks(conn: &Connection, limit: i64) -> Result<Vec<Task>, String> {
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks ORDER BY created_at DESC LIMIT ?1"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], task_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn pending_tasks(conn: &Connection, limit: i64) -> Result<Vec<Task>, String> {
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks WHERE status IN ('todo','queued') ORDER BY created_at ASC LIMIT ?1"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], task_from_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_task(conn: &Connection, id: &str) -> Result<Option<Task>, String> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1");
    conn.query_row(&sql, params![id], task_from_row)
        .optional()
        .map_err(|e| e.to_string())
}

pub fn set_task_status(
    conn: &Connection,
    id: &str,
    status: &str,
    progress: Option<i64>,
) -> Result<(), String> {
    let now = now_string();
    match progress {
        Some(p) => conn.execute(
            "UPDATE tasks SET status=?1, progress=?2, updated_at=?3 WHERE id=?4",
            params![status, p, now, id],
        ),
        None => conn.execute(
            "UPDATE tasks SET status=?1, updated_at=?2 WHERE id=?3",
            params![status, now, id],
        ),
    }
    .map_err(|e| format!("更新任务状态失败: {e}"))?;
    Ok(())
}

pub fn set_task_progress(conn: &Connection, id: &str, progress: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE tasks SET progress=?1, updated_at=?2 WHERE id=?3",
        params![progress, now_string(), id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_task_dispatch(
    conn: &Connection,
    id: &str,
    assigned_tool: &str,
    output_dir: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE tasks SET status='running', assigned_tool=?1, output_dir=?2, progress=5, updated_at=?3 WHERE id=?4",
        params![assigned_tool, output_dir, now_string(), id],
    )
    .map_err(|e| format!("更新任务派发信息失败: {e}"))?;
    Ok(())
}

pub fn set_task_output_dir(conn: &Connection, id: &str, output_dir: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE tasks SET output_dir=?1, updated_at=?2 WHERE id=?3",
        params![output_dir, now_string(), id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_task(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM tasks WHERE id=?1", params![id])
        .map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM task_runs WHERE task_id=?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

// --------------------------------------------------------------------- runs

pub fn insert_run(
    conn: &Connection,
    task_id: &str,
    tool_key: &str,
    mode: &str,
    log_path: &str,
) -> Result<i64, String> {
    conn.execute(
        "INSERT INTO task_runs (task_id, tool_key, mode, pid, exit_code, log_path, started_at, finished_at)
         VALUES (?1, ?2, ?3, NULL, NULL, ?4, ?5, NULL)",
        params![task_id, tool_key, mode, log_path, now_string()],
    )
    .map_err(|e| format!("写入执行记录失败: {e}"))?;
    Ok(conn.last_insert_rowid())
}

pub fn set_run_pid(conn: &Connection, run_id: i64, pid: u32) -> Result<(), String> {
    conn.execute(
        "UPDATE task_runs SET pid=?1 WHERE id=?2",
        params![pid as i64, run_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn latest_open_run(conn: &Connection, task_id: &str) -> Result<Option<i64>, String> {
    conn.query_row(
        "SELECT id FROM task_runs WHERE task_id=?1 AND finished_at IS NULL ORDER BY id DESC LIMIT 1",
        params![task_id],
        |row| row.get::<_, i64>(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn finish_run(conn: &Connection, run_id: i64, exit_code: i32) -> Result<(), String> {
    conn.execute(
        "UPDATE task_runs SET exit_code=?1, finished_at=?2 WHERE id=?3",
        params![exit_code, now_string(), run_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// -------------------------------------------------------------------- quota

pub fn add_quota_log(
    conn: &Connection,
    tool_key: &str,
    task_id: Option<&str>,
    input_tokens: i64,
    output_tokens: i64,
    estimated_cost_usd: f64,
    request_count: i64,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO quota_logs (tool_key, task_id, input_tokens, output_tokens, estimated_cost_usd, request_count, recorded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            tool_key,
            task_id,
            input_tokens,
            output_tokens,
            estimated_cost_usd,
            request_count,
            now_string()
        ],
    )
    .map_err(|e| format!("写入额度流水失败: {e}"))?;
    Ok(())
}

pub fn quota_summary(conn: &Connection, tool_key: &str) -> Result<QuotaSummary, String> {
    let now = Local::now();
    let five_hours_ago = (now - Duration::hours(5))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let today = now.format("%Y-%m-%d").to_string();
    let month = now.format("%Y-%m").to_string();

    let calls_5h: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(request_count),0) FROM quota_logs WHERE tool_key=?1 AND recorded_at >= ?2",
            params![tool_key, five_hours_ago],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let calls_today: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(request_count),0) FROM quota_logs WHERE tool_key=?1 AND recorded_at LIKE ?2",
            params![tool_key, format!("{today}%")],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let calls_month: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(request_count),0) FROM quota_logs WHERE tool_key=?1 AND recorded_at LIKE ?2",
            params![tool_key, format!("{month}%")],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let (input_tokens_month, output_tokens_month, cost_month): (i64, i64, f64) = conn
        .query_row(
            "SELECT COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0), COALESCE(SUM(estimated_cost_usd),0.0)
             FROM quota_logs WHERE tool_key=?1 AND recorded_at LIKE ?2",
            params![tool_key, format!("{month}%")],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| e.to_string())?;

    Ok(QuotaSummary {
        calls_5h,
        calls_today,
        calls_month,
        input_tokens_month,
        output_tokens_month,
        cost_month,
    })
}

pub fn list_quota_logs(conn: &Connection, limit: i64) -> Result<Vec<QuotaLog>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, tool_key, task_id, COALESCE(input_tokens,0), COALESCE(output_tokens,0),
                    COALESCE(estimated_cost_usd,0.0), COALESCE(request_count,0), COALESCE(recorded_at,'')
             FROM quota_logs ORDER BY id DESC LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], |row| {
            Ok(QuotaLog {
                id: row.get(0)?,
                tool_key: row.get(1)?,
                task_id: row.get(2)?,
                input_tokens: row.get(3)?,
                output_tokens: row.get(4)?,
                estimated_cost_usd: row.get(5)?,
                request_count: row.get(6)?,
                recorded_at: row.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn reset_quota(conn: &Connection, tool_key: Option<&str>) -> Result<(), String> {
    match tool_key {
        Some(k) => conn.execute("DELETE FROM quota_logs WHERE tool_key=?1", params![k]),
        None => conn.execute("DELETE FROM quota_logs", []),
    }
    .map_err(|e| format!("重置额度统计失败: {e}"))?;
    Ok(())
}

pub fn evaluate_quota(
    conn: &Connection,
    tool_key: &str,
    tool: &ToolDef,
) -> Result<QuotaCheck, String> {
    let Some(rule) = &tool.quota else {
        return Ok(QuotaCheck {
            level: "ok".to_string(),
            ratio: 0.0,
            message: "未配置额度限制".to_string(),
        });
    };
    let summary = quota_summary(conn, tool_key)?;
    let (used, limit, label) = match rule.quota_type.as_str() {
        "window_limit" => (
            summary.calls_5h as f64,
            rule.max_requests_per_5h.unwrap_or(0) as f64,
            "近 5 小时调用",
        ),
        "daily_limit" => (
            summary.calls_today as f64,
            rule.max_requests_per_day.unwrap_or(0) as f64,
            "今日调用",
        ),
        "token_billing" => (
            summary.cost_month,
            rule.monthly_budget_usd.unwrap_or(0.0),
            "本月费用 (USD)",
        ),
        _ => (0.0, 0.0, "未知限制"),
    };
    if limit <= 0.0 {
        return Ok(QuotaCheck {
            level: "ok".to_string(),
            ratio: 0.0,
            message: "未设置上限".to_string(),
        });
    }
    let ratio = used / limit;
    let level = if ratio >= 1.0 {
        "exceeded"
    } else if ratio >= rule.warn_threshold {
        "warn"
    } else {
        "ok"
    };
    let message = format!("{label}: {used:.2} / {limit:.2}");
    Ok(QuotaCheck {
        level: level.to_string(),
        ratio,
        message,
    })
}
