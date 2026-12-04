pub mod config;
pub mod db;
pub mod mcp;
pub mod runner;
pub mod scheduler;
pub mod workspace;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::config::ConfigBundle;
use crate::db::{Document, QuotaLog, Task};
use crate::mcp::{McpShared, McpStatus};
use crate::runner::{EventSink, RunningProc};

// ------------------------------------------------------------------ 事件出口

struct AppSink {
    app: AppHandle,
}

impl EventSink for AppSink {
    fn log(&self, task_id: &str, line: &str) {
        let _ = self
            .app
            .emit("task-log", json!({ "taskId": task_id, "line": line }));
    }

    fn status(&self, task_id: &str, status: &str, progress: i64) {
        let _ = self.app.emit(
            "task-updated",
            json!({ "taskId": task_id, "status": status, "progress": progress }),
        );
    }

    fn notify(&self, title: &str, body: &str) {
        use tauri_plugin_notification::NotificationExt;
        let _ = self
            .app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show();
    }

    fn output_changed(&self, task_id: &str) {
        let _ = self
            .app
            .emit("task-output", json!({ "taskId": task_id }));
    }

    fn clipboard(&self, text: &str) {
        use tauri_plugin_clipboard_manager::ClipboardExt;
        let _ = self.app.clipboard().write_text(text);
    }
}

// ------------------------------------------------------------------ 应用状态

pub struct AppState {
    db: Arc<Mutex<Connection>>,
    config: Arc<RwLock<ConfigBundle>>,
    running: Arc<Mutex<HashMap<String, RunningProc>>>,
    watcher: Arc<Mutex<Option<notify::RecommendedWatcher>>>,
    mcp_status: Arc<Mutex<McpStatus>>,
    mcp_shutdown: Arc<Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
}

