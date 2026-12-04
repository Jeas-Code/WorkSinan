use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use worksinan_lib::db::{self, Task};
use worksinan_lib::runner::{self, RunKind, RunningProc};

fn setup() -> (tempfile::TempDir, Arc<Mutex<rusqlite::Connection>>) {
    let dir = tempfile::tempdir().unwrap();
    for folder in ["data/knowledge", "data/meetings", "outputs", "trash"] {
        std::fs::create_dir_all(dir.path().join(folder)).unwrap();
    }
    let conn = db::init(&dir.path().join("data/work_assistant.db")).unwrap();
    (dir, Arc::new(Mutex::new(conn)))
}

fn seed(root: &std::path::Path, conn: &rusqlite::Connection, tool: &str, status: &str) -> Task {
    let mut task = Task::new(
        "桌面任务".to_string(),
        String::new(),
        Some(tool.to_string()),
        false,
        vec![],
    );
    task.status = status.to_string();
    task.output_dir = Some(
        root.join("outputs")
            .join(&task.id)
            .to_string_lossy()
            .to_string(),
    );
    db::insert_task(conn, &task).unwrap();
    task
}

#[test]
fn desktop_abort_releases_slot_and_marks_failed() {
    let (dir, db_handle) = setup();
    let task = {
        let conn = db_handle.lock().unwrap();
        seed(dir.path(), &conn, "workbuddy_desktop", "running")
    };
    let running = Arc::new(Mutex::new(HashMap::from([(
        task.id.clone(),
        RunningProc::new(0, "workbuddy_desktop".to_string(), RunKind::Desktop),
    )])));

    runner::abort_task(&db_handle, &running, &task.id).expect("中止桌面任务");
    assert!(
        running.lock().unwrap().get(&task.id).is_none(),
        "占位应被释放"
    );

    let conn = db_handle.lock().unwrap();
    let status: String = conn
        .query_row("SELECT status FROM tasks WHERE id=?1", [&task.id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(status, "failed");
    drop(conn);
    let _ = dir;
}

#[test]
fn complete_desktop_task_writes_result_and_moves_to_review() {
    let (dir, db_handle) = setup();
    let task = {
        let conn = db_handle.lock().unwrap();
        seed(dir.path(), &conn, "workbuddy_desktop", "running")
    };
    let running = Arc::new(Mutex::new(HashMap::from([(
        task.id.clone(),
        RunningProc::new(0, "workbuddy_desktop".to_string(), RunKind::Desktop),
    )])));

    runner::complete_desktop_task(
        &db_handle,
        &running,
        dir.path(),
        &task.id,
        "已在 WorkBuddy 完成",
    )
    .expect("手动完成");

    assert!(running.lock().unwrap().get(&task.id).is_none());
    let result = format!("outputs/{}/RESULT.md", task.id);
    let content = std::fs::read_to_string(dir.path().join(&result)).expect("应写入 RESULT.md");
    assert!(content.contains("已在 WorkBuddy 完成"), "{content}");

    let conn = db_handle.lock().unwrap();
    let status: String = conn
        .query_row("SELECT status FROM tasks WHERE id=?1", [&task.id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(status, "waiting_review");
}

#[test]
fn complete_desktop_task_rejects_untracked_task() {
    let (dir, db_handle) = setup();
    let task = {
        let conn = db_handle.lock().unwrap();
        // 没有 running 占位（例如 CLI 任务或已完成任务）
        seed(dir.path(), &conn, "claude_cli", "running")
    };
    let running = Arc::new(Mutex::new(HashMap::<String, RunningProc>::new()));
    let err =
        runner::complete_desktop_task(&db_handle, &running, dir.path(), &task.id, "x").unwrap_err();
    assert!(err.contains("桌面工具"), "{err}");
}

#[test]
fn complete_desktop_task_rejects_non_running_status() {
    let (dir, db_handle) = setup();
    let task = {
        let conn = db_handle.lock().unwrap();
        seed(dir.path(), &conn, "workbuddy_desktop", "todo")
    };
    let running = Arc::new(Mutex::new(HashMap::from([(
        task.id.clone(),
        RunningProc::new(0, "workbuddy_desktop".to_string(), RunKind::Desktop),
    )])));
    let err =
        runner::complete_desktop_task(&db_handle, &running, dir.path(), &task.id, "x").unwrap_err();
    assert!(err.contains("执行中"), "{err}");
}
