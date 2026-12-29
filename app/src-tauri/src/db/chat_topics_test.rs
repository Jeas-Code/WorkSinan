use super::*;
use crate::db;

fn fixture() -> (tempfile::TempDir, Connection, String, ChatTopic, ChatTopic) {
    let dir = tempfile::tempdir().unwrap();
    let c = db::init(&dir.path().join("topics.db")).unwrap();
    db::seed_default_employees(&c, true).unwrap();
    let g = db::seed_default_chat_group(&c).unwrap().unwrap().id;
    c.execute(
        "INSERT INTO projects(id,name) VALUES ('p','A'),('q','B')",
        [],
    )
    .unwrap();
    let a = create(&c, &g, "p", "话题一", None).unwrap();
    let b = create(&c, &g, "p", "话题二", None).unwrap();
    (dir, c, g, a, b)
}

fn msg(group: &str, topic: Option<&str>, text: &str) -> ChatMessage {
    ChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        group_id: group.into(),
        topic_id: topic.map(str::to_owned),
        sender_type: "user".into(),
        sender_id: "user".into(),
        content: text.into(),
        mentions: vec![],
        reply_to_id: None,
        linked_task_ids: vec![],
        tool_calls_log: vec![],
        attachments: vec![],
        status: "done".into(),
        created_at: db::now_string(),
        updated_at: db::now_string(),
    }
}

#[test]
fn filter_topic_before_history_limit_and_deny_cross_replies() {
    let (_dir, c, g, a, b) = fixture();
    let one = msg(&g, Some(&a.id), "话题 A 的内容");
    db::insert_chat_message(&c, &one).unwrap();
    for _ in 0..4 {
        db::insert_chat_message(&c, &msg(&g, Some(&b.id), "话题 B 的内容")).unwrap();
    }
    db::insert_chat_message(&c, &msg(&g, None, "公共讨论")).unwrap();
    assert_eq!(
        db::list_topic_messages(&c, &g, Some(&a.id), 1).unwrap()[0].id,
        one.id
    );
    assert_eq!(db::list_chat_messages(&c, &g, 10).unwrap().len(), 1);
    let mut reply = msg(&g, Some(&b.id), "跨话题");
    reply.reply_to_id = Some(one.id);
    assert!(db::insert_chat_message(&c, &reply).is_err());
    assert!(source(&c, "another", Some(&a.id)).is_err());
    archive(&c, &g, &a.id, true).unwrap();
    assert!(db::insert_chat_message(&c, &msg(&g, Some(&a.id), "只读")).is_err());
    assert_eq!(
        db::list_topic_messages(&c, &g, Some(&a.id), 20)
            .unwrap()
            .len(),
        1
    );
    assert!(db::insert_chat_message(&c, &msg(&g, Some(&b.id), "仍可接力")).is_ok());
}