// ------------------------------------------------------------------ DTO

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SchedulerDto {
    enabled: bool,
    interval_seconds: u64,
    max_concurrency: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct McpConfigDto {
    host: String,
    port: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolInfoDto {
    key: String,
    name: String,
    mode: String,
    executable: String,
    context_file: String,
    mcp_enabled: bool,
    quota_type: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapDto {
    workspace_root: String,
    outputs_root: String,
    tools_yaml: String,
    scheduler: SchedulerDto,
    mcp: McpConfigDto,
    tools: Vec<ToolInfoDto>,
    mcp_status: McpStatus,
    app_version: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolQuotaDto {
    key: String,
    name: String,
    mode: String,
    quota_type: Option<String>,
    level: String,
    ratio: f64,
    message: String,
    calls_5h: i64,
    calls_today: i64,
    calls_month: i64,
    input_tokens_month: i64,
    output_tokens_month: i64,
    cost_month: f64,
    warn_threshold: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolProbeDto {
    key: String,
    name: String,
    mode: String,
    executable: String,
    found: bool,
    version: Option<String>,
    path: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct McpClientDto {
    key: String,
    name: String,
    path: String,
    exists: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct McpSnippetDto {
    url: String,
    json: String,
    cli: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewTaskDto {
    title: String,
    description: Option<String>,
    context_doc_ids: Option<Vec<String>>,
    assigned_tool: Option<String>,
    auto_run: Option<bool>,
}

// ------------------------------------------------------------------ 辅助

fn build_bootstrap(state: &AppState) -> Result<BootstrapDto, String> {
    let bundle = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?;
    let mut tools = Vec::new();
    for key in config::ordered_tool_keys(&bundle.tools.tools) {
        if let Some(tool) = bundle.tools.tools.get(&key) {
            tools.push(ToolInfoDto {
                key: key.clone(),
                name: tool.name.clone(),
                mode: tool.mode.clone(),
                executable: tool.executable.clone(),
                context_file: tool
                    .context_file
                    .clone()
                    .unwrap_or_else(|| "AGENTS.md".to_string()),
                mcp_enabled: tool.mcp_enabled,
                quota_type: tool.quota.as_ref().map(|q| q.quota_type.clone()),
            });
        }
    }
    let mcp_status = state
        .mcp_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    Ok(BootstrapDto {
        workspace_root: bundle.workspace_root.to_string_lossy().to_string(),
        outputs_root: bundle
            .workspace_root
            .join("outputs")
            .to_string_lossy()
            .to_string(),
        tools_yaml: bundle.raw_yaml.clone(),
        scheduler: SchedulerDto {
            enabled: bundle.tools.scheduler.enabled,
            interval_seconds: bundle.tools.scheduler.interval_seconds,
            max_concurrency: bundle.tools.scheduler.max_concurrency,
        },
        mcp: McpConfigDto {
            host: config::sanitize_mcp_host(&bundle.tools.mcp_server.host),
            port: bundle.tools.mcp_server.port,
        },
        tools,
        mcp_status,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

fn append_app_log(root: &Path, message: &str) {
    let dir = root.join("logs");
    let _ = fs::create_dir_all(&dir);
    let line = format!("[{}] {}\n", db::now_string(), message);
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("app.log"))
    {
        use std::io::Write;
        let _ = file.write_all(line.as_bytes());
    }
}

fn setup_tray(app: &AppHandle) -> Result<(), String> {
    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let quit = MenuItem::with_id(app, "quit", "退出 WorkAssistant", true, None::<&str>)
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let menu = Menu::with_items(app, &[&show, &quit])
        .map_err(|e| format!("创建托盘菜单失败: {e}"))?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))
        .map_err(|e| format!("加载托盘图标失败: {e}"))?;

    TrayIconBuilder::with_id("workassistant-tray")
        .icon(icon)
        .tooltip("WorkAssistant")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        })
        .build(app)
        .map_err(|e| format!("创建系统托盘失败: {e}"))?;
    Ok(())
}

fn launch_mcp(app: &AppHandle, state: &AppState) {
    let (tx, mut rx) = tokio::sync::watch::channel(false);
    if let Ok(mut guard) = state.mcp_shutdown.lock() {
        *guard = Some(tx);
    }
    let shared = Arc::new(McpShared {
        db: state.db.clone(),
        cfg: state.config.clone(),
        running: state.running.clone(),
        sink: Arc::new(AppSink { app: app.clone() }),
    });
    let status = state.mcp_status.clone();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        mcp::serve(shared, status.clone(), async move {
            let _ = rx.changed().await;
        })
        .await;
        let snapshot = status.lock().map(|s| s.clone()).unwrap_or_default();
        let _ = app_handle.emit("mcp-status-changed", snapshot);
    });
}

async fn restart_mcp(app: &AppHandle, state: &AppState) -> Result<(), String> {
    if let Ok(mut guard) = state.mcp_shutdown.lock() {
        if let Some(tx) = guard.take() {
            let _ = tx.send(true);
        }
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    launch_mcp(app, state);
    tokio::time::sleep(Duration::from_millis(400)).await;
    Ok(())
}

// ------------------------------------------------------------------ 初始化

fn init_app(app: &AppHandle) -> Result<(), String> {
    let root = config::load_client_workspace();
    config::ensure_layout(&root)?;
    config::save_client_workspace(&root)?;
    let bundle = config::load_config(&root)?;
    let host = config::sanitize_mcp_host(&bundle.tools.mcp_server.host);
    let port = bundle.tools.mcp_server.port;

    let db_path = root.join("data").join("work_assistant.db");
    let conn = db::init(&db_path)?;
    workspace::sync_documents(&conn, &root)?;

    let state = AppState {
        db: Arc::new(Mutex::new(conn)),
        config: Arc::new(RwLock::new(bundle)),
        running: Arc::new(Mutex::new(HashMap::new())),
        watcher: Arc::new(Mutex::new(None)),
        mcp_status: Arc::new(Mutex::new(McpStatus {
            running: false,
            url: format!("http://{host}:{port}/mcp"),
            error: None,
            started_at: None,
        })),
        mcp_shutdown: Arc::new(Mutex::new(None)),
    };
    app.manage(state);

    let state = app.state::<AppState>();
    setup_tray(app)?;
    launch_mcp(app, &state);
    scheduler::start_scheduler(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.running.clone(),
        Arc::new(AppSink { app: app.clone() }),
    );
    if let Err(e) = scheduler::start_meeting_watcher(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.watcher.clone(),
    ) {
        append_app_log(&root, &format!("[watcher] 启动会议目录监听失败: {e}"));
    }
    append_app_log(&root, "WorkAssistant 启动完成");
    Ok(())
}

// ------------------------------------------------------------------ 命令：基础

#[tauri::command]
fn get_bootstrap(state: State<'_, AppState>) -> Result<BootstrapDto, String> {
    build_bootstrap(&state)
}

#[tauri::command]
fn open_workspace_dir(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .to_string_lossy()
        .to_string();
    app.opener()
        .open_path(root, None::<String>)
        .map_err(|e| format!("打开工作区失败: {e}"))
}

#[tauri::command]
fn open_output_dir(app: AppHandle, path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let target = PathBuf::from(path.trim());
    if target.as_os_str().is_empty() {
        return Err("产物目录为空".to_string());
    }
    if !target.exists() {
        return Err(format!("产物目录不存在: {}", target.display()));
    }
    app.opener()
        .open_path(target.to_string_lossy().to_string(), None::<String>)
        .map_err(|e| format!("打开产物目录失败: {e}"))
}

#[tauri::command]
fn open_document(app: AppHandle, state: State<'_, AppState>, rel_path: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let path = workspace::resolve_doc_path(&root, &rel_path)?;
    app.opener()
        .open_path(path.to_string_lossy().to_string(), None::<String>)
        .map_err(|e| format!("打开文档失败: {e}"))
}

// ------------------------------------------------------------------ 命令：知识库 / 会议

#[tauri::command]
fn list_documents(
    state: State<'_, AppState>,
    doc_type: Option<String>,
) -> Result<Vec<Document>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_documents(&conn, doc_type.as_deref())
}

#[tauri::command]
fn read_document_content(
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<String, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::read_document(&root, &rel_path)
}

#[tauri::command]
fn create_document(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_type: String,
    title: String,
    tags: Option<Vec<String>>,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let rel_path =
        workspace::create_document(&root, &doc_type, &title, &tags.unwrap_or_default())?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc = db::get_document_by_rel(&conn, &rel_path)?
        .ok_or_else(|| "文档索引创建失败".to_string())?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
fn save_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
    content: String,
) -> Result<Document, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::save_document(&root, &rel_path, &content)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let doc = db::get_document_by_rel(&conn, &rel_path)?
        .ok_or_else(|| "文档索引更新失败".to_string())?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(doc)
}

#[tauri::command]
fn delete_document(
    app: AppHandle,
    state: State<'_, AppState>,
    rel_path: String,
) -> Result<(), String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    workspace::delete_document(&root, &rel_path)?;
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(())
}

#[tauri::command]
fn rescan_documents(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<Document>, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    workspace::sync_documents(&conn, &root)?;
    let docs = db::list_documents(&conn, None)?;
    let _ = app.emit("documents-changed", json!({}));
    Ok(docs)
}

#[tauri::command]
fn extract_todos(
    state: State<'_, AppState>,
    rel_path: String,
    selected_text: Option<String>,
) -> Result<Vec<workspace::TodoItem>, String> {
    let text = match selected_text {
        Some(text) if !text.trim().is_empty() => text,
        _ => {
            let root = state
                .config
                .read()
                .map_err(|_| "读取配置失败".to_string())?
                .workspace_root
                .clone();
            workspace::read_document(&root, &rel_path)?
        }
    };
    Ok(workspace::extract_todos(&text))
}

// ------------------------------------------------------------------ 命令：任务

fn make_task(state: &AppState, input: NewTaskDto) -> Result<Task, String> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err("任务标题不能为空".to_string());
    }
    let assigned_tool = input.assigned_tool.filter(|v| !v.trim().is_empty());
    if let Some(key) = &assigned_tool {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        if !bundle.tools.tools.contains_key(key) {
            return Err(format!("工具配置不存在: {key}"));
        }
    }
    let mut doc_ids = input.context_doc_ids.unwrap_or_default();
    doc_ids.retain(|id| !id.trim().is_empty());
    doc_ids.sort();
    doc_ids.dedup();
    Ok(Task::new(
        title,
        input.description.unwrap_or_default().trim().to_string(),
        assigned_tool,
        input.auto_run.unwrap_or(false),
        doc_ids,
    ))
}

