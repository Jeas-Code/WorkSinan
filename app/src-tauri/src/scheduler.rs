use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::config::ConfigBundle;
use crate::db;
use crate::logging;
use crate::runner::{self, EventSink, RunningProc};
use crate::workspace;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerSkip {
    pub task_id: String,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SchedulerStatus {
    pub enabled: bool,
    pub last_patrol_at: Option<String>,
    pub scanned: usize,
    pub dispatched: usize,
    pub skipped: Vec<SchedulerSkip>,
    pub next_run_at: Option<String>,
}

fn append_patrol_log(cfg: &Arc<RwLock<ConfigBundle>>, message: &str) {
    if let Ok(bundle) = cfg.read() {
        logging::append_app_log(&bundle.workspace_root, message);
    }
}

/// 主动工作引擎：定时巡检待办任务，在额度与并发允许时自动派发
pub fn start_scheduler(
    app: AppHandle,
    db: Arc<Mutex<Connection>>,
    cfg: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    status: Arc<Mutex<SchedulerStatus>>,
    sink: Arc<dyn EventSink>,
) {
    tauri::async_runtime::spawn(async move {
        loop {
            let (enabled, interval_seconds, max_concurrency, cli_tools, ordered_cli_tools) = {
                match cfg.read() {
                    Ok(bundle) => {
                        let mut cli = HashSet::new();
                        let mut ordered_cli = Vec::new();
                        for key in crate::config::ordered_tool_keys(&bundle.tools.tools) {
                            if let Some(tool) = bundle.tools.tools.get(&key) {
                                if tool.mode == "cli" {
                                    cli.insert(key.clone());
                                    ordered_cli.push((key, tool.clone()));
                                }
                            }
                        }
                        (
                            bundle.tools.scheduler.enabled,
                            bundle.tools.scheduler.interval_seconds.clamp(10, 3600),
                            bundle.tools.scheduler.max_concurrency.max(1),
                            cli,
                            ordered_cli,
                        )
                    }
                    Err(_) => (false, 60, 1, HashSet::new(), Vec::new()),
                }
            };

            if enabled {
                // 1. 先检查并触发到期的定时触发器（Cron / 周期任务）
                let now_str = db::now_string();
                let due_triggers = match db.lock() {
                    Ok(conn) => db::list_due_triggers(&conn, &now_str).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                if !due_triggers.is_empty() {
                    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
                    let mut fired = 0usize;
                    if let Ok(conn) = db.lock() {
                        for trigger in due_triggers {
                            let title = trigger.task_title.replace("{date}", &today);
                            let desc = trigger.task_description.replace("{date}", &today);
                            let mut task = db::Task::new(
                                title.clone(),
                                desc,
                                trigger.assigned_tool.clone(),
                                trigger.auto_run,
                                trigger.context_doc_ids.clone(),
                            );
                            task.work_dir = trigger.work_dir.clone();
                            task.verify_cmd = trigger.verify_cmd.clone();
                            task.auto_approve = trigger.auto_approve;
                            task.max_retries = trigger.max_retries;
                            task.priority = trigger.priority;
                            task.tags = trigger.tags.clone();
                            if db::insert_task(&conn, &task).is_ok() {
                                fired += 1;
                                if let Ok(next_at) = db::compute_next_run(
                                    &trigger.schedule_kind,
                                    &trigger.schedule_value,
                                ) {
                                    let _ = db::mark_trigger_fired(
                                        &conn,
                                        &trigger.id,
                                        &now_str,
                                        &next_at,
                                    );
                                }
                                sink.notify(
                                    "定时触发器已生成任务",
                                    &format!("「{}」已自动加入待办队列", title),
                                );
                            }
                        }
                    }
                    if fired > 0 {
                        let _ = app.emit(
                            "tasks-changed",
                            json!({ "reason": "trigger-fired", "count": fired }),
                        );
                    }
                }

                // 2. 扫描待办队列并按优先级派发
                let pending = match db.lock() {
                    Ok(conn) => db::pending_tasks(&conn, 100).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                let scanned = pending.len();
                let mut skipped: Vec<SchedulerSkip> = Vec::new();
                let mut candidates: Vec<(db::Task, Option<String>)> = Vec::new();
                for task in pending {
                    if !task.auto_run {
                        continue;
                    }
                    // 校验前置依赖链：全部前置任务必须已 done，否则暂缓派发
                    if !task.depends_on.is_empty() {
                        let mut waiting = Vec::new();
                        let mut failed_deps = Vec::new();
                        if let Ok(conn) = db.lock() {
                            for dep_id in &task.depends_on {
                                match db::get_task(&conn, dep_id).ok().flatten() {
                                    Some(dep) if dep.status == "done" => {}
                                    Some(dep) if dep.status == "failed" => {
                                        failed_deps.push(dep.title);
                                    }
                                    Some(dep) => waiting.push(dep.title),
                                    None => waiting.push(dep_id.clone()),
                                }
                            }
                        }
                        if !failed_deps.is_empty() {
                            skipped.push(SchedulerSkip {
                                task_id: task.id.clone(),
                                title: task.title.clone(),
                                reason: format!("前置任务已失败：{}", failed_deps.join("、")),
                            });
                            continue;
                        }
                        if !waiting.is_empty() {
                            skipped.push(SchedulerSkip {
                                task_id: task.id.clone(),
                                title: task.title.clone(),
                                reason: format!("等待前置任务完成：{}", waiting.join("、")),
                            });
                            continue;
                        }
                    }

                    match task.assigned_tool.clone() {
                        None => {
                            // 数据驱动智能路由：优先按同目录/同标签/全局历史通过率与耗时挑选最优可用 CLI 工具
                            let auto_key = db.lock().ok().and_then(|conn| {
                                crate::advisor::recommend_tool_for_task(
                                    &conn,
                                    &ordered_cli_tools,
                                    task.work_dir.as_deref(),
                                    &task.tags,
                                )
                                .map(|rec| rec.tool_key)
                            });
                            match auto_key {
                                Some(key) => candidates.push((task, Some(key))),
                                None => skipped.push(SchedulerSkip {
                                    task_id: task.id.clone(),
                                    title: task.title.clone(),
                                    reason: "未分配 AI 工具，且当前无可用 CLI 工具".to_string(),
                                }),
                            }
                        }
                        Some(key) if !cli_tools.contains(&key) => skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: format!("工具 {key} 不是 CLI 模式或未在配置中启用"),
                        }),
                        Some(key) => candidates.push((task, Some(key))),
                    }
                }

                let active = running
                    .lock()
                    .map(|m| runner::active_task_count(&m))
                    .unwrap_or(max_concurrency);
                let mut slots = max_concurrency.saturating_sub(active);
                let mut dispatched = 0usize;
                for (task, resolved_tool_key) in candidates {
                    if slots == 0 {
                        skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: format!("并发已满（{}）", max_concurrency),
                        });
                        continue;
                    }
                    match runner::dispatch(
                        db.clone(),
                        cfg.clone(),
                        running.clone(),
                        task.id.clone(),
                        resolved_tool_key,
                        sink.clone(),
                    )
                    .await
                    {
                        Ok(_) => {
                            dispatched += 1;
                            slots -= 1;
                            let _ = app.emit(
                                "tasks-changed",
                                json!({ "reason": "auto-dispatch", "taskId": task.id }),
                            );
                        }
                        Err(e) => skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: e,
                        }),
                    }
                }

                let next_run_at = (chrono::Local::now()
                    + chrono::Duration::seconds(interval_seconds as i64))
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
                if let Ok(mut guard) = status.lock() {
                    // 只在有意义的状态变化时通知前端，避免每轮巡检无条件 emit
                    let changed = !guard.enabled
                        || guard.scanned != scanned
                        || guard.dispatched != dispatched
                        || guard.skipped != skipped;
                    *guard = SchedulerStatus {
                        enabled: true,
                        last_patrol_at: Some(db::now_string()),
                        scanned,
                        dispatched,
                        skipped: skipped.clone(),
                        next_run_at: Some(next_run_at),
                    };
                    if changed {
                        let _ = app.emit("scheduler-status", guard.clone());
                    }
                }
                append_patrol_log(
                    &cfg,
                    &format!(
                        "[scheduler] 巡检完成：待办 {scanned}，派发 {dispatched}，跳过 {}",
                        skipped.len()
                    ),
                );
                for skip in &skipped {
                    append_patrol_log(
                        &cfg,
                        &format!(
                            "[scheduler] 跳过任务 {}（{}）：{}",
                            skip.task_id, skip.title, skip.reason
                        ),
                    );
                }
            } else if let Ok(mut guard) = status.lock() {
                let changed = guard.enabled || guard.last_patrol_at.is_none();
                guard.enabled = false;
                guard.next_run_at = None;
                if changed {
                    let _ = app.emit("scheduler-status", guard.clone());
                }
            }

            let sleep_seconds = if enabled { interval_seconds } else { 5 };
            tokio::time::sleep(Duration::from_secs(sleep_seconds)).await;
        }
    });
}

