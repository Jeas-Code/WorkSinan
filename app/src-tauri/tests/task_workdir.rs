use worksinan_lib::db::{self, Task};

fn insert(conn: &rusqlite::Connection, title: &str, work_dir: Option<&str>) -> Task {
    let mut task = Task::new(title.to_string(), String::new(), None, false, Vec::new());
    task.work_dir = work_dir.map(str::to_string);
    db::insert_task(conn, &task).unwrap();
    task
}

fn open_db() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempfile::tempdir().unwrap();
    let conn = db::init(&dir.path().join("data/t.sqlite")).unwrap();
    (dir, conn)
}

#[test]
fn work_dir_round_trips_through_create_and_update() {
    let (_dir, conn) = open_db();
    let task = insert(&conn, "目录任务", Some(r"D:\projects\demo"));

    let stored = db::get_task(&conn, &task.id).unwrap().expect("任务存在");
    assert_eq!(stored.work_dir.as_deref(), Some(r"D:\projects\demo"));

    let mut edited = stored.clone();
    edited.work_dir = Some(r"D:\projects\other".to_string());
    db::update_task(&conn, &edited).unwrap();
    let reloaded = db::get_task(&conn, &task.id).unwrap().expect("任务存在");
    assert_eq!(reloaded.work_dir.as_deref(), Some(r"D:\projects\other"));

    // 清空目录也要能落库
    let mut cleared = reloaded;
    cleared.work_dir = None;
    db::update_task(&conn, &cleared).unwrap();
    let cleared = db::get_task(&conn, &task.id).unwrap().expect("任务存在");
    assert!(cleared.work_dir.is_none());
}

#[test]
fn search_filters_by_work_dir_and_collects_counts() {
    let (_dir, conn) = open_db();
    insert(&conn, "项目 A 需求", Some(r"D:\projects\a"));
    insert(&conn, "项目 A 评审", Some(r"D:\projects\a"));
    insert(&conn, "项目 B 调研", Some(r"D:\projects\b"));
    insert(&conn, "临时任务", None);

    let all = db::search_tasks(&conn, None, None, None, 50, 0).unwrap();
    assert_eq!(all.total, 4);
    let counts: Vec<(Option<String>, i64)> = all
        .work_dirs
        .iter()
        .map(|item| (item.path.clone(), item.count))
        .collect();
    assert_eq!(
        counts,
        vec![
            (Some(r"D:\projects\a".to_string()), 2),
            (Some(r"D:\projects\b".to_string()), 1),
            (None, 1),
        ],
        "按目录分组计数，未指定目录排最后"
    );

    let project_a = db::search_tasks(&conn, None, None, Some(r"D:\projects\a"), 50, 0).unwrap();
    assert_eq!(project_a.total, 2);
    assert!(project_a
        .items
        .iter()
        .all(|task| task.work_dir.as_deref() == Some(r"D:\projects\a")));

    let unassigned =
        db::search_tasks(&conn, None, None, Some(db::WORK_DIR_UNASSIGNED), 50, 0).unwrap();
    assert_eq!(unassigned.total, 1);
    assert!(unassigned.items[0].work_dir.is_none());

    // 目录分布是全量统计，不应被关键词过滤影响，界面分类标签才不会闪动
    let filtered = db::search_tasks(&conn, Some("评审"), None, None, 50, 0).unwrap();
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.work_dirs.len(), all.work_dirs.len());
}
