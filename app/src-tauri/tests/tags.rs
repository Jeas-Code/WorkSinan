use worksinan_lib::db::{self, Task, TASK_TAG_MAX};

fn task_with(title: &str, tags: &[&str]) -> Task {
    let mut task = Task::new(title.to_string(), String::new(), None, false, Vec::new());
    task.tags = db::normalize_tags(&tags.iter().map(|t| t.to_string()).collect::<Vec<_>>())
        .expect("标签规范化");
    task
}

fn open_db() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempfile::tempdir().expect("临时目录");
    let conn = db::init(&dir.path().join("data").join("work_assistant.db")).expect("初始化数据库");
    (dir, conn)
}

#[test]
fn create_tag_trims_hashes_and_is_idempotent() {
    let (_dir, conn) = open_db();

    let first = db::create_tag(&conn, "  #产品  ").expect("创建标签");
    assert_eq!(first.name, "产品");
    assert_eq!(first.task_count, 0);

    // 同名（规范化后）再建一次不应报错，也不应产生重复
    let again = db::create_tag(&conn, "产品").expect("重复创建");
    assert_eq!(again.name, "产品");
    assert_eq!(db::list_tags(&conn).unwrap().len(), 1);
}

#[test]
fn normalize_tags_dedupes_and_rejects_overflow() {
    let tags = db::normalize_tags(&[
        "产品".to_string(),
        " 产品 ".to_string(),
        "".to_string(),
        "#运营".to_string(),
    ])
    .expect("规范化");
    assert_eq!(tags, vec!["产品".to_string(), "运营".to_string()]);

    let too_many: Vec<String> = (0..(TASK_TAG_MAX + 1))
        .map(|i| format!("标签{i}"))
        .collect();
    assert!(db::normalize_tags(&too_many).is_err(), "超过上限应报错");

    let too_long = "字".repeat(db::TAG_MAX_LEN + 1);
    assert!(db::normalize_tags(&[too_long]).is_err(), "超长标签应报错");
}

#[test]
fn delete_tag_strips_it_from_tasks() {
    let (_dir, conn) = open_db();
    db::create_tag(&conn, "产品").expect("创建标签");
    db::create_tag(&conn, "运营").expect("创建标签");

    let mut first = task_with("任务一", &["产品", "运营"]);
    first.id = "tag-a".to_string();
    let mut second = task_with("任务二", &["产品"]);
    second.id = "tag-b".to_string();
    let third = {
        let mut task = task_with("任务三", &[]);
        task.id = "tag-c".to_string();
        task
    };
    for task in [&first, &second, &third] {
        db::insert_task(&conn, task).expect("写入任务");
    }

    let touched = db::delete_tag(&conn, "产品").expect("删除标签");
    assert_eq!(touched, 2, "应返回被摘掉标签的任务数");

    let stored = db::get_task(&conn, "tag-a").unwrap().expect("任务存在");
    assert_eq!(stored.tags, vec!["运营".to_string()]);
    let untouched = db::get_task(&conn, "tag-c").unwrap().expect("任务存在");
    assert!(untouched.tags.is_empty());

    let remaining: Vec<String> = db::list_tags(&conn)
        .unwrap()
        .into_iter()
        .map(|tag| tag.name)
        .collect();
    assert_eq!(remaining, vec!["运营".to_string()]);
}

#[test]
fn list_tags_counts_usage_and_keeps_unused_tags() {
    let (_dir, conn) = open_db();
    db::create_tag(&conn, "闲置").expect("创建标签");

    let mut a = task_with("任务一", &["产品"]);
    a.id = "count-a".to_string();
    let mut b = task_with("任务二", &["产品", "运营"]);
    b.id = "count-b".to_string();
    db::insert_task(&conn, &a).expect("写入任务");
    db::insert_task(&conn, &b).expect("写入任务");

    let tags = db::list_tags(&conn).expect("列出标签");
    let by_name: Vec<(String, i64)> = tags
        .iter()
        .map(|tag| (tag.name.clone(), tag.task_count))
        .collect();
    assert_eq!(
        by_name,
        vec![
            ("产品".to_string(), 2),
            ("运营".to_string(), 1),
            ("闲置".to_string(), 0),
        ],
        "按使用量倒序，未使用的注册标签也要列出"
    );
}

#[test]
fn task_tags_round_trip_through_create_and_update() {
    let (_dir, conn) = open_db();
    let mut task = task_with("带标签的任务", &["产品", "运营"]);
    task.id = "round-trip".to_string();
    db::insert_task(&conn, &task).expect("写入任务");

    let stored = db::get_task(&conn, "round-trip")
        .unwrap()
        .expect("任务存在");
    assert_eq!(stored.tags, vec!["产品".to_string(), "运营".to_string()]);

    let mut edited = stored.clone();
    edited.tags = vec!["运营".to_string()];
    db::update_task(&conn, &edited).expect("更新任务");
    let reloaded = db::get_task(&conn, "round-trip")
        .unwrap()
        .expect("任务存在");
    assert_eq!(reloaded.tags, vec!["运营".to_string()]);
}
