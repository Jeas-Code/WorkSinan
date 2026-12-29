use std::sync::Arc;

use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use crate::{
    db::{self, Task},
    runner::{self, checkpoint, EventSink, RunKind, RunningProc},
    AppSink, AppState,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovery {
    run_id: i64,
    phase: String,
    revision: i64,
    files: usize,
    fingerprint: Vec<u8>,
    verify: bool,
    disabled: Option<String>,
}

fn candidate(conn: &Connection, id: &str) -> Result<Task, String> {
    let task = db::get_task(conn, id)?.ok_or("任务不存在")?;
    if task.status != "failed" || task.blocked.is_some() || task.clarification_question.is_some() {
        return Err("任务状态已变化，不能从失败状态恢复".into());
    }
    if let Some(project) = task.project_id.as_deref() {
        crate::projects::active(conn, project)?;
    }
    if db::latest_open_run(conn, id)?.is_some() {
        return Err("仍有未结束的执行，请先核对回执".into());
    }
    Ok(task)
}

fn preview(conn: &Connection, root: &std::path::Path, task: &Task) -> Result<Recovery, String> {
    let (run_id, phase) = checkpoint::latest(conn, &task.id)?;
    let mut state = Recovery {
        run_id,
        phase,
        revision: task.revision,
        files: 0,
        fingerprint: Vec::new(),
        verify: false,
        disabled: None,
    };
    let result = checkpoint::inventory(root, task).and_then(|(count, files)| {
        state.files = count;
        state.fingerprint = files;
        if count == 0 {
            return Err("没有有效交付文件，请先核对产物".into());
        }
        crate::projects::guard(conn, task, None)?;
        crate::goal_engine::policy::admission(conn, task)?;
        checkpoint::validate(conn, task, run_id, &state.phase, &state.fingerprint)
    });
    match result {
        Ok(verify) => state.verify = verify,
        Err(error) => state.disabled = Some(error),
    }
    Ok(state)
}

#[tauri::command]
pub fn task_recovery(state: State<'_, AppState>, id: String) -> Result<Recovery, String> {
    let root = super::task_root(&state)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用")?;
    preview(&conn, &root, &candidate(&conn, &id)?)
}

fn event(conn: &Connection, id: &str, action: &str, run: i64) -> Result<(), String> {
    conn.execute(
        "INSERT INTO task_events(task_id,action,revision,detail,created_at)
         SELECT id,?1,revision,?2,?3 FROM tasks WHERE id=?4",
        params![
            action,
            json!({"runId":run}).to_string(),
            db::now_string(),
            id
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn manual(conn: &Connection, task: &Task, run: i64) -> Result<(), String> {
    let changed = conn
        .execute(
            "UPDATE tasks SET status='todo',auto_run=0,progress=0,updated_at=?1,
            review_note='已人工核对上轮结果，等待手动派发'
         WHERE id=?2 AND status='failed' AND revision=?3 AND blocked IS NULL",
            params![db::now_string(), task.id, task.revision],
        )
        .map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("任务已变化，请重新核对".into());
    }
    event(conn, &task.id, "manual_requeue", run)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    id: String,
    revision: i64,
    run_id: i64,
    action: String,
    confirmed: bool,
    fingerprint: Vec<u8>,
}

fn check_request(conn: &Connection, request: &Request) -> Result<Task, String> {
    if !request.confirmed {
        return Err("请先核对产物和外部操作".into());
    }
    let task = candidate(conn, &request.id)?;
    if task.revision != request.revision || checkpoint::latest(conn, &task.id)?.0 != request.run_id
    {
        return Err("任务或执行轮次已变化，请重新核对".into());
    }
    Ok(task)
}

#[tauri::command]
pub async fn resolve_task_recovery(
    app: AppHandle,
    state: State<'_, AppState>,
    input: Request,
) -> Result<(), String> {
    let root = super::task_root(&state)?;
    let limit = state
        .config
        .read()
        .map_err(|_| "配置不可用")?
        .tools
        .scheduler
        .max_concurrency;
    let id = &input.id;
    let (task, proc, revision) = {
        let conn = state.db.lock().map_err(|_| "数据库不可用")?;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let task = check_request(&tx, &input)?;
        let mut map = state.running.lock().map_err(|_| "运行状态不可用")?;
        if map.contains_key(id) {
            return Err("上轮还未退出".into());
        }
        if input.action == "manual" {
            manual(&tx, &task, input.run_id)?;
            tx.commit().map_err(|e| e.to_string())?;
            drop(map);
            drop(conn);
            let _ = app.emit(
                "tasks-changed",
                json!({"reason":"manual-requeue","taskId":id}),
            );
            return Ok(());
        }
        let plan = preview(&tx, &root, &task)?;
        if let Some(error) = plan.disabled {
            return Err(error);
        }
        if plan.fingerprint != input.fingerprint
            || input.action != if plan.verify { "verify" } else { "deliver" }
        {
            return Err("产物或所需操作已变化，请刷新后核对".into());
        }
        if runner::active_task_count(&map) >= limit
            || task
                .work_dir
                .as_deref()
                .is_some_and(|dir| runner::work_dir_busy_by(&map, dir, Some(id)).is_some())
        {
            return Err("并发已满或目录占用，请稍后重试".into());
        }
        if !plan.verify {
            db::set_task_status(&tx, id, "waiting_review", Some(100))?;
            db::set_task_review_note(&tx, id, "已有产物经人工核对，等待验收")?;
            event(&tx, id, "resume_delivery", input.run_id)?;
            tx.commit().map_err(|e| e.to_string())?;
            drop(map);
            drop(conn);
            let _ = app.emit(
                "tasks-changed",
                json!({"reason":"resume-delivery","taskId":id}),
            );
            return Ok(());
        }
        let proc =
            RunningProc::new(0, "verify".into(), RunKind::Cli).with_work_dir(task.work_dir.clone());
        checkpoint::mark(&tx, input.run_id, "verifying")?;
        db::set_task_status(&tx, id, "running", Some(95))?;
        event(&tx, id, "resume_verification", input.run_id)?;
        let revision = db::get_task(&tx, id)?.ok_or("任务丢失")?.revision;
        tx.commit().map_err(|e| e.to_string())?;
        map.insert(id.clone(), proc.clone());
        (task, proc, revision)
    };
    let sink: Arc<dyn EventSink> = Arc::new(AppSink { app: app.clone() });
    let output = runner::artifact_dir(&root, &task);
    let work = task
        .work_dir
        .as_deref()
        .map(std::path::Path::new)
        .unwrap_or(&output);
    sink.status(id, "running", 95);
    // 这里只运行用户已核对的验收命令，绝不再次调用模型或重做外部操作。
    let check = runner::run_verify_command(
        work,
        task.verify_cmd.as_deref().unwrap_or_default(),
        &output.join("run.log"),
        id,
        &state.running,
        &proc.cancel,
        &sink,
    )
    .await;
    let outcome = (|| {
        let conn = state.db.lock().map_err(|_| "数据库不可用")?;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let current = db::get_task(&tx, id)?.ok_or("任务不存在")?;
        if current.status != "running"
            || current.revision != revision
            || checkpoint::latest(&tx, id)?.0 != input.run_id
        {
            return Err("恢复已中止或执行轮次已变化".to_string());
        }
        let result = check.and_then(|()| {
            if runner::is_aborted(&state.running, id) {
                return Err("已中止验收".into());
            }
            crate::projects::guard(&tx, &current, None)?;
            crate::goal_engine::policy::admission(&tx, &current)?;
            let (count, fingerprint) = checkpoint::inventory(&root, &current)?;
            if count == 0 || input.fingerprint != fingerprint {
                return Err("验收期间产物发生变化，请重新核对".into());
            }
            checkpoint::verified(&tx, input.run_id, &root, &current)
        });
        if result.is_ok() {
            db::set_task_status(&tx, id, "waiting_review", Some(100))?;
            db::set_task_review_note(&tx, id, "恢复验收已通过，等待人工审核")?;
            event(&tx, id, "resume_verified", input.run_id)?;
        } else {
            db::set_task_status(&tx, id, "failed", Some(95))?;
            db::set_task_review_note(&tx, id, "恢复验收未通过，请核对工作目录、产物与日志")?;
            event(&tx, id, "resume_failed", input.run_id)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        result
    })();
    if let Ok(mut map) = state.running.lock() {
        if map
            .get(id)
            .is_some_and(|running| Arc::ptr_eq(&running.token, &proc.token))
        {
            map.remove(id);
        }
    }
    let _ = app.emit(
        "tasks-changed",
        json!({"reason":"resume-finished","taskId":id}),
    );
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(mode: &str) -> (tempfile::TempDir, Connection, Task, i64) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let conn = db::init(&root.join("test.db")).unwrap();
        let mut t = Task::new(
            "月报".into(),
            "PRIVATE_TEST_MARKER".into(),
            None,
            true,
            vec![],
        );
        t.verify_cmd = Some("verification-placeholder".into());
        let dir = runner::output_dir_for(root, &t.id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("old.txt"), "上次遗留").unwrap();
        db::insert_task(&conn, &t).unwrap();
        let before = checkpoint::inventory(root, &t).unwrap().1;
        let tx = conn.unchecked_transaction().unwrap();
        db::set_task_dispatch(&tx, &t.id, mode, &dir.to_string_lossy()).unwrap();
        let run =
            checkpoint::begin(&tx, &t.id, mode, mode, &dir.join("run.log"), Some(before)).unwrap();
        tx.commit().unwrap();
        (temp, conn, t, run)
    }

    #[test]
    fn cloud_restart_never_replays_an_uncertain_action() {
        let (temp, conn, t, run) = sample("cloud");
        assert_eq!(db::reset_interrupted_tasks(&conn).unwrap(), 1);
        let failed = candidate(&conn, &t.id).unwrap();
        assert!(checkpoint::guard_restart(&conn, &failed).is_err());
        let state = preview(&conn, temp.path(), &failed).unwrap();
        assert!(state.disabled.is_some());
        let mut request = Request {
            id: t.id.clone(),
            revision: failed.revision,
            run_id: run,
            confirmed: false,
            action: "manual".into(),
            fingerprint: vec![],
        };
        assert!(check_request(&conn, &request).is_err());
        request.confirmed = true;
        let current = check_request(&conn, &request).unwrap();
        manual(&conn, &current, run).unwrap();
        let restored = db::get_task(&conn, &t.id).unwrap().unwrap();
        assert_eq!(restored.status, "todo");
        assert!(!restored.auto_run);
        assert!(check_request(&conn, &request).is_err());
        assert!(!checkpoint::can_retry_cloud("请求超时", false));
        assert!(!checkpoint::can_retry_cloud(
            "云端模型返回 HTTP 429 Too Many Requests",
            true
        ));
        assert!(checkpoint::can_retry_cloud(
            "云端模型返回 HTTP 429 Too Many Requests",
            false
        ));
    }

    #[test]
    fn dispatch_and_checkpoint_rollback_together() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::init(&dir.path().join("test.db")).unwrap();
        let task = Task::new("临时任务".into(), String::new(), None, false, vec![]);
        db::insert_task(&conn, &task).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        db::set_task_dispatch(&tx, &task.id, "cli", "example").unwrap();
        checkpoint::begin(
            &tx,
            &task.id,
            "cli",
            "cli",
            &dir.path().join("run.log"),
            Some(vec![]),
        )
        .unwrap();
        tx.rollback().unwrap();
        assert_eq!(
            db::get_task(&conn, &task.id).unwrap().unwrap().status,
            "todo"
        );
        assert_eq!(checkpoint::latest(&conn, &task.id).unwrap().0, 0);
    }

    #[test]
    fn inventory_uses_content_not_timestamps_and_limits_large_files() {
        let (temp, _, task, _) = sample("cli");
        let path = runner::output_dir_for(temp.path(), &task.id).join("old.txt");
        let before = checkpoint::inventory(temp.path(), &task).unwrap();
        let old = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::write(&path, "本轮结果").unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(old).unwrap();
        assert_ne!(checkpoint::inventory(temp.path(), &task).unwrap(), before);
        file.set_len(64 * 1024 * 1024 + 1).unwrap();
        assert!(checkpoint::inventory(temp.path(), &task).is_err());
    }

    #[test]
    fn only_current_output_and_valid_definition_can_resume() {
        let (temp, conn, t, run) = sample("cli");
        let root = temp.path();
        let dir = runner::output_dir_for(root, &t.id);
        checkpoint::mark(&conn, run, "generated").unwrap();
        db::reset_interrupted_tasks(&conn).unwrap();
        let mut failed = candidate(&conn, &t.id).unwrap();
        assert!(preview(&conn, root, &failed).unwrap().disabled.is_some());
        std::fs::write(dir.join("RESULT.md"), "本轮交付").unwrap();
        let resume = preview(&conn, root, &failed).unwrap();
        assert!(resume.disabled.is_none());
        assert!(resume.verify);
        checkpoint::verified(&conn, run, root, &failed).unwrap();
        let complete = preview(&conn, root, &failed).unwrap();
        assert!(!complete.verify && complete.disabled.is_none());
        std::fs::write(dir.join("RESULT.md"), "手工调整后需要重新核验").unwrap();
        assert!(preview(&conn, root, &failed).unwrap().verify);
        failed.verify_cmd = Some("different".into());
        assert!(preview(&conn, root, &failed).unwrap().disabled.is_some());
        let spec: String = conn
            .query_row(
                "SELECT recovery_spec FROM task_runs WHERE id=?1",
                [run],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!spec.contains("PRIVATE_TEST_MARKER"));
        assert!(!spec.contains("verification-placeholder"));
        assert_eq!(db::list_task_runs(&conn, &t.id).unwrap().len(), 1);
    }
}
