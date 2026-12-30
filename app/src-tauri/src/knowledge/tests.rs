use super::*;
fn fixture() -> (tempfile::TempDir, Connection) {
    let t = tempfile::tempdir().unwrap();
    let c = db::init(&t.path().join("data/test.db")).unwrap();
    std::fs::create_dir_all(t.path().join("data/knowledge")).unwrap();
    (t, c)
}
fn doc(c: &Connection, root: &Path, key: &str, text: &str) -> String {
    let rel = format!("knowledge/{key}.md");
    std::fs::write(root.join("data").join(&rel), text).unwrap();
    workspace::sync_specific_documents(c, root, std::slice::from_ref(&rel)).unwrap()[0]
        .id
        .clone()
}
fn confirm(c: &Connection, root: &Path, id: &str, n: usize) {
    let version = current(c, id).unwrap();
    let last: i64 = c
        .query_row(
            "SELECT COALESCE(max(id),0) FROM kb_reviews WHERE version=?",
            [version],
            |r| r.get(0),
        )
        .unwrap();
    run(c,root,"review",&json!({"doc":id,"version":version,"decision":"confirmed","note":"核验原件","line":n,"last":last})).unwrap();
}
#[test]
fn changed_metric_and_dependent_result_only() {
    let (dir, c) = fixture();
    let root = dir.path();
    let id = doc(&c, root, "本月", "收入 100 万\n成本 60 万\n毛利润 40 万");
    let other = doc(&c, root, "上月", "收入 100 万");
    confirm(&c, root, &other, 1);
    for n in 1..=3 {
        confirm(&c, root, &id, n)
    }
    let before = current(&c, &id).unwrap();
    assert_eq!(
        id,
        doc(&c, root, "本月", "收入 120 万\n成本 60 万\n毛利润 40 万")
    );
    let result = view(&c, &id).unwrap();
    assert_eq!(result.status, "conflict");
    assert_eq!(result.usable(), "成本 60 万");
    assert!(!result.context().contains("120"));
    assert_eq!(view(&c, &other).unwrap().usable(), "收入 100 万");
    let prior = run(&c, root, "history", &json!({"doc":id,"version":before})).unwrap();
    assert!(prior.as_str().unwrap().contains("100 万"));
    assert!(run(
        &c,
        root,
        "review",
        &json!({"doc":id,"version":before,"line":1,"note":"旧审批","decision":"confirmed","last":0})
    )
    .is_err());
}
#[test]
fn independently_approved_evidence_is_reused_and_invalidated() {
    let (dir, c) = fixture();
    let root = dir.path();
    let text = "资料归档前应核对文件完整性";
    let a = doc(&c, root, "制度", text);
    let b = doc(&c, root, "摘要", &format!("{text}\n当月收入 100 万"));
    assert_eq!(verify(&c, &b, 100).unwrap(), 0);
    confirm(&c, root, &a, 0);
    let args = json!({"doc":a,"version":current(&c,&a).unwrap(),"enable":true});
    run(&c, root, "authority", &args).unwrap();
    assert_eq!(verify(&c, &b, 100).unwrap(), 1);
    assert_eq!(verify(&c, &b, 100).unwrap(), 0);
    assert_eq!(view(&c, &b).unwrap().usable(), text);
    doc(&c, root, "制度", "原制度已替换");
    assert!(view(&c, &b).unwrap().usable().is_empty());
}
#[test]
fn full_review_cannot_override_unread_and_old_approval() {
    let (dir, c) = fixture();
    let root = dir.path();
    let id = doc(&c, root, "混排", "### 第 6 页\n未完整读取\n收入 100 万");
    let a = json!({"doc":id,"version":current(&c,&id).unwrap(),"note":"核验","decision":"confirmed","last":0});
    assert!(run(&c, root, "review", &a).is_err());
    assert_eq!(
        run(&c, root, "list", &json!({})).unwrap()["docs"][0]["status"],
        "pending"
    );
    let id = doc(&c, root, "条款", "合同金额 100 万");
    let a = json!({"doc":id,"version":current(&c,&id).unwrap(),"note":"已核对","decision":"confirmed","last":0});
    run(&c, root, "review", &a).unwrap();
    assert!(run(&c, root, "review", &a).is_err());
}
#[test]
fn source_authorization_does_not_send_document_content() {
    let (dir, c) = fixture();
    for bad in [
        "https://example.org/doc?q=abc",
        "http://example.org/doc",
        "https://localhost/private",
        "https://example.org/doc#anchor",
    ] {
        assert!(run(
            &c,
            dir.path(),
            "site",
            &json!({"url":bad,"topic":"手册","published":"2020-01-01","expires":"2099-12-31"})
        )
        .is_err())
    }
    let text = "手册明确要求保存独立的工作副本";
    let id = doc(&c, dir.path(), "知识", text);
    run(&c,dir.path(),"site",&json!({"url":"https://example.org/doc","topic":"手册","published":"2020-01-01","expires":"2099-12-31"})).unwrap();
    c.execute(
        "UPDATE kb_sites SET content=?,revision=1,checked=? WHERE id=1",
        params![text, db::now_string()],
    )
    .unwrap();
    assert_eq!(verify(&c, &id, 100).unwrap(), 1);
    assert_eq!(view(&c, &id).unwrap().usable(), text);
    run(&c, dir.path(), "revoke", &json!({"site":1})).unwrap();
    assert!(view(&c, &id).unwrap().usable().is_empty());
}

#[test]
#[ignore = "only with WORKSINAN_VERIFY_DB; SQLite snapshot, no scheduler or external calls"]
fn read_only_inventory_rehearsal() {
    let src =
        std::path::PathBuf::from(std::env::var_os("WORKSINAN_VERIFY_DB").expect("请指定来源库"));
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("sample.db");
    let from =
        Connection::open_with_flags(&src, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    from.backup(rusqlite::DatabaseName::Main, &path, None)
        .unwrap();
    drop(from);
    let c = db::init(&path).unwrap();
    let old_count: i64 = c
        .query_row(
            "SELECT count(*) FROM documents WHERE doc_type='knowledge'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let start = std::time::Instant::now();
    let inventory = run(&c, temp.path(), "list", &json!({})).unwrap();
    let docs = inventory["docs"].as_array().unwrap();
    assert_eq!(docs.len() as i64, old_count);
    println!(
        "Knowledge snapshot: {} documents, local database inventory {:?}.",
        docs.len(),
        start.elapsed()
    );
    let before: i64 = c
        .query_row("SELECT count(*) FROM kb_versions", [], |r| r.get(0))
        .unwrap();
    for doc in docs {
        let info = run(&c, temp.path(), "detail", doc).unwrap();
        assert_eq!(info["version"], doc["version"]);
    }
    assert_eq!(
        c.query_row("SELECT count(*) FROM kb_versions", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        before
    );
    assert_eq!(
        c.query_row("SELECT count(*) FROM kb_checks", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}