#[tauri::command]
fn list_tasks(state: State<'_, AppState>, limit: Option<i64>) -> Result<Vec<Task>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_tasks(&conn, limit.unwrap_or(300).clamp(1, 1000))
}

#[tauri::command]
fn create_task(
    app: AppHandle,
    state: State<'_, AppState>,
    input: NewTaskDto,
) -> Result<Task, String> {
    let task = make_task(&state, input)?;
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::insert_task(&conn, &task)?;
    }
    let _ = app.emit("tasks-changed", json!({ "reason": "created", "taskId": task.id }));
    Ok(task)
}

#[tauri::command]
fn create_tasks_from_todos(
    app: AppHandle,
    state: State<'_, AppState>,
    inputs: Vec<NewTaskDto>,
) -> Result<Vec<Task>, String> {
    if inputs.is_empty() {
        return Err("没有可创建的任务".to_string());
    }
    let mut tasks = Vec::new();
    for input in inputs {
        tasks.push(make_task(&state, input)?);
    }
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        for task in &tasks {
            db::insert_task(&conn, task)?;
        }
    }
    let _ = app.emit(
        "tasks-changed",
        json!({ "reason": "created-from-meeting", "count": tasks.len() }),
    );
    Ok(tasks)
}

#[tauri::command]
fn update_task_status(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    status: String,
) -> Result<(), String> {
    const ALLOWED: [&str; 6] = ["todo", "queued", "running", "waiting_review", "done", "failed"];
    if !ALLOWED.contains(&status.as_str()) {
        return Err(format!("非法任务状态: {status}"));
    }
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        let progress = if status == "done" {
            Some(100)
        } else if status == "todo" {
            Some(0)
        } else {
            None
        };
        db::set_task_status(&conn, &id, &status, progress)?;
    }
    let _ = app.emit("tasks-changed", json!({ "reason": "status", "taskId": id }));
    Ok(())
}

