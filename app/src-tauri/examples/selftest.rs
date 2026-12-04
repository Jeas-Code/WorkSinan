//! WorkSinan 链路自检工具
//!
//! 会真实调用 tools.yaml 里配置的 CLI 工具，跑通「建任务 → 派发 → 日志流 → 产物落盘 → 额度统计」。
//! 因此运行前必须至少配置一个可用的 CLI 工具（codex_cli / claude_cli ...），
//! 否则本示例会直接报错退出。
//!
//! 用法：
//!   cargo run --example selftest                      使用第一个可用的 CLI 工具跑完整链路
//!   WORKSINAN_SELFTEST_TOOL=claude_cli cargo run --example selftest   指定工具
//!   cargo run --example selftest -- --create-todo     仅创建一个待办任务（用于 MCP 联调）
//!   cargo run --example selftest -- --create-auto     创建自动执行任务并等待调度器派发

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use worksinan_lib::config;
use worksinan_lib::db;
use worksinan_lib::runner::{self, EventSink};
use worksinan_lib::workspace;

struct ConsoleSink;

impl EventSink for ConsoleSink {
    fn log(&self, task_id: &str, line: &str) {
        let short = &task_id[..task_id.len().min(8)];
        println!("[log][{short}] {line}");
    }

    fn status(&self, task_id: &str, status: &str, progress: i64) {
        let short = &task_id[..task_id.len().min(8)];
        println!("[status][{short}] {status} {progress}%");
    }

    fn notify(&self, title: &str, body: &str) {
        println!("[notify] {title} - {body}");
    }
}

/// 选取自检要调用的工具：优先 `WORKSINAN_SELFTEST_TOOL`，否则取第一个 CLI 模式工具。
/// 桌面工具在这里没法用——自检需要一个能拿到 stdout 的后台进程。
fn pick_cli_tool(bundle: &config::ConfigBundle) -> Result<String, String> {
    let tools = &bundle.tools.tools;
    if let Ok(explicit) = std::env::var("WORKSINAN_SELFTEST_TOOL") {
        let key = explicit.trim();
        if !key.is_empty() {
            if tools.contains_key(key) {
                return Ok(key.to_string());
            }
            return Err(format!("WORKSINAN_SELFTEST_TOOL={key} 不在 tools.yaml 里"));
        }
    }
    config::ordered_tool_keys(tools)
        .into_iter()
        .find(|key| {
            tools
                .get(key)
                .map(|tool| tool.mode == "cli")
                .unwrap_or(false)
        })
        .ok_or_else(|| {
            "tools.yaml 里没有可用的 CLI 工具，请先配置 codex_cli / claude_cli 后再自检".to_string()
        })
}

/// 产物目录里实际落了哪些文件；真实 CLI 的文件名不固定，只做展示不做硬断言
fn print_artifacts(dir: &str) {
    let path = std::path::Path::new(dir);
    let mut files: Vec<String> = std::fs::read_dir(path)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    println!("OUTPUT_DIR={dir}");
    println!("ARTIFACTS={}", files.join(", "));
}

