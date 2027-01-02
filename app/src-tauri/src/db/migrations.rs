use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;
use rusqlite::{Connection, OptionalExtension};

use crate::logging;

type Migration = (i64, fn(&Connection) -> Result<(), String>);

const MIGRATIONS: &[Migration] = &[
    (1, migrate_baseline),
    (2, migrate_review_search_usage),
    (3, migrate_document_versions),
    (4, migrate_task_tags),
    (5, migrate_task_work_dir),
    (6, migrate_task_attachments),
    (7, migrate_documents_fts),
    (8, migrate_task_autonomy),
    (9, migrate_triggers_and_clarification),
    (10, migrate_trigger_context_docs),
    (11, migrate_self_evolution),
    (12, migrate_embeddings_and_playbooks),
    (13, migrate_digital_employees_and_chat),
    (14, migrate_chat_group_context_limit),
    (15, migrate_watch_folders),
    (16, migrate_chat_message_attachments),
    (17, migrate_trigger_playbook),
    (18, migrate_trigger_employee),
    (19, migrate_doc_embedding_chunks),
    (20, migrate_quick_chat_sessions),
    (21, migrate_employee_profile),
    (22, migrate_goals),
    (23, migrate_task_rework_guardrail),
    (24, migrate_fact_governance),
    (25, migrate_goal_milestones_and_events),
    (26, migrate_goal_quality_loop),
    (27, |c| {
        c.execute_batch(include_str!("../goal_engine/v27.sql"))
            .map_err(|e| e.to_string())
    }),
    (28, |c| {
        c.execute_batch(include_str!("../goal_engine/v28.sql"))
            .map_err(|e| e.to_string())
    }),
    (29, |c| {
        c.execute_batch(include_str!("../goal_engine/v29.sql"))
            .map_err(|e| e.to_string())
    }),
    (30, |c| {
        c.execute_batch(include_str!("../goal_engine/v30.sql"))
            .map_err(|e| e.to_string())
    }),
    (31, |c| {
        c.execute_batch(include_str!("../goal_engine/v31.sql"))
            .map_err(|e| e.to_string())
    }),
    (32, |c| {
        c.execute_batch(include_str!("../goal_engine/v32.sql"))
            .map_err(|e| e.to_string())
    }),
    (33, |c| {
        c.execute_batch(include_str!("../goal_engine/v33.sql"))
            .map_err(|e| e.to_string())
    }),
    (34, |c| {
        c.execute_batch(include_str!("v34.sql"))
            .map_err(|e| e.to_string())
    }),
    (35, |c| {
        c.execute_batch(include_str!("v35.sql"))
            .map_err(|e| e.to_string())
    }),
    (36, |c| {
        c.execute_batch(include_str!("v36.sql"))
            .map_err(|e| e.to_string())
    }),
    (37, |c| {
        c.execute_batch(include_str!("v37.sql"))
            .map_err(|e| e.to_string())
    }),
    (38, |c| {
        c.execute_batch(include_str!("v38.sql"))
            .map_err(|e| e.to_string())
    }),
    (39, |c| {
        c.execute_batch(include_str!("v39.sql"))
            .map_err(|e| e.to_string())
    }),
    (40, |c| {
        c.execute_batch(include_str!("v40.sql"))
            .map_err(|e| e.to_string())
    }),
    (41, |c| {
        c.execute_batch(include_str!("v41.sql"))
            .map_err(|e| e.to_string())
    }),
    (42, |c| {
        c.execute_batch(include_str!("v42.sql"))
            .map_err(|e| e.to_string())
    }),
];

/// 当前数据库结构版本，新增迁移时同步递增
pub const LATEST_VERSION: i64 = 42;

fn user_version(conn: &Connection) -> Result<i64, String> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("读取数据库版本失败: {e}"))
}

/// 迁移前把数据库复制到 data/ 下的 .bak-时间戳 文件，只保留最近 3 份
fn backup_before_migration(source: &Connection, path: &Path) -> Result<PathBuf, String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "work_assistant.db".to_string());
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%f").to_string();
    let backup = parent.join(format!("{file_name}.bak-{stamp}"));
    source
        .backup(rusqlite::DatabaseName::Main, &backup, None)
        .map_err(|e| {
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
        let version = user_version(&probe)?;
        if version > LATEST_VERSION {
            return Err(format!(
                "工作区数据库 v{version} 高于当前程序支持的 v{LATEST_VERSION}，请使用兼容版本"
            ));
        }
        if version < LATEST_VERSION {
            // 在线备份包含 WAL 中已提交的数据，不能仅复制主文件。
            backup_before_migration(&probe, path)?;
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
    logging::append_app_log(root, message);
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
                    "数据库迁移到 v{target} 失败，已回滚本次变更，当前版本 v{version}: {e}"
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

/// v7：知识库与会议纪要 FTS5 全文检索表，并回填历史文档索引
fn migrate_documents_fts(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE VIRTUAL TABLE IF NOT EXISTS documents_fts USING fts5(
            doc_id UNINDEXED,
            title,
            tags,
            summary,
            body,
            tokenize = 'unicode61 remove_diacritics 2'
        );
        "#,
    )
    .map_err(|e| format!("创建文档 FTS5 索引表失败: {e}"))?;

    let existing_docs: Vec<(String, String, String, String, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, title, COALESCE(tags,''), COALESCE(summary,''), COALESCE(body,'')
                 FROM documents",
            )
            .map_err(|e| format!("读取待回填文档失败: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(|e| format!("遍历待回填文档失败: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("读取历史文档失败: {e}"))?
    };

    for (id, title, tags, summary, body) in existing_docs {
        super::documents::sync_document_fts(conn, &id, &title, &tags, &summary, &body)?;
    }
    Ok(())
}

/// v8：任务自治闭环字段（优先级、前置依赖链、自动验收命令、自动通过、自愈重试次数）
fn migrate_task_autonomy(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "priority", "INTEGER NOT NULL DEFAULT 0")?;
    add_column_if_missing(conn, "tasks", "depends_on", "TEXT NOT NULL DEFAULT '[]'")?;
    add_column_if_missing(conn, "tasks", "verify_cmd", "TEXT")?;
    add_column_if_missing(conn, "tasks", "auto_approve", "INTEGER NOT NULL DEFAULT 0")?;
    add_column_if_missing(conn, "tasks", "max_retries", "INTEGER NOT NULL DEFAULT 0")?;
    add_column_if_missing(conn, "tasks", "retry_count", "INTEGER NOT NULL DEFAULT 0")?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_tasks_priority_created ON tasks(status, priority DESC, created_at ASC);",
    )
    .map_err(|e| format!("创建任务优先级索引失败: {e}"))
}

