use std::time::{Duration, Instant};
use worksinan_lib::{db, projects, workspace};

#[test]
fn report_from_topic_through_dependencies_and_review() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let c = db::init(&root.join("data/report.db")).unwrap();
    db::seed_default_employees(&c, true).unwrap();
    let group = db::seed_default_chat_group(&c).unwrap().unwrap().id;
    c.execute_batch("INSERT INTO projects(id,name) VALUES ('a','渠道甲'),('b','渠道乙');")
        .unwrap();
    let topic = db::chat_topics::create(&c, &group, "a", "月报", None).unwrap();
    let doc_path = workspace::create_document(root, "knowledge", "通用制度", &[]).unwrap();
    workspace::save_document(root, &doc_path, "通用制度第二版").unwrap();
    workspace::sync_specific_documents(&c, root, std::slice::from_ref(&doc_path)).unwrap();
    let doc = db::get_document_by_rel(&c, &doc_path).unwrap().unwrap();
    c.execute("UPDATE documents SET project_id='b' WHERE id=?1", [&doc.id])
        .unwrap();
    assert!(projects::read_document(&c, root, Some("a"), &doc.id).is_err());
    c.execute(
        "INSERT INTO share_grants VALUES(?1,'a','fixed','通用制度第一版',CURRENT_TIMESTAMP)",
        [&doc.id],
    )
    .unwrap();
    assert_eq!(
        projects::read_document(&c, root, Some("a"), &doc.id).unwrap(),
        "通用制度第一版"
    );
    c.execute(
        "INSERT INTO chat_messages(id,group_id,topic_id,sender_type,content,created_at,updated_at)
       VALUES ('msg',?1,?2,'user','制作月报',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
        [&group, &topic.id],
    )
    .unwrap();
    let order = db::Task::new("订单".into(), String::new(), None, false, vec![]);
    let compare = db::Task::new("同比".into(), String::new(), None, false, vec![]);
    for item in [&order, &compare] {
        let mut t = item.clone();
        t.project_id = Some("a".into());
        db::insert_task(&c, &t).unwrap();
    }
    let mut report = db::Task::new(
        "月报".into(),
        String::new(),
        None,
        false,
        vec![doc.id.clone()],
    );
    report.source_message_id = Some("msg".into());
    report.depends_on = vec![order.id.clone(), compare.id.clone()];
    report.weak_depends_on = vec![compare.id.clone()];
    db::insert_task(&c, &report).unwrap();
    let id = report.id.clone();
    let report = db::get_task(&c, &id).unwrap().unwrap();
    assert_eq!(report.topic_id, Some(topic.id));
    assert_eq!(report.project_id.as_deref(), Some("a"));
    let w = projects::Waiver {
        revision: report.revision,
        reason: "先制作初稿".into(),
        dependencies: vec![(compare.id, 0)],
    };
    assert!(projects::guard(&c, &report, Some(&w)).is_err());
    db::set_task_status(&c, &order.id, "done", Some(100)).unwrap();
    assert!(projects::guard(&c, &report, None).is_err());
    projects::guard(&c, &report, Some(&w)).unwrap();
    db::set_task_dispatch(&c, &id, "sample", "outputs/month").unwrap();
    db::set_task_clarification_question(&c, &id, "退款口径？").unwrap();
    assert!(db::apply_review(&c, &id, true, "不可提前验收").is_err());
    db::answer_task_clarification(&c, &id, "按发生日").unwrap();
    let resumed = db::get_task(&c, &id).unwrap().unwrap();
    assert!(projects::guard(&c, &resumed, Some(&w)).is_err());
    db::set_task_status(&c, &w.dependencies[0].0, "done", Some(100)).unwrap();
    projects::guard(&c, &resumed, None).unwrap();
    db::set_task_dispatch(&c, &id, "sample", "outputs/month").unwrap();
    db::set_task_status(&c, &id, "waiting_review", Some(100)).unwrap();
    db::apply_review(&c, &id, true, "核对通过").unwrap();
    assert!(db::answer_task_clarification(&c, &id, "旧回答").is_err());
    c.execute("DELETE FROM share_grants WHERE document_id=?1", [&doc.id])
        .unwrap();
    assert!(projects::read_document(&c, root, Some("a"), &doc.id).is_err());
    assert_eq!(db::get_task(&c, &id).unwrap().unwrap().status, "done");
}

#[test]
fn ten_thousand_tasks_preserve_pagination_and_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let c = db::init(&dir.path().join("scale.db")).unwrap();
    c.execute_batch("WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<10000)
        INSERT INTO tasks(id,title,created_at,updated_at)
        SELECT printf('sample-%05d',i),'样例月报 '||i,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP FROM seq;").unwrap();
    let mut query = vec![];
    let mut detail = vec![];
    for i in 0..31 {
        let start = Instant::now();
        let page = db::search_tasks(&c, Some("月报"), None, None, 50, 0).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(page.total, 10000);
        assert_eq!(page.items.len(), 50);
        let start = Instant::now();
        let task = db::get_task(&c, "sample-00001").unwrap().unwrap();
        let by_id = start.elapsed();
        assert_eq!(task.title, "样例月报 1");
        if i > 0 {
            query.push(elapsed);
            detail.push(by_id);
        }
    }
    fn p95(mut data: Vec<Duration>) -> Duration {
        data.sort_unstable();
        data[28]
    }
    println!(
        "10k samples, 30 warm runs, P95 first page {:?}, detail {:?}",
        p95(query),
        p95(detail)
    );
}
