use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use worksinan_lib::db::{self, Task};
use worksinan_lib::runner::{self, EventSink, RunKind, RunningProc};

struct TestSink;

impl EventSink for TestSink {
    fn log(&self, _task_id: &str, _line: &str) {}
    fn status(&self, _task_id: &str, _status: &str, _progress: i64) {}
    fn notify(&self, _title: &str, _body: &str) {}
}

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

fn task_status(conn: &rusqlite::Connection, id: &str) -> String {
    conn.query_row("SELECT status FROM tasks WHERE id=?1", [id], |r| r.get(0))
        .unwrap()
}

/// 应用重启时，桌面 AI 里的任务可能仍在执行：不能被当成“中断”复位成失败，
/// 也不能关闭 run 记录，否则 MCP claimToken 失效、AI 无法再回传完成。
#[test]
fn desktop_run_survives_restart_reset() {
    let (dir, db_handle) = setup();
    let (task, run_id) = {
        let conn = db_handle.lock().unwrap();
        let task = seed(dir.path(), &conn, "workbuddy_desktop", "running");
        let run_id = db::insert_run(&conn, &task.id, "workbuddy_desktop", "desktop", "run.log")
            .expect("写入执行记录");
        (task, run_id)
    };

    let changed = {
        let conn = db_handle.lock().unwrap();
        db::reset_interrupted_tasks(&conn).expect("复位中断任务")
    };
    assert_eq!(changed, 0, "外部执行不应被复位");

    let conn = db_handle.lock().unwrap();
    assert_eq!(task_status(&conn, &task.id), "running");
    assert_eq!(
        db::latest_open_run(&conn, &task.id).unwrap(),
        Some(run_id),
        "claimToken 必须保持有效"
    );
}

/// CLI 子进程随应用退出而中断，重启后仍应复位为失败并关闭执行记录。
#[test]
fn cli_run_is_reset_after_restart() {
    let (dir, db_handle) = setup();
    let task = {
        let conn = db_handle.lock().unwrap();
        let task = seed(dir.path(), &conn, "claude_cli", "running");
        db::insert_run(&conn, &task.id, "claude_cli", "cli", "run.log").expect("写入执行记录");
        task
    };

    let changed = {
        let conn = db_handle.lock().unwrap();
        db::reset_interrupted_tasks(&conn).expect("复位中断任务")
    };
    assert_eq!(changed, 1);

    let conn = db_handle.lock().unwrap();
    assert_eq!(task_status(&conn, &task.id), "failed");
    assert_eq!(db::latest_open_run(&conn, &task.id).unwrap(), None);
}

/// 重启接管后，桌面任务应重新占位，用户仍可点“标记完成”收尾。
#[test]
fn adopted_desktop_run_can_still_be_completed() {
    let (dir, db_handle) = setup();
    let task = {
        let conn = db_handle.lock().unwrap();
        let task = seed(dir.path(), &conn, "workbuddy_desktop", "running");
        db::insert_run(&conn, &task.id, "workbuddy_desktop", "desktop", "run.log")
            .expect("写入执行记录");
        task
    };
    let running = Arc::new(Mutex::new(HashMap::<String, RunningProc>::new()));
    let sink: Arc<dyn EventSink> = Arc::new(TestSink);

    let adopted = runner::adopt_external_runs(dir.path(), &db_handle, &running, &sink);
    assert_eq!(adopted, 1);
    assert!(running.lock().unwrap().contains_key(&task.id));

    runner::complete_desktop_task(&db_handle, &running, dir.path(), &task.id, "重启后完成")
        .expect("接管后仍可手动完成");

    let conn = db_handle.lock().unwrap();
    assert_eq!(task_status(&conn, &task.id), "waiting_review");
}
