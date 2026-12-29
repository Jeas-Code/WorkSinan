use std::path::Path;

use rusqlite::Connection;
use worksinan_lib::db;

fn table_sql(conn: &Connection, table: &str) -> String {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name=?1",
        [table],
        |row| row.get(0),
    )
    .unwrap_or_default()
}

fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    let mut rows = stmt.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let name: String = row.get(1).unwrap();
        if name == column {
            return true;
        }
    }
    false
}

/// 构造一个带 queued 状态的旧版 v0 数据库
fn create_legacy_db(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE tasks (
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
        INSERT INTO tasks (id, title, description, status, auto_run, context_doc_ids, progress)
        VALUES ('legacy-1', '旧版任务', '', 'queued', 0, '[]', 0);
        PRAGMA user_version = 0;
        "#,
    )
    .unwrap();
}

#[test]
fn fresh_database_uses_final_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data").join("work_assistant.db");
    let conn = db::init(&path).unwrap();

    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, db::LATEST_VERSION);

    let tasks_sql = table_sql(&conn, "tasks");
    assert!(
        !tasks_sql.contains("'queued'"),
        "新库不应再包含 queued 状态"
    );
    assert!(has_column(&conn, "tasks", "review_note"));
    assert!(has_column(&conn, "tasks", "reviewed_at"));
    assert!(has_column(&conn, "tasks", "tags"));
    assert!(has_column(&conn, "tasks", "work_dir"));
    assert!(has_column(&conn, "tags", "name"));
    assert!(has_column(&conn, "documents", "body"));
    assert!(has_column(&conn, "quota_logs", "usage_source"));

    // 首次建库不需要备份文件
    let backups = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".bak-"))
        .count();
    assert_eq!(backups, 0);
}

#[test]
fn legacy_database_migrates_queued_tasks_and_creates_backup() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let path = data_dir.join("work_assistant.db");
    create_legacy_db(&path);

    let conn = db::init(&path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, db::LATEST_VERSION);

    let status: String = conn
        .query_row("SELECT status FROM tasks WHERE id='legacy-1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(status, "todo");
    assert!(!table_sql(&conn, "tasks").contains("'queued'"));

    // 迁移前备份应包含原始 queued 数据
    let backups: Vec<_> = std::fs::read_dir(&data_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().contains(".bak-"))
        .collect();
    assert_eq!(backups.len(), 1, "迁移前应生成一份备份");
    let backup_conn = Connection::open(&backups[0]).unwrap();
    let backup_status: String = backup_conn
        .query_row("SELECT status FROM tasks WHERE id='legacy-1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(backup_status, "queued");
}

#[test]
fn failed_migration_rolls_back_and_keeps_version() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let path = data_dir.join("work_assistant.db");
    create_legacy_db(&path);

    // 预先占用 tasks_new 表名，让 v2 重建任务表时失败
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE tasks_new (id TEXT);")
            .unwrap();
    }

    let result = db::init(&path);
    assert!(result.is_err(), "迁移失败时应返回错误");

    let conn = Connection::open(&path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    // v1 已成功提交，v2 失败后应停留在 v1，且 v2 的改动全部回滚
    assert_eq!(version, 1, "失败后版本号必须停留在最后一个成功版本");
    let status: String = conn
        .query_row("SELECT status FROM tasks WHERE id='legacy-1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(status, "queued", "失败后原有数据必须保持不变");
    assert!(
        !has_column(&conn, "tasks", "review_note"),
        "失败后 v2 新增字段也必须回滚"
    );
}

#[test]
fn version_three_creates_document_versions_table() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data").join("work_assistant.db");
    let conn = db::init(&path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, db::LATEST_VERSION);
    assert!(has_column(&conn, "document_versions", "content"));
    assert!(has_column(&conn, "document_versions", "doc_id"));
}

/// v4 给老库补 tags 字段时，已有任务必须拿到空数组而不是 NULL，
/// 否则前端 `task.tags.map(...)` 会直接崩在渲染阶段。
#[test]
fn version_four_adds_task_tags_to_legacy_rows() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let path = data_dir.join("work_assistant.db");
    create_legacy_db(&path);

    let conn = db::init(&path).unwrap();
    assert!(has_column(&conn, "tasks", "tags"));
    assert!(has_column(&conn, "tags", "name"));

    let tags: String = conn
        .query_row(
            "SELECT COALESCE(tags,'[]') FROM tasks WHERE id='legacy-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tags, "[]", "老任务的标签应为空数组");
}

/// v5 给老库补 work_dir 字段时，已有任务应保持未指定目录
#[test]
fn version_five_adds_task_work_dir_to_legacy_rows() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let path = data_dir.join("work_assistant.db");
    create_legacy_db(&path);

    let conn = db::init(&path).unwrap();
    assert!(has_column(&conn, "tasks", "work_dir"));

    let work_dir: Option<String> = conn
        .query_row(
            "SELECT work_dir FROM tasks WHERE id='legacy-1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(work_dir.is_none(), "老任务不应被分配默认工作目录");
}

#[test]
fn v33_preserves_daily_goals_and_existing_meter_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data/work_assistant.db");
    {
        let c = db::init(&path).unwrap();
        c.execute_batch("DROP INDEX goal_budget_totals;
            ALTER TABLE goals DROP COLUMN total_token_budget;
            INSERT INTO goals(id,title,group_id,owner_employee_id,daily_turn_budget,daily_token_budget,turns_date,created_at,updated_at)
            VALUES('old','旧目标','g','o',3,1000,'2026-01-01','2026-01-01','2026-01-01');
            UPDATE goals SET turns_used_today=3,tokens_used_today=1000 WHERE id='old';").unwrap();
        // 此夹具保留新版项目表，只重放被移除的预算迁移。完整旧库升级另由 migrations 模块覆盖。
        c.execute_batch(include_str!("../src/goal_engine/v33.sql"))
            .unwrap();
    }
    let c = db::init(&path).unwrap();
    let old = db::get_goal(&c, "old").unwrap().unwrap();
    assert_eq!(old.total_token_budget, None);
    assert_eq!((old.total_tokens_used, old.total_turns_used), (1000, 3));
    assert_eq!((old.daily_turn_budget, old.daily_token_budget), (3, 1000));
    assert!(!db::consume_goal_turn_budget(&c, "old", "2026-01-01").unwrap());
    assert!(db::consume_goal_turn_budget(&c, "old", "2026-01-02").unwrap());
    assert_eq!(
        db::consume_goal_token_budget(&c, "old", 200, "2026-01-02").unwrap(),
        (200, false)
    );
}
