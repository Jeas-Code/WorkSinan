use std::path::Path;

use worksinan_lib::db::{self, Task};

fn sample_task() -> Task {
    Task {
        id: "task-edit-1".to_string(),
        title: "原始需求".to_string(),
        description: "描述".to_string(),
        status: "todo".to_string(),
        assigned_tool: Some("claude".to_string()),
        auto_run: false,
        context_doc_ids: Vec::new(),
        attachments: Vec::new(),
        tags: Vec::new(),
        work_dir: None,
        priority: 0,
        depends_on: Vec::new(),
        weak_depends_on: Vec::new(),
        project_id: None,
        autonomy_mode: None,
        topic_id: None,
        scheduled_at: None,
        blocked: None,
        source_key: None,
        revision: 0,
        verify_cmd: None,
        auto_approve: false,
        max_retries: 0,
        retry_count: 0,
        rework_count: 0,
        max_reworks: db::DEFAULT_MAX_REWORKS,
        clarification_question: None,
        clarification_answer: None,
        employee_id: None,
        source_group_id: None,
        source_message_id: None,
        goal_id: None,
        milestone_id: None,
        output_dir: None,
        progress: 0,
        review_note: None,
        reviewed_at: None,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

/// 被驳回的任务改写后，旧的驳回原因必须清空，否则列表会一直显示上一轮的审核结论。
#[test]
fn editing_rejected_task_clears_review_state() {
    let dir = tempfile::tempdir().expect("临时目录");
    let conn = db::init(&dir.path().join("work_assistant.db")).expect("初始化数据库");

    db::insert_task(&conn, &sample_task()).expect("写入任务");
    assert!(db::apply_review(&conn, "task-edit-1", false, "过期操作").is_err());
    db::set_task_status(&conn, "task-edit-1", "waiting_review", Some(100)).unwrap();
    db::apply_review(&conn, "task-edit-1", false, "缺少数据来源").expect("写入驳回结论");

    let rejected = db::get_task(&conn, "task-edit-1")
        .unwrap()
        .expect("任务存在");
    assert_eq!(rejected.status, "todo");
    assert_eq!(rejected.review_note.as_deref(), Some("缺少数据来源"));

    let mut edited = rejected.clone();
    edited.title = "补充数据来源后的需求".to_string();
    db::update_task(&conn, &edited).expect("更新任务");

    let stored = db::get_task(&conn, "task-edit-1")
        .unwrap()
        .expect("任务存在");
    assert_eq!(stored.title, "补充数据来源后的需求");
    assert!(stored.review_note.is_none(), "编辑后不应保留旧的驳回原因");
    assert!(stored.reviewed_at.is_none(), "编辑后审核时间也应清空");
    // 编辑不改变生命周期状态，任务仍留在待执行队列里
    assert_eq!(stored.status, "todo");
}

/// 文档重命名后 ID 会变化，任务里的旧引用必须替换成新 ID，
/// 否则派发时知识库 / 会议纪要正文会丢失。
#[test]
fn document_rename_keeps_task_reference() {
    let dir = tempfile::tempdir().expect("临时目录");
    let conn = db::init(&dir.path().join("work_assistant.db")).expect("初始化数据库");

    let mut task = sample_task();
    task.context_doc_ids = vec!["old-doc-id".to_string(), "other-doc-id".to_string()];
    db::insert_task(&conn, &task).expect("写入任务");

    let changed = db::replace_context_doc_id(&conn, "old-doc-id", "new-doc-id").expect("替换引用");
    assert_eq!(changed, 1);

    let stored = db::get_task(&conn, "task-edit-1")
        .unwrap()
        .expect("任务存在");
    assert_eq!(
        stored.context_doc_ids,
        vec!["new-doc-id".to_string(), "other-doc-id".to_string()]
    );
}

/// 编辑只应影响内容与审核字段，创建时间、产物目录等身份信息保持原样。
#[test]
fn editing_task_preserves_identity_fields() {
    let dir = tempfile::tempdir().expect("临时目录");
    let conn = db::init(&dir.path().join("work_assistant.db")).expect("初始化数据库");

    let mut task = sample_task();
    task.output_dir = Some(
        Path::new("outputs")
            .join("task-edit-1")
            .to_string_lossy()
            .to_string(),
    );
    db::insert_task(&conn, &task).expect("写入任务");
    let original = db::get_task(&conn, "task-edit-1")
        .unwrap()
        .expect("任务存在");

    let mut edited = original.clone();
    edited.title = "新标题".to_string();
    edited.assigned_tool = Some("codex".to_string());
    db::update_task(&conn, &edited).expect("更新任务");

    let stored = db::get_task(&conn, "task-edit-1")
        .unwrap()
        .expect("任务存在");
    assert_eq!(stored.id, original.id);
    assert_eq!(stored.created_at, original.created_at);
    assert_eq!(stored.output_dir, original.output_dir);
    assert_eq!(stored.assigned_tool.as_deref(), Some("codex"));
}