/// v9：定时触发器表（triggers）与任务人机澄清字段（clarification_question / clarification_answer）
fn migrate_triggers_and_clarification(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "clarification_question", "TEXT")?;
    add_column_if_missing(conn, "tasks", "clarification_answer", "TEXT")?;
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS triggers (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1,
            schedule_kind TEXT NOT NULL DEFAULT 'daily',
            schedule_value TEXT NOT NULL DEFAULT '09:00',
            task_title TEXT NOT NULL,
            task_description TEXT DEFAULT '',
            assigned_tool TEXT,
            work_dir TEXT,
            verify_cmd TEXT,
            auto_run INTEGER NOT NULL DEFAULT 1,
            auto_approve INTEGER NOT NULL DEFAULT 0,
            max_retries INTEGER NOT NULL DEFAULT 1,
            priority INTEGER NOT NULL DEFAULT 0,
            tags TEXT DEFAULT '[]',
            last_run_at DATETIME,
            next_run_at DATETIME,
            created_at DATETIME,
            updated_at DATETIME
        );
        CREATE INDEX IF NOT EXISTS idx_triggers_due ON triggers(enabled, next_run_at);
        "#,
    )
    .map_err(|e| format!("创建定时触发器表失败: {e}"))
}

/// v10：定时触发器支持绑定关联知识库 / 会议文档 ID 清单
fn migrate_trigger_context_docs(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "triggers", "context_doc_ids", "TEXT DEFAULT '[]'")
}

