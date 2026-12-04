use worksinan_lib::db::{self, Task};

fn insert(conn: &rusqlite::Connection, title: &str, status: &str, tool: Option<&str>) {
    let mut task = Task::new(
        title.to_string(),
        "描述".to_string(),
        tool.map(String::from),
        false,
        vec![],
    );
    task.status = status.to_string();
    // created_at 相同会让顺序不可预测，这里错开一分钟
    db::insert_task(conn, &task).unwrap();
    conn.execute(
        "UPDATE tasks SET created_at=?1 WHERE id=?2",
        rusqlite::params![format!("2026-12-04 10:{:02}:00", task.title.len()), task.id],
    )
    .unwrap();
}

#[test]
fn pagination_reports_total_beyond_page_size() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/t.sqlite")).unwrap();
    for i in 0..12 {
        insert(&conn, &format!("任务{i:02}"), "todo", Some("claude_cli"));
    }

    let page = db::search_tasks(&conn, None, None, None, 5, 0).unwrap();
    assert_eq!(page.items.len(), 5);
    assert_eq!(page.total, 12, "total 必须是过滤后的总数，而不是本页条数");

    let second = db::search_tasks(&conn, None, None, None, 5, 5).unwrap();
    assert_eq!(second.items.len(), 5);
    // 两页之间不应有重复
    let mut ids: Vec<_> = page
        .items
        .iter()
        .chain(second.items.iter())
        .map(|t| t.id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 10);
}

#[test]
fn keyword_matches_title_and_description_and_tool() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/t.sqlite")).unwrap();
    insert(&conn, "整理 PRD 草稿", "todo", Some("claude_cli"));
    insert(&conn, "复盘会纪要", "todo", Some("codex_cli"));

    let hits = db::search_tasks(&conn, Some("PRD"), None, None, 50, 0).unwrap();
    assert_eq!(hits.total, 1);
    assert_eq!(hits.items[0].title, "整理 PRD 草稿");

    let by_tool = db::search_tasks(&conn, Some("codex"), None, None, 50, 0).unwrap();
    assert_eq!(by_tool.total, 1, "应能按工具 key 搜到");

    let by_desc = db::search_tasks(&conn, Some("描述"), None, None, 50, 0).unwrap();
    assert_eq!(by_desc.total, 2, "应能按描述搜到");
}

#[test]
fn keyword_with_wildcards_is_treated_literally() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/t.sqlite")).unwrap();
    insert(&conn, "100% 完成", "todo", None);
    insert(&conn, "普通任务", "todo", None);

    let hits = db::search_tasks(&conn, Some("100%"), None, None, 50, 0).unwrap();
    assert_eq!(hits.total, 1, "% 不能被当成通配符");
    let underscore = db::search_tasks(&conn, Some("_"), None, None, 50, 0).unwrap();
    assert_eq!(underscore.total, 0, "_ 不能匹配任意单字符");
}

#[test]
fn closed_filter_only_matches_done_not_failed() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/t.sqlite")).unwrap();
    insert(&conn, "完成", "done", None);
    insert(&conn, "失败", "failed", None);
    insert(&conn, "待办", "todo", None);
    insert(&conn, "审核中", "waiting_review", None);

    let closed = db::search_tasks(&conn, None, Some("closed"), None, 50, 0).unwrap();
    assert_eq!(closed.total, 1, "已结束只含已完成，失败不能混进来");
    assert_eq!(closed.items[0].title, "完成");

    let failed = db::search_tasks(&conn, None, Some("failed"), None, 50, 0).unwrap();
    assert_eq!(failed.total, 1, "失败要能单独筛出来");
    assert_eq!(failed.items[0].title, "失败");

    let review = db::search_tasks(&conn, None, Some("waiting_review"), None, 50, 0).unwrap();
    assert_eq!(review.total, 1);
    let all = db::search_tasks(&conn, None, None, None, 50, 0).unwrap();
    assert_eq!(all.total, 4);
}

#[test]
fn limit_is_clamped_to_max_page() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/t.sqlite")).unwrap();
    insert(&conn, "a", "todo", None);
    let page = db::search_tasks(&conn, None, None, None, 100_000, 0).unwrap();
    assert_eq!(page.limit, db::TASK_PAGE_MAX);
}

#[test]
fn document_versions_keep_latest_twenty() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/t.sqlite")).unwrap();
    for i in 0..25 {
        db::record_document_version(&conn, "doc-1", "knowledge/a.md", &format!("v{i}")).unwrap();
    }
    let versions = db::list_document_versions(&conn, "knowledge/a.md").unwrap();
    assert_eq!(versions.len() as i64, db::DOC_VERSION_KEEP);
    // 最新的一版排在最前
    let newest = db::read_document_version(&conn, versions[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(newest, "v24");
    let oldest_kept = db::read_document_version(&conn, versions.last().unwrap().id)
        .unwrap()
        .unwrap();
    assert_eq!(oldest_kept, "v5", "只保留最近 20 份");
}

#[test]
fn status_counts_are_global_not_page_limited() {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/t.sqlite")).unwrap();
    for i in 0..30 {
        insert(&conn, &format!("待办{i:02}"), "todo", None);
    }
    insert(&conn, "完成", "done", None);
    insert(&conn, "失败", "failed", None);

    // 只取 5 条，但标签上的计数必须是全库真实值
    let page = db::search_tasks(&conn, None, None, None, 5, 0).unwrap();
    assert_eq!(page.items.len(), 5);
    assert_eq!(page.status_counts.all, 32);
    assert_eq!(page.status_counts.todo, 30);
    assert_eq!(page.status_counts.closed, 1, "已结束只数已完成");
    assert_eq!(page.status_counts.failed, 1, "失败单独计数");
    assert_eq!(
        page.status_counts.todo
            + page.status_counts.running
            + page.status_counts.waiting_review
            + page.status_counts.closed
            + page.status_counts.failed,
        page.status_counts.all,
        "各状态之和必须等于全部"
    );

    // 关键词过滤不应影响状态计数
    let filtered = db::search_tasks(&conn, Some("完成"), None, None, 5, 0).unwrap();
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.status_counts.all, 32);
}
