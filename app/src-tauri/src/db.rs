use std::fs;
use std::path::{Path, PathBuf};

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

/// 任务附件（图片 / 文档 / 任意文件）。
///
/// `rel_path` 是相对工作区根目录的路径（`data/attachments/<任务ID>/<文件名>`），
/// 派发任务时会被写进上下文文件，AI 可直接按绝对路径读取。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: String,
    /// 展示用文件名（可能因为重名被追加序号）
    pub name: String,
    pub rel_path: String,
    pub size: u64,
    /// image / text / binary，前端据此决定预览方式
    pub kind: String,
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
    /// 任务描述里上传的图片与附件
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// 用户指定的本地工作目录：AI 可在其中检索资料，界面也按它分类任务
    pub work_dir: Option<String>,
    /// 任务分类标签（自由文本，规范化后存 JSON 数组）
    pub tags: Vec<String>,
    pub output_dir: Option<String>,
    pub progress: i64,
    pub review_note: Option<String>,
    pub reviewed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRun {
    pub id: i64,
    pub task_id: String,
    pub tool_key: Option<String>,
    pub mode: Option<String>,
    pub pid: Option<i64>,
    pub exit_code: Option<i64>,
    pub log_path: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentHit {
    pub id: String,
    pub doc_type: String,
    pub title: String,
    pub rel_path: String,
    pub tags: String,
    pub summary: String,
    pub updated_at: String,
    pub snippet: String,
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
            attachments: Vec::new(),
            work_dir: None,
            tags: Vec::new(),
            output_dir: None,
            progress: 0,
            review_note: None,
            reviewed_at: None,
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
    pub unknown_logs_month: i64,
    /// 最近一条流水的记录时间，用来判断数据是否过期
    pub last_log_at: Option<String>,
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
    pub usage_source: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaCheck {
    pub level: String,
    pub ratio: f64,
    pub message: String,
}

type Migration = (i64, fn(&Connection) -> Result<(), String>);

const MIGRATIONS: &[Migration] = &[
    (1, migrate_baseline),
    (2, migrate_review_search_usage),
    (3, migrate_document_versions),
    (4, migrate_task_tags),
    (5, migrate_task_work_dir),
    (6, migrate_task_attachments),
];

/// 当前数据库结构版本，新增迁移时同步递增
pub const LATEST_VERSION: i64 = 6;

fn user_version(conn: &Connection) -> Result<i64, String> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("读取数据库版本失败: {e}"))
}

/// 迁移前把数据库复制到 data/ 下的 .bak-时间戳 文件，只保留最近 3 份
fn backup_before_migration(path: &Path) -> Result<PathBuf, String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "work_assistant.db".to_string());
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let backup = parent.join(format!("{file_name}.bak-{stamp}"));
    fs::copy(path, &backup).map_err(|e| {
        format!(
            "迁移前备份数据库失败（{} -> {}）: {e}，已中止迁移以避免数据损坏",
            path.display(),
            backup.display()
        )
    })?;

    let prefix = format!("{file_name}.bak-");
    let mut backups: Vec<PathBuf> = fs::read_dir(parent)
        .map_err(|e| format!("读取数据库目录失败: {e}"))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with(&prefix))
                .unwrap_or(false)
        })
        .collect();
    backups.sort();
    while backups.len() > 3 {
        let oldest = backups.remove(0);
        let _ = fs::remove_file(oldest);
    }
    Ok(backup)
}

pub fn init(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建数据库目录失败: {e}"))?;
    }

    // 只有已有数据且版本落后时才备份，首次建库无需备份
    if path.exists() && fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
        let probe = Connection::open(path).map_err(|e| format!("打开数据库失败: {e}"))?;
        let version = user_version(&probe).unwrap_or(0);
        // 先落盘 WAL，保证备份文件包含最新数据
        let _ = probe.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        drop(probe);
        if version < LATEST_VERSION {
            backup_before_migration(path)?;
        }
    }

    let conn = Connection::open(path).map_err(|e| format!("打开数据库失败: {e}"))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA foreign_keys=ON;",
    )
    .map_err(|e| format!("初始化数据库连接失败: {e}"))?;
    run_migrations(&conn).map_err(|e| {
        append_db_log(path, &format!("[db] 迁移失败: {e}"));
        e
    })?;
    Ok(conn)
}