#[tauri::command]
fn delete_task(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::delete_task(&conn, &id)?;
    }
    let _ = app.emit("tasks-changed", json!({ "reason": "deleted", "taskId": id }));
    Ok(())
}

#[tauri::command]
async fn dispatch_task(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    tool_key: Option<String>,
) -> Result<(), String> {
    let db_handle = state.db.clone();
    let cfg_handle = state.config.clone();
    let running = state.running.clone();
    runner::dispatch(
        db_handle,
        cfg_handle,
        running,
        id,
        tool_key,
        Arc::new(AppSink { app: app.clone() }),
    )
    .await
}

#[tauri::command]
fn abort_task(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    runner::abort_task(&state.running, &id)?;
    let _ = app.emit("tasks-changed", json!({ "reason": "abort", "taskId": id }));
    Ok(())
}

#[tauri::command]
fn get_task_log(state: State<'_, AppState>, id: String) -> Result<String, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let task = db::get_task(&conn, &id)?.ok_or_else(|| "任务不存在".to_string())?;
    Ok(runner::read_task_log(&root, &task))
}

// ------------------------------------------------------------------ 命令：额度与监控

fn quota_overview(state: &AppState) -> Result<Vec<ToolQuotaDto>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    let bundle = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?;
    let mut result = Vec::new();
    for key in config::ordered_tool_keys(&bundle.tools.tools) {
        let Some(tool) = bundle.tools.tools.get(&key) else {
            continue;
        };
        let summary = db::quota_summary(&conn, &key)?;
        let check = db::evaluate_quota(&conn, &key, tool)?;
        result.push(ToolQuotaDto {
            key: key.clone(),
            name: tool.name.clone(),
            mode: tool.mode.clone(),
            quota_type: tool.quota.as_ref().map(|q| q.quota_type.clone()),
            level: check.level,
            ratio: check.ratio,
            message: check.message,
            calls_5h: summary.calls_5h,
            calls_today: summary.calls_today,
            calls_month: summary.calls_month,
            input_tokens_month: summary.input_tokens_month,
            output_tokens_month: summary.output_tokens_month,
            cost_month: summary.cost_month,
            warn_threshold: tool
                .quota
                .as_ref()
                .map(|q| q.warn_threshold)
                .unwrap_or(0.8),
        });
    }
    Ok(result)
}