#[test]
fn forward_preview_is_read_only_and_confirmation_copies_exact_safe_text_once() {
    let (_dir, c, g, a, b) = fixture();
    let dest = create(&c, &g, "q", "目标", None).unwrap();
    let mut original = msg(&g, Some(&a.id), "@all 请核对数字\nC:\\Work A\\file.txt\n[文档](https://example.test)\n计划 abcdef12\n共享附件 订单.xlsx\n摘要如下");
    original.linked_task_ids = vec!["abcdef12-task".into()];
    original.mentions = vec!["emp".into()];
    original.attachments = vec![db::Attachment {
        id: "file".into(),
        name: "订单.xlsx".into(),
        rel_path: "data/a".into(),
        size: 1,
        kind: "text".into(),
    }];
    db::insert_chat_message(&c, &original).unwrap();
    assert!(forward::preview(&c, &original.id, &g, &b.id).is_err());
    let p = forward::preview(&c, &original.id, &g, &dest.id).unwrap();
    assert_eq!(p.text, "＠all 请核对数字\n摘要如下");
    assert!(forward::confirm(&c, &p.receipt, false).is_err());
    assert!(db::list_topic_messages(&c, &g, Some(&dest.id), 50)
        .unwrap()
        .is_empty());
    let sent = forward::confirm(&c, &p.receipt, true).unwrap();
    assert_eq!(sent.content, p.text);
    assert_eq!(sent.topic_id, Some(dest.id.clone()));
    assert!(
        sent.mentions.is_empty()
            && sent.attachments.is_empty()
            && sent.linked_task_ids.is_empty()
            && sent.reply_to_id.is_none()
    );
    assert!(forward::confirm(&c, &p.receipt, true).is_err());
    assert_eq!(
        db::list_topic_messages(&c, &g, Some(&dest.id), 50)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn forwarding_rejects_content_permission_and_archive_changes() {
    let (_dir, c, g, a, _) = fixture();
    let dest = create(&c, &g, "q", "目标", None).unwrap();
    let original = msg(&g, Some(&a.id), "计划摘要");
    db::insert_chat_message(&c, &original).unwrap();
    let preview = || forward::preview(&c, &original.id, &g, &dest.id).unwrap();
    let p = preview();
    c.execute(
        "UPDATE chat_messages SET content='更新后的摘要' WHERE id=?1",
        [&original.id],
    )
    .unwrap();
    assert!(forward::confirm(&c, &p.receipt, true).is_err());
    let p = preview();
    c.execute("UPDATE digital_employees SET enabled=0", [])
        .unwrap();
    assert!(forward::confirm(&c, &p.receipt, true).is_err());
    let p = preview();
    archive(&c, &g, &dest.id, true).unwrap();
    assert!(forward::confirm(&c, &p.receipt, true).is_err());
    assert!(db::list_topic_messages(&c, &g, Some(&dest.id), 50)
        .unwrap()
        .is_empty());
}

#[test]
fn project_chat_context_excludes_other_topics_and_folder_memory() {
    let (dir, c, g, a, b) = fixture();
    let group = db::get_chat_group(&c, &g).unwrap().unwrap();
    let employee = db::list_employees(&c, true).unwrap().remove(0);
    let history = vec![
        msg(&g, Some(&a.id), "VISIBLE-MARKER"),
        msg(&g, Some(&b.id), "OTHER-TOPIC-MARKER"),
        msg(&g, None, "PUBLIC-MARKER"),
    ];
    let root = dir.path();
    std::fs::write(root.join("MEMORY.md"), "PRIVATE-MARKER").unwrap();
    for hop in [0, 1] {
        let prompt = crate::chat_orchestrator::build_chat_context_md_for_hop(
            &c,
            root,
            "test-endpoint",
            &group,
            &employee,
            &history[0],
            &history,
            &std::collections::HashMap::new(),
            root.to_str(),
            3,
            None,
            hop,
        );
        assert!(prompt.contains("VISIBLE-MARKER"));
        assert!(!prompt.contains("OTHER-TOPIC-MARKER"));
        assert!(!prompt.contains("PUBLIC-MARKER"));
        assert!(!prompt.contains("PRIVATE-MARKER"));
    }
    let private = crate::quick_chat::build_workspace_context_block(
        &c,
        root,
        "test-endpoint",
        "会议纪要",
        root.to_str(),
        3,
    );
    assert!(!private.contains("PRIVATE-MARKER") && !private.contains("test-endpoint"));
}

#[test]
fn task_scope_comes_from_message_and_cannot_be_overridden() {
    let (_dir, c, g, a, _b) = fixture();
    let one = msg(&g, Some(&a.id), "主题任务");
    db::insert_chat_message(&c, &one).unwrap();
    let mut t = Task::new("单据".into(), String::new(), None, false, vec![]);
    t.source_message_id = Some(one.id);
    t.project_id = Some("q".into());
    assert!(db::insert_task(&c, &t).is_err());
    t.project_id = None;
    db::insert_task(&c, &t).unwrap();
    let task = db::get_task(&c, &t.id).unwrap().unwrap();
    assert_eq!(task.project_id.as_deref(), Some("p"));
    assert_eq!(task.topic_id.as_deref(), Some(a.id.as_str()));
    assert!(c
        .execute("UPDATE tasks SET project_id='q' WHERE id=?1", [&t.id])
        .is_err());
    assert!(archive(&c, &g, &a.id, true).is_err());
    let public = msg(&g, None, "待归类");
    db::insert_chat_message(&c, &public).unwrap();
    t.source_message_id = Some(public.id);
    t.id = uuid::Uuid::new_v4().to_string();
    db::insert_task(&c, &t).unwrap();
    assert_eq!(
        db::get_task(&c, &t.id).unwrap().unwrap().blocked.as_deref(),
        Some("pending_project")
    );
}