/// 迁移失败时把原因写入工作区 logs/app.log，便于启动失败后排查
fn append_db_log(db_path: &Path, message: &str) {
    let Some(data_dir) = db_path.parent() else {
        return;
    };
    let Some(root) = data_dir.parent() else {
        return;
    };
    let dir = root.join("logs");
    let _ = fs::create_dir_all(&dir);
    use std::io::Write;
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("app.log"))
    {
        let _ = writeln!(file, "[{}] {}", now_string(), message);
    }
}

fn run_migrations(conn: &Connection) -> Result<(), String> {
    let mut version = user_version(conn)?;
    for (target, migrate) in MIGRATIONS {
        if version >= *target {
            continue;
        }
        // 每个版本的迁移与版本号写入放在同一事务中，失败时整体回滚
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(|e| format!("开启迁移事务失败: {e}"))?;
        let result = migrate(conn).and_then(|_| {
            conn.execute_batch(&format!("PRAGMA user_version = {target};"))
                .map_err(|e| format!("写入数据库版本失败: {e}"))
        });
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT;")
                    .map_err(|e| format!("提交迁移事务失败: {e}"))?;
                version = *target;
            }
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(format!(
                    "数据库迁移到 v{target} 失败，已回滚到迁移前状态: {e}"
                ));
            }
        }
    }
    Ok(())
}

fn migrate_baseline(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS documents (
            id TEXT PRIMARY KEY,
            doc_type TEXT NOT NULL CHECK(doc_type IN ('knowledge','meeting')),
            title TEXT NOT NULL,
            rel_path TEXT NOT NULL UNIQUE,
            tags TEXT DEFAULT '',
            summary TEXT DEFAULT '',
            body TEXT DEFAULT '',
            updated_at DATETIME
        );
        CREATE TABLE IF NOT EXISTS tasks (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            description TEXT DEFAULT '',
            status TEXT NOT NULL DEFAULT 'todo'
                CHECK(status IN ('todo','running','waiting_review','done','failed')),
            assigned_tool TEXT,
            auto_run INTEGER DEFAULT 0,
            context_doc_ids TEXT DEFAULT '[]',
            output_dir TEXT,
            progress INTEGER DEFAULT 0,
            review_note TEXT,
            reviewed_at DATETIME,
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
            usage_source TEXT DEFAULT '',
            recorded_at DATETIME
        );
        CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
        CREATE INDEX IF NOT EXISTS idx_runs_task ON task_runs(task_id);
        CREATE INDEX IF NOT EXISTS idx_quota_tool_time ON quota_logs(tool_key, recorded_at);
        "#,
    )
    .map_err(|e| format!("建表失败: {e}"))
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| e.to_string())?;
    let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let name: String = row.get(1).map_err(|e| e.to_string())?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    decl: &str,
) -> Result<(), String> {
    if column_exists(conn, table, column)? {
        return Ok(());
    }
    conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))
        .map_err(|e| format!("为 {table} 添加字段 {column} 失败: {e}"))
}