#[tokio::main]
async fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let workspace_root = config::load_client_workspace();
    config::ensure_layout(&workspace_root)?;
    let bundle = config::load_config(&workspace_root)?;
    let db_path = workspace_root.join("data").join("work_assistant.db");
    let conn = db::init(&db_path)?;
    workspace::sync_documents(&conn, &workspace_root)?;

    let meeting = db::list_documents(&conn, Some("meeting"))?
        .into_iter()
        .next();
    let context_doc_ids: Vec<String> = meeting.iter().map(|doc| doc.id.clone()).collect();
    println!(
        "工作区: {}\n关联会议: {}",
        workspace_root.display(),
        meeting
            .as_ref()
            .map(|doc| doc.title.clone())
            .unwrap_or_else(|| "（无）".to_string())
    );

    if args.iter().any(|arg| arg == "--create-todo") {
        let task = db::Task::new(
            "MCP 联调：读取会议并提交完成摘要".to_string(),
            "通过 MCP 客户端领取该任务，读取关联会议文档，完成后调用 complete_task 提交摘要。"
                .to_string(),
            None,
            false,
            context_doc_ids,
        );
        db::insert_task(&conn, &task)?;
        println!("CREATED_TASK_ID={}", task.id);
        return Ok(());
    }

    let tool_key = pick_cli_tool(&bundle)?;
    println!("自检工具: {tool_key}");

    if args.iter().any(|arg| arg == "--create-auto") {
        let task = db::Task::new(
            "调度器自检：自动派发给 CLI 工具".to_string(),
            "验证 scheduler 定时扫描 auto_run 待办并派发，自动生成产物。".to_string(),
            Some(tool_key.clone()),
            true,
            context_doc_ids,
        );
        db::insert_task(&conn, &task)?;
        let task_id = task.id.clone();
        println!("AUTO_TASK_ID={task_id}，等待调度器派发（最多 150s）...");
        let deadline = Instant::now() + Duration::from_secs(150);
        loop {
            let current = db::get_task(&conn, &task_id)?;
            if let Some(task) = current {
                if task.status != "todo" && task.status != "running" {
                    println!("FINAL_STATUS={} PROGRESS={}", task.status, task.progress);
                    let dir = task.output_dir.clone().unwrap_or_else(|| {
                        runner::output_dir_for(&workspace_root, &task_id)
                            .display()
                            .to_string()
                    });
                    print_artifacts(&dir);
                    if task.status != "waiting_review" {
                        return Err(format!("调度器任务未成功: {}", task.status));
                    }
                    println!("SCHEDULER_OK");
                    return Ok(());
                }
            }
            if Instant::now() > deadline {
                return Err("等待调度器派发超时（150s），请确认 scheduler.enabled=true".to_string());
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    let task = db::Task::new(
        "链路自检：用真实 CLI 跑通派发与产物落盘".to_string(),
        "读取关联的会议文档，在当前产物目录产出交付说明，并输出 token 用量。".to_string(),
        Some(tool_key.clone()),
        false,
        context_doc_ids,
    );
    db::insert_task(&conn, &task)?;
    let task_id = task.id.clone();
    println!("TASK_ID={task_id}");

    let db_handle = Arc::new(Mutex::new(conn));
    let cfg_handle = Arc::new(RwLock::new(bundle));
    let running = Arc::new(Mutex::new(HashMap::new()));
    let sink: Arc<dyn EventSink> = Arc::new(ConsoleSink);

    runner::dispatch(
        db_handle.clone(),
        cfg_handle.clone(),
        running.clone(),
        task_id.clone(),
        None,
        sink,
    )
    .await?;

    let deadline = Instant::now() + Duration::from_secs(120);
    let final_task = loop {
        let current = {
            let conn = db_handle.lock().map_err(|_| "数据库锁失败".to_string())?;
            db::get_task(&conn, &task_id)?
        };
        if let Some(task) = current {
            if task.status != "running" {
                break task;
            }
        }
        if Instant::now() > deadline {
            return Err("等待任务结束超时（120s）".to_string());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };

    println!(
        "FINAL_STATUS={} PROGRESS={}",
        final_task.status, final_task.progress
    );
    let output_dir = final_task.output_dir.clone().unwrap_or_else(|| {
        runner::output_dir_for(&workspace_root, &task_id)
            .display()
            .to_string()
    });
    print_artifacts(&output_dir);
    println!("--- run.log tail ---");
    let log = runner::read_task_log(&workspace_root, &final_task);
    let tail: String = log
        .chars()
        .rev()
        .take(2400)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    println!("{tail}");

    {
        let conn = db_handle.lock().map_err(|_| "数据库锁失败".to_string())?;
        println!(
            "QUOTA {tool_key}: {:?}",
            db::quota_summary(&conn, &tool_key)?
        );
    }

    if final_task.status != "waiting_review" {
        return Err(format!("任务未进入待审核状态: {}", final_task.status));
    }
    if log.trim().is_empty() {
        return Err("任务没有任何日志输出，CLI 可能未真正启动".to_string());
    }
    println!("SELFTEST_OK");
    Ok(())
}
