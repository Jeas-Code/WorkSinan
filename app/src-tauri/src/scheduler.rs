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
    let Ok(bundle) = cfg.read() else { return };
    let dir = bundle.workspace_root.join("logs");
    let _ = std::fs::create_dir_all(&dir);
    let line = format!("[{}] {}\n", db::now_string(), message);
    let path = dir.join("app.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 5 * 1024 * 1024 {
            let _ = std::fs::rename(&path, dir.join("app.log.1"));
        }
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let _ = file.write_all(line.as_bytes());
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
            let (enabled, interval_seconds, max_concurrency, cli_tools) = {
                match cfg.read() {
                    Ok(bundle) => {
                        let mut cli = HashSet::new();
                        for (key, tool) in &bundle.tools.tools {
                            if tool.mode == "cli" {
                                cli.insert(key.clone());
                            }
                        }
                        (
                            bundle.tools.scheduler.enabled,
                            bundle.tools.scheduler.interval_seconds.clamp(10, 3600),
                            bundle.tools.scheduler.max_concurrency.max(1),
                            cli,
                        )
                    }
                    Err(_) => (false, 60, 1, HashSet::new()),
                }
            };

            if enabled {
                let pending = match db.lock() {
                    Ok(conn) => db::pending_tasks(&conn, 100).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                let scanned = pending.len();
                let mut skipped: Vec<SchedulerSkip> = Vec::new();
                let mut candidates = Vec::new();
                for task in pending {
                    if !task.auto_run {
                        continue;
                    }
                    match task.assigned_tool.clone() {
                        None => skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: "未分配 AI 工具".to_string(),
                        }),
                        Some(key) if !cli_tools.contains(&key) => skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: format!("工具 {key} 不是 CLI 模式或未在配置中启用"),
                        }),
                        Some(_) => candidates.push(task),
                    }
                }

                let active = running.lock().map(|m| m.len()).unwrap_or(max_concurrency);
                let mut slots = max_concurrency.saturating_sub(active);
                let mut dispatched = 0usize;
                for task in candidates {
                    if slots == 0 {
                        skipped.push(SchedulerSkip {
                            task_id: task.id.clone(),
                            title: task.title.clone(),
                            reason: format!("并发已满（{}）", max_concurrency),
                        });
                        continue;
                    }
                    let tool_key = task.assigned_tool.clone();
                    match runner::dispatch(
                        db.clone(),
                        cfg.clone(),
                        running.clone(),
                        task.id.clone(),
                        tool_key,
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
            let Ok(conn) = db.lock() else { continue };
            match workspace::sync_documents(&conn, &root) {
                Ok(added) => {
                    for doc in added {
                        if doc.doc_type == "meeting" {
                            let _ = app.emit(
                                "meeting-added",
                                json!({ "title": doc.title, "relPath": doc.rel_path }),
                            );
                        }
                    }
                    let _ = app.emit("documents-changed", json!({}));
                }
                Err(e) => {
                    let dir = root.join("logs");
                    let _ = std::fs::create_dir_all(&dir);
                    if let Ok(mut file) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(dir.join("app.log"))
                    {
                        use std::io::Write;
                        let _ = writeln!(
                            file,
                            "[{}] [watcher] 同步会议文档失败: {e}",
                            db::now_string()
                        );
                    }
                }
            }
        }
    });

    Ok(())
}