fn migrate_review_search_usage(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "review_note", "TEXT")?;
    add_column_if_missing(conn, "tasks", "reviewed_at", "DATETIME")?;
    add_column_if_missing(conn, "documents", "body", "TEXT DEFAULT ''")?;
    add_column_if_missing(conn, "quota_logs", "usage_source", "TEXT DEFAULT ''")?;

    // 清理 queued 死状态：重建 tasks 表以移除 CHECK 约束中的 queued
    let legacy_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='tasks'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if legacy_sql
        .map(|sql| sql.contains("'queued'"))
        .unwrap_or(false)
    {
        conn.execute_batch(
            r#"
            UPDATE tasks SET status='todo' WHERE status='queued';
            CREATE TABLE tasks_new (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                description TEXT DEFAULT '',
                status TEXT NOT NULL DEFAULT 'todo'
                    CHECK(status IN ('todo','running','waiting_review','done','failed')),
                assigned_tool TEXT,
                auto_run INTEGER DEFAULT 0,
                context_doc_ids TEXT DEFAULT '[]',
                output_dir TEXT,
                progress INTEGER DEFAULT 0,
                review_note TEXT,
                reviewed_at DATETIME,
                created_at DATETIME,
                updated_at DATETIME
            );
            INSERT INTO tasks_new (
                id, title, description, status, assigned_tool, auto_run,
                context_doc_ids, output_dir, progress, review_note, reviewed_at,
                created_at, updated_at
            )
            SELECT
                id, title, COALESCE(description,''), status, assigned_tool, COALESCE(auto_run,0),
                COALESCE(context_doc_ids,'[]'), output_dir, COALESCE(progress,0), review_note, reviewed_at,
                created_at, updated_at
            FROM tasks;
            DROP TABLE tasks;
            ALTER TABLE tasks_new RENAME TO tasks;
            CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
            "#,
        )
        .map_err(|e| format!("迁移任务状态失败: {e}"))?;
    }
    Ok(())
}

/// v3：文档版本历史表 + 任务搜索索引
fn migrate_document_versions(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS document_versions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            doc_id TEXT NOT NULL,
            rel_path TEXT NOT NULL,
            content TEXT NOT NULL,
            created_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_doc_versions_doc ON document_versions(doc_id, id DESC);
        CREATE INDEX IF NOT EXISTS idx_tasks_created ON tasks(created_at DESC);
        "#,
    )
    .map_err(|e| format!("创建文档版本表失败: {e}"))
}

/// v4：任务分类标签（tasks.tags 存 JSON 数组 + tags 注册表）
fn migrate_task_tags(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "tags", "TEXT DEFAULT '[]'")?;
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS tags (
            name TEXT PRIMARY KEY,
            created_at DATETIME
        );
        "#,
    )
    .map_err(|e| format!("创建标签表失败: {e}"))
}

/// v5：任务关联本地工作目录，用于按目录分类展示与给 AI 注入检索范围
fn migrate_task_work_dir(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "work_dir", "TEXT")?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_tasks_work_dir ON tasks(work_dir);")
        .map_err(|e| format!("创建任务工作目录索引失败: {e}"))
}

/// v6：任务附件清单（JSON 数组，文件本体存放在 data/attachments/<任务ID>/ 下）
fn migrate_task_attachments(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "attachments", "TEXT DEFAULT '[]'")
}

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

// -------------------------------------------------------------------- tasks

const TASK_COLUMNS: &str = "id, title, COALESCE(description,''), status, assigned_tool, auto_run, COALESCE(context_doc_ids,'[]'), output_dir, progress, review_note, reviewed_at, COALESCE(created_at,''), COALESCE(updated_at,''), COALESCE(tags,'[]'), work_dir, COALESCE(attachments,'[]')";

fn task_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    let ctx: String = row.get(6)?;
    let tags: String = row.get(13)?;
    let attachments: String = row.get(15)?;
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
        review_note: row.get(9)?,
        reviewed_at: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        work_dir: row.get(14)?,
        attachments: serde_json::from_str(&attachments).unwrap_or_default(),
    })
}

pub fn insert_task(conn: &Connection, task: &Task) -> Result<(), String> {
    conn.execute(
        "INSERT INTO tasks (id, title, description, status, assigned_tool, auto_run, context_doc_ids, output_dir, progress, review_note, reviewed_at, created_at, updated_at, tags, work_dir, attachments)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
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
            task.review_note,
            task.reviewed_at,
            task.created_at,
            task.updated_at,
            tags_to_json(&task.tags),
            task.work_dir,
            attachments_to_json(&task.attachments)
        ],
    )
    .map_err(|e| format!("创建任务失败: {e}"))?;
    Ok(())
}

