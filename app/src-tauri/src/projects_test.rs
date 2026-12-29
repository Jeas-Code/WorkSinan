use super::*;
fn setup() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::init(&dir.path().join("data/work_assistant.db")).unwrap();
    db.execute_batch("INSERT INTO projects(id,name) VALUES('a','财务'),('b','运营')")
        .unwrap();
    (dir, db)
}
fn task() -> db::Task {
    db::Task::new("核算".into(), String::new(), None, true, vec![])
}
#[test]
fn auto_review_requires_authorized_running_task() {
    let (_d, c) = setup();
    let mut t = task();
    t.auto_approve = true;
    db::insert_task(&c, &t).unwrap();
    assert!(db::auto_complete(&c, &t.id, "过期").is_err());
    db::set_task_dispatch(&c, &t.id, "local", "output").unwrap();
    assert!(db::apply_review(&c, &t.id, true, "提前").is_err());
    db::auto_complete(&c, &t.id, "通过").unwrap();
    assert!(db::auto_complete(&c, &t.id, "重复").is_err());
    assert!(db::answer_task_clarification(&c, &t.id, "过期").is_err());
}

#[test]
fn source_binding_is_scoped_and_replay_safe() {
    let (_d, c) = setup();
    let mut t = task();
    let source = Some("trigger:A".to_string());
    insert_event(&c, &mut t, source.clone(), Some("day1")).unwrap();
    assert!(guard(&c, &t, None).is_err());
    assert!(db::auto_pending(&c).unwrap().is_empty());
    assign(&c, std::slice::from_ref(&t.id), "a", true).unwrap();
    let mut replay = task();
    insert_event(&c, &mut replay, source.clone(), Some("day1")).unwrap();
    assert_eq!(replay.id, t.id);
    assert_eq!(replay.project_id.as_deref(), Some("a"));
    let mut next = task();
    insert_event(&c, &mut next, source, Some("day2")).unwrap();
    assert!(guard(&c, &next, None).is_ok());
    let mut other = task();
    bind_source(&c, &mut other, Some("trigger:B".into())).unwrap();
    assert_eq!(other.blocked.as_deref(), Some("pending_project"));
    assert_eq!(overview(&c).unwrap()["items"].as_array().unwrap().len(), 2);
}
#[test]
fn waiver_is_bound_to_both_revisions_and_never_overrides_strong() {
    let (_d, c) = setup();
    let up = task();
    db::insert_task(&c, &up).unwrap();
    let mut t = task();
    t.depends_on.push(up.id.clone());
    let w = Waiver {
        revision: 0,
        reason: "仅做框架".into(),
        dependencies: vec![(up.id.clone(), 0)],
    };
    assert!(guard(&c, &t, Some(&w)).is_err());
    t.weak_depends_on = t.depends_on.clone();
    assert!(guard(&c, &t, None).is_err());
    guard(&c, &t, Some(&w)).unwrap();
    db::set_task_status(&c, &up.id, "failed", None).unwrap();
    assert!(guard(&c, &t, Some(&w)).is_err());
    db::set_task_status(&c, &up.id, "done", Some(100)).unwrap();
    guard(&c, &t, None).unwrap();
}
#[test]
fn archive_rechecks_before_commit_and_prevents_late_dispatch() {
    let (_d, c) = setup();
    assert!(archive(&c, "a", true).unwrap().is_empty());
    let mut t = task();
    t.project_id = Some("a".into());
    db::insert_task(&c, &t).unwrap();
    db::set_task_status(&c, &t.id, "waiting_review", Some(100)).unwrap();
    assert_eq!(archive(&c, "a", false).unwrap().len(), 1);
    db::apply_review(&c, &t.id, true, "通过").unwrap();
    assert!(db::apply_review(&c, &t.id, false, "过期").is_err());
    assert_eq!(overview(&c).unwrap()["today"], 1);
    assert!(archive(&c, "a", false).unwrap().is_empty());
    assert!(db::set_task_status(&c, &t.id, "running", None).is_err());
    let mut other = task();
    other.project_id = Some("a".into());
    assert!(db::insert_task(&c, &other).is_err());
    other.project_id = Some("b".into());
    db::insert_task(&c, &other).unwrap();
}
#[test]
fn snapshots_survive_edits_but_not_revocation() {
    let (dir, c) = setup();
    let root = dir.path();
    let path = workspace::create_document(root, "knowledge", "制度", &[]).unwrap();
    workspace::save_document(root, &path, "退款口径初版").unwrap();
    workspace::sync_specific_documents(&c, root, std::slice::from_ref(&path)).unwrap();
    let id = db::get_document_by_rel(&c, &path).unwrap().unwrap().id;
    c.execute("UPDATE documents SET project_id='a' WHERE id=?1", [&id])
        .unwrap();
    assert!(read_document(&c, root, Some("b"), &id).is_err());
    grant(&c, root, &id, "b", "fixed").unwrap();
    for i in 1..=21 {
        workspace::save_document(root, &path, &format!("第{i}次修改")).unwrap();
    }
    assert_eq!(
        read_document(&c, root, Some("b"), &id).unwrap(),
        "退款口径初版"
    );
    grant(&c, root, &id, "b", "live").unwrap();
    assert_eq!(
        read_document(&c, root, Some("b"), &id).unwrap(),
        "第21次修改"
    );
    grant(&c, root, &id, "b", "revoke").unwrap();
    assert!(read_document(&c, root, Some("b"), &id).is_err());
}
#[test]
fn conflict_cursor_handles_same_timestamp_and_backend_page_cap() {
    let (_d, c) = setup();
    for i in 0..201 {
        let id = format!("{i:03}");
        c.execute("INSERT INTO conflict_tickets(id,subject_key,candidate_id,candidate_value,created_at) VALUES (?1,'退款',?1,'示例','2026-01-31')",[id]).unwrap();
    }
    assert_eq!(db::count_open_conflict_tickets(&c), 201);
    let first = db::conflict_page(&c, None, Some("open"), 200, 0).unwrap();
    let last = db::conflict_page(&c, None, Some("open"), 100, 200).unwrap();
    assert_eq!(first.len(), 200);
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].id, "200");
}

#[test]
fn paged_tasks_keep_stable_ids_and_complete_totals() {
    let (_d, c) = setup();
    let tx = c.unchecked_transaction().unwrap();
    let mut first = String::new();
    for i in 0..600 {
        let mut t = task();
        if i == 0 {
            first = t.id.clone()
        }
        if i < 101 {
            t.status = "waiting_review".into()
        }
        db::insert_task(&tx, &t).unwrap();
    }
    tx.commit().unwrap();
    assert_eq!(
        db::search_tasks(&c, None, None, None, 100, 500)
            .unwrap()
            .items
            .len(),
        100
    );
    assert_eq!(
        db::search_tasks(&c, None, Some("waiting_review"), None, 100, 100)
            .unwrap()
            .items
            .len(),
        1
    );
    assert_eq!(
        db::search_tasks(&c, Some(&first), None, None, 100, 0)
            .unwrap()
            .items[0]
            .id,
        first
    );
}
