use worksinan_lib::db;

fn init_db() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data").join("work_assistant.db");
    let conn = db::init(&path).unwrap();
    (dir, conn)
}

#[test]
fn quota_summary_counts_history_as_unknown() {
    let (_dir, conn) = init_db();
    // 升级前的历史流水没有 usage_source，Token 也缺
    conn.execute(
        "INSERT INTO quota_logs (tool_key, task_id, input_tokens, output_tokens, estimated_cost_usd, request_count, usage_source, recorded_at)
         VALUES ('codex_cli', NULL, 0, 0, 0.0, 1, '', datetime('now','localtime'))",
        [],
    )
    .unwrap();

    let summary = db::quota_summary(&conn, "codex_cli").unwrap();
    assert_eq!(summary.calls_today, 1);
    assert_eq!(summary.calls_5h, 1);
    assert_eq!(summary.unknown_logs_month, 1, "空 usage_source 应视为未取到用量");
    assert!(summary.last_log_at.is_some());
}

#[test]
fn list_quota_logs_hides_duplicate_mcp_rows() {
    let (_dir, conn) = init_db();
    db::add_quota_log(
        &conn,
        "workbuddy_desktop",
        Some("task-1"),
        0,
        0,
        0.0,
        1,
        "not_applicable",
    )
    .unwrap();
    // 旧版本在 MCP 完成时补写的重复流水
    db::add_quota_log(
        &conn,
        "mcp",
        Some("task-1"),
        0,
        0,
        0.0,
        1,
        "not_applicable",
    )
    .unwrap();
    // 纯 MCP 任务仍应保留
    db::add_quota_log(
        &conn,
        "mcp",
        Some("task-2"),
        0,
        0,
        0.0,
        1,
        "not_applicable",
    )
    .unwrap();

    let logs = db::list_quota_logs(&conn, 20).unwrap();
    assert_eq!(logs.len(), 2, "同一任务的 mcp 重复行应被隐藏");
    assert!(logs.iter().any(|log| log.task_id.as_deref() == Some("task-2")));
    assert!(!logs
        .iter()
        .any(|log| log.task_id.as_deref() == Some("task-1") && log.tool_key == "mcp"));
}

#[test]
fn quota_log_is_written_once_per_task() {
    let (_dir, conn) = init_db();
    assert!(!db::has_quota_log_for_task(&conn, "task-9").unwrap());
    db::add_quota_log(
        &conn,
        "trae_cn_desktop",
        Some("task-9"),
        0,
        0,
        0.0,
        1,
        "not_applicable",
    )
    .unwrap();
    assert!(db::has_quota_log_for_task(&conn, "task-9").unwrap());
}