pub fn update_task(conn: &Connection, task: &Task) -> Result<(), String> {
    // 编辑任务等于换了一版需求，上一轮的审核结论（通过/驳回）不再成立，一并清空。
    // 之前这里不碰 review_note，导致被驳回的任务改完仍挂着旧的驳回原因。
    conn.execute(
        "UPDATE tasks SET title=?1, description=?2, assigned_tool=?3, auto_run=?4, context_doc_ids=?5, updated_at=?6, tags=?7, work_dir=?9, review_note=NULL, reviewed_at=NULL, attachments=?10 WHERE id=?8",
        params![
            task.title,
            task.description,
            task.assigned_tool,
            if task.auto_run { 1 } else { 0 },
            serde_json::to_string(&task.context_doc_ids).unwrap_or_else(|_| "[]".to_string()),
            now_string(),
            tags_to_json(&task.tags),
            task.id,
            task.work_dir,
            attachments_to_json(&task.attachments)
        ],
    )
    .map_err(|e| format!("更新任务失败: {e}"))?;
    Ok(())
}

/// 只写附件清单：附件可能在表单落库前后被单独增删，避免整条任务被旧快照覆盖
pub fn set_task_attachments(
    conn: &Connection,
    id: &str,
    attachments: &[Attachment],
) -> Result<(), String> {
    conn.execute(
        "UPDATE tasks SET attachments=?1, updated_at=?2 WHERE id=?3",
        params![attachments_to_json(attachments), now_string(), id],
    )
    .map_err(|e| format!("更新任务附件失败: {e}"))?;
    Ok(())
}

fn attachments_to_json(items: &[Attachment]) -> String {
    serde_json::to_string(items).unwrap_or_else(|_| "[]".to_string())
}

pub fn apply_review(conn: &Connection, id: &str, approved: bool, note: &str) -> Result<(), String> {
    let now = now_string();
    if approved {
        conn.execute(
            "UPDATE tasks SET status='done', progress=100, review_note=?1, reviewed_at=?2, updated_at=?2 WHERE id=?3",
            params![note, now, id],
        )
    } else {
        conn.execute(
            "UPDATE tasks SET status='todo', progress=0, review_note=?1, reviewed_at=?2, updated_at=?2 WHERE id=?3",
            params![note, now, id],
        )
    }
    .map_err(|e| format!("审核任务失败: {e}"))?;
    Ok(())
}