/// 监听 data/meetings 与 data/knowledge 目录，自动把外部新增或修改的 Markdown 同步进数据库
pub fn start_meeting_watcher(
    app: AppHandle,
    db: Arc<Mutex<Connection>>,
    cfg: Arc<RwLock<ConfigBundle>>,
    slot: Arc<Mutex<Option<notify::RecommendedWatcher>>>,
) -> Result<(), String> {
    if let Ok(mut guard) = slot.lock() {
        guard.take();
    }
    let root = cfg
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let meetings: PathBuf = root.join("data").join("meetings");
    let knowledge: PathBuf = root.join("data").join("knowledge");
    std::fs::create_dir_all(&meetings).map_err(|e| format!("创建会议目录失败: {e}"))?;
    std::fs::create_dir_all(&knowledge).map_err(|e| format!("创建知识库目录失败: {e}"))?;

    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(|e| format!("创建文件监听器失败: {e}"))?;
    watcher
        .watch(&meetings, RecursiveMode::Recursive)
        .map_err(|e| format!("监听会议目录失败: {e}"))?;
    watcher
        .watch(&knowledge, RecursiveMode::Recursive)
        .map_err(|e| format!("监听知识库目录失败: {e}"))?;

    if let Ok(mut guard) = slot.lock() {
        *guard = Some(watcher);
    }

    std::thread::spawn(move || {
        let mut last_emit: Option<Instant> = None;
        for res in rx {
            let Ok(event) = res else { continue };
            if matches!(event.kind, notify::EventKind::Access(_)) {
                continue;
            }
            if let Some(last) = last_emit {
                if last.elapsed() < Duration::from_millis(700) {
                    continue;
                }
            }
            last_emit = Some(Instant::now());
            let auto_extract = cfg
                .read()
                .map(|b| b.tools.scheduler.auto_extract_meeting_todos)
                .unwrap_or(false);
            let Ok(conn) = db.lock() else { continue };
            match workspace::sync_documents(&conn, &root) {
                Ok(added) => {
                    let mut created_todos = 0usize;
                    let mut advisor_hits = 0usize;
                    for doc in added {
                        if doc.doc_type == "meeting" {
                            let _ = app.emit(
                                "meeting-added",
                                json!({ "title": doc.title, "relPath": doc.rel_path }),
                            );
                            if let Ok(ingested) =
                                crate::advisor::ingest_meeting_document(&conn, &root, &doc)
                            {
                                advisor_hits +=
                                    ingested.insights_created + ingested.memories_created;
                            }
                            if auto_extract {
                                if let Ok(raw) = workspace::read_document(&root, &doc.rel_path) {
                                    let todos = workspace::extract_todos(&raw);
                                    for todo in todos {
                                        let mut task = db::Task::new(
                                            todo.text,
                                            format!("由会议纪要「{}」自动提取", doc.title),
                                            None,
                                            false,
                                            vec![doc.id.clone()],
                                        );
                                        task.tags = vec!["会议待办".to_string()];
                                        if db::insert_task(&conn, &task).is_ok() {
                                            created_todos += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if created_todos > 0 {
                        let _ = app.emit(
                            "tasks-changed",
                            json!({ "reason": "meeting-auto-extract", "count": created_todos }),
                        );
                    }
                    if advisor_hits > 0 {
                        let _ = app.emit(
                            "insights-changed",
                            json!({ "reason": "meeting-semantic-ingest", "count": advisor_hits }),
                        );
                    }
                    let _ = app.emit("documents-changed", json!({}));
                }
                Err(e) => {
                    logging::append_app_log(&root, &format!("[watcher] 同步文档失败: {e}"));
                }
            }
        }
    });

    Ok(())
}