#[tauri::command]
fn get_quota_overview(state: State<'_, AppState>) -> Result<Vec<ToolQuotaDto>, String> {
    quota_overview(&state)
}

#[tauri::command]
fn reset_quota(
    state: State<'_, AppState>,
    tool_key: Option<String>,
) -> Result<Vec<ToolQuotaDto>, String> {
    {
        let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        db::reset_quota(&conn, tool_key.as_deref())?;
    }
    quota_overview(&state)
}

#[tauri::command]
fn list_quota_logs(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<QuotaLog>, String> {
    let conn = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
    db::list_quota_logs(&conn, limit.unwrap_or(100).clamp(1, 1000))
}

async fn resolve_executable_path(executable: &str) -> Option<String> {
    let trimmed = executable.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = std::path::Path::new(trimmed);
    if direct.is_file() {
        return Some(direct.to_string_lossy().to_string());
    }
    let line = if cfg!(target_os = "windows") {
        format!("where {trimmed}")
    } else {
        format!("command -v {trimmed}")
    };
    let mut cmd = runner::shell_command(&line);
    match tokio::time::timeout(Duration::from_secs(6), cmd.output()).await {
        Ok(Ok(output)) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            text.lines()
                .map(|l| l.trim())
                .find(|l| !l.is_empty())
                .map(|s| s.to_string())
        }
        _ => None,
    }
}

async fn probe_version(executable: &str) -> Option<String> {
    let line = format!("{executable} --version");
    let mut cmd = runner::shell_command(&line);
    match tokio::time::timeout(Duration::from_secs(8), cmd.output()).await {
        Ok(Ok(output)) => {
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let text = if !stdout.is_empty() { stdout } else { stderr };
            text.lines()
                .map(|l| l.trim())
                .find(|l| !l.is_empty())
                .map(|l| l.chars().take(120).collect::<String>())
        }
        _ => None,
    }
}

#[tauri::command]
async fn probe_tools(state: State<'_, AppState>) -> Result<Vec<ToolProbeDto>, String> {
    let tools: Vec<(String, String, String, String)> = {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        config::ordered_tool_keys(&bundle.tools.tools)
            .into_iter()
            .filter_map(|key| {
                bundle.tools.tools.get(&key).map(|tool| {
                    (
                        key,
                        tool.name.clone(),
                        tool.mode.clone(),
                        tool.executable.clone(),
                    )
                })
            })
            .collect()
    };

    let mut result = Vec::new();
    for (key, name, mode, executable) in tools {
        let path = resolve_executable_path(&executable).await;
        let found = path.is_some();
        let version = if found {
            if mode == "desktop" {
                Some("桌面应用已安装".to_string())
            } else {
                probe_version(&executable).await
            }
        } else {
            None
        };
        result.push(ToolProbeDto {
            key,
            name,
            mode,
            executable,
            found,
            version,
            path,
        });
    }
    Ok(result)
}

// ------------------------------------------------------------------ 命令：设置

#[tauri::command]
fn get_tools_yaml(state: State<'_, AppState>) -> Result<String, String> {
    let bundle = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?;
    Ok(bundle.raw_yaml.clone())
}