pub fn pending_tasks(conn: &Connection, limit: i64) -> Result<Vec<Task>, String> {
    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks WHERE status = 'todo' ORDER BY created_at ASC LIMIT ?1"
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

/// MCP 领取任务：带状态条件的原子更新，返回受影响行数，0 表示领取失败
pub fn claim_task_for_mcp(conn: &Connection, id: &str, output_dir: &str) -> Result<usize, String> {
    conn.execute(
        "UPDATE tasks SET status='running', assigned_tool='mcp', output_dir=?1, progress=5, updated_at=?2
         WHERE id=?3 AND status='todo'",
        params![output_dir, now_string(), id],
    )
    .map_err(|e| format!("领取任务失败: {e}"))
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

pub fn list_task_runs(conn: &Connection, task_id: &str) -> Result<Vec<TaskRun>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, task_id, tool_key, mode, pid, exit_code, log_path, started_at, finished_at
             FROM task_runs WHERE task_id=?1 ORDER BY id DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![task_id], |row| {
            Ok(TaskRun {
                id: row.get(0)?,
                task_id: row.get(1)?,
                tool_key: row.get(2)?,
                mode: row.get(3)?,
                pid: row.get(4)?,
                exit_code: row.get(5)?,
                log_path: row.get(6)?,
                started_at: row.get(7)?,
                finished_at: row.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 外部执行来源（桌面 AI / MCP 客户端）遗留的进行中记录。
/// 这类执行不依赖应用进程，应用重启时任务很可能仍在 AI 应用里跑。
#[derive(Debug, Clone)]
pub struct ExternalRun {
    pub task_id: String,
    pub tool_key: String,
    pub mode: String,
    pub output_dir: Option<String>,
}

/// 应用启动或切换工作区时，把上次异常退出遗留的本地执行任务复位。
///
/// 只复位本应用自己拉起的 CLI 执行：桌面 AI 与 MCP 客户端在应用退出后仍可能
/// 继续执行，把它们标成失败会与实际状态不符，还会关闭 run 记录导致 claimToken
/// 失效，AI 后续无法回传进度或提交完成。外部执行保留 running，由调用方接管。
pub fn reset_interrupted_tasks(conn: &Connection) -> Result<usize, String> {
    let now = now_string();
    // 先收尾失效的执行记录：CLI 是本应用的子进程，随应用退出而中断；
    // 非 running 任务上遗留的记录（含已结束任务的桌面 / MCP 记录）也一并关闭。
    conn.execute(
        "UPDATE task_runs SET exit_code=-1, finished_at=?1
         WHERE finished_at IS NULL
           AND (mode='cli' OR task_id NOT IN (SELECT id FROM tasks WHERE status='running'))",
        params![now],
    )
    .map_err(|e| format!("复位中断执行记录失败: {e}"))?;
    // 仍有未结束的外部执行记录时保留 running，其余复位为失败
    let changed = conn
        .execute(
            "UPDATE tasks SET status='failed', progress=0, updated_at=?1
             WHERE status='running'
               AND NOT EXISTS (
                 SELECT 1 FROM task_runs r
                 WHERE r.task_id=tasks.id AND r.finished_at IS NULL
                   AND r.mode IN ('desktop','mcp')
               )",
            params![now],
        )
        .map_err(|e| format!("复位中断任务失败: {e}"))?;
    Ok(changed)
}

/// 列出仍在外部执行中的任务，供应用启动后重新接管占位与产物监听
pub fn list_external_runs(conn: &Connection) -> Result<Vec<ExternalRun>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT t.id, COALESCE(r.tool_key, t.assigned_tool, 'mcp'), r.mode, t.output_dir
             FROM tasks t JOIN task_runs r ON r.task_id=t.id
             WHERE t.status='running' AND r.finished_at IS NULL
               AND r.mode IN ('desktop','mcp')
             ORDER BY r.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ExternalRun {
                task_id: row.get(0)?,
                tool_key: row.get(1)?,
                mode: row.get(2)?,
                output_dir: row.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

// -------------------------------------------------------------------- quota

#[allow(clippy::too_many_arguments)]
pub fn add_quota_log(
    conn: &Connection,
    tool_key: &str,
    task_id: Option<&str>,
    input_tokens: i64,
    output_tokens: i64,
    estimated_cost_usd: f64,
    request_count: i64,
    usage_source: &str,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO quota_logs (tool_key, task_id, input_tokens, output_tokens, estimated_cost_usd, request_count, usage_source, recorded_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            tool_key,
            task_id,
            input_tokens,
            output_tokens,
            estimated_cost_usd,
            request_count,
            usage_source,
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
    let unknown_logs_month: i64 = conn
        .query_row(
            // 升级前的历史流水没有 usage_source（空串），同样属于「未取到用量」
            "SELECT COUNT(*) FROM quota_logs WHERE tool_key=?1 AND recorded_at LIKE ?2
               AND COALESCE(usage_source,'') IN ('unavailable','')",
            params![tool_key, format!("{month}%")],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let last_log_at: Option<String> = conn
        .query_row(
            "SELECT MAX(recorded_at) FROM quota_logs WHERE tool_key=?1",
            params![tool_key],
            |r| r.get(0),
        )
        .unwrap_or(None);

    Ok(QuotaSummary {
        calls_5h,
        calls_today,
        calls_month,
        input_tokens_month,
        output_tokens_month,
        cost_month,
        unknown_logs_month,
        last_log_at,
    })
}

/// 该任务是否已经写过额度流水（桌面任务派发时写过一条，
/// MCP 提交完成时不能再重复写，否则调用次数翻倍）。
pub fn has_quota_log_for_task(conn: &Connection, task_id: &str) -> Result<bool, String> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM quota_logs WHERE task_id=?1",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(count > 0)
}

pub fn list_quota_logs(conn: &Connection, limit: i64) -> Result<Vec<QuotaLog>, String> {
    let mut stmt = conn
        .prepare(
            // 历史版本在桌面任务完成时还会补写一条 tool_key='mcp' 的流水，
            // 与派发时的真实工具流水重复。这里隐藏同一任务下多余的 mcp 记录，
            // 纯 MCP 任务（没有其他工具流水）仍然保留。
            "SELECT id, tool_key, task_id, COALESCE(input_tokens,0), COALESCE(output_tokens,0),
                    COALESCE(estimated_cost_usd,0.0), COALESCE(request_count,0), COALESCE(usage_source,''), COALESCE(recorded_at,'')
             FROM quota_logs q
             WHERE NOT (
                 q.tool_key='mcp' AND q.task_id IS NOT NULL AND EXISTS (
                     SELECT 1 FROM quota_logs other
                     WHERE other.task_id=q.task_id AND other.tool_key<>'mcp'
                 )
             )
             ORDER BY id DESC LIMIT ?1",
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
                usage_source: row.get(7)?,
                recorded_at: row.get(8)?,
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
    let (used, limit, label, is_money) = match rule.quota_type.as_str() {
        "window_limit" => (
            summary.calls_5h as f64,
            rule.max_requests_per_5h.unwrap_or(0) as f64,
            "近 5 小时调用",
            false,
        ),
        "daily_limit" => (
            summary.calls_today as f64,
            rule.max_requests_per_day.unwrap_or(0) as f64,
            "今日调用",
            false,
        ),
        "token_billing" => (
            summary.cost_month,
            rule.monthly_budget_usd.unwrap_or(0.0),
            "本月费用",
            true,
        ),
        _ => (0.0, 0.0, "未知限制", false),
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
    // 请求数是整数，费用保留两位；统一用中文冒号，避免出现 "0.00 / 50.00" 的误导
    let message = if is_money {
        format!("{label}：${used:.2} / ${limit:.2}")
    } else {
        format!(
            "{label}：{} / {}",
            used.round() as i64,
            limit.round() as i64
        )
    };
    Ok(QuotaCheck {
        level: level.to_string(),
        ratio,
        message,
    })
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

// ----------------------------------------------------------------- 任务分页

/// 任务分页结果：`total` 是过滤后的总数，界面据此提示「还有更多」；
/// `statusCounts` 不受关键词影响，供状态标签展示真实的全量计数。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPage {
    pub items: Vec<Task>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
    pub status_counts: StatusCounts,
    /// 全量工作目录分布，供界面按目录分类筛选
    pub work_dirs: Vec<WorkDirCount>,
}

/// 本地工作目录及其任务数；`path` 为 None 表示未指定目录
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkDirCount {
    pub path: Option<String>,
    pub count: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusCounts {
    pub all: i64,
    pub todo: i64,
    pub running: i64,
    pub waiting_review: i64,
    /// 仅统计 `done`。失败是独立结局，不能并进已完成，否则用户会以为失败的活干完了。
    pub closed: i64,
    /// 仅统计 `failed`，单独一个标签，便于快速捞出需要重跑的任务。
    pub failed: i64,
}

/// 全量状态计数：标签上的数字必须是全库真实值，
/// 不能只统计当前已加载的那一页，否则用户会以为任务丢了。
pub fn task_status_counts(conn: &Connection) -> Result<StatusCounts, String> {
    let mut counts = StatusCounts::default();
    let mut stmt = conn
        .prepare("SELECT status, COUNT(*) FROM tasks GROUP BY status")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (status, count) = row.map_err(|e| e.to_string())?;
        counts.all += count;
        // 逐个状态显式匹配：新增状态时不会被兜底分支悄悄算进「已完成」
        match status.as_str() {
            "todo" => counts.todo += count,
            "running" => counts.running += count,
            "waiting_review" => counts.waiting_review += count,
            "failed" => counts.failed += count,
            "done" => counts.closed += count,
            // 历史库里可能残留未知状态，归入已结束以保证 all == 各项之和
            _ => counts.closed += count,
        }
    }
    Ok(counts)
}

/// 单次最多返回的任务数，防止误传超大 limit 卡住界面
pub const TASK_PAGE_MAX: i64 = 500;

/// 工作目录筛选的哨兵值：只看未指定目录的任务
pub const WORK_DIR_UNASSIGNED: &str = "__none__";

/// 全量工作目录分布，按任务数倒序；未指定目录的任务合并为一条（path = None）
pub fn task_work_dir_counts(conn: &Connection) -> Result<Vec<WorkDirCount>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT work_dir, COUNT(*) FROM tasks
             GROUP BY work_dir
             ORDER BY COUNT(*) DESC, work_dir ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            let path: Option<String> = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((path, count))
        })
        .map_err(|e| e.to_string())?;

    let mut assigned = Vec::new();
    let mut unassigned = 0i64;
    for row in rows {
        let (path, count) = row.map_err(|e| e.to_string())?;
        match path {
            Some(p) if !p.trim().is_empty() => assigned.push(WorkDirCount {
                path: Some(p),
                count,
            }),
            _ => unassigned += count,
        }
    }
    if unassigned > 0 {
        assigned.push(WorkDirCount {
            path: None,
            count: unassigned,
        });
    }
    Ok(assigned)
}

/// 分页 + 关键词 + 状态 + 工作目录过滤的任务列表。
/// 关键词命中标题、描述、工具 key；`status = "closed"` 只表示已完成（`done`），
/// 失败的任务用 `status = "failed"` 单独筛选；
/// `work_dir = "__none__"` 表示只看未指定目录的任务。
pub fn search_tasks(
    conn: &Connection,
    keyword: Option<&str>,
    status: Option<&str>,
    work_dir: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<TaskPage, String> {
    let limit = limit.clamp(1, TASK_PAGE_MAX);
    let offset = offset.max(0);
    let kw = keyword.unwrap_or("").trim();
    let pattern = if kw.is_empty() {
        None
    } else {
        let escaped = kw
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        Some(format!("%{escaped}%"))
    };
    let work_dir = work_dir.map(str::trim).filter(|s| !s.is_empty());

    const WHERE_CLAUSE: &str = "
        WHERE (?1 IS NULL
               OR (?1 = 'closed' AND status = 'done')
               OR status = ?1)
          AND (?2 IS NULL
               OR title LIKE ?2 ESCAPE '\\'
               OR COALESCE(description,'') LIKE ?2 ESCAPE '\\'
               OR COALESCE(assigned_tool,'') LIKE ?2 ESCAPE '\\')
          AND (?3 IS NULL
               OR (?3 = '__none__' AND (work_dir IS NULL OR work_dir = ''))
               OR work_dir = ?3)";

    let total: i64 = conn
        .query_row(
            &format!("SELECT COUNT(*) FROM tasks {WHERE_CLAUSE}"),
            params![status, pattern, work_dir],
            |row| row.get(0),
        )
        .map_err(|e| format!("统计任务失败: {e}"))?;

    let sql = format!(
        "SELECT {TASK_COLUMNS} FROM tasks {WHERE_CLAUSE} ORDER BY created_at DESC, rowid DESC LIMIT ?4 OFFSET ?5"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(
            params![status, pattern, work_dir, limit, offset],
            task_from_row,
        )
        .map_err(|e| e.to_string())?;
    let items = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let status_counts = task_status_counts(conn)?;
    let work_dirs = task_work_dir_counts(conn)?;

    Ok(TaskPage {
        items,
        total,
        limit,
        offset,
        status_counts,
        work_dirs,
    })
}

// ---------------------------------------------------------------- 任务标签

/// 单个标签名的最大字符数
pub const TAG_MAX_LEN: usize = 16;
/// 单个任务最多可挂的标签数
pub const TASK_TAG_MAX: usize = 6;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagInfo {
    pub name: String,
    /// 当前挂在该标签下的任务数（含未完成的）
    pub task_count: i64,
}

fn parse_tag_list(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

fn tags_to_json(tags: &[String]) -> String {
    serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string())
}

/// 规范化单个标签名：去空白、去掉手误输入的 `#` 前缀、限制长度
pub fn normalize_tag(raw: &str) -> Result<String, String> {
    let name = raw.trim().trim_start_matches('#').trim().to_string();
    if name.is_empty() {
        return Err("标签名不能为空".to_string());
    }
    if name.chars().count() > TAG_MAX_LEN {
        return Err(format!("标签「{name}」超过 {TAG_MAX_LEN} 个字符"));
    }
    if name.chars().any(char::is_control) {
        return Err("标签名不能包含控制字符".to_string());
    }
    Ok(name)
}

/// 规范化任务上的标签集合：逐个规范化、去重、限制数量
pub fn normalize_tags(raw: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        if item.trim().is_empty() {
            continue;
        }
        let name = normalize_tag(item)?;
        if out.iter().any(|existing| existing == &name) {
            continue;
        }
        if out.len() >= TASK_TAG_MAX {
            return Err(format!("单个任务最多挂 {TASK_TAG_MAX} 个标签"));
        }
        out.push(name);
    }
    Ok(out)
}

/// 列出全部标签：注册表里的标签 + 历史任务上出现过的标签，按使用量倒序
pub fn list_tags(conn: &Connection) -> Result<Vec<TagInfo>, String> {
    let mut counts: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT name FROM tags")
            .map_err(|e| e.to_string())?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for name in names {
            counts.entry(name.map_err(|e| e.to_string())?).or_insert(0);
        }
    }
    {
        let mut stmt = conn
            .prepare("SELECT COALESCE(tags,'[]') FROM tasks")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for raw in rows {
            for tag in parse_tag_list(&raw.map_err(|e| e.to_string())?) {
                *counts.entry(tag).or_insert(0) += 1;
            }
        }
    }
    let mut items: Vec<TagInfo> = counts
        .into_iter()
        .map(|(name, task_count)| TagInfo { name, task_count })
        .collect();
    // 常用标签排前面，同数量按名称排序，保证列表顺序稳定
    items.sort_by(|a, b| b.task_count.cmp(&a.task_count).then(a.name.cmp(&b.name)));
    Ok(items)
}

/// 新建标签。同名标签已存在时直接返回已有记录，方便表单里反复输入。
pub fn create_tag(conn: &Connection, raw: &str) -> Result<TagInfo, String> {
    let name = normalize_tag(raw)?;
    conn.execute(
        "INSERT OR IGNORE INTO tags (name, created_at) VALUES (?1, ?2)",
        params![name, now_string()],
    )
    .map_err(|e| format!("创建标签失败: {e}"))?;
    let task_count = count_tasks_with_tag(conn, &name)?;
    Ok(TagInfo { name, task_count })
}

fn count_tasks_with_tag(conn: &Connection, name: &str) -> Result<i64, String> {
    let mut stmt = conn
        .prepare("SELECT COALESCE(tags,'[]') FROM tasks")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    let mut count = 0;
    for raw in rows {
        if parse_tag_list(&raw.map_err(|e| e.to_string())?)
            .iter()
            .any(|tag| tag == name)
        {
            count += 1;
        }
    }
    Ok(count)
}

/// 删除标签：同时从所有任务的标签数组中移除，返回受影响的任务数
pub fn delete_tag(conn: &Connection, raw: &str) -> Result<i64, String> {
    let name = normalize_tag(raw)?;
    conn.execute_batch("BEGIN IMMEDIATE;")
        .map_err(|e| format!("开启事务失败: {e}"))?;
    let result = (|| -> Result<i64, String> {
        conn.execute("DELETE FROM tags WHERE name = ?1", params![name])
            .map_err(|e| format!("删除标签失败: {e}"))?;
        let rows: Vec<(String, String)> = {
            let mut stmt = conn
                .prepare("SELECT id, COALESCE(tags,'[]') FROM tasks")
                .map_err(|e| e.to_string())?;
            let mapped = stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(|e| e.to_string())?;
            mapped
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        let now = now_string();
        let mut touched = 0i64;
        for (id, raw_tags) in rows {
            let mut tags = parse_tag_list(&raw_tags);
            if !tags.iter().any(|tag| tag == &name) {
                continue;
            }
            tags.retain(|tag| tag != &name);
            conn.execute(
                "UPDATE tasks SET tags = ?1, updated_at = ?2 WHERE id = ?3",
                params![tags_to_json(&tags), now, id],
            )
            .map_err(|e| format!("更新任务标签失败: {e}"))?;
            touched += 1;
        }
        Ok(touched)
    })();
    match result {
        Ok(touched) => {
            conn.execute_batch("COMMIT;")
                .map_err(|e| format!("提交事务失败: {e}"))?;
            Ok(touched)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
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