/// v11：自我进化闭环三表（分层记忆 memory_items、主动建议 proactive_insights、复盘游标 reflection_runs）
fn migrate_self_evolution(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS memory_items (
            id TEXT PRIMARY KEY,
            scope TEXT NOT NULL DEFAULT 'workflow'
                CHECK(scope IN ('user_profile','project','workflow','tool_routing')),
            scope_key TEXT NOT NULL DEFAULT '',
            category TEXT NOT NULL DEFAULT '经验',
            content TEXT NOT NULL,
            evidence_refs TEXT NOT NULL DEFAULT '[]',
            confidence REAL NOT NULL DEFAULT 0.7,
            hit_count INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'active'
                CHECK(status IN ('active','pending_confirm','archived')),
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_memory_items_scope
            ON memory_items(scope, scope_key, status);
        CREATE INDEX IF NOT EXISTS idx_memory_items_status
            ON memory_items(status, updated_at DESC);

        CREATE TABLE IF NOT EXISTS proactive_insights (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL DEFAULT 'task_optimize',
            severity TEXT NOT NULL DEFAULT 'info'
                CHECK(severity IN ('info','warn','high')),
            title TEXT NOT NULL,
            rationale TEXT NOT NULL DEFAULT '',
            evidence_json TEXT NOT NULL DEFAULT '[]',
            action_type TEXT NOT NULL DEFAULT 'none',
            action_payload TEXT NOT NULL DEFAULT '{}',
            fingerprint TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'new'
                CHECK(status IN ('new','accepted','dismissed','snoozed')),
            user_feedback TEXT,
            created_at DATETIME NOT NULL,
            resolved_at DATETIME
        );
        CREATE INDEX IF NOT EXISTS idx_insights_status
            ON proactive_insights(status, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_insights_fingerprint
            ON proactive_insights(fingerprint, created_at DESC);

        CREATE TABLE IF NOT EXISTS reflection_runs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL,
            cursor_at DATETIME NOT NULL,
            tokens_used INTEGER NOT NULL DEFAULT 0,
            insights_created INTEGER NOT NULL DEFAULT 0,
            memories_updated INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'done',
            summary TEXT NOT NULL DEFAULT '',
            created_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_reflection_runs_kind
            ON reflection_runs(kind, id DESC);
        "#,
    )
    .map_err(|e| format!("创建自我进化表失败: {e}"))
}

/// v12：云端语义向量缓存表（doc_embeddings）与自定义 Playbook 模板表（custom_playbooks）
fn migrate_embeddings_and_playbooks(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS doc_embeddings (
            doc_id TEXT PRIMARY KEY,
            model TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            vector_blob BLOB NOT NULL,
            dims INTEGER NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_doc_embeddings_model
            ON doc_embeddings(model);

        CREATE TABLE IF NOT EXISTS custom_playbooks (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            steps_json TEXT NOT NULL DEFAULT '[]',
            tags TEXT NOT NULL DEFAULT '[]',
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        "#,
    )
    .map_err(|e| format!("创建向量与自定义 Playbook 表失败: {e}"))
}

/// v13：数字员工表（digital_employees）、聊天群组表（chat_groups）、群聊消息表（chat_messages）
/// 以及 tasks 表的数字员工与群聊来源扩展字段
fn migrate_digital_employees_and_chat(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "employee_id", "TEXT")?;
    add_column_if_missing(conn, "tasks", "source_group_id", "TEXT")?;
    add_column_if_missing(conn, "tasks", "source_message_id", "TEXT")?;
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS digital_employees (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            handle TEXT NOT NULL UNIQUE,
            role TEXT NOT NULL DEFAULT '',
            avatar_color TEXT NOT NULL DEFAULT 'indigo',
            bio TEXT NOT NULL DEFAULT '',
            persona_prompt TEXT NOT NULL DEFAULT '',
            skills TEXT NOT NULL DEFAULT '[]',
            runtime_mode TEXT NOT NULL DEFAULT 'cli_agent'
                CHECK(runtime_mode IN ('cli_agent','cloud_llm')),
            tool_key TEXT,
            default_work_dir TEXT,
            default_verify_cmd TEXT,
            permission_level TEXT NOT NULL DEFAULT 'full_local'
                CHECK(permission_level IN ('readonly','workspace','full_local')),
            allowed_mcp_tools TEXT NOT NULL DEFAULT '["*"]',
            enabled INTEGER NOT NULL DEFAULT 1,
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_employees_handle_lower
            ON digital_employees(LOWER(handle));

        CREATE TABLE IF NOT EXISTS chat_groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            default_work_dir TEXT,
            member_ids TEXT NOT NULL DEFAULT '[]',
            pinned INTEGER NOT NULL DEFAULT 0,
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );

        CREATE TABLE IF NOT EXISTS chat_messages (
            id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL,
            sender_type TEXT NOT NULL DEFAULT 'user'
                CHECK(sender_type IN ('user','employee','system')),
            sender_id TEXT NOT NULL DEFAULT 'user',
            content TEXT NOT NULL DEFAULT '',
            mentions TEXT NOT NULL DEFAULT '[]',
            reply_to_id TEXT,
            linked_task_ids TEXT NOT NULL DEFAULT '[]',
            tool_calls_log TEXT NOT NULL DEFAULT '[]',
            status TEXT NOT NULL DEFAULT 'done'
                CHECK(status IN ('done','streaming','running','failed','cancelled')),
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_chat_messages_group_time
            ON chat_messages(group_id, created_at ASC);
        CREATE INDEX IF NOT EXISTS idx_tasks_employee
            ON tasks(employee_id);
        "#,
    )
    .map_err(|e| format!("创建数字员工与聊天群组表失败: {e}"))
}

/// v14：聊天群组支持自定义历史上下文条数（context_message_limit，默认 15）
fn migrate_chat_group_context_limit(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(
        conn,
        "chat_groups",
        "context_message_limit",
        "INTEGER NOT NULL DEFAULT 15",
    )
}

/// v15：外部监控目录（Watch Folders）与内容哈希去重同步记录表
fn migrate_watch_folders(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS watch_folders (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            path TEXT NOT NULL UNIQUE,
            enabled INTEGER NOT NULL DEFAULT 1,
            recursive INTEGER NOT NULL DEFAULT 1,
            target_doc_type TEXT NOT NULL DEFAULT 'knowledge'
                CHECK(target_doc_type IN ('knowledge','meeting','auto')),
            target_subdir TEXT NOT NULL DEFAULT 'inbox',
            auto_tags TEXT NOT NULL DEFAULT '[]',
            extensions TEXT NOT NULL DEFAULT '["md","markdown","txt","csv","docx","xlsx","pdf"]',
            import_existing INTEGER NOT NULL DEFAULT 0,
            last_sync_at DATETIME,
            last_error TEXT,
            imported_count INTEGER NOT NULL DEFAULT 0,
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );

        CREATE TABLE IF NOT EXISTS watch_folder_records (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            folder_id TEXT NOT NULL,
            source_path TEXT NOT NULL,
            file_size INTEGER NOT NULL DEFAULT 0,
            mtime_secs INTEGER NOT NULL DEFAULT 0,
            content_hash TEXT NOT NULL DEFAULT '',
            target_rel_path TEXT,
            status TEXT NOT NULL DEFAULT 'imported'
                CHECK(status IN ('imported','updated','dedup_skipped','failed')),
            note TEXT NOT NULL DEFAULT '',
            synced_at DATETIME NOT NULL,
            UNIQUE(folder_id, source_path)
        );
        CREATE INDEX IF NOT EXISTS idx_wfr_folder_synced
            ON watch_folder_records(folder_id, synced_at DESC);
        CREATE INDEX IF NOT EXISTS idx_wfr_content_hash
            ON watch_folder_records(content_hash);
        "#,
    )
    .map_err(|e| format!("创建外部监控目录表失败: {e}"))
}

/// v16：群聊消息支持图片与多格式文档附件（JSON 数组，文件落盘在 data/attachments/chat-<msg_id>/）
fn migrate_chat_message_attachments(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(
        conn,
        "chat_messages",
        "attachments",
        "TEXT NOT NULL DEFAULT '[]'",
    )
}

/// v17：定时触发器支持直接绑定 Playbook 流水线模板（playbook_id）
fn migrate_trigger_playbook(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "triggers", "playbook_id", "TEXT")
}

/// v18：定时触发器支持直接指派数字员工（employee_id）
fn migrate_trigger_employee(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "triggers", "employee_id", "TEXT")
}

/// v19：长文档分段切片语义向量表（doc_embedding_chunks），支持按章节/段落精准召回
fn migrate_doc_embedding_chunks(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS doc_embedding_chunks (
            doc_id TEXT NOT NULL,
            chunk_index INTEGER NOT NULL,
            model TEXT NOT NULL,
            heading TEXT NOT NULL DEFAULT '',
            excerpt TEXT NOT NULL DEFAULT '',
            vector_blob BLOB NOT NULL,
            dims INTEGER NOT NULL,
            updated_at DATETIME NOT NULL,
            PRIMARY KEY (doc_id, chunk_index, model)
        );
        CREATE INDEX IF NOT EXISTS idx_doc_embedding_chunks_model
            ON doc_embedding_chunks(model, doc_id);
        "#,
    )
    .map_err(|e| format!("创建文档切片向量表失败: {e}"))
}