#[tauri::command]
async fn save_tools_yaml_text(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> Result<BootstrapDto, String> {
    let (root, old_host, old_port) = {
        let bundle = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?;
        (
            bundle.workspace_root.clone(),
            config::sanitize_mcp_host(&bundle.tools.mcp_server.host),
            bundle.tools.mcp_server.port,
        )
    };

    let bundle = config::save_tools_yaml(&root, &text)?;
    let new_host = config::sanitize_mcp_host(&bundle.tools.mcp_server.host);
    let new_port = bundle.tools.mcp_server.port;
    {
        let mut guard = state
            .config
            .write()
            .map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }
    if old_host != new_host || old_port != new_port {
        restart_mcp(&app, &state).await?;
    }
    build_bootstrap(&state)
}

#[tauri::command]
fn update_scheduler_settings(
    state: State<'_, AppState>,
    enabled: bool,
    interval_seconds: u64,
    max_concurrency: usize,
) -> Result<BootstrapDto, String> {
    let root = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?
        .workspace_root
        .clone();
    let bundle =
        config::update_scheduler(&root, enabled, interval_seconds, max_concurrency)?;
    {
        let mut guard = state
            .config
            .write()
            .map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }
    build_bootstrap(&state)
}

#[tauri::command]
async fn set_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<BootstrapDto, String> {
    let new_root = PathBuf::from(path.trim());
    if new_root.as_os_str().is_empty() {
        return Err("工作区路径不能为空".to_string());
    }
    if !state
        .running
        .lock()
        .map_err(|_| "运行状态不可用".to_string())?
        .is_empty()
    {
        return Err("仍有任务正在运行，请先等待完成或手动中止后再切换工作区".to_string());
    }

    config::ensure_layout(&new_root)?;
    let bundle = config::load_config(&new_root)?;
    let db_path = new_root.join("data").join("work_assistant.db");
    let new_conn = db::init(&db_path)?;
    workspace::sync_documents(&new_conn, &new_root)?;
    config::save_client_workspace(&new_root)?;

    {
        let mut guard = state.db.lock().map_err(|_| "数据库不可用".to_string())?;
        *guard = new_conn;
    }
    {
        let mut guard = state
            .config
            .write()
            .map_err(|_| "配置不可用".to_string())?;
        *guard = bundle;
    }

    scheduler::start_meeting_watcher(
        app.clone(),
        state.db.clone(),
        state.config.clone(),
        state.watcher.clone(),
    )?;
    restart_mcp(&app, &state).await?;
    let _ = app.emit(
        "workspace-changed",
        json!({ "workspaceRoot": new_root.to_string_lossy() }),
    );
    build_bootstrap(&state)
}

// ------------------------------------------------------------------ 命令：MCP

#[tauri::command]
fn get_mcp_status(state: State<'_, AppState>) -> Result<McpStatus, String> {
    Ok(state
        .mcp_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default())
}

#[tauri::command]
async fn restart_mcp_server(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<McpStatus, String> {
    restart_mcp(&app, &state).await?;
    Ok(state
        .mcp_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default())
}

fn mcp_url(state: &AppState) -> Result<String, String> {
    let bundle = state
        .config
        .read()
        .map_err(|_| "读取配置失败".to_string())?;
    Ok(format!(
        "http://{}:{}/mcp",
        config::sanitize_mcp_host(&bundle.tools.mcp_server.host),
        bundle.tools.mcp_server.port
    ))
}

#[tauri::command]
fn mcp_config_snippet(state: State<'_, AppState>) -> Result<McpSnippetDto, String> {
    let url = mcp_url(&state)?;
    let value = json!({
        "mcpServers": {
            "workassistant": {
                "url": url
            }
        }
    });
    Ok(McpSnippetDto {
        url: url.clone(),
        json: serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?,
        cli: format!("claude mcp add --transport http workassistant {url}"),
    })
}

fn node_executable() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Ok(program_files) = std::env::var("ProgramFiles") {
            let candidate = Path::new(&program_files).join("nodejs").join("node.exe");
            if candidate.is_file() {
                return candidate.to_string_lossy().to_string();
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for candidate in ["/opt/homebrew/bin/node", "/usr/local/bin/node"] {
            if Path::new(candidate).is_file() {
                return candidate.to_string();
            }
        }
    }
    "node".to_string()
}

fn mcp_client_candidates() -> Vec<(String, String, PathBuf)> {
    let mut list = Vec::new();
    if let Some(config_dir) = dirs::config_dir() {
        list.push((
            "claude_desktop".to_string(),
            "Claude Desktop".to_string(),
            config_dir
                .join("Claude")
                .join("claude_desktop_config.json"),
        ));
    }
    if let Some(local_dir) = dirs::data_local_dir() {
        list.push((
            "claude_desktop_3p".to_string(),
            "Claude Desktop (Claude-3p)".to_string(),
            local_dir
                .join("Claude-3p")
                .join("claude_desktop_config.json"),
        ));
    }
    if let Some(home) = dirs::home_dir() {
        list.push((
            "antigravity".to_string(),
            "Antigravity CLI / IDE".to_string(),
            home.join(".gemini").join("config").join("mcp_config.json"),
        ));
    }
    list
}

#[tauri::command]
fn detect_mcp_clients() -> Vec<McpClientDto> {
    mcp_client_candidates()
        .into_iter()
        .map(|(key, name, path)| McpClientDto {
            key,
            name,
            exists: path.exists(),
            path: path.to_string_lossy().to_string(),
        })
        .collect()
}

#[tauri::command]
fn write_mcp_config_file(state: State<'_, AppState>, path: String) -> Result<String, String> {
    let url = mcp_url(&state)?;
    let target = PathBuf::from(path.trim());
    if target.as_os_str().is_empty() {
        return Err("配置文件路径为空".to_string());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }

    let mut root = if target.exists() {
        let raw = fs::read_to_string(&target).map_err(|e| format!("读取配置失败: {e}"))?;
        if raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&raw)
                .map_err(|e| format!("目标文件不是合法 JSON，请手动合并: {e}"))?
        }
    } else {
        json!({})
    };
    if !root.is_object() {
        root = json!({});
    }

    let lower = target.to_string_lossy().to_lowercase();
    let entry = if lower.contains("antigravity")
        || lower.contains("windsurf")
        || lower.contains(".gemini")
    {
        json!({ "serverUrl": url })
    } else if lower.ends_with("claude_desktop_config.json") {
        // Claude Desktop 的该配置文件只接受本机 stdio 命令，远端 HTTP 需经本地桥接
        let root = state
            .config
            .read()
            .map_err(|_| "读取配置失败".to_string())?
            .workspace_root
            .clone();
        let bridge = root.join("config").join("mcp_stdio_bridge.js");
        json!({
            "command": node_executable(),
            "args": [bridge.to_string_lossy().to_string(), url]
        })
    } else {
        json!({ "url": url })
    };

    {
        let obj = root.as_object_mut().expect("object checked");
        let servers = obj.entry("mcpServers").or_insert_with(|| json!({}));
        if !servers.is_object() {
            *servers = json!({});
        }
        servers
            .as_object_mut()
            .expect("mcpServers object")
            .insert("workassistant".to_string(), entry);
    }

    if target.exists() {
        let backup = target.with_extension("json.bak");
        let _ = fs::copy(&target, &backup);
    }
    let text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    fs::write(&target, text).map_err(|e| format!("写入配置失败: {e}"))?;
    Ok(target.to_string_lossy().to_string())
}

// ------------------------------------------------------------------ 启动

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            init_app(app.handle())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap,
            open_workspace_dir,
            open_output_dir,
            open_document,
            list_documents,
            read_document_content,
            create_document,
            save_document,
            delete_document,
            rescan_documents,
            extract_todos,
            list_tasks,
            create_task,
            create_tasks_from_todos,
            update_task_status,
            delete_task,
            dispatch_task,
            abort_task,
            get_task_log,
            get_quota_overview,
            reset_quota,
            list_quota_logs,
            probe_tools,
            get_tools_yaml,
            save_tools_yaml_text,
            update_scheduler_settings,
            set_workspace,
            get_mcp_status,
            restart_mcp_server,
            mcp_config_snippet,
            detect_mcp_clients,
            write_mcp_config_file
        ])
        .run(tauri::generate_context!())
        .expect("启动 WorkAssistant 失败");
}
