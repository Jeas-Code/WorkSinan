use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;
use rusqlite::{Connection, OptionalExtension};

use super::now_string;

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
         PRAGMA foreign_keys=ON;
         PRAGMA busy_timeout=5000;",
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
