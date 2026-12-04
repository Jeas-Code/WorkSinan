use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use rusqlite::Connection;
use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::config::ConfigBundle;
use crate::db;
use crate::runner::{self, EventSink, RunningProc};
use crate::workspace;

/// 主动工作引擎：定时巡检待办任务，在额度与并发允许时自动派发
pub fn start_scheduler(
    app: AppHandle,
    db: Arc<Mutex<Connection>>,
    cfg: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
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
                let candidates = {
                    match db.lock() {
                        Ok(conn) => match db::pending_tasks(&conn, 100) {
                            Ok(tasks) => tasks
                                .into_iter()
                                .filter(|t| {
                                    t.auto_run
                                        && t.status == "todo"
                                        && t.assigned_tool
                                            .as_ref()
                                            .map(|k| cli_tools.contains(k))
                                            .unwrap_or(false)
                                })
                                .collect::<Vec<_>>(),
                            Err(e) => {
                                eprintln!("[scheduler] 读取待办失败: {e}");
                                Vec::new()
                            }
                        },
                        Err(_) => Vec::new(),
                    }
                };

                if !candidates.is_empty() {
                    let active = running.lock().map(|m| m.len()).unwrap_or(max_concurrency);
                    let mut started = 0usize;
                    for task in candidates {
                        if active + started >= max_concurrency {
                            break;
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
                                started += 1;
                                let _ = app.emit(
                                    "tasks-changed",
                                    json!({ "reason": "auto-dispatch", "taskId": task.id }),
                                );
                            }
                            Err(e) => {
                                eprintln!("[scheduler] 任务 {} 自动派发跳过: {}", task.id, e);
                            }
                        }
                    }
                }
            }

            let sleep_seconds = if enabled { interval_seconds } else { 5 };
            tokio::time::sleep(Duration::from_secs(sleep_seconds)).await;
        }
    });
}

/// 监听 data/meetings 目录，自动把新放入的 Markdown 同步进数据库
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
    std::fs::create_dir_all(&meetings).map_err(|e| format!("创建会议目录失败: {e}"))?;

    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })
    .map_err(|e| format!("创建文件监听器失败: {e}"))?;
    watcher
        .watch(&meetings, RecursiveMode::Recursive)
        .map_err(|e| format!("监听会议目录失败: {e}"))?;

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
                        let _ = app.emit(
                            "meeting-added",
                            json!({ "title": doc.title, "relPath": doc.rel_path }),
                        );
                    }
                    let _ = app.emit("documents-changed", json!({}));
                }
                Err(e) => eprintln!("[watcher] 同步会议文档失败: {e}"),
            }
        }
    });

    Ok(())
}