/// v20：悬浮助手 / AI 私聊会话与消息持久化表（按 AI 工具/数字员工、会话主题与创建日期留存并支持续聊）
fn migrate_quick_chat_sessions(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS quick_chat_sessions (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            target_type TEXT NOT NULL DEFAULT 'tool'
                CHECK(target_type IN ('tool','employee')),
            tool_key TEXT,
            employee_id TEXT,
            engine_label TEXT NOT NULL DEFAULT '',
            work_dir TEXT,
            enable_workspace_mcp INTEGER NOT NULL DEFAULT 1,
            message_count INTEGER NOT NULL DEFAULT 0,
            last_preview TEXT NOT NULL DEFAULT '',
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_quick_chat_sessions_updated
            ON quick_chat_sessions(updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_quick_chat_sessions_created
            ON quick_chat_sessions(created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_quick_chat_sessions_target
            ON quick_chat_sessions(target_type, tool_key, employee_id);

        CREATE TABLE IF NOT EXISTS quick_chat_messages (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL CHECK(role IN ('user','assistant')),
            content TEXT NOT NULL DEFAULT '',
            engine_label TEXT,
            status TEXT NOT NULL DEFAULT 'done'
                CHECK(status IN ('streaming','done','error','aborted')),
            attachments TEXT NOT NULL DEFAULT '[]',
            tool_calls_log TEXT NOT NULL DEFAULT '[]',
            linked_task_ids TEXT NOT NULL DEFAULT '[]',
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_quick_chat_messages_session_time
            ON quick_chat_messages(session_id, created_at ASC);
        "#,
    )
    .map_err(|e| format!("创建悬浮助手会话记录表失败: {e}"))
}

fn migrate_employee_profile(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(
        conn,
        "digital_employees",
        "profile",
        "TEXT NOT NULL DEFAULT '{}'",
    )
}

/// v22：长期目标（goals）表，支持目标级活状态、每日心跳巡检与 AI 自主 @ 接力预算护栏
fn migrate_goals(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS goals (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            success_criteria TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'active'
                CHECK(status IN ('active','paused','completed','archived')),
            group_id TEXT NOT NULL,
            owner_employee_id TEXT NOT NULL,
            work_dir TEXT,
            schedule_kind TEXT NOT NULL DEFAULT 'daily',
            schedule_value TEXT NOT NULL DEFAULT '09:30',
            max_hops INTEGER NOT NULL DEFAULT 3,
            daily_turn_budget INTEGER NOT NULL DEFAULT 8,
            turns_used_today INTEGER NOT NULL DEFAULT 0,
            turns_date TEXT NOT NULL DEFAULT '',
            current_state TEXT NOT NULL DEFAULT '',
            last_heartbeat_at DATETIME,
            next_heartbeat_at DATETIME,
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_goals_due ON goals(status, next_heartbeat_at);
        CREATE INDEX IF NOT EXISTS idx_goals_group ON goals(group_id, status);
        "#,
    )
    .map_err(|e| format!("创建长期目标表失败: {e}"))
}

/// v23：任务审查打回返工计数器与最大返工次数护栏（rework_count / max_reworks）
fn migrate_task_rework_guardrail(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "rework_count", "INTEGER NOT NULL DEFAULT 0")?;
    add_column_if_missing(conn, "tasks", "max_reworks", "INTEGER NOT NULL DEFAULT 2")
}

/// v24：链路一（清洗 + 冲突工单 + 日报）L2 候选事实、L1 规范事实与冲突工单表
fn migrate_fact_governance(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS fact_candidates (
            id TEXT PRIMARY KEY,
            subject_key TEXT NOT NULL,
            predicate TEXT NOT NULL DEFAULT '',
            fact_value TEXT NOT NULL,
            source_doc_id TEXT,
            source_rel_path TEXT NOT NULL DEFAULT '',
            source_quote TEXT NOT NULL DEFAULT '',
            quote_verified INTEGER NOT NULL DEFAULT 0,
            confidence REAL NOT NULL DEFAULT 0.7,
            status TEXT NOT NULL DEFAULT 'pending'
                CHECK(status IN ('pending','promoted','conflicted','rejected')),
            created_by TEXT NOT NULL DEFAULT '',
            work_dir TEXT,
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_fact_candidates_subject
            ON fact_candidates(subject_key, status);
        CREATE INDEX IF NOT EXISTS idx_fact_candidates_status
            ON fact_candidates(status, updated_at DESC);

        CREATE TABLE IF NOT EXISTS canonical_facts (
            id TEXT PRIMARY KEY,
            subject_key TEXT NOT NULL UNIQUE,
            predicate TEXT NOT NULL DEFAULT '',
            fact_value TEXT NOT NULL,
            source_doc_id TEXT,
            source_rel_path TEXT NOT NULL DEFAULT '',
            source_quote TEXT NOT NULL DEFAULT '',
            version INTEGER NOT NULL DEFAULT 1,
            status TEXT NOT NULL DEFAULT 'active'
                CHECK(status IN ('active','superseded','archived')),
            approved_by TEXT NOT NULL DEFAULT '',
            work_dir TEXT,
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_canonical_facts_status
            ON canonical_facts(status, updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_canonical_facts_workdir
            ON canonical_facts(work_dir, status);

        CREATE TABLE IF NOT EXISTS conflict_tickets (
            id TEXT PRIMARY KEY,
            subject_key TEXT NOT NULL,
            existing_fact_id TEXT,
            existing_value TEXT NOT NULL DEFAULT '',
            candidate_id TEXT NOT NULL,
            candidate_value TEXT NOT NULL,
            source_rel_path TEXT NOT NULL DEFAULT '',
            source_quote TEXT NOT NULL DEFAULT '',
            severity TEXT NOT NULL DEFAULT 'warn'
                CHECK(severity IN ('info','warn','high')),
            status TEXT NOT NULL DEFAULT 'open'
                CHECK(status IN ('open','accepted_new','kept_old','dismissed')),
            resolution_note TEXT,
            resolved_by TEXT,
            created_at DATETIME NOT NULL,
            resolved_at DATETIME
        );
        CREATE INDEX IF NOT EXISTS idx_conflict_tickets_status
            ON conflict_tickets(status, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_conflict_tickets_subject
            ON conflict_tickets(subject_key, status);
        "#,
    )
    .map_err(|e| format!("创建事实治理与冲突工单表失败: {e}"))
}

/// v25：长期目标强绑定（tasks.goal_id / milestone_id）、里程碑（goal_milestones）、事件驱动唤醒表（goal_events）与目标规划态/Token 预算字段
fn migrate_goal_milestones_and_events(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "tasks", "goal_id", "TEXT")?;
    add_column_if_missing(conn, "tasks", "milestone_id", "TEXT")?;
    add_column_if_missing(
        conn,
        "goals",
        "planning_phase",
        "TEXT NOT NULL DEFAULT 'executing'",
    )?;
    add_column_if_missing(
        conn,
        "goals",
        "daily_token_budget",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        conn,
        "goals",
        "tokens_used_today",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(conn, "goals", "last_event_wakeup_at", "DATETIME")?;

    conn.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_tasks_goal_status
            ON tasks(goal_id, status, updated_at DESC);
        CREATE INDEX IF NOT EXISTS idx_tasks_milestone
            ON tasks(milestone_id, status);

        CREATE TABLE IF NOT EXISTS goal_milestones (
            id TEXT PRIMARY KEY,
            goal_id TEXT NOT NULL,
            seq INTEGER NOT NULL DEFAULT 1,
            title TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            acceptance_criteria TEXT NOT NULL DEFAULT '',
            verify_cmd TEXT,
            status TEXT NOT NULL DEFAULT 'pending'
                CHECK(status IN ('pending','in_progress','verifying','completed','blocked')),
            blocked_reason TEXT,
            completed_at DATETIME,
            created_at DATETIME NOT NULL,
            updated_at DATETIME NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_goal_milestones_goal
            ON goal_milestones(goal_id, seq ASC);

        CREATE TABLE IF NOT EXISTS goal_events (
            id TEXT PRIMARY KEY,
            goal_id TEXT NOT NULL,
            event_type TEXT NOT NULL,
            source_task_id TEXT,
            payload_json TEXT NOT NULL DEFAULT '{}',
            handled INTEGER NOT NULL DEFAULT 0,
            created_at DATETIME NOT NULL,
            handled_at DATETIME
        );
        CREATE INDEX IF NOT EXISTS idx_goal_events_pending
            ON goal_events(goal_id, handled, created_at ASC);
        "#,
    )
    .map_err(|e| format!("创建长期目标里程碑与事件表失败: {e}"))
}

/// v26：长期目标多岗位质量闭环（里程碑阶段负责人/审查员/审查门禁/冻结基线产物、目标停滞看门狗/终版报告路径、事实治理 goal_id 关联）
fn migrate_goal_quality_loop(conn: &Connection) -> Result<(), String> {
    add_column_if_missing(conn, "goal_milestones", "owner_employee_id", "TEXT")?;
    add_column_if_missing(conn, "goal_milestones", "reviewer_employee_id", "TEXT")?;
    add_column_if_missing(
        conn,
        "goal_milestones",
        "require_review",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(conn, "goal_milestones", "review_task_id", "TEXT")?;
    add_column_if_missing(
        conn,
        "goal_milestones",
        "baseline_artifacts",
        "TEXT NOT NULL DEFAULT '[]'",
    )?;
    add_column_if_missing(
        conn,
        "goals",
        "stall_timeout_minutes",
        "INTEGER NOT NULL DEFAULT 30",
    )?;
    add_column_if_missing(conn, "goals", "last_stall_alert_at", "DATETIME")?;
    add_column_if_missing(conn, "goals", "final_report_path", "TEXT")?;
    add_column_if_missing(conn, "fact_candidates", "goal_id", "TEXT")?;
    add_column_if_missing(conn, "canonical_facts", "goal_id", "TEXT")?;
    add_column_if_missing(conn, "conflict_tickets", "goal_id", "TEXT")?;

    conn.execute_batch(
        r#"
        CREATE INDEX IF NOT EXISTS idx_canonical_facts_goal
            ON canonical_facts(goal_id, status);
        CREATE INDEX IF NOT EXISTS idx_conflict_tickets_goal
            ON conflict_tickets(goal_id, status);
        "#,
    )
    .map_err(|e| format!("创建长期目标质量闭环索引失败: {e}"))
}

#[cfg(test)]
mod fts_migration_tests {
    use super::*;
    use crate::db;

    #[test]
    fn interruption_after_partial_schema_change_can_resume() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/work_assistant.db");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        {
            let c = Connection::open(&path).unwrap();
            for (v, f) in &MIGRATIONS[..33] {
                f(&c).unwrap();
                c.pragma_update(None, "user_version", v).unwrap();
            }
            c.execute("INSERT INTO tasks(id,title) VALUES('stable','迁移前')", [])
                .unwrap();
            // A late name collision aborts v38 after the ALTERs, not the four committed versions.
            c.execute_batch("CREATE INDEX idx_quota_run ON quota_logs(task_id);")
                .unwrap();
            assert!(run_migrations(&c).unwrap_err().contains("v38"));
            assert_eq!(user_version(&c).unwrap(), 37);
            assert!(!column_exists(&c, "task_runs", "recovery_phase").unwrap());
            c.execute_batch("DROP INDEX idx_quota_run; BEGIN IMMEDIATE; ALTER TABLE task_runs ADD COLUMN recovery_phase TEXT;").unwrap();
            // Drop a connection with an open migration just like an interrupted process.
        }
        let c = init(&path).unwrap();
        assert_eq!(user_version(&c).unwrap(), LATEST_VERSION);
        assert_eq!(db::get_task(&c, "stable").unwrap().unwrap().title, "迁移前");
        assert!(column_exists(&c, "task_runs", "recovery_phase").unwrap());
        run_migrations(&c).unwrap();
        assert_eq!(db::task_status_counts(&c).unwrap().all, 1);
    }

    #[test]
    fn upgrade_v33_and_rollback_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let c = Connection::open(&path).unwrap();
            for (v, f) in &MIGRATIONS[..33] {
                f(&c).unwrap();
                c.pragma_update(None, "user_version", v).unwrap();
            }
            c.execute(
                "INSERT INTO tasks(id,title,depends_on) VALUES('old','原有任务','[]')",
                [],
            )
            .unwrap();
        }
        let c = init(&path).unwrap();
        let t = db::get_task(&c, "old").unwrap().unwrap();
        assert!(t.project_id.is_none() && t.weak_depends_on.is_empty());
        assert_eq!(user_version(&c).unwrap(), LATEST_VERSION);
        drop(c);
        let c = init(&path).unwrap();
        assert_eq!(db::task_status_counts(&c).unwrap().todo, 1);
        let copy = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .find(|item| {
                item.file_name()
                    .to_string_lossy()
                    .starts_with("old.db.bak-")
            })
            .unwrap()
            .path();
        let backup = Connection::open(copy).unwrap();
        assert_eq!(user_version(&backup).unwrap(), 33);
        assert_eq!(
            backup
                .query_row("SELECT title FROM tasks WHERE id='old'", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "原有任务"
        );
    }

    #[test]
    fn v21_preserves_existing_employee_identity_and_permissions() {
        let conn = Connection::open_in_memory().unwrap();
        for (_, migrate) in &MIGRATIONS[..20] {
            migrate(&conn).unwrap();
        }
        conn.execute_batch(
            r#"PRAGMA user_version = 20;
               INSERT INTO digital_employees
               (id, name, handle, permission_level, allowed_mcp_tools, created_at, updated_at)
               VALUES ('old', '资料', 'docs', 'readonly', '["list_tasks"]', 'a', 'b');"#,
        )
        .unwrap();
        run_migrations(&conn).unwrap();
        run_migrations(&conn).unwrap();
        let emp = db::get_employee_by_handle(&conn, "docs").unwrap().unwrap();
        assert_eq!(emp.id, "old");
        assert_eq!(emp.permission_level, "readonly");
        assert_eq!(emp.allowed_mcp_tools, ["list_tasks"]);
        assert_eq!(emp.profile, Default::default());
    }

    #[test]
    fn migrates_v6_documents_into_fts5_automatically() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v6.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..6] {
                func(&conn).unwrap();
                conn.execute_batch(&format!("PRAGMA user_version = {ver};"))
                    .unwrap();
            }
            conn.execute(
                "INSERT INTO documents (id, doc_type, title, rel_path, tags, summary, body, updated_at)
                 VALUES ('doc-legacy', 'meeting', 'ERP 财务对账周会', 'meetings/erp.md', 'ERP,财务', '确认对账接口', '讨论了供应商回款与自动对账流程', '2026-12-01 10:00:00')",
                [],
            )
            .unwrap();
        }

        let conn = init(&db_path).expect("v6 升级到 v7 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);

        let hits = db::search_documents(&conn, "ERP 对账", Some("meeting")).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel_path, "meetings/erp.md");
    }

    #[test]
    fn migrates_v7_to_v9_autonomy_priority_retry_and_clarification() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v7.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..7] {
                func(&conn).unwrap();
                conn.execute_batch(&format!("PRAGMA user_version = {ver};"))
                    .unwrap();
            }
            conn.execute(
                "INSERT INTO tasks (id, title, description, status, auto_run, context_doc_ids, progress, created_at, updated_at)
                 VALUES ('t-normal', '普通历史任务', '老版本任务', 'todo', 1, '[]', 0, '2026-12-01 09:00:00', '2026-12-01 09:00:00')",
                [],
            )
            .unwrap();
        }

        let conn = init(&db_path).expect("v7 升级到 v9 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);

        let legacy = db::get_task(&conn, "t-normal")
            .unwrap()
            .expect("历史任务应保留");
        assert_eq!(legacy.priority, 0);
        assert!(legacy.depends_on.is_empty());
        assert!(!legacy.auto_approve);
        assert_eq!(legacy.max_retries, 0);
        assert_eq!(legacy.retry_count, 0);
        assert!(legacy.clarification_question.is_none());

        // 紧急任务应排在更早创建的普通任务之前
        let mut urgent = db::Task::new(
            "紧急任务".to_string(),
            String::new(),
            None,
            true,
            Vec::new(),
        );
        urgent.priority = 2;
        urgent.max_retries = 2;
        urgent.verify_cmd = Some("cargo test".to_string());
        urgent.auto_approve = true;
        db::insert_task(&conn, &urgent).unwrap();

        let pending = db::pending_tasks(&conn, 10).unwrap();
        assert_eq!(pending[0].id, urgent.id, "高优先级任务应排在待办队列最前");

        // 自愈重试递增并写入原因
        let count = db::increment_task_retry(&conn, &urgent.id, "单测失败重试").unwrap();
        assert_eq!(count, 1);
        let retried = db::get_task(&conn, &urgent.id).unwrap().unwrap();
        assert_eq!(retried.status, "todo");
        assert_eq!(retried.retry_count, 1);
        assert_eq!(retried.review_note.as_deref(), Some("单测失败重试"));

        // 澄清提问与人工回复往返
        db::set_task_clarification_question(&conn, &urgent.id, "是否保留旧接口兼容？").unwrap();
        let waiting = db::get_task(&conn, &urgent.id).unwrap().unwrap();
        assert_eq!(waiting.status, "waiting_review");
        assert_eq!(
            waiting.clarification_question.as_deref(),
            Some("是否保留旧接口兼容？")
        );

        assert!(db::apply_review(&conn, &urgent.id, true, "不可误审").is_err());
        assert!(db::apply_review(&conn, &urgent.id, false, "不可打回").is_err());
        db::answer_task_clarification(&conn, &urgent.id, "保留兼容 30 天").unwrap();
        assert!(db::answer_task_clarification(&conn, &urgent.id, "旧回复").is_err());
        let resumed = db::get_task(&conn, &urgent.id).unwrap().unwrap();
        assert_eq!(resumed.status, "todo");
        assert!(resumed.clarification_question.is_none());
        assert_eq!(
            resumed.clarification_answer.as_deref(),
            Some("保留兼容 30 天")
        );
    }

    #[test]
    fn migrates_v12_to_v13_employees_chat_and_task_fields() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v12.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..12] {
                func(&conn).unwrap();
                conn.execute_batch(&format!("PRAGMA user_version = {ver};"))
                    .unwrap();
            }
            conn.execute(
                "INSERT INTO tasks (id, title, description, status, auto_run, context_doc_ids, progress, created_at, updated_at)
                 VALUES ('t-v12', 'v12 历史任务', '', 'todo', 0, '[]', 0, '2026-12-05 10:00:00', '2026-12-05 10:00:00')",
                [],
            )
            .unwrap();
        }

        let conn = init(&db_path).expect("v12 升级到 v13 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);

        let task = db::get_task(&conn, "t-v12")
            .unwrap()
            .expect("历史任务应保留");
        assert!(task.employee_id.is_none());
        assert!(task.source_group_id.is_none());
        assert!(task.source_message_id.is_none());

        for table in ["digital_employees", "chat_groups", "chat_messages"] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "表 {table} 应已创建");
        }
    }

    #[test]
    fn migrates_v14_to_v15_watch_folders_and_records() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v14.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..14] {
                func(&conn).unwrap();
                conn.execute_batch(&format!("PRAGMA user_version = {ver};"))
                    .unwrap();
            }
        }

        let conn = init(&db_path).expect("v14 升级到 v15 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);

        for table in ["watch_folders", "watch_folder_records"] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "表 {table} 应已创建");
        }
    }

    #[test]
    fn migrates_v22_to_v23_rework_guardrail() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v22.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..22] {
                func(&conn).unwrap();
                conn.execute_batch(&format!("PRAGMA user_version = {ver};"))
                    .unwrap();
            }
            conn.execute(
                "INSERT INTO tasks (id, title, description, status, auto_run, context_doc_ids, progress, created_at, updated_at)
                 VALUES ('t-v22', 'v22 历史任务', '', 'waiting_review', 0, '[]', 100, '2026-12-20 10:00:00', '2026-12-20 10:00:00')",
                [],
            )
            .unwrap();
        }

        let conn = init(&db_path).expect("v22 升级到 v23 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);

        let task = db::get_task(&conn, "t-v22")
            .unwrap()
            .expect("历史任务应保留");
        assert_eq!(task.rework_count, 0);
        assert_eq!(task.max_reworks, db::DEFAULT_MAX_REWORKS);
    }

    #[test]
    fn migrates_v24_to_v25_goal_milestones_and_events() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v24.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..24] {
                func(&conn).unwrap();
                conn.execute_batch(&format!("PRAGMA user_version = {ver};"))
                    .unwrap();
            }
            conn.execute(
                "INSERT INTO goals (id, title, status, group_id, owner_employee_id, schedule_kind, schedule_value, created_at, updated_at)
                 VALUES ('g-v24', '历史长期目标', 'active', 'grp-1', 'emp-1', 'daily', '09:30', '2026-12-24 09:00:00', '2026-12-24 09:00:00')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO tasks (id, title, description, status, auto_run, context_doc_ids, progress, created_at, updated_at)
                 VALUES ('t-v24', 'v24 历史任务', '', 'todo', 0, '[]', 0, '2026-12-24 09:00:00', '2026-12-24 09:00:00')",
                [],
            )
            .unwrap();
        }

        let conn = init(&db_path).expect("v24 升级到 v25 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);
        // 验证幂等重跑
        run_migrations(&conn).unwrap();

        let goal = db::get_goal(&conn, "g-v24")
            .unwrap()
            .expect("历史目标应保留");
        assert_eq!(goal.planning_phase, "executing");
        assert_eq!(goal.daily_token_budget, 0);
        assert_eq!(goal.tokens_used_today, 0);
        assert!(goal.last_event_wakeup_at.is_none());

        let task = db::get_task(&conn, "t-v24")
            .unwrap()
            .expect("历史任务应保留");
        assert!(task.goal_id.is_none());
        assert!(task.milestone_id.is_none());

        for table in ["goal_milestones", "goal_events"] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "表 {table} 应已创建");
        }
    }

    #[test]
    fn migrates_v25_to_v26_goal_quality_loop() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v25.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..25] {
                func(&conn).unwrap();
                conn.execute_batch(&format!("PRAGMA user_version = {ver};"))
                    .unwrap();
            }
            conn.execute(
                "INSERT INTO goals (id, title, status, group_id, owner_employee_id, schedule_kind, schedule_value, created_at, updated_at)
                 VALUES ('g-v25', '历史 v25 目标', 'active', 'grp-1', 'emp-1', 'daily', '09:30', '2026-12-25 09:00:00', '2026-12-25 09:00:00')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO goal_milestones (id, goal_id, seq, title, status, created_at, updated_at)
                 VALUES ('m-v25', 'g-v25', 1, '阶段一', 'in_progress', '2026-12-25 09:00:00', '2026-12-25 09:00:00')",
                [],
            )
            .unwrap();
        }

        let conn = init(&db_path).expect("v25 升级到 v26 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);
        run_migrations(&conn).unwrap();

        let goal = db::get_goal(&conn, "g-v25")
            .unwrap()
            .expect("历史目标应保留");
        assert_eq!(goal.stall_timeout_minutes, 30);
        assert!(goal.last_stall_alert_at.is_none());
        assert!(goal.final_report_path.is_none());

        let ms = db::get_goal_milestone(&conn, "m-v25")
            .unwrap()
            .expect("历史里程碑应保留");
        assert!(ms.owner_employee_id.is_none());
        assert!(ms.reviewer_employee_id.is_none());
        assert!(!ms.require_review);
        assert!(ms.review_task_id.is_none());
        assert!(ms.baseline_artifacts.is_empty());
    }

    #[test]
    fn l4_t00_restores_committed_wal_and_rejects_future_schema() {
        for version in [24, 25, 26, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("pilot.db");
            let source = Connection::open(&path).unwrap();
            source
                .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
                .unwrap();
            for (v, migrate) in &MIGRATIONS[..version] {
                migrate(&source).unwrap();
                source.pragma_update(None, "user_version", v).unwrap();
            }
            source.execute_batch("INSERT INTO tasks(id,title,status,attachments,created_at,updated_at) VALUES('a','before','todo','[]','t','t'); INSERT INTO tasks(id,title,status,depends_on,created_at,updated_at) VALUES('b','after','todo','[\"a\"]','t','t');").unwrap();
            db::insert_run(&source, "a", "test", "cli", "fixture.log").unwrap();
            source
                .execute(
                    "INSERT INTO quota_logs(task_id,tool_key) VALUES('a','test')",
                    [],
                )
                .unwrap();
            let backup = backup_before_migration(&source, &path).unwrap();
            let restore = dir.path().join("restored.db");
            std::fs::copy(backup, &restore).unwrap();
            let restored = init(&restore).unwrap();
            assert_eq!(
                db::get_task(&restored, "b").unwrap().unwrap().depends_on,
                vec!["a"]
            );
            assert_eq!(db::list_task_runs(&restored, "a").unwrap().len(), 1);
            let legacy:bool=restored.query_row("SELECT employee_name_snapshot IS NULL AND role_snapshot IS NULL AND recovery_phase IS NULL FROM task_runs WHERE task_id='a'",[],|r|r.get(0)).unwrap();
            assert!(legacy);
            assert!(restored
                .query_row(
                    "SELECT run_id IS NULL FROM quota_logs WHERE task_id='a'",
                    [],
                    |r| r.get::<_, bool>(0)
                )
                .unwrap());
            assert_eq!(user_version(&restored).unwrap(), LATEST_VERSION);
            restored
                .pragma_update(None, "user_version", LATEST_VERSION + 1)
                .unwrap();
            drop(restored);
            assert!(init(&restore).is_err());
        }
    }

    #[test]
    fn migrates_v39_to_v40_playbook_sop_fields() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v39.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..39] {
                func(&conn).unwrap();
                conn.pragma_update(None, "user_version", ver).unwrap();
            }
            conn.execute(
                "INSERT INTO custom_playbooks (id, name, description, steps_json, tags, created_at, updated_at)
                 VALUES ('pb-v39', '旧版流水线', '来自 v39', '[{\"title\":\"步骤1\",\"role\":\"执行\",\"promptTemplate\":\"处理 {topic}\",\"autoApprove\":false}]', '[\"旧版\"]', '2026-12-28 10:00:00', '2026-12-28 10:00:00')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO tasks (id, title, description, status, auto_run, context_doc_ids, progress, created_at, updated_at)
                 VALUES ('t-v39', 'v39 任务', '', 'todo', 0, '[]', 0, '2026-12-28 10:00:00', '2026-12-28 10:00:00')",
                [],
            )
            .unwrap();
        }

        let conn = init(&db_path).expect("v39 升级到 v40 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);
        run_migrations(&conn).unwrap();

        let pb = db::get_custom_playbook(&conn, "pb-v39")
            .unwrap()
            .expect("旧版 Playbook 应保留");
        assert!(pb.input_vars.is_empty());
        assert!(pb.checklist.is_empty());
        assert!(pb.anti_patterns.is_empty());
        assert!(pb.source_kind.is_none());
        assert!(pb.source_refs.is_empty());
        assert_eq!(pb.run_count, 0);
        assert_eq!(pb.pass_count, 0);
        assert_eq!(pb.steps.len(), 1);
        assert!(pb.steps[0].checklist.is_empty());
        assert!(pb.steps[0].anti_patterns.is_empty());

        let has_col = column_exists(&conn, "tasks", "source_playbook_id").unwrap();
        assert!(has_col, "tasks.source_playbook_id 列应已创建");
    }

    #[test]
    fn migrates_v41_to_v42_memory_hit_and_embeddings() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v41.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            for (ver, func) in &MIGRATIONS[..41] {
                func(&conn).unwrap();
                conn.pragma_update(None, "user_version", ver).unwrap();
            }
            conn.execute(
                "INSERT INTO memory_items (id, scope, scope_key, category, content, evidence_refs, confidence, hit_count, status, created_at, updated_at)
                 VALUES ('mem-v41', 'workflow', 'ERP', '避坑', '历史 v41 记忆', '[]', 0.8, 2, 'active', '2026-12-28 10:00:00', '2026-12-28 10:00:00')",
                [],
            )
            .unwrap();
        }

        let conn = init(&db_path).expect("v41 升级到 v42 应成功");
        assert_eq!(user_version(&conn).unwrap(), LATEST_VERSION);
        run_migrations(&conn).unwrap();

        assert!(
            column_exists(&conn, "memory_items", "last_hit_at").unwrap(),
            "memory_items.last_hit_at 列应已创建"
        );
        let mem = db::get_memory_item(&conn, "mem-v41")
            .unwrap()
            .expect("历史记忆应保留");
        assert!(mem.last_hit_at.is_none());

        let table_exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='memory_embeddings'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(table_exists, 1, "memory_embeddings 表应已创建");
    }
}
